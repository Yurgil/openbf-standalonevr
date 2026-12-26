//! Headless GPU tests of several views sharing one frame (issue #194, splitscreen):
//! `Renderer::render_view` draws each view from its own camera into its own rectangle of the
//! window, in one present. Ignored by default - needs a real adapter (`scripts/gpu_tests.sh`).

use glam::{Mat4, Vec3};
use render::{Camera, DrawCmd, LightPath, ViewSlot};

use crate::common;
use common::{headless, pixel, view_quad, N};

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

fn slot(rect: [u32; 4], first: bool, last: bool) -> ViewSlot {
    ViewSlot { rect, first, last }
}

fn is(p: [u8; 4], rgb: [u8; 3]) -> bool {
    let near = |a: u8, b: u8| a.abs_diff(b) <= 12;
    near(p[0], rgb[0]) && near(p[1], rgb[1]) && near(p[2], rgb[2])
}

/// Two side-by-side views in one present: the left sees a red quad ahead, the right is turned the
/// other way and sees only its blue clear colour. Each pixel belongs to exactly one view.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn two_views_each_fill_their_own_half_with_their_own_camera() {
    let mut r = headless();
    let quad = view_quad(&mut r, -5.0);
    let draws = [DrawCmd::flat(quad, RED, Mat4::IDENTITY).with_light(LightPath::Unlit)];
    let ahead = Camera::default();
    let behind = Camera {
        yaw: std::f32::consts::PI,
        ..Camera::default()
    };
    let half = N / 2;
    r.render_view(
        slot([0, 0, half, N], true, false),
        &ahead,
        &draws,
        &[],
        [0.0, 0.0, 0.0, 1.0],
        None,
    )
    .expect("view 1");
    r.render_view(
        slot([half, 0, half, N], false, true),
        &behind,
        &draws,
        &[],
        [0.0, 0.0, 1.0, 1.0],
        None,
    )
    .expect("view 2");
    let (buf, w, h) = r.capture_rgba().expect("capture");
    assert_eq!((w, h), (N, N));
    for y in [0, N / 2, N - 1] {
        for x in 0..half {
            assert!(is(pixel(&buf, w, x, y), [255, 0, 0]), "left ({x},{y}) red");
        }
        for x in half..N {
            assert!(
                is(pixel(&buf, w, x, y), [0, 0, 255]),
                "right ({x},{y}) blue"
            );
        }
    }
}

/// Four views in a 2x2 grid, each its own clear colour and the draw list seen or not by its own
/// camera: no view leaves anything in another's cell, and the later views do not clear the earlier.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn four_views_in_a_grid_do_not_bleed_into_each_other() {
    let mut r = headless();
    let quad = view_quad(&mut r, -5.0);
    let draws = [DrawCmd::flat(quad, RED, Mat4::IDENTITY).with_light(LightPath::Unlit)];
    let cell = N / 2;
    let cells = [[0, 0], [cell, 0], [0, cell], [cell, cell]];
    let clears = [
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 1.0, 0.0, 1.0],
        [0.0, 1.0, 1.0, 1.0],
    ];
    // Views 0 and 3 look at the quad; 1 and 2 look away from it.
    let looks_at = [true, false, false, true];
    for (i, at) in cells.iter().enumerate() {
        let cam = Camera {
            yaw: if looks_at[i] {
                0.0
            } else {
                std::f32::consts::PI
            },
            position: Vec3::ZERO,
            ..Camera::default()
        };
        r.render_view(
            slot([at[0], at[1], cell, cell], i == 0, i == 3),
            &cam,
            &draws,
            &[],
            clears[i],
            None,
        )
        .expect("view");
    }
    let (buf, w, _) = r.capture_rgba().expect("capture");
    let expect = [[255, 0, 0], [0, 0, 255], [255, 255, 0], [255, 0, 0]];
    for (i, at) in cells.iter().enumerate() {
        for (dx, dy) in [
            (0, 0),
            (cell - 1, 0),
            (0, cell - 1),
            (cell - 1, cell - 1),
            (cell / 2, cell / 2),
        ] {
            let p = pixel(&buf, w, at[0] + dx, at[1] + dy);
            assert!(is(p, expect[i]), "cell {i} at ({dx},{dy}): {p:?}");
        }
    }
}

/// The overlay of a view is told the view's size, not the window's.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn a_views_overlay_gets_the_views_size() {
    let mut r = headless();
    let mut seen = Vec::new();
    for i in 0..2u32 {
        let mut overlay = |_: &wgpu::Device,
                           _: &wgpu::Queue,
                           _: &mut wgpu::CommandEncoder,
                           _: &wgpu::TextureView,
                           size: [u32; 2]| seen.push(size);
        r.render_view(
            slot([i * N / 2, 0, N / 2, N], i == 0, i == 1),
            &Camera::default(),
            &[],
            &[],
            [0.0, 0.0, 0.0, 1.0],
            Some(&mut overlay),
        )
        .expect("view");
    }
    assert_eq!(seen, vec![[N / 2, N], [N / 2, N]]);
}

/// The present's wait for the window's image is its first view's: the later views of a split
/// present take the held image and leave `acquire_ms` alone (the quality governor reads it), and
/// a one-view present writes its own.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn acquire_ms_is_the_first_views_wait() {
    const WAIT_MS: f64 = 20.0;
    let mut r = headless();
    let cell = N / 2;
    let cells = [[0, 0], [cell, 0], [0, cell], [cell, cell]];
    r.acquire_delay = Some(std::time::Duration::from_secs_f64(WAIT_MS / 1000.0));
    for (i, at) in cells.iter().enumerate() {
        r.render_view(
            slot([at[0], at[1], cell, cell], i == 0, i == 3),
            &Camera::default(),
            &[],
            &[],
            [0.0, 0.0, 0.0, 1.0],
            None,
        )
        .expect("view");
        let ms = r.acquire_ms();
        assert!(
            (WAIT_MS..WAIT_MS + 15.0).contains(&ms),
            "after view {i}: {ms} ms"
        );
    }
    // One view is its present's first: it writes its own wait, once.
    r.acquire_delay = None;
    r.render(&Camera::default(), &[], [0.0, 0.0, 0.0, 1.0])
        .expect("frame");
    assert!(r.acquire_ms() < WAIT_MS / 2.0, "{} ms", r.acquire_ms());
    r.acquire_delay = Some(std::time::Duration::from_secs_f64(WAIT_MS / 1000.0));
    r.render(&Camera::default(), &[], [0.0, 0.0, 0.0, 1.0])
        .expect("frame");
    let ms = r.acquire_ms();
    assert!((WAIT_MS..WAIT_MS + 15.0).contains(&ms), "one view: {ms} ms");
}

fn glow(r: &mut render::Renderer) -> DrawCmd {
    use render::Bloom;
    let tex = common::upload_tex(r, 1, 1, &[255, 100, 10, 255], "orange glow");
    let quad = view_quad(r, -3.0);
    let mut d = DrawCmd::textured(quad, tex, Mat4::from_scale(Vec3::splat(0.1)));
    d.model = Mat4::from_translation(Vec3::new(0.0, 0.0, -2.7)) * d.model;
    d.light = LightPath::Glow;
    // A lamp: the composite also softens the frame around it.
    d.color[3] = 2.0;
    r.set_bloom(Some(Bloom {
        passes: 5,
        weight: 1.2,
        threshold: 0.5,
    }));
    d
}

/// A split view's bloom (composited into a second world target rather than over a copy of the
/// frame, `bloom.rs`) leaves the same pixels as one view of the cell's size, lamp softening
/// included; and the next view's cell is untouched by it.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn a_split_views_bloom_matches_one_view_of_its_size() {
    use render::Renderer;
    const S: u32 = 128;
    let mut one = Renderer::new_headless(S, S).unwrap();
    let d = glow(&mut one);
    one.render(&Camera::default(), &[d], [0.0, 0.0, 0.0, 1.0])
        .unwrap();
    let (want, _, _) = one.capture_rgba().unwrap();
    assert!(
        want.iter().step_by(4).filter(|&&r| r > 0).count() > 100,
        "the glow shows"
    );

    let mut split = Renderer::new_headless(2 * S, S).unwrap();
    let d = [glow(&mut split)];
    for i in 0..2u32 {
        split
            .render_view(
                slot([i * S, 0, S, S], i == 0, i == 1),
                &Camera::default(),
                if i == 0 { &d } else { &[] },
                &[],
                [0.0, 0.0, 0.0, 1.0],
                None,
            )
            .unwrap();
    }
    let (got, w, _) = split.capture_rgba().unwrap();
    for y in 0..S {
        for x in 0..S {
            let at = ((y * S + x) * 4) as usize;
            assert_eq!(
                pixel(&got, w, x, y)[..3],
                want[at..at + 3],
                "left cell ({x},{y})"
            );
            assert_eq!(
                pixel(&got, w, S + x, y)[..3],
                [0, 0, 0],
                "right cell ({x},{y})"
            );
        }
    }
}

/// On Quest a missing world resolve can leave the later particles and HUD
/// intact. Check the opaque scene all the way through bloom and atlas packing.
#[test]
#[ignore = "requires an adapter with 2x MSAA"]
fn quest_stereo_world_reaches_both_eyes_with_and_without_bloom() {
    use render::{Bloom, Renderer, StereoView};
    let (w, h) = (1680, 1760);
    let mut r = Renderer::new_test_quest(w, h).unwrap();
    let quad = view_quad(&mut r, -3.0);
    let draws = [DrawCmd::flat(quad, RED, Mat4::IDENTITY).with_light(LightPath::Unlit)];
    let clear = [0.0, 0.0, 1.0, 1.0];
    let ahead = Camera::default();
    let away = Camera { yaw: std::f32::consts::PI, ..ahead };
    let mut failures = Vec::new();
    for msaa in [false, true] {
        r.set_test_stereo_msaa(msaa);
        let samples = if msaa { 2 } else { 1 };
        for bloom in [false, true] {
            r.set_bloom(bloom.then_some(Bloom { passes: 3, weight: 1.0, threshold: 0.5 }));
            for scale in [1.0, 0.75] {
                r.set_world_scale(scale);
                for lit in [0, 1] {
                    let eyes = [0, 1].map(|eye| StereoView {
                        camera: if eye == lit { ahead } else { away },
                        rect: [eye * w, 0, w, h],
                    });
                    assert!(r
                        .render_stereo_frame(&ahead, &eyes, &draws, &[], clear, None)
                        .unwrap());
                    assert_eq!(r.eye_attachment_samples(), [[samples; 2]; 2]);
                    let (rgba, width, _) = r.capture_rgba().unwrap();
                    for eye in [0, 1] {
                        let want = if eye == lit { [255, 0, 0] } else { [0, 0, 255] };
                        for x in [w / 8, w / 2, 7 * w / 8] {
                            let got = pixel(&rgba, width, eye * w + x, h / 2);
                            if !is(got, want) {
                                failures.push((samples, bloom, scale, lit, eye, x, got));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "samples, bloom, scale, lit, eye, x, rgba: {failures:?}");
}

/// Compare the stereo path against the mono frame copy. The lamp swaps eyes
/// on the next frame, so stale colours or a missing composite are visible.
#[test]
#[ignore = "requires a GPU adapter"]
fn stereo_bloom_matches_the_copied_frame_in_each_eye() {
    use render::{Renderer, StereoView};
    const S: u32 = 128;
    let clear = [0.0, 0.0, 0.0, 1.0];
    let ahead = Camera::default();
    let away = Camera {
        yaw: std::f32::consts::PI,
        ..ahead
    };
    // Match the direct stereo path. Desktop's default FXAA would filter the
    // mono reference after bloom, making the pixel comparison meaningless.
    let look = render::Look {
        aa: render::Aa::Off,
        ..Default::default()
    };
    let mut mono = Renderer::new_headless(S, S).unwrap();
    mono.set_look(&look);
    let lamp = glow(&mut mono);
    mono.render(&ahead, &[lamp], clear).unwrap();
    let expected = mono.capture_rgba().unwrap().0;
    assert!(expected.iter().step_by(4).filter(|&&r| r > 0).count() > 100);
    drop(mono);

    let mut stereo = Renderer::new_headless_stereo(S, S).unwrap();
    let draws = [glow(&mut stereo)];
    for lit in [0, 1] {
        let eyes = [0, 1].map(|eye| StereoView {
            camera: if eye == lit { ahead } else { away },
            rect: [eye * S, 0, S, S],
        });
        assert!(stereo
            .render_stereo_frame(&ahead, &eyes, &draws, &[], clear, None)
            .unwrap());
        let (rgba, w, h) = stereo.capture_rgba().unwrap();
        assert_eq!((w, h), (S * 2, S));
        for y in 0..S {
            for x in 0..S {
                assert_eq!(pixel(&rgba, w, lit * S + x, y), pixel(&expected, S, x, y));
                assert_eq!(pixel(&rgba, w, (1 - lit) * S + x, y), [0, 0, 0, 255]);
            }
        }
    }

    drop(stereo);

    // Exercise the replicated edges of a partial 4x4 block and reuse the
    // original targets after a scale change. Mono still copies its input.
    let scales = [1.0, 0.75, 1.0];
    let mut mono = Renderer::new_headless(129, 131).unwrap();
    mono.set_look(&look);
    let mut lamp = glow(&mut mono);
    lamp.model = Mat4::IDENTITY;
    let draws = [lamp];
    let reference = scales.map(|scale| {
        mono.set_world_scale(scale);
        mono.render(&ahead, &draws, clear).unwrap();
        mono.capture_rgba().unwrap().0
    });
    drop(mono);
    let mut odd = Renderer::new_headless_stereo(129, 131).unwrap();
    let mut lamp = glow(&mut odd);
    lamp.model = Mat4::IDENTITY;
    let draws = [lamp];
    let eyes = [0, 1].map(|eye| StereoView {
        camera: ahead,
        rect: [eye * 129, 0, 129, 131],
    });
    for (scale, expected) in scales.into_iter().zip(reference) {
        odd.set_world_scale(scale);
        assert!(odd.render_stereo_frame(&ahead, &eyes, &draws, &[], clear, None).unwrap());
        let (rgba, w, h) = odd.capture_rgba().unwrap();
        assert_eq!((w, h), (258, 131));
        for (y, row) in expected.chunks_exact(129 * 4).enumerate() {
            let start = y * 258 * 4;
            for eye in [0, 1] {
                let x = start + eye * row.len();
                assert!(row == &rgba[x..x + row.len()], "eye {eye} row {y} scale {scale}");
            }
        }
        if odd.gpu_timing_on() {
            odd.collect_gpu_timing();
            for sample in odd.gpu_eye_samples().unwrap() {
                let has = |name| sample.sections.iter().any(|&(label, _)| label == name);
                assert!(has("bloom extract"));
                assert!(!has("bloom copy"));
            }
        }
    }
}

/// Heat distortion belongs to the scene sampled by bloom. A blur drawn into
/// the final eye target instead is lost when the composite overwrites it.
#[test]
#[ignore = "requires a GPU adapter"]
fn stereo_bloom_keeps_particle_blur_in_both_eyes() {
    use render::{Bloom, ParticleDraw, ParticleShape, Renderer, StereoView};
    if common::skipped_without_display_blends("stereo_bloom_keeps_particle_blur_in_both_eyes") {
        return;
    }
    let (w, h) = (512, 448);
    let mut r = Renderer::new_headless_stereo(w, h).unwrap();
    let stripes = common::upload_tex(
        &mut r,
        2,
        1,
        &[64, 64, 64, 255, 220, 220, 220, 255],
        "background stripes",
    );
    let mask = common::upload_tex(&mut r, 1, 1, &[255; 4], "heat mask");
    let scene = [DrawCmd::textured(view_quad(&mut r, -4.0), stripes, Mat4::IDENTITY)];
    let camera = Camera::default();
    let eyes = [0, 1].map(|eye| StereoView { camera, rect: [eye * w, 0, w, h] });
    r.set_bloom(Some(Bloom { passes: 5, weight: 1.2, threshold: 0.5 }));
    for scale in [1.0, 0.75] {
        r.set_world_scale(scale);
        let mut sample = |alpha| {
            let pos = Vec3::new(0.0, 0.0, -3.0);
            r.set_particles(vec![ParticleDraw {
                shape: ParticleShape::Blur { pos, half: 4.0, angle: 0.0 },
                key: pos,
                color: [255, 255, 255, alpha],
                texture: Some(mask),
                additive: false,
            }]);
            assert!(r.render_stereo_frame(&camera, &eyes, &scene, &[], [0.0; 4], None).unwrap());
            let (rgba, width, _) = r.capture_rgba().unwrap();
            [0, 1].map(|eye| pixel(&rgba, width, eye * w + w / 2 - 1, h / 2)[0])
        };
        let sharp = sample(0);
        let soft = sample(255);
        for eye in [0, 1] {
            assert!(soft[eye] > sharp[eye], "eye {eye} scale {scale}: {sharp:?} -> {soft:?}");
        }
    }
}

/// Heat behind a visible soldier softens it, while a nearer wall hides
/// both. Compare the R8 mask in both eyes with the mono stencil result.
#[test]
#[ignore = "requires a GPU adapter"]
fn stereo_heat_matches_stencil_with_occluded_characters() {
    use render::{DrawLayer, ParticleDraw, ParticleShape, Renderer, SkinnedDrawCmd, StereoView};
    if common::skipped_without_display_blends(
        "stereo_heat_matches_stencil_with_occluded_characters",
    ) {
        return;
    }
    let (w, h) = (512, 448);
    let camera = Camera::default();
    let eyes = [0, 1].map(|i| StereoView {
        camera,
        rect: [i * w, 0, w, h],
    });
    let render = |stereo: bool| {
        let mut r = if stereo {
            Renderer::new_headless_stereo(w, h).unwrap()
        } else {
            Renderer::new_headless(w, h).unwrap()
        };
        r.set_look(&render::Look {
            aa: render::Aa::Off,
            ..Default::default()
        });
        let stripes = common::upload_tex(
            &mut r,
            2,
            1,
            &[64, 64, 64, 255, 220, 220, 220, 255],
            "stripes",
        );
        let mask = common::upload_tex(&mut r, 1, 1, &[255; 4], "heat");
        let skin = [SkinnedDrawCmd {
            mesh: common::skinned_quad(&mut r, -4.0),
            texture: Some(stripes),
            color: [1.0; 4],
            model: Mat4::IDENTITY,
            palette: vec![Mat4::IDENTITY].into(),
            layer: DrawLayer::Opaque,
            lit: None,
            light: LightPath::Character,
            framed: false,
        }];
        let wall = [DrawCmd::textured(
            view_quad(&mut r, -3.0),
            stripes,
            Mat4::IDENTITY,
        )];
        [
            (false, 0),
            (false, 255),
            (true, 255),
            (true, 0),
            (false, 255),
        ]
        .map(|(hidden, alpha)| {
            let pos = Vec3::new(0.0, 0.0, -5.0);
            r.set_particles(vec![ParticleDraw {
                shape: ParticleShape::Blur {
                    pos,
                    half: 4.0,
                    angle: 0.0,
                },
                key: pos,
                color: [255, 255, 255, alpha],
                texture: Some(mask),
                additive: false,
            }]);
            let draws = if hidden { &wall[..] } else { &[] };
            if stereo {
                assert!(r
                    .render_stereo_frame(&camera, &eyes, draws, &skin, [0.0; 4], None)
                    .unwrap());
            } else {
                r.render_frame(&camera, draws, &skin, [0.0; 4], None)
                    .unwrap();
            }
            let (frame, width, _) = r.capture_rgba().unwrap();
            [0, 1].map(|i| {
                pixel(
                    &frame,
                    width,
                    if stereo { i * w + w / 2 - 1 } else { w / 2 - 1 },
                    h / 2,
                )
            })
        })
    };
    let stencil = render(false);
    assert_ne!(stencil[0], stencil[1]);
    assert_eq!(stencil[2], stencil[3]);
    assert_eq!(render(true), stencil);
}

/// Each eye starts cold. Switching just the palette must move the third
/// quad, even though it still uses the same mesh and white texture.
#[test]
#[ignore = "requires a GPU adapter"]
fn stereo_scene_reuses_buffers_but_observes_palette_changes() {
    use render::{DrawLayer, Renderer, SkinnedDrawCmd, StereoView};
    let mut r = Renderer::new_headless_stereo(N, N).unwrap();
    let camera = Camera::default();
    let eyes = [0, 1].map(|eye| StereoView { camera, rect: [eye * N, 0, N, N] });
    let quad = SkinnedDrawCmd {
        framed: false,
        mesh: common::skinned_quad(&mut r, 0.0),
        texture: None,
        color: RED,
        model: Mat4::from_scale_rotation_translation(
            Vec3::splat(0.06), glam::Quat::IDENTITY, Vec3::new(-0.8, 0.0, -3.0),
        ),
        palette: vec![Mat4::IDENTITY].into(),
        layer: DrawLayer::Opaque,
        light: LightPath::Character,
        lit: None,
    };
    let mut middle = quad.clone();
    middle.model.w_axis.x = 0.0;
    let mut right = middle.clone();
    right.palette = vec![Mat4::from_translation(Vec3::X * 13.0)].into();
    let skin = [quad, middle, right];
    for _ in 0..2 {
        assert!(r.render_stereo_frame(&camera, &eyes, &[], &skin, [0.0; 4], None).unwrap());
        let pixels = r.capture_rgba().unwrap().0;
        for eye in 0..2 {
            let mut lit = false;
            let mut patches = 0;
            for x in 0..N {
                let red = pixel(&pixels, 2 * N, eye * N + x, N / 2)[0] > 0;
                patches += usize::from(red && !lit);
                lit = red;
            }
            assert_eq!(patches, 3, "eye {eye}");
        }
    }
}

/// An additive particle exactly on the opaque plane contributes to bloom
/// (GreaterEqual) but not to the scene (Greater). Exercise overlap, a core
/// between two additive runs and a particle completely behind the plane.
#[test]
#[ignore = "requires a GPU adapter"]
fn stereo_bloom_particles_keep_both_depth_tests() {
    use render::{Bloom, ParticleDraw, ParticleShape, Renderer, StereoView};
    let camera = Camera::default();
    let eyes = [0, 1].map(|eye| StereoView {
        camera,
        rect: [eye * N, 0, N, N],
    });
    let render = |stereo: bool| {
        let mut r = if stereo {
            Renderer::new_headless_stereo(N, N).unwrap()
        } else {
            Renderer::new_headless(N, N).unwrap()
        };
        r.set_look(&render::Look {
            aa: render::Aa::Off,
            ..Default::default()
        });
        r.set_bloom(Some(Bloom {
            passes: 2,
            weight: 1.2,
            threshold: 0.12,
        }));
        let wall = DrawCmd::flat(
            view_quad(&mut r, -3.0),
            [0.0, 0.0, 0.0, 1.0],
            Mat4::IDENTITY,
        )
        .with_light(LightPath::Unlit);
        let tex = common::upload_tex(&mut r, 2, 1, &[243, 202, 88, 240, 179, 90, 57, 0], "fire");
        let sprite = |x, z, additive| {
            let pos = Vec3::new(x, 0.0, z);
            ParticleDraw {
                shape: ParticleShape::Sprite {
                    pos,
                    half: 0.7,
                    angle: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                },
                key: pos,
                color: [255, 221, 168, 190],
                texture: Some(tex),
                additive,
            }
        };
        [-3.1, -3.0, -2.9].map(|z| {
            r.set_particles(vec![
                sprite(0.3, z, true),
                sprite(0.1, -2.5, false),
                sprite(-0.2, -2.0, true),
            ]);
            let scene = std::slice::from_ref(&wall);
            if stereo {
                assert!(r
                    .render_stereo_frame(&camera, &eyes, scene, &[], [0.0; 4], None)
                    .unwrap());
            } else {
                r.render(&camera, scene, [0.0; 4]).unwrap();
            }
            r.capture_rgba().unwrap().0
        })
    };
    let reference = render(false);
    let paired = render(true);
    assert!(reference.windows(2).all(|pair| pair[0] != pair[1]));
    for (depth, (mono, atlas)) in reference.iter().zip(paired).enumerate() {
        for (row, eyes) in mono
            .chunks_exact(N as usize * 4)
            .zip(atlas.chunks_exact(N as usize * 8))
        {
            assert!(
                eyes.chunks_exact(row.len()).all(|eye| eye == row),
                "depth {depth}"
            );
        }
    }
}

/// A core separates the two glow sprites in the main pass, but gather
/// filters it out. Only gather may reuse their shared texture.
#[test]
#[ignore = "requires a GPU adapter"]
fn stereo_gather_reuses_glow_texture_across_filtered_cores() {
    use render::{ParticleDraw, ParticleShape, Renderer, StereoView};
    let mut r = Renderer::new_headless_stereo(N, N).unwrap();
    let camera = Camera::default();
    let eyes = [0, 1].map(|eye| StereoView { camera, rect: [eye * N, 0, N, N] });
    let lamp = glow(&mut r);
    let core = common::upload_tex(&mut r, 1, 1, &[0, 0, 255, 255], "core");
    let sprite = |x, z, texture, additive| {
        let pos = Vec3::new(x, 0.0, z);
        ParticleDraw {
            shape: ParticleShape::Sprite {
                pos,
                half: 0.25,
                angle: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
            },
            key: pos,
            color: [255; 4],
            texture,
            additive,
        }
    };
    // Force a texture change on the second glow with identical texels
    // but a distinct handle. Compare with the normal shared texture.
    let other = common::upload_tex(&mut r, 1, 1, &[255, 100, 10, 255], "second glow");
    let [separate, shared] = [Some(other), lamp.texture].map(|texture| {
        r.set_particles(vec![
            sprite(-1.0, -4.0, lamp.texture, true),
            sprite(0.0, -3.0, Some(core), false),
            sprite(0.8, -2.0, texture, true),
        ]);
        assert!(r.render_stereo_frame(&camera, &eyes, &[], &[], [0.0; 4], None).unwrap());
        r.capture_rgba().unwrap().0
    });
    assert!(shared.iter().step_by(4).any(|&v| v > 0));
    assert!(separate == shared);
}

#[test]
#[ignore = "requires a GPU adapter"]
fn stereo_defaults_skip_hidden_sprites_and_bolts_per_eye() {
    use render::{BoltDraw, ParticleDraw, ParticleShape, Renderer, StereoView};
    let mut r = Renderer::new_headless_stereo(N, N).unwrap();
    let tex = Some(common::upload_tex(&mut r, 1, 1, &[255; 4], "white"));
    let ahead = Camera::default();
    let away = Camera { yaw: std::f32::consts::PI, ..ahead };
    let pos = Vec3::new(0.0, 0.0, -3.0);
    assert!(r.cull);
    for bolt in [false, true] {
        for front in [0, 1] {
            let eyes = [0, 1].map(|i| StereoView {
                camera: if i == front { ahead } else { away },
                rect: [i * N, 0, N, N],
            });
            let mut render_eye_pair = |cull| {
                r.cull = cull;
                if bolt {
                    r.set_particles(Vec::new());
                    r.set_bolts(vec![BoltDraw {
                        head: pos + Vec3::X * 0.4,
                        dir: Vec3::X,
                        core_len: 0.8,
                        glow_len: 0.8,
                        width: 0.1,
                        core_texture: tex,
                        glow_texture: tex,
                        core_color: [255; 4],
                        glow_color: [255; 4],
                        beam: None,
                    }]);
                } else {
                    r.set_particles(vec![ParticleDraw {
                        shape: ParticleShape::Sprite {
                            pos, half: 0.25, angle: 0.0, uv: [0.0, 0.0, 1.0, 1.0],
                        },
                        key: pos,
                        color: [255; 4],
                        texture: tex,
                        additive: false,
                    }]);
                }
                assert!(r.render_stereo_frame(&ahead, &eyes, &[], &[], [0.0; 4], None).unwrap());
                (r.frame_stats().draw_calls, r.capture_rgba().unwrap().0)
            };
            let (calls, pixels) = render_eye_pair(true);
            let (all_calls, reference) = render_eye_pair(false);
            assert!(calls < all_calls, "bolt {bolt}, eye {front}");
            assert!(pixels == reference);
            assert!(pixel(&pixels, 2 * N, front * N + N / 2, N / 2)[0] > 0);
            assert_eq!(pixel(&pixels, 2 * N, (1 - front) * N + N / 2, N / 2)[0], 0);
        }
    }
}
