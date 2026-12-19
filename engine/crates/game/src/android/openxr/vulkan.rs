//! OpenXR owns the presentation images. wgpu renders and copies on the queue
//! registered with the runtime, which associates each released image with its poses.

use std::{cell::RefCell, ffi::c_void};

use ::openxr::{sys::Handle, SystemId};
use anyhow::{ensure, Result};
use openbf_vr::Atlas;

use super::{openbf_xr_window, OpenXr};

extern "C" {
    fn openbf_xr_bind_vulkan(xr: *mut c_void, session: *mut c_void, swapchain: *mut c_void)
        -> bool;
    fn openbf_xr_vulkan_acquire(xr: *mut c_void, index: *mut u32) -> bool;
    fn openbf_xr_vulkan_release(xr: *mut c_void) -> bool;
}

pub(super) struct NativeVulkan {
    target: Atlas,
    atlas: RefCell<Option<wgpu::Texture>>,
    mono: [u32; 4],
}

impl NativeVulkan {
    pub(super) fn initialize(owner: &mut OpenXr, system: SystemId, sdk: u32) -> Result<()> {
        let xr = owner.handle.as_ptr();
        let mut size = [0; 2];
        let mut mono = [0; 4];
        unsafe { openbf_xr_window(xr, size.as_mut_ptr(), mono.as_mut_ptr()) };
        let target = Atlas::new(&owner.instance, system, sdk, size)?;
        let (session, chain) = target.handles();
        // Install the owner before attaching actions. On partial failure the C
        // spaces must still be released before the Rust session is destroyed.
        owner.native = Some(Self {
            target,
            atlas: RefCell::new(None),
            mono,
        });
        ensure!(
            unsafe {
                openbf_xr_bind_vulkan(
                    xr,
                    session.into_raw() as *mut c_void,
                    chain.into_raw() as *mut c_void,
                )
            },
            "attach Touch to OpenXR Vulkan session"
        );
        Ok(())
    }

    pub(super) fn renderer(&self) -> Result<render::Renderer> {
        let (renderer, atlas) = self.target.renderer(self.mono)?;
        self.atlas.replace(Some(atlas));
        Ok(renderer)
    }

    pub(super) fn acquire_image(&self, xr: *mut c_void) -> Option<&wgpu::Texture> {
        let mut index = 0;
        if !unsafe { openbf_xr_vulkan_acquire(xr, &mut index) } {
            return None;
        }
        let image = self.target.image(index);
        if image.is_none() {
            unsafe { openbf_xr_vulkan_release(xr) };
            super::super::log(&format!("Invalid OpenXR Vulkan image index {index}"));
        }
        image
    }

    pub(super) fn present(&self, xr: *mut c_void) -> bool {
        let atlas = self.atlas.borrow();
        let Some(atlas) = atlas.as_ref() else {
            return false;
        };
        let Some(image) = self.acquire_image(xr) else {
            return false;
        };
        self.release_image(xr, image, Some(atlas))
    }

    pub(super) fn release_image(
        &self,
        xr: *mut c_void,
        image: &wgpu::Texture,
        source: Option<&wgpu::Texture>,
    ) -> bool {
        self.target.submit(image, source);
        unsafe { openbf_xr_vulkan_release(xr) }
    }

    pub(super) fn release_wgpu_images(&mut self) {
        self.atlas.get_mut().take();
        if let Err(error) = self.target.drain() {
            super::super::log(&format!("Wait before OpenXR Vulkan shutdown: {error}"));
        }
    }
}
