//! Paint one HUD texture for a stereo frame. The curved visor follows the head
//! and the optional reticle tile projects onto the game's aim point.

use crate::{bindings, pipelines::PipelineDesc, StereoOverlay, StereoView};
use glam::{Mat4, Vec2, Vec3, Vec4};
use std::ops::Range;

// OURS, measure: readability and comfort across the Quest eye-box/IPD range.
const DISTANCE_M: f32 = 2.75;
const CAMPAIGN_POPUP_DISTANCE_M: f32 = 3.0;
const PERIPHERAL_DISTANCE_M: f32 = 3.75;
const WIDTH_M: f32 = 2.60;
const VISIBLE_NDC: f32 = 0.90;
// Leave room for Quest's optical mask around the corners of the eye image.
const PERIPHERAL_NDC: f32 = 0.78;
// 16×12 visor cells, kept in sync with stereo_hud.wgsl.
const VISOR_VERTICES: u32 = 16 * 12 * 6;

/// The native reticle outline takes up about 16% of the canvas height.
pub fn stereo_reticle_tile(size: [u32; 2]) -> u32 {
    size[1].div_ceil(5).min(size[0])
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Plane {
    matrix: [[f32; 4]; 4],
    uv: [f32; 4],
    visor: [f32; 4],
}

impl Plane {
    fn new(matrix: Mat4, uv: [f32; 4], visor: Vec3) -> Self {
        Self { matrix: matrix.to_cols_array_2d(), uv, visor: visor.extend(0.0).to_array() }
    }
}

fn projected_reticle(
    eyes: &[StereoView; 2],
    point: Vec3,
    tile_fraction: f32,
) -> Option<[Mat4; 2]> {
    let head = eyes[0].camera.orientation().slerp(eyes[1].camera.orientation(), 0.5);
    let mid = eyes[0].camera.position.lerp(eyes[1].camera.position, 0.5);
    let depth = (point - mid).dot(head * Vec3::NEG_Z);
    // Match the panel's angular scale at the center, at the actual aim depth.
    let width = (WIDTH_M / DISTANCE_M) * tile_fraction * depth;
    let matrices = eyes.map(|eye| eye.camera.view_proj(eye.rect[2] as f32 / eye.rect[3] as f32));
    if !matrices.iter().all(|matrix| {
        let clip = *matrix * point.extend(1.0);
        clip.is_finite() && clip.w > 0.0 && (0.0..=clip.w).contains(&clip.z)
    }) {
        return None;
    }
    let model = Mat4::from_scale_rotation_translation(Vec3::new(width, width, 1.0), head, point);
    Some(matrices.map(|matrix| matrix * model))
}

struct Visor {
    eyes: [Mat4; 2],
    // Width and height of a tangent frame, and the sphere's radius in metres.
    shape: Vec3,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisorMode {
    Standard,
    Peripheral,
    CampaignPopup,
}

fn projected_visor(eyes: &[StereoView; 2], size: [u32; 2], mode: VisorMode) -> Option<Visor> {
    let head = eyes[0].camera.orientation().slerp(eyes[1].camera.orientation(), 0.5);
    let radius = match mode {
        VisorMode::Standard => DISTANCE_M,
        VisorMode::Peripheral => PERIPHERAL_DISTANCE_M,
        VisorMode::CampaignPopup => CAMPAIGN_POPUP_DISTANCE_M,
    };
    let center = eyes[0].camera.position.lerp(eyes[1].camera.position, 0.5);
    let head_to_world = Mat4::from_rotation_translation(head, center);
    let eyes = eyes.map(|eye| {
        eye.camera.view_proj(eye.rect[2] as f32 / eye.rect[3] as f32) * head_to_world
    });
    let bound = if mode == VisorMode::Standard { VISIBLE_NDC } else { PERIPHERAL_NDC };
    let aspect = size[0] as f32 / size[1] as f32;
    let tangent = match mode {
        VisorMode::Standard => Vec2::new(WIDTH_M, WIDTH_M / aspect),
        VisorMode::Peripheral | VisorMode::CampaignPopup => {
            let shared =
                shared_plane_size(eyes.map(|eye| eye * Mat4::from_translation(Vec3::NEG_Z * radius)))?;
            if mode == VisorMode::CampaignPopup {
                let width = shared.x.min(shared.y * aspect);
                Vec2::new(width, width / aspect)
            } else {
                shared
            }
        }
    };
    // Like upstream, put the display on a sphere centred between the eyes.
    // Unlike the PC pass's full-screen ray/sphere shader, tessellate just the
    // existing HUD tile on Quest. Bound its curved points by the convex hull
    // of two rectangles: the tangent frame and its smallest radial scale.
    // This accounts for asymmetric/canted eyes without testing every vertex.
    let fits = |scale: f32| {
        let half = tangent * (0.5 * scale);
        let radial_min = radius / half.extend(radius).length();
        eyes.iter().all(|eye| {
            [radial_min, 1.0].into_iter().all(|radial| {
                [-half.x, half.x].into_iter().all(|x| {
                    [-half.y, half.y].into_iter().all(|y| {
                        let clip = *eye * (Vec3::new(x, y, -radius) * radial).extend(1.0);
                        clip.w > 0.0
                            && clip.x.abs() <= bound * clip.w
                            && clip.y.abs() <= bound * clip.w
                            && (0.0..=clip.w).contains(&clip.z)
                    })
                })
            })
        })
    };
    let scale = if fits(1.0) {
        1.0
    } else {
        if !fits(0.0) {
            return None;
        }
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..8 {
            let mid = (low + high) * 0.5;
            if fits(mid) {
                low = mid;
            } else {
                high = mid;
            }
        }
        low
    };
    (scale > 0.0).then(|| Visor { eyes, shape: (tangent * scale).extend(radius) })
}

/// Fit a head-centred rectangle to both eye frusta at the HUD's shared depth.
fn shared_plane_size(eyes: [Mat4; 2]) -> Option<Vec2> {
    let clip_planes = [
        Vec4::new(1.0, 0.0, 0.0, PERIPHERAL_NDC),
        Vec4::new(-1.0, 0.0, 0.0, PERIPHERAL_NDC),
        Vec4::new(0.0, 1.0, 0.0, PERIPHERAL_NDC),
        Vec4::new(0.0, -1.0, 0.0, PERIPHERAL_NDC),
        Vec4::Z,
        Vec4::W - Vec4::Z,
    ];
    let bounds = eyes.map(|eye| {
        clip_planes.map(|plane| {
            let margin = plane.dot(eye.w_axis);
            let slopes = Vec2::new(plane.dot(eye.x_axis), plane.dot(eye.y_axis)).abs();
            (margin, slopes)
        })
    });
    let mut half = Vec2::splat(f32::INFINITY);
    for (margin, slopes) in bounds.iter().flatten().copied() {
        if !margin.is_finite() || margin <= 0.0 {
            return None;
        }
        half = half.min(Vec2::splat(margin) / slopes);
    }
    if !half.is_finite() {
        return None;
    }
    // A canted eye can constrain both axes at once. Check the corners too.
    let fit = bounds.iter().flatten()
        .map(|(margin, slopes)| margin / slopes.dot(half))
        .fold(1.0, f32::min);
    Some(2.0 * fit * half)
}

struct HudTexture {
    size: [u32; 2],
    view: wgpu::TextureView,
    sample_group: wgpu::BindGroup,
}

pub(crate) struct StereoHud {
    pipeline: wgpu::RenderPipeline,
    sample_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    matrices: [(wgpu::Buffer, wgpu::BindGroup); 2],
    format: wgpu::TextureFormat,
    display: Option<wgpu::TextureFormat>,
    texture: Option<HudTexture>,
    planes: Range<u32>,
}

impl StereoHud {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        display: Option<wgpu::TextureFormat>,
    ) -> Self {
        let transform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("stereo HUD matrix layout"),
            entries: &[bindings::uniform_layout(0, wgpu::ShaderStages::VERTEX, false, None)],
        });
        let sample_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("stereo HUD texture layout"),
            entries: &[bindings::texture_layout(0, true), bindings::sampler_layout(1)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("stereo HUD layout"),
            bind_group_layouts: &[&transform_layout, &sample_layout],
            push_constant_ranges: &[],
        });
        let shader = crate::made::shader_module(device, wgpu::ShaderModuleDescriptor {
            label: Some("stereo HUD shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("stereo_hud.wgsl").into()),
        });
        let pipeline = PipelineDesc {
            label: "stereo HUD projection",
            layout: &layout,
            vs: "vs_hud_plane",
            buffers: &[],
            fs: "fs_hud_plane",
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            depth_write: false,
            depth_compare: None,
        }.build(device, &shader, display.unwrap_or(format));
        let matrices = std::array::from_fn(|_| {
            let matrix = crate::resources::buffer(
                device, "stereo HUD planes", (2 * std::mem::size_of::<Plane>()) as u64,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            );
            let group = crate::made::bind_group(device, &wgpu::BindGroupDescriptor {
                label: Some("stereo HUD matrix bind group"), layout: &transform_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: matrix.as_entire_binding() }],
            });
            (matrix, group)
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("stereo HUD sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { pipeline, sample_layout, sampler, matrices, format, display, texture: None, planes: 0..0 }
    }

    /// Returns false if the shared plane can't fit into both views.
    pub fn paint(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        eyes: &[StereoView; 2],
        panel_size: [u32; 2],
        overlay: &mut StereoOverlay<'_>,
    ) -> bool {
        // Still paint the prepared overlay if tracking momentarily can't fit
        // a plane, so cached textures receive every egui delta.
        let size = overlay.peripheral_size.unwrap_or(panel_size);
        let tile = overlay.aim_point.map_or(0, |_| stereo_reticle_tile(size));
        let target_size = [size[0], size[1] + tile];
        let mode = if overlay.campaign_popup {
            VisorMode::CampaignPopup
        } else if overlay.peripheral_size.is_some() {
            VisorMode::Peripheral
        } else {
            VisorMode::Standard
        };
        let panel = projected_visor(eyes, size, mode);
        let reticle = overlay.aim_point.and_then(|point| {
            projected_reticle(eyes, point, tile as f32 / size[0] as f32)
        });
        let boundary = size[1] as f32 / target_size[1] as f32;
        let tile_right = tile as f32 / target_size[0] as f32;
        self.planes = u32::from(panel.is_none())..(1 + u32::from(reticle.is_some()));
        for (i, (buffer, _)) in self.matrices.iter().enumerate() {
            let uniforms = [
                Plane::new(
                    panel.as_ref().map_or(Mat4::IDENTITY, |v| v.eyes[i]),
                    [0.0, 0.0, 1.0, boundary],
                    panel.as_ref().map_or(Vec3::ZERO, |v| v.shape),
                ),
                Plane::new(reticle.map_or(Mat4::IDENTITY, |m| m[i]), [0.0, boundary, tile_right, 1.0], Vec3::ZERO),
            ];
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(&uniforms));
        }
        if self.texture.as_ref().is_none_or(|target| target.size != target_size) {
            let texture = crate::resources::texture_2d(
                device, "shared stereo HUD", target_size, self.format,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                self.display.as_slice(),
            );
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let sample = texture.create_view(&wgpu::TextureViewDescriptor {
                format: self.display, ..Default::default()
            });
            let sample_group = crate::made::bind_group(device, &wgpu::BindGroupDescriptor {
                label: Some("stereo HUD image"), layout: &self.sample_layout,
                entries: &[bindings::texture_view(0, &sample), bindings::sampler(1, &self.sampler)],
            });
            self.texture = Some(HudTexture { size: target_size, view, sample_group });
        }
        let target = self.texture.as_ref().expect("stereo HUD target allocated");
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("shared stereo HUD"),
        });
        Self::pass(&mut encoder, &target.view, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT));
        (overlay.paint)(None, device, queue, &mut encoder, &target.view, size);
        queue.submit([encoder.finish()]);
        !self.planes.is_empty()
    }

    pub fn composite(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, eye: usize) {
        let target = self.texture.as_ref().expect("stereo HUD has been painted");
        let display = self.display.map(|format| view.texture().create_view(&wgpu::TextureViewDescriptor {
            format: Some(format), ..Default::default()
        }));
        let mut pass = Self::pass(encoder, display.as_ref().unwrap_or(view), wgpu::LoadOp::Load);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.matrices[eye].1, &[]);
        pass.set_bind_group(1, &target.sample_group, &[]);
        if self.planes.contains(&0) {
            pass.draw(0..VISOR_VERTICES, 0..1);
        }
        if self.planes.contains(&1) {
            pass.draw(0..6, 1..2);
        }
    }

    fn pass<'a>(
        encoder: &'a mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
    ) -> wgpu::RenderPass<'a> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("stereo HUD"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view, resolve_target: None, depth_slice: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Camera;
    use glam::Quat;

    fn eyes(horizontal: [[f32; 2]; 2]) -> [StereoView; 2] {
        std::array::from_fn(|i| StereoView {
            camera: Camera::default().eye(
                Vec3::X * [-0.0337, 0.0337][i], Quat::IDENTITY,
                [horizontal[i][0], horizontal[i][1], 0.64, -0.60],
            ),
            rect: [1600 * i as u32, 0, 1600, 1600],
        })
    }

    fn point(visor: &Visor, x: f32, y: f32) -> Vec3 {
        let [width, height, radius] = visor.shape.to_array();
        Vec3::new(x * width, y * height, -radius).normalize() * radius
    }

    #[test]
    fn asymmetric_frusta_reproject_to_a_shared_curved_surface() {
        let eyes = eyes([[-0.95, 0.73], [-0.73, 0.95]]);
        let visor = projected_visor(&eyes, [1920, 1080], VisorMode::Standard).unwrap();
        let center = point(&visor, 0.0, 0.0);
        let edge = point(&visor, 0.5, 0.5);
        assert!(edge.z > center.z);
        for surface in [center, edge] {
            let world = eyes.iter().zip(visor.eyes).map(|(eye, eye_from_head)| {
                let ndc = eye_from_head.project_point3(surface);
                eye.camera.view_proj(1.0).inverse().project_point3(ndc)
            }).collect::<Vec<_>>();
            assert!(world[0].abs_diff_eq(world[1], 1e-4));
            assert!((world[0].length() - DISTANCE_M).abs() < 1e-4);
        }
    }

    fn assert_fits(visor: &Visor, bound: f32) {
        for eye in visor.eyes {
            // Check every mesh vertex, not just the tangent plane corners.
            for x in 0..=16 {
                for y in 0..=12 {
                    let p = point(visor, x as f32 / 16.0 - 0.5, y as f32 / 12.0 - 0.5);
                    let ndc = eye.project_point3(p);
                    assert!(ndc.x.abs() <= bound + 1e-5 && ndc.y.abs() <= bound + 1e-5);
                    assert!((0.0..=1.0).contains(&ndc.z));
                }
            }
        }
    }

    #[test]
    fn the_visor_fits_both_eyes_when_the_shared_frustum_is_narrow() {
        let eyes = eyes([[-0.52, 0.34], [-0.34, 0.52]]);
        let visor = projected_visor(&eyes, [1920, 1080], VisorMode::Standard).unwrap();
        assert_fits(&visor, VISIBLE_NDC);
    }

    #[test]
    fn curved_peripheral_hud_reaches_both_axes() {
        let eyes = eyes([[-0.95, 0.73], [-0.73, 0.95]]);
        let visor = projected_visor(&eyes, [1600, 1600], VisorMode::Peripheral).unwrap();
        assert_fits(&visor, PERIPHERAL_NDC);
        for eye in visor.eyes {
            let extent = eye.project_point3(point(&visor, 0.5, 0.5))
                - eye.project_point3(point(&visor, -0.5, -0.5));
            assert!(extent.x > 1.08 && extent.y > 1.44, "NDC coverage {extent:?}");
        }
    }

    #[test]
    fn campaign_canvas_fills_the_shared_view_at_three_metres() {
        let eyes = eyes([[-0.95, 0.73], [-0.73, 0.95]]);
        for size in [[1920, 1080], [720, 960]] {
            let popup = projected_visor(&eyes, size, VisorMode::CampaignPopup).unwrap();
            let center = point(&popup, 0.0, 0.0);
            assert!((center.length() - 3.0).abs() < 1e-5);
            assert!((popup.shape.x / popup.shape.y - size[0] as f32 / size[1] as f32).abs() < 1e-5);
            assert_fits(&popup, PERIPHERAL_NDC);
            // A centred canvas can reach the margin of the narrower eye
            // before covering the same NDC span in each eye.
            let at_margin = popup.eyes.iter().any(|eye| {
                [-0.5, 0.5].into_iter().any(|x| {
                    [-0.5, 0.5].into_iter().any(|y| {
                        let corner = eye.project_point3(point(&popup, x, y));
                        corner.x.abs().max(corner.y.abs()) > PERIPHERAL_NDC - 0.02
                    })
                })
            });
            assert!(at_margin, "the canvas leaves unused room in both eyes");
        }
    }

    #[test]
    #[ignore = "requires a GPU adapter"]
    fn curved_visor_shader_composites_both_eyes() {
        let [w, h] = [128, 128];
        let mut renderer = crate::Renderer::new_headless_stereo(w, h).unwrap();
        let mut eyes = eyes([[-0.82, 0.73], [-0.73, 0.82]]);
        for (i, eye) in eyes.iter_mut().enumerate() {
            eye.rect = [w * i as u32, 0, w, h];
        }
        let mut paint = |eye, _: &wgpu::Device, _: &wgpu::Queue,
                         encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, _| {
            assert_eq!(eye, None);
            StereoHud::pass(
                encoder,
                view,
                wgpu::LoadOp::Clear(wgpu::Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 }),
            );
        };
        assert!(renderer.render_stereo_frame(
            &Camera::default(), &eyes, &[], &[], [0.0, 0.0, 0.0, 1.0],
            Some(StereoOverlay {
                paint: &mut paint, aim_point: Some(Vec3::NEG_Z * 2.0),
                peripheral_size: Some([w, h]), campaign_popup: false, eye_markers: false,
            }),
        ).unwrap());
        let (rgba, width, height) = renderer.capture_rgba().unwrap();
        assert_eq!([width, height], [2 * w, h]);
        let pixel = |x, y| &rgba[(4 * (y * width + x)) as usize..][..4];
        for x in [0, w] {
            assert_eq!(pixel(x + w / 2, h / 2), [0, 255, 0, 255]);
            assert_eq!(pixel(x + 1, 1), [0, 0, 0, 255]);
        }
    }

    #[test]
    #[ignore = "requires a GPU adapter"]
    fn stereo_visor_paints_each_eye_marker_before_atlas_blit() {
        let [w, h] = [128, 128];
        let mut renderer = crate::Renderer::new_headless_stereo(w, h).unwrap();
        // The marker pass must receive the full eye image, not the scaled world.
        renderer.set_world_scale(0.5);
        let mut eyes = eyes([[-0.82, 0.73], [-0.73, 0.82]]);
        for (i, eye) in eyes.iter_mut().enumerate() {
            eye.rect = [w * i as u32, 0, w, h];
        }
        let mut calls = Vec::new();
        let mut paint = |eye,
                         _: &wgpu::Device,
                         _: &wgpu::Queue,
                         encoder: &mut wgpu::CommandEncoder,
                         view: &wgpu::TextureView,
                         size| {
            assert_eq!(size, [w, h]);
            assert_eq!([view.texture().width(), view.texture().height()], [w, h]);
            calls.push(eye);
            let color = match eye {
                None => wgpu::Color::GREEN,
                Some(0) => wgpu::Color::RED,
                Some(1) => wgpu::Color::BLUE,
                _ => panic!("unexpected eye: {eye:?}"),
            };
            StereoHud::pass(encoder, view, wgpu::LoadOp::Clear(color));
        };
        assert!(renderer
            .render_stereo_frame(
                &Camera::default(),
                &eyes,
                &[],
                &[],
                [0.0, 0.0, 0.0, 1.0],
                Some(StereoOverlay {
                    paint: &mut paint,
                    aim_point: None,
                    peripheral_size: Some([w, h]),
                    campaign_popup: false,
                    eye_markers: true,
                }),
            )
            .unwrap());
        assert_eq!(calls, [None, Some(0), Some(1)]);
        let (rgba, width, height) = renderer.capture_rgba().unwrap();
        assert_eq!([width, height], [2 * w, h]);
        let pixel = |x, y| &rgba[(4 * (y * width + x)) as usize..][..4];
        // The visor covers the centre, while the outer corners preserve each
        // eye's own marker pass. This also detects a later eye overwriting both.
        assert_eq!(pixel(1, 1), [255, 0, 0, 255]);
        assert_eq!(pixel(w + 1, 1), [0, 0, 255, 255]);
        for x in [0, w] {
            assert_eq!(pixel(x + w / 2, h / 2), [0, 255, 0, 255]);
        }
    }
}
