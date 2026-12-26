//! GameActivity entry, app storage and Android logging for the shared shell.

use std::ffi::{c_char, CString};

use anyhow::{bail, Context, Result};
use winit::platform::android::activity::AndroidApp;

pub mod openxr;
mod touch_check;

#[link(name = "log")]
extern "C" {
    fn __android_log_write(priority: i32, tag: *const c_char, text: *const c_char) -> i32;
}

pub fn log(message: &str) {
    if let Ok(text) = CString::new(message) {
        // The tag and text remain live throughout the call to liblog.
        unsafe { __android_log_write(4, c"OpenBF".as_ptr(), text.as_ptr()) };
    }
}

#[no_mangle]
fn android_main(app: AndroidApp) {
    if let Err(error) = run(app) {
        log(&format!("OpenBF startup failed: {error:#}"));
    }
}

/// Use the app's private directory, or an isolated directory in a headless test.
pub fn init_storage(private: &std::path::Path) {
    crate::profile::ANDROID_DATA_DIR.get_or_init(|| private.join("openbf_data"));
}

fn run(app: AndroidApp) -> Result<()> {
    let private = app
        .internal_data_path()
        .context("Private app storage is unavailable")?;
    init_storage(&private);

    let root = app.external_data_path().unwrap_or(private);
    let assets = root.join("assets_baked");
    let missions = root.join("missions");
    let xr = openxr::OpenXr::create(&app)?;
    if !(assets.is_dir() && missions.is_dir()) {
        let pack_path = root.join(pak::PAK_NAME);
        if !pack_path.is_file() {
            return touch_check::run(app, xr, root);
        }
        pak::select_archive(&pack_path, &["assets_baked", "missions"])
            .with_context(|| format!("Could not open {}", pack_path.display()))?;
        // Keep partial loose trees from shadowing a valid pack.
        let packed = root.join(".openbf-pack");
        let assets = packed.join("assets_baked");
        let missions = packed.join("missions");
        if !(pak::mount(&assets, "assets_baked") && pak::mount(&missions, "missions")) {
            bail!("Could not mount openbf.pak");
        }
        match galactic::mount_quest_supplement(&assets, &root.join("galactic")) {
            Ok(true) => log("Mounted Galactic Conquest alongside openbf.pak"),
            Ok(false) => {}
            Err(e) => log(&format!("Ignoring invalid Galactic Conquest supplement: {e}")),
        }
        log("Starting OpenBF shell from openbf.pak");
        return crate::android_runtime::windowed::run_android_shell(app, assets, missions, xr);
    }

    log("Starting OpenBF shell from loose data");
    crate::android_runtime::windowed::run_android_shell(app, assets, missions, xr)
}
