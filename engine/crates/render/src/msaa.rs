//! Desktop MSAA uses 4 samples at High and Ultra. Quest defaults to one
//! sample in stereo and flat views. Tests can enable 2x stereo MSAA.
//! Each renderer builds only one multisample
//! variant alongside the single-sample pipelines. Quest resolves linear colour
//! and the nearer reverse-Z depth together in a fullscreen draw. The empty
//! hardware resolve pass used at 4x can leave black or stale tiles on Adreno.
//!
//! With 4 samples the map pass draws from the sky through the blend pass
//! into a 4-sample colour target and a 4-sample depth-stencil target, with
//! the 4-sample world pipelines (`pass_key.rs`). At the end of the blend
//! pass the colour resolves (the hardware's average) into the one-sample
//! world target, and the depth resolves into its depth by a small
//! full-screen pass (`msaa.wgsl`): a pixel whose samples lie on one plane
//! keeps their mean, which is the 1-sample depth at its centre; a pixel
//! across an edge keeps its nearest sample. The stencil is cleared.
//! Everything after that draws one sample as at 1x: the energy dome, bolts
//! and particles, the particle heat blur, the bloom gather and its depth
//! test, the sun flare, the frame filter, softness, underwater, overlays,
//! the upscale and FXAA.
//!
//! The passes inside the 4-sample part that read the scene, one approach
//! each:
//! - terrain lights and water refraction copy the opaque colour: the colour
//!   is resolved into the world target first and copied from there;
//! - the sun shadow composite samples the scene depth: the depth is resolved
//!   first and the composite samples that, drawing into the 4-sample
//!   colour; at an edge both sides take the nearer surface's shadow;
//! - vehicle and character stencil shadows (`shadow.rs`,
//!   `character_shadow.rs`) count their volumes per sample in the 4-sample
//!   stencil, with 4-sample pipelines.
//!
//! Alpha-tested foliage keeps its alpha test (no alpha to coverage).
//!
//! At 1 sample none of this exists and no pass is added. The renderer draws
//! 4 samples only where the adapter can ([`crate::Renderer::msaa`]): both
//! formats at 4 samples, the colour resolvable, texture view formats (the
//! world target needs them; OpenGL has none) and a 4-sample pipeline set
//! that builds without a validation error. Else it draws 1 and says why
//! once.

/// The multisampled colour and depth of one world size. Handles, so a frame can
/// hold them while it draws.
#[derive(Clone)]
pub(crate) struct MsaaTarget {
    pub size: [u32; 2],
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub depth: wgpu::TextureView,
    /// Depth aspect only, plus the multisampled colour on Quest.
    resolve_group: wgpu::BindGroup,
}

/// Resolve pipelines and the targets made so far.
pub(crate) struct MsaaState {
    samples: u32,
    depth_resolve: wgpu::RenderPipeline,
    quest_resolve: Option<[wgpu::RenderPipeline; 2]>,
    layout: wgpu::BindGroupLayout,
    targets: Vec<MsaaTarget>,
    /// Frames drawn at 1 sample since the last 4-sample one.
    idle: u32,
}

/// The sample count MSAA draws with.
const SAMPLES: u32 = 4;
pub(crate) const QUEST_SAMPLES: u32 = 2;

/// Frames at 1 sample before the 4-sample targets are freed: about 10 s at
/// 60 fps, the quality governor's wait before a step up. A bench that
/// switches MSAA every frame (OPENBF_FRAMEAB) keeps them, so it prices
/// drawing, not making targets.
pub(crate) const FREE_AFTER: u32 = 600;

impl MsaaState {
    pub fn new(device: &wgpu::Device, samples: u32, format: wgpu::TextureFormat) -> Self {
        let input = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: true,
            },
            count: None,
        };
        let quest = samples == QUEST_SAMPLES;
        let inputs = [
            input(0, wgpu::TextureSampleType::Depth),
            input(1, wgpu::TextureSampleType::Float { filterable: false }),
        ];
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("msaa resolve"),
            entries: if quest { &inputs } else { &inputs[..1] },
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("msaa resolve"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("msaa resolve"),
                source: wgpu::ShaderSource::Wgsl(include_str!("msaa.wgsl").into()),
            },
        );
        let pipeline = |entry, targets: &[Option<wgpu::ColorTargetState>]| {
            crate::made::render_pipeline(
                device,
                &wgpu::RenderPipelineDescriptor {
                    label: Some("msaa resolve"),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_full"),
                        buffers: &[],
                        compilation_options: Default::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry),
                        targets,
                        compilation_options: Default::default(),
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: crate::device::depth_format(device.features()),
                        depth_write_enabled: true,
                        depth_compare: wgpu::CompareFunction::Always,
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    multiview: None,
                    cache: None,
                },
            )
        };
        Self {
            samples,
            depth_resolve: pipeline("fs_depth", &[]),
            quest_resolve: quest.then(|| {
                [format, crate::tonemap::HDR_FORMAT]
                    .map(|color| pipeline("fs_quest", &[Some(color.into())]))
            }),
            layout,
            targets: Vec::new(),
            idle: 0,
        }
    }

    /// The multisampled targets of `size`, made on first use. The colour is
    /// `format` and lists `display` as a view, like the world target.
    pub fn target(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        display: Option<wgpu::TextureFormat>,
        size: [u32; 2],
    ) -> MsaaTarget {
        if let Some(t) = self
            .targets
            .iter()
            .find(|t| t.size == size && t.texture.format() == format)
        {
            return t.clone();
        }
        // Both Quest eyes share a single pair, including across scale changes.
        if self.samples == QUEST_SAMPLES {
            self.clear();
        }
        let extent = wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        };
        let make = |label, format, usage, views: &[wgpu::TextureFormat]| {
            crate::made::texture(
                device,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: self.samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: views,
                },
            )
        };
        let views: Vec<_> = display.into_iter().collect();
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if self.quest_resolve.is_some() {
            usage |= wgpu::TextureUsages::TEXTURE_BINDING;
        }
        let texture = make("msaa world colour", format, usage, &views);
        let view = texture.create_view(&Default::default());
        let depth_texture = make(
            "msaa world depth",
            crate::device::depth_format(device.features()),
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            &[],
        );
        let depth_only = depth_texture.create_view(&wgpu::TextureViewDescriptor {
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let inputs = [
            crate::bindings::texture_view(0, &depth_only),
            crate::bindings::texture_view(1, &view),
        ];
        let resolve_group = crate::made::bind_group(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("msaa resolve"),
                layout: &self.layout,
                entries: if self.quest_resolve.is_some() {
                    &inputs
                } else {
                    &inputs[..1]
                },
            },
        );
        let target = MsaaTarget {
            size,
            view,
            texture,
            depth: depth_texture.create_view(&Default::default()),
            resolve_group,
        };
        self.targets.push(target.clone());
        target
    }

    /// Forget the targets: the window changed size, or MSAA has been off
    /// for [`FREE_AFTER`] frames.
    pub fn clear(&mut self) {
        self.targets.clear();
    }

    /// Resolve the 4-sample colour into `single` (the world target's view,
    /// same format): the hardware's average of the samples.
    fn hardware_color(
        encoder: &mut wgpu::CommandEncoder,
        ms: &MsaaTarget,
        single: &wgpu::TextureView,
    ) {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("msaa colour resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &ms.view,
                resolve_target: Some(single),
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
    }

    /// Sun shadows need depth alone. On Quest the same pass also writes
    /// colour for scene copies and the final transition to post-processing.
    pub fn resolve(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        ms: &MsaaTarget,
        color: Option<&wgpu::TextureView>,
        depth: &wgpu::TextureView,
    ) {
        let mut pipeline = &self.depth_resolve;
        let mut output = None;
        if let Some(view) = color {
            if let Some([sdr, hdr]) = &self.quest_resolve {
                pipeline = if ms.texture.format() == crate::tonemap::HDR_FORMAT {
                    hdr
                } else {
                    sdr
                };
                output = Some(Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                }));
            } else {
                Self::hardware_color(encoder, ms, view);
            }
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("msaa resolve"),
            color_attachments: output.as_slice(),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Store,
                }),
            }),
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &ms.resolve_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl crate::Renderer {
    fn msaa_requested(&self) -> bool {
        self.quest_msaa.unwrap_or(self.look.msaa >= SAMPLES)
    }

    /// The count used to prepare the world pipelines. The Quest mono crop
    /// always draws with the single-sample set.
    pub fn msaa(&self) -> u32 {
        self.msaa
            .as_ref()
            .filter(|_| self.msaa_requested())
            .map_or(1, |state| state.samples)
    }

    pub fn stereo_scene_samples(&self) -> u32 {
        self.msaa()
    }

    pub fn scene_anisotropy(&self) -> u16 {
        self.texture_anisotropy
    }

    #[cfg(feature = "test-support")]
    pub fn set_test_stereo_msaa(&mut self, enabled: bool) {
        self.configure_quest(enabled);
        if !enabled {
            if let Some(state) = &mut self.msaa {
                state.clear();
            }
        }
    }

    #[cfg(feature = "test-support")]
    pub fn eye_attachment_samples(&self) -> [[u32; 2]; 2] {
        self.eye_samples
    }

    /// Tests only: the frames at 1 sample before the 4-sample targets go.
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub fn msaa_free_after(&self) -> u32 {
        FREE_AFTER
    }

    /// Tests only: how many 4-sample target sizes are held.
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub fn msaa_targets(&self) -> usize {
        self.msaa.as_ref().map_or(0, |s| s.targets.len())
    }

    /// The multisampled world pass key for this renderer.
    pub(crate) fn msaa_key(&self) -> crate::PassKey {
        self.world.key.with_samples(if self.quest_msaa.is_some() {
            QUEST_SAMPLES
        } else {
            SAMPLES
        })
    }

    /// Get MSAA ready when requested: the multisampled world set, the
    /// shadow, sun shadow and water twins and the depth resolve, all built
    /// now rather than mid-frame. An adapter that cannot is told once and
    /// draws 1 sample from then on. The targets stay until MSAA has been
    /// off a while ([`Renderer::age_msaa`]).
    pub(crate) fn prepare_msaa(&mut self) {
        if !self.msaa_requested() || self.msaa.is_some() || self.msaa_refused {
            return;
        }
        let key = self.msaa_key();
        let samples = key.samples;
        let display = key.color.remove_srgb_suffix();
        let display_ok = samples != QUEST_SAMPLES
            || crate::pass_key::format_allows(
                crate::pass_key::format_features(&self.adapter, &self.device, display),
                samples,
                false,
            );
        let why = match refusal(self.view_formats_ok, display_ok && self.supports(key)) {
            Some(why) => Some(why.to_string()),
            None => self.prepare_pass(key).err().map(|e| e.to_string()),
        };
        let why = why.or_else(|| {
            self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let state = MsaaState::new(&self.device, samples, key.color);
            self.shadows.prepare_msaa(&self.device, samples);
            self.water_reflect.prepare_msaa(&self.device, samples);
            if let Some(s) = &self.sun_shadow {
                s.receivers(&self.device, samples);
            }
            match pollster::block_on(self.device.pop_error_scope()) {
                Some(e) => Some(format!("{samples}-sample pipelines: {e}")),
                None => {
                    self.msaa = Some(state);
                    None
                }
            }
        });
        if let Some(why) = why {
            eprintln!("render: {samples}x MSAA is off ({why}); the world draws 1 sample");
            self.msaa_refused = true;
        }
    }

    /// Once a frame, at its first view: free the 4-sample colour and depth
    /// (about 100 MB at 1080p) once MSAA has been off for [`FREE_AFTER`]
    /// frames. The pipelines stay for when it comes back.
    pub(crate) fn age_msaa(&mut self) {
        let on = self.msaa() > 1;
        if let Some(s) = &mut self.msaa {
            s.idle = if on { 0 } else { s.idle.saturating_add(1) };
            if s.idle >= FREE_AFTER {
                s.clear();
            }
        }
    }
}

impl crate::Renderer {
    /// The one-sample colour a mid-frame copy reads (terrain lights, water
    /// refraction): `single` itself, with the multisampled colour resolved into
    /// it first under MSAA.
    pub(crate) fn msaa_copy_source<'t>(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        ms: Option<&MsaaTarget>,
        single: &'t wgpu::Texture,
        single_view: &wgpu::TextureView,
        depth: &wgpu::TextureView,
    ) -> &'t wgpu::Texture {
        if let (Some(ms), Some(state)) = (ms, &self.msaa) {
            if state.quest_resolve.is_some() {
                state.resolve(encoder, ms, Some(single_view), depth);
            } else {
                MsaaState::hardware_color(encoder, ms, single_view);
            }
        }
        single
    }

    /// The one-sample depth a mid-frame pass samples (the sun shadow
    /// composite): `single` itself, with the multisampled depth resolved into it
    /// first under MSAA.
    pub(crate) fn msaa_depth_source<'t>(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        ms: Option<&MsaaTarget>,
        single: &'t wgpu::TextureView,
    ) -> &'t wgpu::TextureView {
        if let (Some(ms), Some(state)) = (ms, &self.msaa) {
            state.resolve(encoder, ms, None, single);
        }
        single
    }
}

/// Why an adapter cannot draw 4 samples, before any pipeline is built: no
/// texture view formats (OpenGL; the world target needs them), or no
/// 4-sample world formats ([`crate::Renderer::supports`]).
fn refusal(view_formats: bool, supports: bool) -> Option<&'static str> {
    if !view_formats {
        Some("this adapter has no texture view formats")
    } else if !supports {
        Some("this adapter cannot draw the world formats at the requested sample count")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OpenGL (no view formats) and an adapter without 4-sample formats
    /// both draw 1 sample; only an adapter with both tries the pipelines.
    #[test]
    fn msaa_needs_view_formats_and_four_sample_formats() {
        assert!(refusal(false, true).is_some_and(|w| w.contains("view formats")));
        assert!(refusal(true, false).is_some_and(|w| w.contains("sample count")));
        assert_eq!(refusal(true, true), None);
    }
}
