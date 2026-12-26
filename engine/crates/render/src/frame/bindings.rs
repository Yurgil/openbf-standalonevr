//! Bindings shared by adjacent indexed scene draws. The caller owns the
//! pipeline, globals and instance slot. Start cold after any other draw or
//! render pass boundary, even when resuming with the same pipeline.

use super::bind_mesh;
use crate::{
    DrawCmd, MeshHandle, Renderer, SkinnedDrawCmd, SkinnedMeshHandle, TextureHandle, PALETTE_STRIDE,
};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mesh {
    World(MeshHandle),
    Skinned(SkinnedMeshHandle),
}

#[derive(Default)]
pub(super) struct SceneBindings {
    // None is unbound. Some(None) is the white fallback texture.
    texture: Option<Option<TextureHandle>>,
    mesh: Option<Mesh>,
    palette: Option<usize>,
}

fn changed<T: PartialEq>(bound: &mut Option<T>, next: T) -> bool {
    if bound.as_ref() == Some(&next) {
        return false;
    }
    *bound = Some(next);
    true
}

impl SceneBindings {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn world(
        &mut self,
        r: &Renderer,
        pass: &mut wgpu::RenderPass<'_>,
        d: &DrawCmd,
        instances: Range<u32>,
    ) {
        self.draw(r, pass, Mesh::World(d.mesh), d.texture, None, instances);
    }

    pub fn skinned(
        &mut self,
        r: &Renderer,
        pass: &mut wgpu::RenderPass<'_>,
        d: &SkinnedDrawCmd,
        i: usize,
        palette: usize,
    ) {
        let inst = i as u32;
        self.draw(
            r,
            pass,
            Mesh::Skinned(d.mesh),
            d.texture,
            Some(palette),
            inst..inst + 1,
        );
    }

    pub fn texture(
        &mut self,
        r: &Renderer,
        pass: &mut wgpu::RenderPass<'_>,
        texture: Option<TextureHandle>,
    ) {
        if changed(&mut self.texture, texture) {
            pass.set_bind_group(1, r.tex_bg(texture), &[]);
        }
    }

    fn draw(
        &mut self,
        r: &Renderer,
        pass: &mut wgpu::RenderPass<'_>,
        key: Mesh,
        texture: Option<TextureHandle>,
        palette: Option<usize>,
        instances: Range<u32>,
    ) {
        let mesh = match key {
            Mesh::World(h) => &r.meshes[h.0 as usize],
            Mesh::Skinned(h) => &r.skinned_meshes[h.0 as usize],
        };
        self.texture(r, pass, texture);
        if let Some(slot) = palette {
            if changed(&mut self.palette, slot) {
                pass.set_bind_group(2, &r.palette_bg, &[(slot * PALETTE_STRIDE) as u32]);
            }
        }
        if changed(&mut self.mesh, key) {
            bind_mesh(pass, mesh);
        }
        pass.draw_indexed(0..mesh.index_count, 0, instances);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_slots_are_skipped_until_a_switch_or_reset() {
        let mut cache = SceneBindings::default();
        for _ in 0..2 {
            // A missing texture selects white, distinct from an empty slot.
            assert!(changed(&mut cache.texture, None));
            assert!(!changed(&mut cache.texture, None));
            let glow = Some(TextureHandle(0));
            assert!(changed(&mut cache.texture, glow));
            assert!(!changed(&mut cache.texture, glow));
            assert!(changed(&mut cache.texture, None));
            let mesh = Mesh::World(MeshHandle(0));
            assert!(changed(&mut cache.mesh, mesh));
            assert!(!changed(&mut cache.mesh, mesh));
            assert!(changed(&mut cache.mesh, Mesh::Skinned(SkinnedMeshHandle(0))));
            assert!(changed(&mut cache.palette, 2));
            assert!(!changed(&mut cache.palette, 2));
            assert!(changed(&mut cache.palette, 3));
            cache.reset();
        }
    }
}
