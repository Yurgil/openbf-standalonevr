//! Quest presentation over the shared scene renderer. The compositor owns
//! the swapchain; each eye is rendered to a reusable colour/depth target.

use super::{present::PresentTarget, FrameStats, OverlayFn, ViewProjection};
use crate::{Camera, DrawCmd, RenderError, Renderer, SkinnedDrawCmd, ViewFov};

#[derive(Clone, Copy)]
pub struct StereoView {
    pub camera: Camera,
    pub rect: [u32; 4],
}

pub(crate) struct EyeTarget<'a> {
    pub target: &'a super::FrameTarget,
    pub index: usize,
    pub shadow_center: glam::Vec3,
    pub shared_map_ready: &'a std::cell::Cell<bool>,
    atlas: &'a wgpu::TextureView,
    rect: [u32; 4],
    copy: bool,
    has_hud: bool,
}

impl EyeTarget<'_> {
    pub(super) fn finish(&self, renderer: &Renderer, encoder: &mut wgpu::CommandEncoder) {
        #[cfg(feature = "test-support")]
        renderer.test_clock_mark(encoder, self.index as u32 * 4 + 2);
        if self.has_hud {
            renderer
                .stereo_hud
                .as_ref()
                .expect("painted visor")
                .composite(encoder, self.target.view(), self.index);
        }
        if self.copy {
            let mut dst = self.atlas.texture().as_image_copy();
            dst.origin.x = self.rect[0];
            let texture = &self.target.0.texture;
            encoder.copy_texture_to_texture(texture.as_image_copy(), dst, texture.size());
        } else {
            renderer.world_scale.upscale_into(
                encoder,
                &self.target.0,
                self.atlas,
                Some(self.rect),
                self.index == 0,
                false,
            );
        }
        #[cfg(feature = "test-support")]
        renderer.test_clock_mark(encoder, self.index as u32 * 4 + 3);
    }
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
    /// Headless Quest atlas with the flat view cropped to the left eye.
    #[cfg(feature = "test-support")]
    pub fn new_test_quest(width: u32, height: u32) -> Result<Self, RenderError> {
        let mut r = Self::new_headless_stereo(width, height)?;
        r.set_test_stereo_msaa(crate::device::QUEST_MSAA_DEFAULT);
        let crate::Target::Headless { mono_rect, .. } = &mut r.target else {
            unreachable!()
        };
        *mono_rect = Some([0, 0, width, height]);
        Ok(r)
    }

    /// Headless bench only. Two timestamp pairs per eye (world + atlas).
    #[cfg(feature = "test-support")]
    pub fn test_stereo_timestamps(&mut self) -> wgpu::Buffer {
        let set = self.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("stereo benchmark"),
            ty: wgpu::QueryType::Timestamp,
            count: 8,
        });
        let buffer = crate::resources::buffer(
            &self.device,
            "stereo timestamps",
            4 * wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT,
            wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
        );
        self.stereo_clock = Some((set, buffer.clone()));
        buffer
    }

    // Resolve each pair in the encoder that wrote it, before the next submit.
    #[cfg(feature = "test-support")]
    pub(super) fn test_clock_mark(&self, encoder: &mut wgpu::CommandEncoder, index: u32) {
        if let Some((set, buffer)) = &self.stereo_clock {
            encoder.write_timestamp(set, index);
            if index % 2 == 1 {
                let offset = u64::from(index / 2) * wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT;
                encoder.resolve_query_set(set, index - 1..index + 1, buffer, offset);
            }
        }
    }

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
        let target = self.world_scale.target(&self.device, self.format, size);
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
        // A full side-by-side atlas needs no resampling, clear or reload of
        // the first eye. Keep the clearing blit for padded layouts and for
        // presentation surfaces that only support attachment writes.
        let atlas = present.view.texture();
        let split = eyes[0].rect[2];
        let copy = atlas.usage().contains(wgpu::TextureUsages::COPY_DST)
            && atlas.format() == self.format
            && eyes[0].rect == [0, 0, split, size.1]
            && eyes[1].rect == [split, 0, size.0 - split, size.1];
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
            // Never carry readiness across frames, even on early return.
            let shared_map_ready = std::cell::Cell::new(false);
            for (index, eye) in eyes.iter().enumerate() {
                let [_, _, width, height] = eye.rect;
                let target = super::FrameTarget(self.world_scale.target(
                    &self.device,
                    self.format,
                    [width, height],
                ));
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
                    super::SceneTarget::Eye(EyeTarget {
                        target: &target,
                        shadow_center: center.position,
                        shared_map_ready: &shared_map_ready,
                        index,
                        atlas: &present.view,
                        rect: eye.rect,
                        copy,
                        has_hud,
                    }),
                    false,
                )?;
                let view = self.frame_stats();
                stats.draw_calls += view.draw_calls + u32::from(!copy);
                stats.culled += view.culled;
                stats.submitted += view.submitted;
            }
            Ok::<(), RenderError>(())
        })();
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
    use crate::{Aa, Look};

    const SIDE: u32 = 64;

    fn stereo(r: &mut Renderer) -> [u8; 2] {
        let camera = Camera::default();
        let eyes = [0, 1].map(|eye| StereoView {
            camera,
            rect: [eye * SIDE, 0, SIDE, SIDE],
        });
        assert!(r
            .render_stereo_frame(&camera, &eyes, &[], &[], [1.0, 0.0, 0.0, 1.0], None)
            .unwrap());
        centers(r, 0)
    }

    fn centers(r: &Renderer, channel: usize) -> [u8; 2] {
        let (pixels, width, _) = r.capture_rgba().unwrap();
        [0, 1].map(|eye| {
            let index = SIDE / 2 * width + eye * SIDE + SIDE / 2;
            pixels[4 * index as usize + channel]
        })
    }

    #[test]
    #[ignore = "requires a GPU adapter with FXAA"]
    fn quest_mono_fxaa_at_native_scale_after_stereo() {
        let mut r = Renderer::new_test_quest(SIDE, SIDE).unwrap();
        r.set_look(&Look::default());
        assert_eq!(r.aa(), Aa::Fxaa);
        assert!(!r.hdr());
        assert_eq!(r.world_scale(), 1.0);
        assert_eq!(stereo(&mut r), [255, 255]);
        r.render_frame(&Camera::default(), &[], &[], [0.0, 1.0, 0.0, 1.0], None)
            .unwrap();
        assert_eq!(centers(&r, 1), [255, 0]);
        assert_eq!(centers(&r, 0), [0, 0]);
        assert_eq!(stereo(&mut r), [255, 255]);
    }

    #[test]
    #[ignore = "requires a GPU adapter with 4x MSAA"]
    fn quest_stereo_msaa_at_native_sdr_scale() {
        let mut r = Renderer::new_headless_stereo(SIDE, SIDE).unwrap();
        r.set_look(&Look {
            aa: Aa::Off,
            msaa: 4,
            hdr: false,
            ..Look::default()
        });
        assert_eq!(r.msaa(), 4);
        assert!(!r.hdr());
        for scale in [1.0, 0.75, 1.0] {
            r.set_world_scale(scale);
            assert_eq!(stereo(&mut r), [255, 255], "scale {scale}");
        }
    }
}
