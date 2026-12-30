//! USB only. Pin every operation to the same Quest and never uninstall the app.
use anyhow::{bail, ensure, Context, Result};
use std::{path::Path, process::Command};

const DIR: &str = "/sdcard/Android/data/org.openbf.quest/files";
const PACKAGE: &str = "org.openbf.quest";

pub(super) fn run(adb: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new(adb);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd
        .args(args)
        .output()
        .context("Can't run adb. Select Android SDK Platform-Tools in the Quest tab")?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if !out.status.success() {
        bail!("{} {}", text, String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(text)
}

// Match the whole model. Never send APKs or game files to an arbitrary Android device.
fn quest_model(reported: &str) -> Option<&'static str> {
    let model = reported.trim().to_ascii_lowercase();
    let model = model
        .strip_prefix("meta ")
        .or_else(|| model.strip_prefix("oculus "))
        .unwrap_or(&model);
    match model {
        "quest 2" => Some("Quest 2"),
        "quest pro" => Some("Quest Pro"),
        "quest 3" => Some("Quest 3"),
        "quest 3s" => Some("Quest 3S"),
        _ => None,
    }
}

pub(super) fn deploy(
    mut adb: impl FnMut(&[&str]) -> Result<String>,
    apk: Option<&Path>,
    pack: Option<&Path>,
    progress: impl Fn(&str),
) -> Result<String> {
    let serial =
        adb(&["-d", "get-serialno"]).context("Connect one USB headset and accept USB debugging")?;
    ensure!(
        !serial.is_empty() && serial != "unknown",
        "No USB headset found"
    );
    let mut device = |args: &[&str]| adb(&[&["-s", serial.as_str()][..], args].concat());
    let reported = device(&["shell", "getprop", "ro.product.model"])?;
    let model = quest_model(&reported).with_context(|| {
        format!("Expected Quest 2, Quest Pro, Quest 3 or Quest 3S. Device reported '{reported}'")
    })?;
    let Some(apk) = apk else {
        return Ok(format!("{model} connected"));
    };
    let staged = format!("{DIR}/openbf.pak.partial");
    let dest = format!("{DIR}/openbf.pak");
    let path = |p: &Path| p.to_str().map(str::to_owned).context("Choose a UTF-8 path");
    let mut digest = String::new();
    if let Some(pack) = pack {
        progress("Checking game data and available space...");
        let archive =
            pak::Archive::open(pack)?.context("Invalid openbf.pak. Rebuild game data.")?;
        for prefix in ["assets_baked/", "missions/"] {
            ensure!(
                archive.names().any(|n| n.starts_with(prefix)),
                "Missing {prefix} in openbf.pak"
            );
        }

        let df = device(&["shell", "df", "-k", "/sdcard"])?;
        let free = df
            .lines()
            .last()
            .and_then(|s| s.split_whitespace().nth(3))
            .and_then(|s| s.parse::<u64>().ok())
            .context("Can't read Quest free space")?;
        ensure!(
            free >= pack.metadata()?.len().div_ceil(1024),
            "Not enough free space for a staged copy on Quest"
        );
        digest = crate::build_stamp::sha256_file(pack)?;
    }
    progress("Installing OpenBF VR...");
    let result = device(&["install", "-r", "--pkg", PACKAGE, &path(apk)?])?;
    ensure!(
        result.lines().any(|s| s.trim() == "Success"),
        "APK installation failed: {result}"
    );
    let Some(pack) = pack else {
        return Ok("APK installed. Game data unchanged.".into());
    };
    progress("APK installed. Copying game data over USB...");
    device(&["shell", "mkdir", "-p", DIR])
        .context("APK installed but Quest data folder unavailable")?;
    let transfer = (|| -> Result<()> {
        device(&["push", &path(pack)?, &staged])?;
        progress("APK installed. Verifying game data on Quest...");
        let output = device(&["shell", "sha256sum", &staged])?;
        ensure!(
            output.split_whitespace().next() == Some(digest.as_str()),
            "SHA-256 mismatch"
        );
        device(&["shell", "mv", "-f", &staged, &dest])?;
        Ok(())
    })();
    if let Err(err) = transfer {
        let _ = device(&["shell", "rm", "-f", &staged]);
        return Err(err.context("APK installed but game data transfer failed"));
    }
    Ok("APK installed and game data verified. Open OpenBF VR on Quest.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn reject_other_device_before_install() {
        for reported in ["", "Phone", "Quest", "Quest 1", "Quest 30", "Quest 3S clone"] {
            let result = deploy(
                |args| match args {
                    ["-d", "get-serialno"] => Ok("usb".into()),
                    ["-s", "usb", "shell", "getprop", "ro.product.model"] => Ok(reported.into()),
                    _ => panic!("unexpected {args:?}"),
                },
                Some(Path::new("test.apk")),
                None,
                |_| {},
            );
            assert!(result.unwrap_err().to_string().contains("Expected Quest"));
        }
    }

    #[test]
    fn usb_probe_reports_the_connected_model_without_writes() {
        for (reported, expected) in [
            ("Quest 2", "Quest 2"),
            ("Quest Pro", "Quest Pro"),
            ("Quest 3", "Quest 3"),
            ("Quest 3S", "Quest 3S"),
            ("Meta Quest 3s", "Quest 3S"),
            (" Oculus Quest 2 ", "Quest 2"),
        ] {
            let message = deploy(
                |args| match args {
                    ["-d", "get-serialno"] => Ok("usb".into()),
                    ["-s", "usb", "shell", "getprop", "ro.product.model"] => Ok(reported.into()),
                    _ => panic!("unexpected {args:?}"),
                },
                None,
                None,
                |_| {},
            )
            .unwrap();
            assert_eq!(message, format!("{expected} connected"));
        }
    }

    #[test]
    fn apk_only_never_writes_data() {
        for model in ["Quest 2", "Quest Pro", "Quest 3", "Quest 3S"] {
            let mut installed = false;
            deploy(
                |args| match args {
                    ["-d", "get-serialno"] => Ok("usb".into()),
                    ["-s", "usb", "shell", "getprop", "ro.product.model"] => Ok(model.into()),
                    ["-s", "usb", "install", "-r", "--pkg", PACKAGE, "my game.apk"] => {
                        installed = true;
                        Ok("Success".into())
                    }
                    _ => panic!("unexpected {args:?}"),
                },
                Some(Path::new("my game.apk")),
                None,
                |_| {},
            )
            .unwrap();
            assert!(installed);
        }
    }

    #[test]
    fn staged_pack_requires_space_install_and_matching_hash() {
        let dir = std::env::temp_dir().join(format!("quest-pack-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("stub");
        std::fs::write(&stub, b"example").unwrap();
        let pak = dir.join(pak::PAK_NAME);
        pak::write_pack_at(
            &stub,
            &dir.join("out"),
            &pak,
            &[
                ("assets_baked/sample".into(), stub.clone()),
                ("missions/sample".into(), stub.clone()),
            ],
            0,
        )
        .unwrap();
        let hash = format!("{:x}", Sha256::digest(std::fs::read(&pak).unwrap()));
        for (case, model) in [
            ("space", "Quest 2"),
            ("install", "Quest Pro"),
            ("push", "Quest 3S"),
            ("hash", "Quest 3"),
            ("success", "Quest 2"),
            ("success", "Quest Pro"),
            ("success", "Quest 3"),
            ("success", "Quest 3S"),
        ] {
            let mut calls = Vec::new();
            let result = deploy(
                |args| {
                    if args == ["-d", "get-serialno"] {
                        return Ok("usb".into());
                    }
                    assert_eq!(&args[..2], ["-s", "usb"]);
                    let args = &args[2..];
                    let op = if args[0] == "shell" { args[1] } else { args[0] };
                    calls.push(op.to_string());
                    match op {
                        "getprop" => Ok(model.into()),
                        "df" => Ok(format!(
                            "/dev/fuse 100 50 {} 50% /sdcard",
                            if case == "space" { 0 } else { 50 }
                        )),
                        "install" if case == "install" => Ok("Failure".into()),
                        "push" if case == "push" => bail!("USB disconnected"),
                        "install" => Ok("Success".into()),
                        "sha256sum" if case == "hash" => Ok("bad".into()),
                        "sha256sum" => Ok(hash.clone()),
                        "push" | "rm" => {
                            assert!(args.last().unwrap().ends_with(".partial"));
                            Ok(String::new())
                        }
                        "mkdir" | "mv" => Ok(String::new()),
                        _ => panic!("unexpected {args:?}"),
                    }
                },
                Some(&stub),
                Some(&pak),
                |_| {},
            );
            assert_eq!(result.is_ok(), case == "success", "{result:?}");
            assert_eq!(calls.iter().any(|s| s == "mv"), case == "success");
            assert_eq!(
                calls.iter().any(|s| s == "rm"),
                matches!(case, "hash" | "push")
            );
            assert_eq!(calls.iter().any(|s| s == "install"), case != "space");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "set OPENBF_TEST_PAK to a local game archive, no USB access"]
    fn local_pack_preflight() {
        let pack = std::env::var_os("OPENBF_TEST_PAK").unwrap();
        let result = deploy(
            |args| match args {
                ["-d", "get-serialno"] => Ok("mock".into()),
                ["-s", "mock", "shell", "getprop", "ro.product.model"] => Ok("Quest 3".into()),
                ["-s", "mock", "shell", "df", "-k", "/sdcard"] => {
                    Ok("/dev/fuse 99999999 0 99999999 0% /sdcard".into())
                }
                ["-s", "mock", "install", ..] => bail!("preflight completed"),
                _ => panic!("unexpected {args:?}"),
            },
            Some(Path::new("mock.apk")),
            Some(Path::new(&pack)),
            |_| {},
        );
        assert_eq!(result.unwrap_err().to_string(), "preflight completed");
    }

    #[test]
    #[ignore = "needs one authorized Quest over USB, read only"]
    fn usb_probe() {
        let adb = std::env::var_os("ADB").unwrap_or_else(|| "adb".into());
        deploy(|args| run(Path::new(&adb), args), None, None, |_| {}).unwrap();
    }
}
