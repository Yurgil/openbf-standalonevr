//! In stereo, shade an additive particle once for both the scene and
//! bloom. Keep all intervening non-glowing runs in their display order.
use super::FORMAT;
use crate::bolt::BoltRun;
use crate::grass::{GrassInstance, GrassVertex};
use crate::pipelines::{PipelineDesc, FRAME_WRITES};
use crate::world_pipelines::WorldShaders;
use crate::{bindings, mesh::Instance, Renderer, Vertex};

const ADD: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::REPLACE, // Both additive outputs write RGB only.
};

pub(crate) struct Surfaces {
    pub sky: [wgpu::RenderPipeline; 2],
    pub world: wgpu::RenderPipeline,
    pub mask: wgpu::RenderPipeline,
    pub blend: wgpu::RenderPipeline,
}

impl Surfaces {
    fn new(device: &wgpu::Device, s: &WorldShaders, display: Option<wgpu::TextureFormat>) -> Self {
        let vb = [Vertex::layout(), Instance::rigid_layout()];
        // Surfaces are already in the scene. Their replay only writes the
        // light target, including the opaque lamp's boost in its alpha.
        let pipe = |vs, fs, blend, writes| {
            let scene = display.map(|format| wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::empty(),
            });
            PipelineDesc {
                vs,
                fs,
                blend,
                depth_write: false,
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                ..PipelineDesc::world(
                    if vs == "vs_sky_bloom" {
                        "bloom sky"
                    } else {
                        "bloom surface"
                    },
                    &s.pipeline_layout,
                    &vb,
                )
            }
            .build_color_targets(device, &s.shader, FORMAT, writes, scene)
        };
        Self {
            sky: [None, Some(wgpu::BlendState::ALPHA_BLENDING)]
                .map(|blend| pipe("vs_sky_bloom", "fs_sky_bloom", blend, FRAME_WRITES)),
            world: pipe("vs_main", "fs_bloom", None, wgpu::ColorWrites::ALL),
            mask: pipe("vs_main", "fs_bloom_mask", None, wgpu::ColorWrites::ALL),
            blend: pipe("vs_main", "fs_bloom", Some(ADD), FRAME_WRITES),
        }
    }
}

pub(crate) struct Gather {
    pub surfaces: Surfaces,
    pub particle: wgpu::RenderPipeline,
}

impl Gather {
    pub(super) fn new(device: &wgpu::Device, s: &WorldShaders) -> Self {
        let vb = [GrassVertex::layout(), GrassInstance::layout()];
        let particle = PipelineDesc {
            vs: "vs_grass",
            fs: "fs_bloom_particle",
            blend: Some(ADD),
            depth_write: false,
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..PipelineDesc::world("bloom particle", &s.pipeline_layout, &vb)
        }
        .build(device, &s.bolt_shader, FORMAT);
        Self {
            surfaces: Surfaces::new(device, s, None),
            particle,
        }
    }
}

pub(crate) struct Paired {
    pub surfaces: Surfaces,
    glow: wgpu::RenderPipeline,
    glow_tint: wgpu::RenderPipeline,
    core: wgpu::RenderPipeline,
    cutout: wgpu::RenderPipeline,
    atmosphere: wgpu::RenderPipeline,
    depth_layout: wgpu::BindGroupLayout,
    depth: Option<(wgpu::Texture, wgpu::BindGroup)>,
}

impl Paired {
    fn new(r: &Renderer) -> Self {
        let device = &r.device;
        let display = r.format.remove_srgb_suffix();
        let depth_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom depth"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("stereo bloom sprites"),
            bind_group_layouts: &[&r.globals_bgl_soft, &r.texture_bgl, &depth_layout],
            push_constant_ranges: &[],
        });
        let vb = [GrassVertex::layout(), GrassInstance::layout()];
        let particle = |vs, fs, blend, glow: bool| {
            let scene = wgpu::ColorTargetState {
                format: display,
                blend: Some(blend),
                write_mask: FRAME_WRITES,
            };
            let writes = if glow {
                FRAME_WRITES
            } else {
                wgpu::ColorWrites::empty()
            };
            PipelineDesc {
                vs,
                fs,
                blend: glow.then_some(ADD),
                depth_write: false,
                depth_compare: Some(if glow {
                    wgpu::CompareFunction::GreaterEqual
                } else {
                    wgpu::CompareFunction::Greater
                }),
                ..PipelineDesc::world("stereo bloom particle", &layout, &vb)
            }
            .build_color_targets(
                device,
                &r.world_shaders.bolt_shader,
                FORMAT,
                writes,
                Some(scene),
            )
        };
        let alpha = wgpu::BlendState::ALPHA_BLENDING;
        Self {
            surfaces: Surfaces::new(device, &r.world_shaders, Some(display)),
            glow: particle("vs_grass", "fs_glow_both", ADD, true),
            glow_tint: particle("vs_glow_tint", "fs_glow_both_tint", ADD, true),
            core: particle("vs_grass", "fs_core_second", alpha, false),
            cutout: particle("vs_grass", "fs_cutout_second", alpha, false),
            atmosphere: particle(
                "vs_grass",
                "fs_atmosphere_second",
                wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
                false,
            ),
            depth_layout,
            depth: None,
        }
    }

    pub fn pipeline(&self, run: &BoltRun, vertices: &[GrassVertex]) -> &wgpu::RenderPipeline {
        if run.glow {
            // A flat tint can be converted to linear light per vertex.
            // Gradients still use the interpolated fragment colour.
            let range = run.vertices.start as usize..run.vertices.end as usize;
            let flat = vertices[range]
                .chunks_exact(3)
                .all(|t| t[0].color[..3] == t[1].color[..3] && t[1].color[..3] == t[2].color[..3]);
            if flat {
                &self.glow_tint
            } else {
                &self.glow
            }
        } else if run.cutout {
            &self.cutout
        } else if run.premultiplied {
            &self.atmosphere
        } else {
            &self.core
        }
    }

    pub fn depth_group(&self) -> &wgpu::BindGroup {
        &self.depth.as_ref().expect("prepared bloom depth").1
    }

    pub fn prepare(&mut self, device: &wgpu::Device, depth: &wgpu::TextureView) {
        let texture = depth.texture();
        if self.depth.as_ref().is_some_and(|(t, _)| t == texture) {
            return;
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let group = crate::made::bind_group(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("bloom depth"),
                layout: &self.depth_layout,
                entries: &[bindings::texture_view(3, &view)],
            },
        );
        self.depth = Some((texture.clone(), group));
    }
}

impl Renderer {
    pub(crate) fn prepare_paired_bloom(&mut self) {
        if self.bloom.paired.is_none() {
            self.bloom.paired = Some(Paired::new(self));
        }
    }
}
