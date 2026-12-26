//! Owns the OpenXR session, its Touch sample and the active frame's eye views.

mod vulkan;

use std::{ffi::c_void, ptr::NonNull, rc::Rc, sync::Arc};

use ::openxr::{self as xr, sys::Handle};
use anyhow::{bail, Context, Result};
use gilrs::Button;
use winit::{platform::android::activity::AndroidApp, window::Window};

use crate::rumble::{Feedback, TouchHands};

extern "C" {
    fn openbf_xr_create(
        vm: *mut c_void,
        instance: *mut c_void,
        system: u64,
        vulkan: bool,
        touch_plus: bool,
        flip: bool,
        synchronous: bool,
        capture_mask: bool,
    ) -> *mut c_void;
    fn openbf_xr_destroy(xr: *mut c_void);
    fn openbf_xr_window(xr: *mut c_void, size: *mut u32, mono: *mut u32) -> *mut c_void;
    fn openbf_xr_shrink_surface(xr: *mut c_void) -> i32;
    fn openbf_xr_poll(xr: *mut c_void) -> i32;
    fn openbf_xr_begin(xr: *mut c_void, sample: *mut TouchSample) -> i32;
    fn openbf_xr_tracking_epoch(xr: *mut c_void) -> u32;
    fn openbf_xr_hands(xr: *mut c_void, poses: *mut XrPose);
    fn openbf_xr_haptics(xr: *mut c_void, hands: u32, amplitude: f32, duration_ns: i64);
    fn openbf_xr_views(xr: *mut c_void, views: *mut XrView) -> i32;
    fn openbf_xr_panel(xr: *mut c_void, pose: *mut XrPose, extent: *mut f32) -> i32;
    fn openbf_xr_end(xr: *mut c_void, submission: u32);
}

/// OpenXR LOCAL coordinates, with +X right, +Y up and -Z forward.
/// The quaternion is XYZW. FOV angles are left, right, up and down in radians.
/// The atlas rectangle is x, y, width and height from the top left in pixels.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct XrView {
    pub position: [f32; 3],
    pub orientation: [f32; 4],
    pub fov: [f32; 4],
    pub rect: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<XrView>() == 60);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct XrPose {
    pub position: [f32; 3],
    pub orientation: [f32; 4],
    pub tracked: u32,
}

const _: () = assert!(std::mem::size_of::<XrPose>() == 32);

/// Matches the C sample. Button indices match the OpenXR action order.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TouchSample {
    pub axes: [f32; 4],
    /// Native action bits that were sampled as pressed.
    pub buttons: u32,
    /// Native action bits (including sticks) with a valid reading, independently of session focus.
    pub active_buttons: u32,
    pub focused: u32,
    y_change_time_ns: i64,
    x_change_time_ns: i64,
    r3_change_time_ns: i64,
}

const _: () = assert!(std::mem::size_of::<TouchSample>() == 56);

impl TouchSample {
    // Touch sensors are excluded from loading and neutral rearm checks.
    const LEFT_THUMBREST: u32 = 1 << 13;
    const RIGHT_THUMBREST: u32 = 1 << 14;

    pub fn button_bits(self) -> u32 {
        self.buttons & !(Self::LEFT_THUMBREST | Self::RIGHT_THUMBREST)
    }

    /// None means the runtime did not observe the thumbrest touch sensor.
    pub fn left_thumbrest_state(self) -> Option<bool> {
        self.action_state(Self::LEFT_THUMBREST)
    }

    pub fn right_thumbrest_state(self) -> Option<bool> {
        self.action_state(Self::RIGHT_THUMBREST)
    }

    pub fn right_stick(self) -> Option<[f32; 2]> {
        (self.active_buttons & (1 << 1) != 0).then_some([self.axes[2], self.axes[3]])
    }

    /// Latest observed change in the OpenXR clock, or none for inactive input.
    pub fn y_changed_at_ns(self) -> Option<i64> {
        (self.y_change_time_ns != 0).then_some(self.y_change_time_ns)
    }

    pub fn x_changed_at_ns(self) -> Option<i64> {
        (self.x_change_time_ns != 0).then_some(self.x_change_time_ns)
    }

    pub fn r3_changed_at_ns(self) -> Option<i64> {
        (self.r3_change_time_ns != 0).then_some(self.r3_change_time_ns)
    }

    pub fn pressed(self, button: Button) -> bool {
        Self::button_mask(button).is_some_and(|mask| self.buttons & mask != 0)
    }

    /// None means the runtime did not observe this button, not that it was up.
    pub fn button_state(self, button: Button) -> Option<bool> {
        self.action_state(Self::button_mask(button)?)
    }

    fn action_state(self, mask: u32) -> Option<bool> {
        (self.active_buttons & mask != 0).then_some(self.buttons & mask != 0)
    }

    fn button_mask(button: Button) -> Option<u32> {
        let bit = match button {
            Button::LeftTrigger2 => 2,
            Button::RightTrigger2 => 3,
            Button::LeftTrigger => 4,
            Button::RightTrigger => 5,
            Button::South => 6,
            Button::East => 7,
            Button::West => 8,
            Button::North => 9,
            Button::LeftThumb => 10,
            Button::RightThumb => 11,
            Button::Start => 12,
            _ => return None,
        };
        Some(1 << bit)
    }
}

pub struct OpenXr {
    handle: NonNull<c_void>,
    native: Option<vulkan::NativeVulkan>,
    // The C adapter borrows the instance until openbf_xr_destroy.
    instance: xr::Instance,
}

impl OpenXr {
    pub fn play_haptics(&self, feedback: &Feedback, strength: f32) {
        if let Some((amplitude, duration_ns)) = feedback.touch_vibration(strength) {
            unsafe {
                openbf_xr_haptics(
                    self.handle.as_ptr(),
                    feedback.hands as u32,
                    amplitude,
                    duration_ns,
                )
            };
        }
    }

    pub fn stop_haptics(&self) {
        unsafe { openbf_xr_haptics(self.handle.as_ptr(), TouchHands::Both as u32, 0.0, 0) };
    }

    pub fn create(app: &AndroidApp) -> Result<Rc<Self>> {
        if std::env::var("OPENBF_XR_ANDROID_SURFACE").as_deref() != Ok("1") {
            match Self::create_with(app, true) {
                Ok(xr) => return Ok(Rc::new(xr)),
                Err(error) => super::log(&format!(
                    "Native Vulkan OpenXR unavailable: {error:#}; using Android Surface"
                )),
            }
        }
        Self::create_with(app, false).map(Rc::new)
    }

    fn create_with(app: &AndroidApp, vulkan: bool) -> Result<Self> {
        // GameActivity owns both JNI references for the lifetime of this session.
        let platform = unsafe { xr::AndroidPlatformInfo::new(app.vm_as_ptr(), app.activity_as_ptr()) };
        let entry = xr::Entry::linked(&platform).context("initialize Android OpenXR loader")?;
        let available = entry.enumerate_extensions()?;
        let mut ext = xr::ExtensionSet::default();
        ext.khr_android_create_instance = true;
        ext.meta_touch_controller_plus = available.meta_touch_controller_plus;
        if vulkan {
            ext.khr_vulkan_enable2 = true;
            let capture = std::env::var_os("OPENBF_XR_VISIBILITY_MASK_DIR")
                .is_some_and(|dir| !dir.is_empty());
            ext.khr_visibility_mask = capture && available.khr_visibility_mask;
            if capture && !ext.khr_visibility_mask {
                super::log("OpenXR visibility mask extension unavailable");
            }
        } else {
            ext.khr_opengl_es_enable = true;
            ext.khr_android_surface_swapchain = true;
            ext.fb_composition_layer_image_layout = available.fb_composition_layer_image_layout;
            ext.fb_android_surface_swapchain_create = available.fb_android_surface_swapchain_create;
        }
        let app_info = xr::ApplicationInfo {
            application_name: "OpenBF Quest 3",
            engine_name: "OpenBF",
            // The previous Quest adapter used XR_API_VERSION_1_0 from the
            // 1.1.49 SDK. Meta's runtime uses the patch number to select its
            // Touch aim pose, and the weapon model is calibrated for 1.0.49.
            api_version: xr::Version::new(1, 0, 49),
            ..Default::default()
        };
        let (instance, system) = openbf_vr::headset(&entry, &platform, &app_info, &ext)?;
        let handle = unsafe {
            openbf_xr_create(
                app.vm_as_ptr(),
                instance.as_raw().into_raw() as *mut c_void,
                system.into_raw(),
                vulkan,
                ext.meta_touch_controller_plus,
                ext.fb_composition_layer_image_layout,
                ext.fb_android_surface_swapchain_create,
                ext.khr_visibility_mask,
            )
        };
        let mut xr = Self {
            handle: NonNull::new(handle).context("OpenXR initialization failed")?,
            native: None,
            instance,
        };
        if vulkan {
            vulkan::NativeVulkan::initialize(&mut xr, system, AndroidApp::sdk_version() as u32)?;
        }
        Ok(xr)
    }

    pub fn poll(&self) -> Result<()> {
        if unsafe { openbf_xr_poll(self.handle.as_ptr()) } < 0 {
            bail!("OpenXR session ended");
        }
        Ok(())
    }

    pub fn uses_native_vulkan(&self) -> bool {
        self.native.is_some()
    }

    /// Drop the renderer before this session to release its swapchain producer.
    pub fn renderer(&self, window: Arc<Window>) -> Result<render::Renderer> {
        if let Some(native) = self.native.as_ref() {
            return native.renderer();
        }
        match self.surface_renderer(window.clone()) {
            Ok(renderer) => Ok(renderer),
            Err(error) => {
                super::log(&format!("OpenXR Vulkan Surface setup failed: {error:#}"));
                // The failed renderer and its handles dropped before replacement.
                if unsafe { openbf_xr_shrink_surface(self.handle.as_ptr()) } != 1 {
                    return Err(error);
                }
                self.surface_renderer(window)
                    .context("Vulkan setup for the compact OpenXR Surface")
            }
        }
    }

    fn surface_renderer(&self, window: Arc<Window>) -> Result<render::Renderer> {
        let mut size = [0; 2];
        let mut mono = [0; 4];
        let native = unsafe { openbf_xr_window(self.handle.as_ptr(), size.as_mut_ptr(), mono.as_mut_ptr()) };
        let native = NonNull::new(native).context("No Android surface for OpenXR")?;
        let renderer = unsafe { render::Renderer::new_android_surface(window, native, size, mono) }?;
        if let Some((adapter, device)) = renderer.android_surface_limits() {
            super::log(&format!(
                "OpenXR Vulkan atlas {}x{}, mono {}x{} at ({},{}), max 2D GPU adapter/device={adapter}/{device}",
                size[0], size[1], mono[2], mono[3], mono[0], mono[1],
            ));
        }
        Ok(renderer)
    }

    pub fn begin(self: &Rc<Self>) -> Result<Option<(XrFrame, TouchSample)>> {
        let mut sample = TouchSample::default();
        let status = unsafe { openbf_xr_begin(self.handle.as_ptr(), &mut sample) };
        match status {
            0 => Ok(None),
            1 | 2 => {
                let visible = status == 2;
                let submission = if visible { Submission::Flat } else { Submission::None };
                let frame = XrFrame { xr: self.clone(), visible, submission, stereo_image: None };
                Ok(Some((frame, sample)))
            }
            _ => bail!("OpenXR frame failed"),
        }
    }
}

impl Drop for OpenXr {
    fn drop(&mut self) {
        if let Some(native) = self.native.as_mut() {
            native.release_wgpu_images();
        }
        unsafe { openbf_xr_destroy(self.handle.as_ptr()) };
    }
}

#[repr(u32)]
#[derive(Clone, Copy, PartialEq)]
enum Submission {
    None,
    Flat,
    Stereo,
}

pub struct XrFrame {
    xr: Rc<OpenXr>,
    pub visible: bool,
    submission: Submission,
    stereo_image: Option<(wgpu::Texture, f32)>,
}

impl XrFrame {
    /// Native Vulkan can use the runtime image as its stereo atlas.
    pub fn acquire_stereo_target(&mut self) -> Result<Option<&wgpu::Texture>, render::RenderError> {
        let Some(native) = self.xr.native.as_ref() else { return Ok(None) };
        if self.stereo_image.is_none() {
            let start = std::time::Instant::now();
            let image = native.acquire_image(self.xr.handle.as_ptr()).cloned()
                .ok_or_else(|| render::RenderError::Surface("OpenXR stereo image acquisition failed".into()))?;
            self.stereo_image = Some((image, start.elapsed().as_secs_f32() * 1000.0));
        }
        Ok(self.stereo_image.as_ref().map(|(image, _)| image))
    }

    pub fn stereo_acquire_ms(&self) -> Option<f32> {
        self.stereo_image.as_ref().map(|(_, wait_ms)| *wait_ms)
    }

    /// The two eye views at this frame's predicted display time, in left/right order.
    /// The compositor uses these same poses and angles to display the next atlas.
    pub fn stereo_views(&self) -> Option<[XrView; 2]> {
        if !self.visible {
            return None;
        }
        let mut views = [XrView::default(); 2];
        let ready = unsafe { openbf_xr_views(self.xr.handle.as_ptr(), views.as_mut_ptr()) };
        (ready == 1).then_some(views)
    }

    /// Grip and aim poses in LOCAL at the eyes' predicted display time.
    /// The primary (right) pair is first, then the secondary (left) pair.
    pub fn hands(&self) -> [[XrPose; 2]; 2] {
        let mut poses = [[XrPose::default(); 2]; 2];
        unsafe { openbf_xr_hands(self.xr.handle.as_ptr(), poses.as_mut_ptr().cast()) };
        poses
    }

    /// Pose and physical extent of this frame's flat menu layer in LOCAL.
    pub fn panel(&self) -> Option<(XrPose, [f32; 2])> {
        let mut pose = XrPose::default();
        let mut extent = [0.0; 2];
        let ready = self.visible && unsafe {
            openbf_xr_panel(self.xr.handle.as_ptr(), &mut pose, extent.as_mut_ptr()) == 1
        };
        ready.then_some((pose, extent))
    }

    /// Changes after the runtime replaces the LOCAL origin or restarts the session.
    pub fn tracking_epoch(&self) -> u32 {
        unsafe { openbf_xr_tracking_epoch(self.xr.handle.as_ptr()) }
    }

    /// Call after the Vulkan renderer has queued an atlas containing both eye views.
    pub fn present_stereo(&mut self) {
        self.submission = Submission::Stereo;
    }

    /// End the frame without showing a stale or partially rendered surface image.
    pub fn discard(&mut self) {
        self.submission = Submission::None;
    }
}

impl Drop for XrFrame {
    fn drop(&mut self) {
        let xr = self.xr.handle.as_ptr();
        if let Some(native) = self.xr.native.as_ref() {
            let ready = match self.stereo_image.take() {
                Some((image, _)) => native.release_image(xr, &image, None),
                None if self.submission != Submission::None => native.present(xr),
                None => true,
            };
            if !ready {
                self.discard();
            }
        }
        unsafe { openbf_xr_end(xr, self.submission as u32) };
    }
}
