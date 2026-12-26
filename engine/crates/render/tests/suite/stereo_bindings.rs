//! Pixel regression for mesh and texture bindings in the stereo world pass.

use glam::{Mat4, Vec3};
use render::{Camera, DrawCmd, LightPath, MeshData, Renderer, StereoView};

use crate::common::{pixel, upload_tex, N};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 255];

#[test]
#[ignore = "requires a GPU adapter"]
fn stereo_mesh_and_texture_bindings_match_expected_pixels() {
    let mut renderer = Renderer::new_headless_stereo(N, N).expect("headless stereo renderer");
    if std::env::var("WGPU_BACKEND").as_deref() == Ok("metal") {
        assert_eq!(renderer.adapter_info().backend, wgpu::Backend::Metal);
    }

    let red = upload_tex(&mut renderer, 1, 1, &RED, "stereo red");
    let blue = upload_tex(
        &mut renderer,
        1,
        2,
        &[0, 0, 255, 255, 0, 0, 255, 0],
        "stereo blue cutout",
    );
    let square = renderer
        .add_mesh(&MeshData {
            positions: &[
                [-0.375, -0.375, 0.0],
                [0.375, -0.375, 0.0],
                [0.375, 0.375, 0.0],
                [-0.375, 0.375, 0.0],
            ],
            normals: &[[0.0, 0.0, 1.0]; 4],
            uvs: &[[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            colors: None,
            indices: &[0, 1, 2, 0, 2, 3],
        })
        .expect("square mesh");
    let triangle = renderer
        .add_mesh(&MeshData {
            positions: &[
                [-0.375, -0.375, 0.0],
                [0.375, -0.375, 0.0],
                [0.375, 0.375, 0.0],
                [0.0, 0.375, 0.0],
            ],
            normals: &[[0.0, 0.0, 1.0]; 4],
            uvs: &[[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.5, 0.0]],
            colors: None,
            // An old square index buffer would select vertex 2 for the tip.
            indices: &[0, 1, 3],
        })
        .expect("triangle mesh");

    let place = |x, y| Mat4::from_translation(Vec3::new(x, y, -2.0));
    // The world sort leaves these runs in this order. Change just the mesh,
    // then just the texture, then just the layer among the binding keys.
    let draws = [
        DrawCmd::textured(square, red, place(-0.75, 0.75)),
        DrawCmd::textured(triangle, red, place(0.75, 0.75)),
        DrawCmd::textured(triangle, blue, place(-0.75, -0.75)),
        DrawCmd::textured_masked(triangle, blue, place(0.75, -0.75)),
    ]
    .map(|draw| draw.with_light(LightPath::Unlit));

    let center = Camera {
        fov_y: std::f32::consts::FRAC_PI_2,
        ..Camera::default()
    };
    // At z = -2 the half-metre eye offsets move the scene by exactly 8 px.
    // Swap poses in a second frame to verify that both atlas cells refresh.
    for eye_offsets in [[-0.5, 0.5], [0.5, -0.5]] {
        let mut eyes = eye_offsets.map(|x| StereoView {
            camera: Camera {
                position: Vec3::new(x, 0.0, 0.0),
                ..center
            },
            rect: [0, 0, N, N],
        });
        eyes[1].rect[0] = N;
        assert!(renderer
            .render_stereo_frame(&center, &eyes, &draws, &[], [0.0, 0.0, 0.0, 1.0], None)
            .expect("stereo frame"));

        let (rgba, width, height) = renderer.capture_rgba().expect("read stereo atlas");
        assert_eq!((width, height), (2 * N, N));
        for (eye, offset) in eye_offsets.into_iter().enumerate() {
            let shift = if offset < 0.0 { 8 } else { -8 };
            let samples = [
                ("square upper corner", 16 + shift, 16, RED),
                ("triangle center", 44 + shift, 20, RED),
                ("triangle left interior", 41 + shift, 21, RED),
                ("outside triangle", 39 + shift, 16, CLEAR),
                ("blue top", 20 + shift, 42, BLUE),
                ("opaque ignores alpha", 20 + shift, 46, BLUE),
                ("mask keeps opaque texel", 44 + shift, 42, BLUE),
                ("mask discards transparent texel", 44 + shift, 46, CLEAR),
            ];
            for (label, x, y, expected) in samples {
                let atlas_x = eye as u32 * N + x as u32;
                assert_eq!(
                    pixel(&rgba, width, atlas_x, y),
                    expected,
                    "eye {eye}, camera x={offset}: {label} at ({x}, {y})"
                );
            }
        }
    }
}

#[test]
#[ignore = "requires a GPU adapter"]
fn stereo_msaa_resolves_oblique_edges_for_each_eye() {
    let mut r = Renderer::new_headless_stereo(N, N).unwrap();
    let mesh = r.add_mesh(&MeshData {
        positions: &[[-0.84, -0.81, -1.0], [0.77, -0.81, -1.0], [-0.84, 0.63, -1.0]],
        normals: &[[0.0, 0.0, 1.0]; 3],
        uvs: &[[0.0; 2]; 3],
        colors: None,
        indices: &[0, 1, 2],
    }).unwrap();
    let draws = [DrawCmd::flat(mesh, [1.0; 4], Mat4::IDENTITY).with_light(LightPath::Unlit)];
    let center = Camera { fov_y: std::f32::consts::FRAC_PI_2, ..Default::default() };
    let eyes = [0, 1].map(|i| StereoView {
        camera: Camera { position: Vec3::X * (i as f32 - 0.5) * 0.064, ..center },
        rect: [i * N, 0, N, N],
    });
    for request in [false, true, false] {
        r.set_test_stereo_msaa(request);
        let samples = r.stereo_scene_samples();
        if !request {
            assert_eq!(samples, 1);
        }
        for scale in [1.0, 0.75] {
            r.set_world_scale(scale);
            assert!(r.render_stereo_frame(&center, &eyes, &draws, &[], [0.0; 4], None).unwrap());
            assert_eq!(r.eye_attachment_samples(), [[samples; 2]; 2]);
            let (rgba, w, _) = r.capture_rgba().unwrap();
            for eye in [0, 1] {
                let red = |x, y| pixel(&rgba, w, eye * N + x, y)[0];
                assert_eq!(red(12, 45), 255);
                assert_eq!(red(50, 12), 0);
                let partial = (0..N).map(|y| {
                    (0..N).filter(|&x| (5..250).contains(&red(x, y))).count()
                }).sum::<usize>();
                eprintln!("edges request={request} samples={samples} scale={scale} eye={eye} partial={partial}");
                if scale == 1.0 {
                    assert_eq!(partial > 0, samples > 1);
                }
            }
        }
    }
}
