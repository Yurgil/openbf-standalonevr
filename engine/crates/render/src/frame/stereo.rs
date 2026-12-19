//! Quest presentation over the shared scene renderer. The compositor owns
//! the swapchain; each eye is rendered to a reusable colour/depth target.

use super::{present::PresentTarget, FrameStats, OverlayFn, ViewProjection};
use crate::{Camera, DrawCmd, RenderError, Renderer, SkinnedDrawCmd, ViewFov};

#[derive(Clone, Copy)]
pub struct StereoView {
    pub camera: Camera,
    pub rect: [u32; 4],
}

pub struct StereoOverlay<'a> {
    /// Paint the shared visor with `None`, or an eye-local layer with its index.
    pub paint: &'a mut dyn FnMut(
        Option<usize>,
        &wgpu::Device,
        &wgpu::Queue,
        &mut wgpu::CommandEncoder,
        &wgpu::TextureView,
        [u32; 2],
    ),
    pub aim_point: Option<glam::Vec3>,
    pub peripheral_size: Option<[u32; 2]>,
    /// Fit the full campaign UI canvas into the shared field of view.
    pub campaign_popup: bool,
    /// Paint each eye's world markers at full eye resolution before the visor.
    pub eye_markers: bool,
}

#[derive(Clone, Copy)]
pub struct GpuEyeSample<'a> {
    pub number: u64,
    pub sections: &'a [(&'static str, f64)],
}

fn fits([x, y, w, h]: [u32; 4], (width, height): (u32, u32)) -> bool {
    w != 0
        && h != 0
        && x.checked_add(w).is_some_and(|r| r <= width)
        && y.checked_add(h).is_some_and(|b| b <= height)
}

impl Renderer {
    pub fn gpu_eye_samples(&self) -> Option<[GpuEyeSample<'_>; 2]> {
        self.gpu_timer.as_ref()?.eye_samples()
    }

    /// Render the Android mono crop or the ordinary flat frame.
    pub fn render_mono_frame(
        &mut self,
        camera: &Camera,
        draws: &[DrawCmd],
        skinned: &[SkinnedDrawCmd],
        clear: [f64; 4],
        overlay: Option<OverlayFn<'_>>,
    ) -> Result<bool, RenderError> {
        let Some(rect) = self.mono_presentation_rect() else {
            self.render_frame(camera, draws, skinned, clear, overlay)?;
            return Ok(true);
        };
        let Some(present) = self.acquire_presentation()? else {
            self.shadows.clear();
            return Ok(false);
        };
        let size = [rect[2], rect[3]];
        let target = self.world_scale.presentation_target(&self.device, self.format, size);
        let target = super::FrameTarget(target);
        self.render_frame_to(
            &target,
            camera,
            ViewProjection::Camera,
            draws,
            skinned,
            clear,
            overlay,
        )?;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.world_scale
            .upscale_into(&mut encoder, &target.0, &present.view, Some(rect), true, false);
        self.queue.submit([encoder.finish()]);
        self.present(present);
        Ok(true)
    }

    pub fn render_stereo_frame(
        &mut self,
        center: &Camera,
        eyes: &[StereoView; 2],
        draws: &[DrawCmd],
        skinned: &[SkinnedDrawCmd],
        clear: [f64; 4],
        overlay: Option<StereoOverlay<'_>>,
    ) -> Result<bool, RenderError> {
        self.render_atlas(center, eyes, draws, skinned, clear, overlay, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_stereo_frame_to(
        &mut self,
        center: &Camera,
        eyes: &[StereoView; 2],
        draws: &[DrawCmd],
        skinned: &[SkinnedDrawCmd],
        clear: [f64; 4],
        overlay: Option<StereoOverlay<'_>>,
        destination: &wgpu::Texture,
    ) -> Result<bool, RenderError> {
        if (destination.width(), destination.height()) != self.presentation_size()
            || destination.format() != self.format
            || destination.sample_count() != 1
            || !destination
                .usage()
                .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return Err(RenderError::BadTexture(
                "incompatible stereo destination".into(),
            ));
        }
        self.render_atlas(
            center,
            eyes,
            draws,
            skinned,
            clear,
            overlay,
            Some(destination),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_atlas(
        &mut self,
        center: &Camera,
        eyes: &[StereoView; 2],
        draws: &[DrawCmd],
        skinned: &[SkinnedDrawCmd],
        clear: [f64; 4],
        mut overlay: Option<StereoOverlay<'_>>,
        destination: Option<&wgpu::Texture>,
    ) -> Result<bool, RenderError> {
        let size = self.presentation_size();
        if !eyes.iter().all(|eye| fits(eye.rect, size))
            || eyes[0].rect[0] + eyes[0].rect[2] > eyes[1].rect[0]
        {
            return Err(RenderError::BadTexture(
                "invalid stereo atlas rectangles".into(),
            ));
        }
        let present = if let Some(texture) = destination {
            Some(PresentTarget::from_texture(
                texture.create_view(&Default::default()),
            ))
        } else {
            self.acquire_presentation()?
        };
        let Some(present) = present else {
            self.shadows.clear();
            return Ok(false);
        };
        let display = self.display_view_format();
        let mono = self.size().into();
        let has_hud = overlay.as_mut().is_some_and(|overlay| {
            self.stereo_hud
                .get_or_insert_with(|| {
                    crate::stereo_hud::StereoHud::new(&self.device, self.format, display)
                })
                .paint(&self.device, &self.queue, eyes, mono, overlay)
        });
        self.advance_sky();
        self.update_falling(center, self.size());
        let mut stats = FrameStats::default();
        let result = (|| {
            for (index, eye) in eyes.iter().enumerate() {
                let [_, _, width, height] = eye.rect;
                let target = super::FrameTarget(self.world_scale.presentation_target(
                    &self.device,
                    self.format,
                    [width, height],
                ));
                self.stereo_eye = Some(index);
                let projection = eye.camera.frustum_tangents.map_or(
                    ViewProjection::Camera,
                    |[left, right, up, down]| {
                        ViewFov {
                            left,
                            right,
                            down,
                            up,
                        }
                        .into()
                    },
                );
                let mut eye_overlay =
                    overlay
                        .as_mut()
                        .filter(|overlay| overlay.eye_markers)
                        .map(|overlay| {
                            move |device: &wgpu::Device,
                                  queue: &wgpu::Queue,
                                  encoder: &mut wgpu::CommandEncoder,
                                  view: &wgpu::TextureView,
                                  size| {
                                (overlay.paint)(Some(index), device, queue, encoder, view, size);
                            }
                        });
                // The scene submits this eye's overlay before the next eye can
                // update the shared HUD buffers. The curved visor goes over it.
                self.render_scene(
                    &eye.camera,
                    projection,
                    draws,
                    skinned,
                    clear,
                    eye_overlay.as_mut().map(|paint| paint as OverlayFn<'_>),
                    Some(&target),
                    false,
                    None,
                )?;
                let mut encoder = self.device.create_command_encoder(&Default::default());
                if has_hud {
                    self.stereo_hud
                        .as_ref()
                        .unwrap()
                        .composite(&mut encoder, target.view(), index);
                }
                self.world_scale.upscale_into(
                    &mut encoder,
                    &target.0,
                    &present.view,
                    Some(eye.rect),
                    index == 0,
                    false,
                );
                self.queue.submit([encoder.finish()]);
                let view = self.frame_stats();
                stats.draw_calls += view.draw_calls + 1;
                stats.culled += view.culled;
                stats.submitted += view.submitted;
            }
            Ok::<(), RenderError>(())
        })();
        self.stereo_eye = None;
        self.shadows.clear();
        result?;
        self.frame_stats = stats;
        self.present(present);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "GPU referee: scripts/gpu_tests.sh --render --lib stereo"]
    fn mono_crop_keeps_its_output_separate_from_the_native_fxaa_pass() {
        let mut renderer = Renderer::new_headless(128, 64).unwrap();
        let crate::Target::Headless { mono_rect, .. } = &mut renderer.target else {
            unreachable!()
        };
        *mono_rect = Some([32, 0, 64, 64]);
        for scale in [1.0, 0.5, 1.0] {
            renderer.set_world_scale(scale);
            assert!(renderer
                .render_mono_frame(&Camera::default(), &[], &[], [1.0, 0.0, 0.0, 1.0], None)
                .unwrap());
            let (pixels, width, _) = renderer.capture_rgba().unwrap();
            let row = &pixels[32 * width as usize * 4..];
            assert_eq!(&row[..3], &[0, 0, 0]);
            assert_eq!(&row[64 * 4..64 * 4 + 3], &[255, 0, 0]);
        }
    }
}
