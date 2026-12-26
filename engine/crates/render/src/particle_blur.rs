use crate::{bindings, grass::GrassVertex, made, pipelines::PipelineDesc};

pub(crate) fn character_stencil(pass_op: wgpu::StencilOperation) -> wgpu::StencilState {
    let write = pass_op == wgpu::StencilOperation::Replace;
    let face = wgpu::StencilFaceState {
        compare: if write {
            wgpu::CompareFunction::Always
        } else {
            wgpu::CompareFunction::Equal
        },
        pass_op,
        ..Default::default()
    };
    wgpu::StencilState {
        front: face,
        back: face,
        read_mask: 1,
        write_mask: u32::from(write),
    }
}

pub(crate) struct ParticleBlur {
    pipes: BlurPipes,
    stereo_mask: Option<StereoMask>,
    /// The HDR world's twins (`hdr.rs`), built on its first blur.
    hdr_pipes: Option<BlurPipes>,
    /// This frame draws into the HDR target ([`ParticleBlur::prepare`]).
    hdr: bool,
    source: BlurSource,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    scenes: Vec<BlurScene>,
    /// The adapter takes texture view formats (resources::display_copy).
    view_formats: bool,
}

struct BlurScene {
    input: wgpu::Texture,
    direct: bool,
    reduced: wgpu::TextureView,
    coverage: wgpu::TextureView,
    input_group: wgpu::BindGroup,
    reduced_group: wgpu::BindGroup,
}

/// Shared by both eyes. No additional pipelines on the ordinary stencil path.
struct StereoMask {
    write: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
}

/// The blur's pipelines for one target format.
#[derive(Clone)]
struct BlurPipes {
    pipeline: wgpu::RenderPipeline,
    over_character: wgpu::RenderPipeline,
    downsample: wgpu::RenderPipeline,
}

/// What [`BlurPipes`] are built from.
struct BlurSource {
    shader: wgpu::ShaderModule,
    pipeline_layout: wgpu::PipelineLayout,
    downsample_shader: wgpu::ShaderModule,
    downsample_layout: wgpu::PipelineLayout,
}

impl BlurSource {
    /// The pipelines drawing into `format`'s display view (the format
    /// itself for the HDR target, which has none).
    fn pipes(&self, device: &wgpu::Device, format: wgpu::TextureFormat) -> BlurPipes {
        let composite = PipelineDesc {
            label: "particle blur",
            layout: &self.pipeline_layout,
            vs: "vs_particle_blur",
            buffers: &[GrassVertex::layout()],
            fs: "fs_particle_blur",
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
        };
        let display_format = format.remove_srgb_suffix();
        let pipeline = composite.build(device, &self.shader, display_format);
        let over_character = PipelineDesc {
            label: "particle blur over character",
            depth_compare: Some(wgpu::CompareFunction::Less),
            ..composite
        }
        .build_with_stencil(
            device,
            &self.shader,
            display_format,
            &[],
            wgpu::ColorWrites::COLOR,
            character_stencil(wgpu::StencilOperation::Keep),
        );
        let downsample = PipelineDesc {
            label: "particle blur downsample",
            layout: &self.downsample_layout,
            vs: "vs_upscale",
            buffers: &[],
            fs: "fs_upscale",
            blend: None,
            depth_write: false,
            depth_compare: None,
        }
        .build(device, &self.downsample_shader, display_format);
        BlurPipes {
            pipeline,
            over_character,
            downsample,
        }
    }
}

impl ParticleBlur {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        globals: &wgpu::BindGroupLayout,
        mask: &wgpu::BindGroupLayout,
        view_formats: bool,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particle blur scene layout"),
            entries: &[
                bindings::texture_layout(0, true),
                bindings::sampler_layout(1),
                bindings::texture_layout(2, true),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particle blur pipeline layout"),
            bind_group_layouts: &[globals, mask, &layout],
            push_constant_ranges: &[],
        });
        let shader = made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("particle blur"),
                source: wgpu::ShaderSource::Wgsl(
                    crate::world_wgsl::world_wgsl!("particle_blur.wgsl").into(),
                ),
            },
        );
        let downsample_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particle blur downsample layout"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let downsample_shader = made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("particle blur downsample"),
                source: wgpu::ShaderSource::Wgsl(include_str!("world_scale.wgsl").into()),
            },
        );
        let source = BlurSource {
            shader,
            pipeline_layout,
            downsample_shader,
            downsample_layout,
        };
        let pipes = source.pipes(device, format);
        let sampler = made::sampler(
            device,
            &wgpu::SamplerDescriptor {
                label: Some("particle blur scene sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            },
        );
        Self {
            pipes,
            stereo_mask: None,
            hdr_pipes: None,
            hdr: false,
            source,
            layout,
            sampler,
            scenes: Vec::new(),
            view_formats,
        }
    }

    /// The pipelines for this frame's target.
    fn now(&self) -> &BlurPipes {
        match (&self.hdr_pipes, self.hdr) {
            (Some(p), true) => p,
            _ => &self.pipes,
        }
    }

    pub fn prepare_mask(
        &mut self,
        device: &wgpu::Device,
        shaders: &crate::world_pipelines::WorldShaders,
        format: wgpu::TextureFormat,
    ) {
        self.stereo_mask.get_or_insert_with(|| {
            let vb = [
                crate::SkinnedVertex::layout(),
                crate::mesh::Instance::layout(),
            ];
            let write = PipelineDesc {
                vs: "vs_skinned",
                fs: "fs_heat_mask",
                depth_write: false,
                depth_compare: Some(wgpu::CompareFunction::Equal),
                ..PipelineDesc::world("heat coverage", &shaders.skinned_layout, &vb)
            }
            .build(device, &shaders.shader, wgpu::TextureFormat::R8Unorm);
            let composite = PipelineDesc {
                label: "heat over character coverage",
                layout: &self.source.pipeline_layout,
                vs: "vs_particle_blur",
                buffers: &[GrassVertex::layout()],
                fs: "fs_particle_masked",
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                depth_write: false,
                depth_compare: Some(wgpu::CompareFunction::Less),
            }
            .build(device, &self.source.shader, format.remove_srgb_suffix());
            StereoMask { write, composite }
        });
    }

    fn mask(&self) -> &StereoMask {
        self.stereo_mask
            .as_ref()
            .expect("prepared stereo heat mask")
    }

    pub fn mask_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.mask().write
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: [u32; 2],
        direct: Option<&wgpu::TextureView>,
    ) {
        self.hdr = format == crate::tonemap::HDR_FORMAT;
        if self.hdr && self.hdr_pipes.is_none() {
            self.hdr_pipes = Some(self.source.pipes(device, format));
        }
        let made = crate::resources::display_copy_format(format, self.view_formats);
        if crate::resources::touch_cached(&mut self.scenes, |scene| match direct {
            Some(view) => scene.direct && &scene.input == view.texture(),
            None => {
                !scene.direct
                    && [scene.input.width(), scene.input.height()] == size
                    && scene.input.format() == made
            }
        }) {
            return;
        }
        let display_format = format.remove_srgb_suffix();
        let (input, view) = match direct {
            Some(view) => (view.texture().clone(), view.clone()),
            None => crate::resources::display_copy(
                device,
                "particle blur scene copy",
                size,
                format,
                wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                self.view_formats,
            ),
        };
        let [width, height] = size;
        let reduced_size = [
            ((96.0 * width as f32 / height as f32).round() as u32).clamp(1, width),
            112.min(height),
        ];
        let reduced = crate::resources::texture_2d(
            device,
            "particle blur reduced scene",
            reduced_size,
            display_format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            &[],
        )
        .create_view(&Default::default());
        // An R8 mask keeps the exact Equal-depth silhouette without a
        // stencil load/store on mobile GPUs. The ordinary stencil path
        // never samples binding 2 and needs no additional texture.
        let coverage = if direct.is_some() {
            crate::resources::texture_2d(
                device,
                "character coverage",
                size,
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                &[],
            )
            .create_view(&Default::default())
        } else {
            view.clone()
        };
        let group = |view| {
            made::bind_group(
                device,
                &wgpu::BindGroupDescriptor {
                    label: Some("particle blur scene"),
                    layout: &self.layout,
                    entries: &[
                        bindings::texture_view(0, view),
                        bindings::sampler(1, &self.sampler),
                        bindings::texture_view(2, &coverage),
                    ],
                },
            )
        };
        crate::resources::push_cached(
            &mut self.scenes,
            BlurScene {
                input,
                direct: direct.is_some(),
                input_group: group(&view),
                reduced_group: group(&reduced),
                reduced,
                coverage,
            },
        );
    }

    pub fn coverage_pass<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
    ) -> wgpu::RenderPass<'e> {
        let view = &self.scenes.last().expect("prepared particle blur").coverage;
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("character coverage"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: None,
                stencil_ops: None,
            }),
            ..Default::default()
        })
    }

    pub fn pass<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        target: &wgpu::TextureView,
        depth: &wgpu::TextureView,
    ) -> wgpu::RenderPass<'e> {
        let scene = self.scenes.last().expect("prepared particle blur");
        if !scene.direct {
            encoder.copy_texture_to_texture(
                source.as_image_copy(),
                scene.input.as_image_copy(),
                scene.input.size(),
            );
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("particle blur downsample pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scene.reduced,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.now().downsample);
            pass.set_bind_group(0, &scene.input_group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("particle blur pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: (!scene.direct).then_some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: (!scene.direct).then_some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Discard,
                }),
            }),
            ..Default::default()
        })
    }

    pub fn bind_composite(&self, pass: &mut wgpu::RenderPass<'_>, over_character: bool) {
        let p = self.now();
        let scene = self.scenes.last().expect("prepared particle blur");
        pass.set_pipeline(if over_character && scene.direct {
            &self.mask().composite
        } else if over_character {
            &p.over_character
        } else {
            &p.pipeline
        });
        pass.set_bind_group(2, &scene.reduced_group, &[]);
    }
}
