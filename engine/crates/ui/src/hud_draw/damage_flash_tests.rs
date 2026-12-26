use super::*;
#[test]
fn damage_flash_covers_the_whole_viewport_with_normal_red_alpha() {
    let layout = manifest::hud::HudLayout {
        name: String::new(),
        nodes: Vec::new(),
    };
    let mut hud = Hud::new(&layout, &layout);
    hud.damage_flash = 0.5;
    let frame = draw(&hud, &HudArt::default(), [1280.0, 720.0]);
    assert_eq!(frame.verts.len(), 4);
    assert_eq!(frame.indices.len(), 6);
    assert_eq!(frame.verts[0].pos, [0.0, 0.0, 0.0]);
    assert_eq!(frame.verts[2].pos, [1280.0, 720.0, 0.0]);
    assert!(frame.verts.iter().all(|v| v.color == [1.0, 0.0, 0.0, 0.5]));
    assert_eq!(frame.batches[0].texture, "white");
    assert!(!frame.batches[0].additive);
    hud.damage_flash = 0.0;
    assert!(draw(&hud, &HudArt::default(), [1280.0, 720.0])
        .verts
        .is_empty());
}

#[test]
fn first_person_stereo_scales_the_stock_reticle_around_the_tile_center() {
    let hud = super::frame_identity::reticle_hud();
    let art = super::frame_identity::art();
    let size = [960.0, 720.0];
    let standard = draw(&hud, &art, size);
    let stereo = draw_viewport(
        &hud,
        &art,
        size,
        Viewport::FirstPersonStereo { reticle_tile: Some(144) },
    );
    assert!(!standard.verts.is_empty());
    assert_eq!(stereo.reticle_batch_start, Some(0));
    assert_eq!(stereo.batches, standard.batches);
    assert_eq!(stereo.indices, standard.indices);
    assert_eq!(stereo.verts.len(), standard.verts.len());

    let origin = Frame::window(size).project([0.5, 0.4375]);
    for (ordinary, tiled) in standard.verts.iter().zip(&stereo.verts) {
        assert_eq!(ordinary.uv, tiled.uv);
        assert_eq!(ordinary.color, tiled.color);
        assert_eq!(ordinary.pos[2], tiled.pos[2]);
        assert!(((ordinary.pos[0] - origin[0]) * 0.4 - (tiled.pos[0] - 72.0)).abs() < 1e-4);
        assert!(((ordinary.pos[1] - origin[1]) * 0.4 - (tiled.pos[1] - 792.0)).abs() < 1e-4);
    }
    let no_aim_point = draw_viewport(
        &hud,
        &art,
        size,
        Viewport::FirstPersonStereo { reticle_tile: None },
    );
    assert!(no_aim_point.verts.is_empty());
}

#[test]
fn stereo_damage_skips_the_visor_and_covers_each_eye() {
    let layout = manifest::hud::HudLayout {
        name: String::new(),
        nodes: Vec::new(),
    };
    let mut hud = Hud::new(&layout, &layout);
    let art = HudArt::default();
    let panel = [800.0, 720.0];
    for viewport in [
        Viewport::Standard,
        Viewport::ReticleTile(144),
        Viewport::Peripheral { reticle_tile: Some(144) },
        Viewport::FirstPersonStereo { reticle_tile: None },
    ] {
        for alpha in [0.5, 0.25, 0.0] {
            hud.damage_flash = alpha;
            let (visor, flash) = draw_stereo_visor(&hud, &art, panel, viewport, None);
            assert!(visor.verts.is_empty());
            assert_eq!(flash, alpha);
            for size in [[800.0, 720.0], [820.0, 730.0]] {
                let eye = draw_eye_markers(&hud, &art, size, &[], None, &[], flash);
                if alpha == 0.0 {
                    assert!(eye.verts.is_empty());
                    continue;
                }
                assert_eq!(eye.verts.len(), 4);
                assert_eq!(eye.verts[0].pos, [0.0, 0.0, 0.0]);
                assert_eq!(eye.verts[2].pos, [size[0], size[1], 0.0]);
                assert!(eye.verts.iter().all(|v| v.color == [1.0, 0.0, 0.0, alpha]));
            }
        }
    }
    hud.damage_flash = 0.5;
    hud.spawn = Some(crate::spawn_draw::SpawnPage::Side {
        title: String::new(),
        rows: Vec::new(),
        selected: 0,
        select: String::new(),
    });
    let (_, flash) = draw_stereo_visor(&hud, &art, panel, Viewport::Standard, None);
    assert_eq!(flash, 0.0);
}
