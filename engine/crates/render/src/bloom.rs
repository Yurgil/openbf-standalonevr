//! Selective BF2 HDR bloom (`analysis/re-glow.md` §2 [D]). Gather unclipped
//! self-lit surfaces and additive sprites in half-scale display units against
//! the scene depth; threshold before downsampling, then the authored cascade.
//! [ours] Only emissive sources bloom. Ordinary lit whites are excluded.
//! [ours] The 4x downsample averages all 16 texels of a block (the PS2 takes one
//! bilinear sample of the central 2x2, `re-glow.md` §2.2).
//! Native quarter-size buffers replace the fixed PS2 128×112 buffers.
//! [ours] Split views (issue #194) skip the frame copy: the composite reads the
//! view's world target and writes a second one (`WorldScale::alternate`), and
//! the passes that overwrite every texel load instead of clearing. The image is
//! the same; the copy and the clears cost about 1 ms a frame with 4 views on a
//! Radeon 780M at 4K (`analysis/plan/perf-4-result.md`).
//! Stereo renders the scene into the existing bloom input at world resolution.
//! The composite writes the eye's original target, retaining its depth for overlays.
use crate::{bindings, pipelines::PipelineDesc, Renderer};

mod gather;
mod tiles;

pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bloom {
    pub passes: u32,
    pub weight: f32,
    pub threshold: f32,
}
impl Bloom {
    fn checked(self) -> Option<Self> {
        (self.passes > 0
            && self.passes <= 16
            && self.weight.is_finite()
            && self.weight > 0.0
            && self.weight <= 2.0
            && self.threshold.is_finite()
            && self.threshold >= 0.0)
            .then_some(self)
    }
    fn tap(self) -> f32 {
        ((self.weight * 127.0).floor() * 0.2).floor() / 128.0
    }
}

struct Dest {
    raw: wgpu::TextureView,
    ping: [wgpu::TextureView; 2],
    frame: wgpu::TextureView,
    extract_bg: wgpu::BindGroup,
    blur_bg: Vec<wgpu::BindGroup>,
    composite_bg: wgpu::BindGroup,
    /// The split views' composite inputs: the world target it reads in place of `frame`.
    direct: Option<(wgpu::Texture, wgpu::BindGroup)>,
    size: [u32; 2],
    settings: Bloom,
}

pub(crate) struct BloomState {
    /// What the chain draws: the authored bloom, its blur halved at a look
    /// with `half_bloom` ([`BloomState::refresh`]).
    pub settings: Option<Bloom>,
    /// The map's bloom as authored ([`Renderer::set_bloom`]).
    pub(crate) authored: Option<Bloom>,
    /// The look's half blur (`look.rs`).
    pub half: bool,
    pub gather: gather::Gather,
    pub paired: Option<gather::Paired>,
    pub can_pair: bool,
    can_tile: bool,
    tiles: std::sync::OnceLock<tiles::Tiles>,
    extract: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    /// The composite into the HDR world (`hdr.rs`), built on its first bloom.
    composite_hdr: Option<wgpu::RenderPipeline>,
    /// What the HDR composite is built from.
    hdr_source: (wgpu::PipelineLayout, wgpu::ShaderModule),
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    dests: Vec<Dest>,
    copyable: bool,
}
impl BloomState {
    /// The map's bloom as authored (the physical bloom's weight).
    pub fn authored(&self) -> Option<Bloom> {
        self.authored
    }
    /// The drawn bloom from the authored one and the look: half the blur
    /// passes, rounded up, when `half`; exactly the authored one otherwise.
    pub fn refresh(&mut self) {
        self.settings = self.authored.map(|b| match self.half {
            true => Bloom {
                passes: b.passes.div_ceil(2),
                ..b
            },
            false => b,
        });
    }
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        copyable: bool,
        shaders: &crate::world_pipelines::WorldShaders,
        flags: wgpu::DownlevelFlags,
    ) -> Self {
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom layout"),
            entries: &[
                bindings::texture_layout(0, true),
                bindings::sampler_layout(1),
                bindings::uniform_layout(2, wgpu::ShaderStages::VERTEX_FRAGMENT, false, None),
                bindings::texture_layout(3, true),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bloom"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("bloom"),
                source: wgpu::ShaderSource::Wgsl(include_str!("bloom.wgsl").into()),
            },
        );
        let pipeline = |fs, format, write_mask| {
            PipelineDesc {
                label: fs,
                layout: &layout,
                vs: "vs_bloom",
                buffers: &[],
                fs,
                blend: None,
                depth_write: false,
                depth_compare: None,
            }
            .build_with_stencil(
                device,
                &shader,
                format,
                &[],
                write_mask,
                wgpu::StencilState::default(),
            )
        };
        Self {
            settings: None,
            authored: None,
            half: false,
            gather: gather::Gather::new(device, shaders),
            paired: None,
            can_pair: flags.contains(wgpu::DownlevelFlags::INDEPENDENT_BLEND)
                && device
                    .features()
                    .contains(wgpu::Features::DEPTH32FLOAT_STENCIL8),
            can_tile: flags.contains(wgpu::DownlevelFlags::FRAGMENT_WRITABLE_STORAGE)
                && device.limits().max_storage_buffers_per_shader_stage != 0,
            tiles: std::sync::OnceLock::new(),
            extract: pipeline("fs_extract", FORMAT, wgpu::ColorWrites::ALL),
            blur: pipeline("fs_blur", FORMAT, wgpu::ColorWrites::ALL),
            composite: pipeline("fs_composite", format, crate::pipelines::FRAME_WRITES),
            composite_hdr: None,
            hdr_source: (layout.clone(), shader.clone()),
            bgl,
            sampler: crate::made::sampler(
                device,
                &wgpu::SamplerDescriptor {
                    label: Some("bloom linear"),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                },
            ),
            dests: Vec::new(),
            copyable,
        }
    }
}
impl BloomState {
    /// A split view's composite reads `frame` directly and writes to the
    /// alternate colour target. After [`Renderer::prepare_bloom`].
    pub(crate) fn prepare_direct(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        frame: &wgpu::Texture,
    ) {
        let d = self.dests.last().expect("prepared bloom");
        if d.direct.as_ref().is_some_and(|(t, _)| t == frame) {
            return;
        }
        let view = frame.create_view(&wgpu::TextureViewDescriptor {
            format: Some(format.remove_srgb_suffix()),
            ..Default::default()
        });
        let group = inputs(device, self, d.settings, &d.ping[0], [0.0; 2], &view);
        let d = self.dests.last_mut().expect("prepared bloom");
        d.direct = Some((frame.clone(), group));
    }
}
impl Renderer {
    pub fn set_bloom(&mut self, settings: Option<Bloom>) {
        self.bloom.authored = settings.and_then(Bloom::checked);
        self.bloom.refresh();
    }
    pub(crate) fn prepare_bloom(&mut self, w: u32, h: u32) -> bool {
        let format = self.world.key.color;
        let made = crate::resources::display_copy_format(format, self.view_formats_ok);
        let b = &mut self.bloom;
        let Some(settings) = b.settings.filter(|_| b.copyable) else {
            return false;
        };
        if format == crate::tonemap::HDR_FORMAT && b.composite_hdr.is_none() {
            let (layout, shader) = &b.hdr_source;
            b.composite_hdr = Some(composite_hdr(&self.device, layout, shader));
        }
        if crate::resources::touch_cached(&mut b.dests, |d| {
            d.size == [w, h] && d.settings == settings && d.frame.texture().format() == made
        }) {
            return true;
        }
        b.dests
            .retain(|d| d.size != [w, h] || d.frame.texture().format() != made);
        let texture = |label, size, format, usage, views: &[wgpu::TextureFormat]| {
            crate::resources::texture_2d(&self.device, label, size, format, usage, views)
        };
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let raw =
            texture("bloom light", [w, h], FORMAT, usage, &[]).create_view(&Default::default());
        let small = [w.div_ceil(4), h.div_ceil(4)];
        let ping = [0, 1].map(|_| {
            texture("bloom ping", small, FORMAT, usage, &[]).create_view(&Default::default())
        });
        let (frame, view) = crate::resources::display_copy(
            &self.device,
            "bloom frame",
            [w, h],
            format,
            usage | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            self.view_formats_ok,
        );
        let group = |source: &wgpu::TextureView, offset| {
            inputs(&self.device, b, settings, source, offset, &view)
        };
        let extract_bg = group(&raw, [0.0; 2]);
        // Include the bilinear footprint of every preceding pass, rounded
        // outwards to the coverage grid. Allow one extra cell for raster edges.
        let mut support = 0.0;
        let blur_bg = (0..settings.passes * 2)
            .map(|n| {
                let step = (n + 1) as f32 * 0.5 * h as f32 / 448.0;
                support += step.ceil() + 1.0;
                let cells = (support * 32.0 / small[0].min(small[1]) as f32).ceil() + 1.0;
                group(&ping[(n % 2) as usize], [step, cells.min(32.0)])
            })
            .collect();
        let composite_bg = group(&ping[0], [0.0; 2]);
        crate::resources::push_cached(
            &mut b.dests,
            Dest {
                raw,
                ping,
                frame: frame.create_view(&Default::default()),
                extract_bg,
                blur_bg,
                composite_bg,
                direct: None,
                size: [w, h],
                settings,
            },
        );
        true
    }
    /// Drop the direct bind groups' world targets with the world-scale targets.
    pub(crate) fn forget_bloom_direct(&mut self) {
        for d in &mut self.bloom.dests {
            d.direct = None;
        }
    }
    pub(crate) fn bloom_gather_view(&self) -> &wgpu::TextureView {
        &self.bloom.dests.last().expect("prepared bloom").raw
    }
    /// Same texture as the composite's display-unit input, with the scene's sRGB view.
    pub(crate) fn bloom_scene_view(&self) -> &wgpu::TextureView {
        &self.bloom.dests.last().expect("prepared bloom").frame
    }
    /// Extract, blur and composite over `view`. Stereo already drew into `d.frame`.
    /// A split view passes `out`
    /// (after [`BloomState::prepare_direct`] on `src`): the composite reads `src` and
    /// writes `out`, and the extract and blur, which write every texel, load rather than clear.
    pub(crate) fn bloom_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src: &wgpu::Texture,
        view: &wgpu::TextureView,
        out: Option<&wgpu::TextureView>,
        timer: &mut Option<crate::gpu_timer::GpuTimer>,
    ) -> u32 {
        let b = &self.bloom;
        let d = b.dests.last().expect("prepared bloom");
        let mut mark = |encoder: &mut wgpu::CommandEncoder, label| {
            if let Some(t) = timer {
                t.mark(encoder, label);
            }
        };
        let (load, composite_target, composite_bg) = match out {
            Some(out) => {
                // The caller draws on in `out`, so the composite must write it.
                let (_, bg) = d
                    .direct
                    .as_ref()
                    .filter(|(frame, _)| frame == src)
                    .expect("prepare_direct on this frame before a split bloom");
                (true, out, bg)
            }
            None if src == d.frame.texture() => (false, view, &d.composite_bg),
            None => {
                encoder.copy_texture_to_texture(
                    src.as_image_copy(),
                    d.frame.texture().as_image_copy(),
                    wgpu::Extent3d {
                        width: d.size[0],
                        height: d.size[1],
                        depth_or_array_layers: 1,
                    },
                );
                mark(encoder, "bloom copy");
                (false, view, &d.composite_bg)
            }
        };
        let fullscreen = |encoder: &mut wgpu::CommandEncoder,
                          target: &wgpu::TextureView,
                          pipeline: &wgpu::RenderPipeline,
                          bg: &wgpu::BindGroup,
                          load: bool,
                          mask: Option<(&wgpu::BindGroup, u32)>| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bloom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: if load {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(if mask.is_some() {
                                wgpu::Color::TRANSPARENT
                            } else {
                                wgpu::Color::BLACK
                            })
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bg, &[]);
            if let Some((coverage, vertices)) = mask {
                pass.set_bind_group(1, coverage, &[]);
                pass.draw(0..vertices, 0..1);
            } else {
                pass.draw(0..3, 0..1);
            }
        };
        let stereo = src == d.frame.texture();
        let tiles = (stereo && b.can_tile).then(|| {
            b.tiles
                .get_or_init(|| tiles::Tiles::new(&self.device, &b.bgl))
        });
        let extract = if let Some(t) = tiles {
            encoder.clear_buffer(&t.mask, 0, None);
            &t.extract
        } else {
            &b.extract
        };
        fullscreen(
            encoder,
            &d.ping[0],
            extract,
            &d.extract_bg,
            load,
            tiles.map(|t| (&t.write, 3)),
        );
        mark(encoder, "bloom extract");
        for (n, bg) in d.blur_bg.iter().enumerate() {
            // Reach only grows. After both ping-pong surfaces have been
            // initialized this eye, all texels outside the next rows are zero.
            fullscreen(
                encoder,
                &d.ping[(n + 1) % 2],
                tiles.map_or(&b.blur, |t| &t.blur),
                bg,
                load || (tiles.is_some() && n > 0),
                tiles.map(|t| (&t.read, 32 * 6)),
            );
        }
        mark(encoder, "bloom blur");
        // The composite clears its target either way: black with alpha 1, the alpha every
        // frame pixel keeps (`FRAME_WRITES`).
        let composite = match (
            d.frame.texture().format() == crate::tonemap::HDR_FORMAT,
            &b.composite_hdr,
        ) {
            (true, Some(p)) => p,
            _ => &b.composite,
        };
        fullscreen(
            encoder,
            composite_target,
            composite,
            composite_bg,
            false,
            None,
        );
        mark(encoder, "bloom composite");
        2 + d.blur_bg.len() as u32
    }
}

/// One bloom pass's inputs: `source`, the params (threshold, tap weight, blur `offset`) and
/// `frame`, the display-unit view the composite reads.
fn inputs(
    device: &wgpu::Device,
    b: &BloomState,
    settings: Bloom,
    source: &wgpu::TextureView,
    [offset, reach]: [f32; 2],
    frame: &wgpu::TextureView,
) -> wgpu::BindGroup {
    use wgpu::util::DeviceExt;
    let data = [settings.threshold, settings.tap(), offset, reach];
    let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("bloom params"),
        contents: bytemuck::cast_slice(&data),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    crate::made::bind_group(
        device,
        &wgpu::BindGroupDescriptor {
            label: Some("bloom inputs"),
            layout: &b.bgl,
            entries: &[
                bindings::texture_view(0, source),
                bindings::sampler(1, &b.sampler),
                bindings::entire_buffer(2, &params),
                bindings::texture_view(3, frame),
            ],
        },
    )
}
/// The composite into the HDR world: `fs_composite` with the shader's `HDR`
/// constant on.
fn composite_hdr(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    PipelineDesc {
        label: "fs_composite hdr",
        layout,
        vs: "vs_bloom",
        buffers: &[],
        fs: "fs_composite",
        blend: None,
        depth_write: false,
        depth_compare: None,
    }
    .build_with_stencil(
        device,
        shader,
        crate::tonemap::HDR_FORMAT,
        &[("HDR", 1.0)],
        crate::pipelines::FRAME_WRITES,
        wgpu::StencilState::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authored_taps_and_invalid_settings() {
        for (weight, expected) in [(1.2, 30.0), (1.1, 27.0), (1.05, 26.0), (1.0, 25.0)] {
            let b = Bloom {
                passes: 5,
                weight,
                threshold: 0.5,
            };
            assert_eq!(b.tap(), expected / 128.0);
            assert!(b.checked().is_some());
        }
        for passes in [0, 17, u32::MAX] {
            assert!(Bloom {
                passes,
                weight: 1.2,
                threshold: 0.5
            }
            .checked()
            .is_none());
        }
        assert!(Bloom {
            passes: 5,
            weight: f32::NAN,
            threshold: 0.5
        }
        .checked()
        .is_none());
    }
}
