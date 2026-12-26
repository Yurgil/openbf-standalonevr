//! Avoid shading zero rows of each authored blur. The threshold pass
//! produces a small occupancy grid, entirely on the GPU and local to an eye.
use super::FORMAT;
use crate::{bindings, made, pipelines::PipelineDesc, resources};

pub(super) struct Tiles {
    pub mask: wgpu::Buffer,
    pub extract: wgpu::RenderPipeline,
    pub write: wgpu::BindGroup,
    pub blur: wgpu::RenderPipeline,
    pub read: wgpu::BindGroup,
}

impl Tiles {
    pub fn new(device: &wgpu::Device, inputs: &wgpu::BindGroupLayout) -> Self {
        let mask = resources::buffer(
            device,
            "bloom coverage",
            8 * 16,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::UNIFORM
                | wgpu::BufferUsages::COPY_DST,
        );
        let shader = made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("bloom coverage"),
                source: wgpu::ShaderSource::Wgsl(
                    concat!(include_str!("../bloom.wgsl"), include_str!("tiles.wgsl")).into(),
                ),
            },
        );
        let stage = |entry: wgpu::BindGroupLayoutEntry, vs, fs| {
            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("bloom mask"),
                entries: std::slice::from_ref(&entry),
            });
            let group = made::bind_group(
                device,
                &wgpu::BindGroupDescriptor {
                    label: Some("bloom mask"),
                    layout: &bgl,
                    entries: &[bindings::entire_buffer(entry.binding, &mask)],
                },
            );
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("bloom mask"),
                bind_group_layouts: &[inputs, &bgl],
                push_constant_ranges: &[],
            });
            let pipe = PipelineDesc {
                label: fs,
                layout: &layout,
                vs,
                buffers: &[],
                fs,
                blend: None,
                depth_write: false,
                depth_compare: None,
            }
            .build_with_stencil(
                device,
                &shader,
                FORMAT,
                &[],
                wgpu::ColorWrites::ALL,
                wgpu::StencilState::default(),
            );
            (group, pipe)
        };
        let storage = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            count: None,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
        };
        let (write, extract) = stage(storage, "vs_bloom", "fs_extract_cells");
        let (read, blur) = stage(
            bindings::uniform_layout(1, wgpu::ShaderStages::VERTEX, false, None),
            "vs_lit_rows",
            "fs_blur",
        );
        Self {
            mask,
            extract,
            write,
            blur,
            read,
        }
    }
}
