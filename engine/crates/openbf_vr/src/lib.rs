//! OpenBF VR shared tracking, graphics backend and bundled desktop extension.
//!
//! Provides OpenXR stereo headset rendering, motion-controller spatial aim and
//! melee/grenade tracking, curved visor HUD compositing, and VR menu cursor
//! interaction via [`extensions::runtime::EngineExtension`].

#[cfg(any(windows, target_os = "linux", all(test, target_os = "macos")))]
mod actions;
#[cfg(any(windows, target_os = "linux", all(test, target_os = "macos")))]
mod gesture;
#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "android",
    all(test, target_os = "macos")
))]
mod graphics;
#[cfg(target_os = "android")]
pub use graphics::{headset, Atlas};

#[cfg(any(windows, target_os = "linux", all(test, target_os = "macos")))]
mod panel;
#[cfg(any(windows, target_os = "linux", all(test, target_os = "macos")))]
mod rig;
#[cfg(any(windows, target_os = "linux", all(test, target_os = "macos")))]
mod session;
pub mod tracking;

use anyhow::Result;
use extensions::runtime::{EarlyDisplayContext, EngineExtension};
use extensions::{bundled_vr_manifest, ExtensionManifest};

/// Bundled OpenBF VR extension descriptor.
#[derive(Debug, Default, Clone, Copy)]
pub struct VrExtension;

impl EngineExtension for VrExtension {
    fn manifest(&self) -> ExtensionManifest {
        bundled_vr_manifest(true)
    }

    fn early_init_display(&self) -> Result<Box<dyn EarlyDisplayContext>> {
        #[cfg(any(windows, target_os = "linux"))]
        {
            let loader = std::env::var_os("OPENBF_XR_LOADER");
            Ok(Box::new(session::Runtime::new(loader)?))
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            anyhow::bail!("OpenBF VR is only supported on Windows and Linux")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use extensions::{
        Capability, ExclusiveCapability, ExtensionKind, ExtensionOrigin, OPENBF_VR_ID,
    };

    #[test]
    fn vr_extension_declares_expected_manifest_and_exclusive_display_capability() {
        let ext = VrExtension;
        let m = ext.manifest();
        assert_eq!(m.id, OPENBF_VR_ID);
        assert_eq!(m.name, "OpenBF VR");
        assert_eq!(m.kind, ExtensionKind::EngineExtension);
        assert_eq!(m.origin, ExtensionOrigin::Bundled);
        assert!(m.capabilities.contains(&Capability::DisplayBackend));
        assert!(m.capabilities.contains(&Capability::StereoPresentation));
        assert!(m.capabilities.contains(&Capability::TrackedWeapons));
        assert_eq!(
            m.exclusive_capabilities,
            vec![ExclusiveCapability::DisplayBackend]
        );
        #[cfg(any(windows, target_os = "linux"))]
        assert!(m.supported);
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn invalid_openxr_loader_override_fails_early_init_cleanly() {
        // Exercise the real initialization path without mutating process-wide
        // environment variables or connecting to an installed headset.
        let res = session::Runtime::new(Some("nonexistent_openxr_loader_12345.dll".into()));
        assert!(res.is_err());
    }
}
