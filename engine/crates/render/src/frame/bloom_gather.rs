//! The bloom gather (`bloom.rs`): the frame's glowing draws again, into the
//! bloom's own target, depth tested against the world's depth.
use super::{bindings::SceneBindings, mark};
use crate::bolt::BoltFrame;
use crate::gpu_timer::GpuTimer;
use crate::{DrawCmd, DrawLayer, LightPath, Renderer};

/// What the gather draws: the frame's sorted draws and sky order.
pub(super) struct GatherList<'a> {
    pub draws: &'a [DrawCmd],
    pub order: &'a [usize],
    pub sky_order: &'a [usize],
    pub sky_base: usize,
    pub sky_hidden: &'a [bool],
    pub bolts: &'a BoltFrame,
}

impl Renderer {
    /// One pass into the bloom's gather target, over `depth_view` (read for
    /// the test); the draw calls made.
    pub(super) fn bloom_gather_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        depth_view: &wgpu::TextureView,
        list: GatherList<'_>,
        skip_sky: bool,
        display: Option<&wgpu::TextureView>,
        timer: &mut Option<GpuTimer>,
    ) -> u32 {
        let GatherList {
            draws,
            order,
            sky_order,
            sky_base,
            sky_hidden,
            bolts,
        } = list;
        let mut draw_calls = 0;
        let paired = display.map(|_| self.bloom.paired.as_ref().expect("prepared paired bloom"));
        let surfaces = paired.map_or(&self.bloom.gather.surfaces, |p| &p.surfaces);
        let attachments = [
            Some(wgpu::RenderPassColorAttachment {
                view: self.bloom_gather_view(),
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            }),
            display.map(|view| wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            }),
        ];
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bloom gather"),
            color_attachments: &attachments[..1 + usize::from(paired.is_some())],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                // The display uses a strict test while bloom includes ties.
                // Paired sprites sample this same read-only attachment.
                depth_ops: None,
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, &self.globals_bg, &[]);
        pass.set_vertex_buffer(1, self.instance_buf.slice(..));
        if !skip_sky && self.sky.iter().any(|s| s.emission.is_some()) {
            for &slot in sky_order {
                if sky_hidden.get(slot) == Some(&true) {
                    continue;
                }
                let pipeline = &surfaces.sky[Self::sky_mode(&self.sky[slot]).index()];
                draw_calls += self.draw_sky_slot(&mut pass, slot, pipeline);
            }
        }
        let mut bindings = SceneBindings::default();
        for (slot, &i) in order.iter().enumerate() {
            let d = &draws[i];
            if !matches!(d.light, LightPath::Glow | LightPath::Unscaled)
                || !matches!(
                    d.layer,
                    DrawLayer::Opaque | DrawLayer::Mask | DrawLayer::Blend
                )
            {
                continue;
            }
            pass.set_pipeline(match d.layer {
                DrawLayer::Mask => &surfaces.mask,
                DrawLayer::Blend => &surfaces.blend,
                _ => &surfaces.world,
            });
            let inst = (sky_base + slot) as u32;
            bindings.world(self, &mut pass, d, inst..inst + 1);
            draw_calls += 1;
        }
        if let (Some((vbuf, _)), Some((ibuf, _))) =
            (&self.bolts.vertex_buf, &self.bolts.instance_buf)
        {
            if let Some(p) = paired {
                pass.set_bind_group(2, p.depth_group(), &[]);
            } else {
                pass.set_pipeline(&self.bloom.gather.particle);
            }
            pass.set_vertex_buffer(0, vbuf.slice(..));
            pass.set_vertex_buffer(1, ibuf.slice(..));
            bindings.reset();
            for run in bolts.runs.iter().filter(|r| paired.is_some() || r.glow) {
                if let Some(p) = paired {
                    pass.set_pipeline(p.pipeline(run, &bolts.vertices));
                }
                bindings.texture(self, &mut pass, run.texture);
                pass.draw(run.vertices.clone(), 0..1);
                draw_calls += 1;
            }
        }
        mark(timer, &mut pass, "bloom gather");
        draw_calls
    }
}
