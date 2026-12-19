//! Android side-by-side target for the shared Vulkan backend.

use super::{create_session, open_device, swapchain_images, Format, Gpu, Swapchain};
use anyhow::Result;
use openxr as xr;
use std::sync::{Arc, Mutex};

/// One side-by-side target for a compositor without a desktop mirror.
/// Field order keeps the device alive through swapchain and session teardown.
pub struct Atlas {
    images: Vec<wgpu::Texture>,
    chain: Arc<Mutex<Swapchain>>,
    session: xr::Session<xr::Vulkan>,
    gpu: Gpu,
    format: Format,
    size: [u32; 2],
}

impl Atlas {
    pub fn new(
        instance: &xr::Instance,
        system: xr::SystemId,
        sdk: u32,
        size: [u32; 2],
    ) -> Result<Self> {
        let (gpu, _) = open_device(instance, system, None, sdk)?;
        let (session, _, _) = create_session(instance, system, &gpu.device)?;
        let format = Format::choose(&session)?;
        let (chain, images) = swapchain_images(&session, &gpu.device, size, format, true)?;
        Ok(Self {
            images,
            chain,
            session,
            gpu,
            format,
            size,
        })
    }

    /// Borrowed by the Android frame loop for Touch, image acquisition,
    /// release and layer submission. Rust alone destroys these handles.
    pub fn handles(&self) -> (xr::sys::Session, xr::sys::Swapchain) {
        (self.session.as_raw(), self.chain.lock().unwrap().as_raw())
    }

    pub fn image(&self, index: u32) -> Option<&wgpu::Texture> {
        self.images.get(index as usize)
    }

    pub fn renderer(&self, mono: [u32; 4]) -> Result<(render::Renderer, wgpu::Texture)> {
        Ok(render::Renderer::new_xr_atlas(
            &self.gpu.adapter,
            self.gpu.device.clone(),
            self.gpu.queue.clone(),
            self.size,
            self.format.0,
            mono,
        )?)
    }

    pub fn submit(&self, image: &wgpu::Texture, source: Option<&wgpu::Texture>) {
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("OpenXR image release"),
            });
        if let Some(atlas) = source {
            encoder.copy_texture_to_texture(
                atlas.as_image_copy(),
                image.as_image_copy(),
                atlas.size(),
            );
        }
        // The runtime consumes the image in COLOR_ATTACHMENT_OPTIMAL.
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture: image,
                selector: None,
                state: wgpu::TextureUses::COLOR_TARGET,
            }),
        );
        self.gpu.queue.submit([encoder.finish()]);
    }

    pub fn drain(&mut self) -> Result<()> {
        self.images.clear();
        self.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        Ok(())
    }
}
