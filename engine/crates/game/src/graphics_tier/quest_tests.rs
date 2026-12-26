use super::{look_for, GraphicsTier, Look};
use crate::profile::Settings;
use glam::{Mat4, Vec3};
use render::{Ao, Camera, DrawCmd, Lighting, LitSphere, MeshData, PointLight, Renderer, StereoView};

#[test]
#[ignore = "requires a GPU with HDR, AO and 2x MSAA"]
fn quest_mono_keeps_ao_and_pixel_lights_between_stereo_frames() {
    const N: u32 = 128;
    let mut r = Renderer::new_test_quest(N, N).unwrap();
    r.set_test_stereo_msaa(true);
    let camera = Camera {
        position: Vec3::new(0.0, 2.0, 3.0),
        pitch: -0.5_f32.atan(), // The floor meets the wall at the centre of the view.
        ..Camera::default()
    };
    let eyes = [0, 1].map(|eye| StereoView {
        camera,
        rect: [eye * N, 0, N, N],
    });
    r.lighting = Lighting {
        sun_color: [0.0; 3],
        ambient_sky: [0.35; 3],
        ambient_ground: [0.35; 3],
        ..Lighting::default()
    };
    // Only the interior of the floor is in range. Vertex lighting cannot
    // pick up the red lamp. The green channel sees ambient light alone.
    r.set_point_lights(vec![PointLight {
        pos: Vec3::new(0.0, 1.0, 0.5),
        color: [0.6, 0.0, 0.0],
        lum: 0.6,
        range: 4.0,
        is_static: false,
        spot: false,
        cone: None,
    }]);
    let mut quad = |positions: [[f32; 3]; 4], normal: [f32; 3]| {
        let mesh = r
            .add_mesh(&MeshData {
                positions: &positions,
                normals: &[normal; 4],
                uvs: &[[0.0; 2]; 4],
                colors: None,
                indices: &[0, 1, 2, 0, 2, 3],
            })
            .unwrap();
        DrawCmd::flat(mesh, [1.0; 4], Mat4::IDENTITY).with_lit(Some(LitSphere {
            centre: Vec3::ZERO,
            radius: 15.0,
        }))
    };
    let h = 10.0;
    let draws = [
        quad(
            [[-h, 0.0, -1.0], [h, 0.0, -1.0], [h, 0.0, h], [-h, 0.0, h]],
            [0.0, 1.0, 0.0],
        ),
        quad(
            [[-h, 0.0, -1.0], [h, 0.0, -1.0], [h, h, -1.0], [-h, h, -1.0]],
            [0.0, 0.0, 1.0],
        ),
    ];
    let stereo = |r: &mut Renderer| {
        assert!(r
            .render_stereo_frame(&camera, &eyes, &draws, &[], [0.0; 4], None)
            .unwrap());
        assert_eq!(r.eye_attachment_samples(), [[2, 2]; 2]);
    };
    let mono = |r: &mut Renderer, look: Look| {
        r.set_look(&look);
        assert_eq!(r.hdr(), look.hdr);
        assert_eq!(r.ao(), look.ao);
        assert_eq!(r.pixel_lights(), look.pixel_lights);
        // The second frame reads the first frame's occlusion.
        for _ in 0..2 {
            r.render_frame(&camera, &draws, &[], [0.0; 4], None).unwrap();
        }
        let (rgba, width, _) = r.capture_rgba().unwrap();
        let index = |y| (4 * (width * y + N / 2)) as usize;
        assert_eq!(rgba[index(3 * N / 4) + (4 * N) as usize], 0, "mono crop");
        (rgba[index(3 * N / 4)], rgba[index(N / 2 + 2) + 1])
    };
    // Reuse one renderer so returning from Medium also exercises cached sets.
    use GraphicsTier::{High, Medium, Ultra};
    let mut settings = Settings::default();
    for tier in [Medium, High, Ultra, Medium, High] {
        settings.set_graphics_tier(tier);
        let look = look_for(&settings, 0);
        r.set_look(&look);
        stereo(&mut r);
        let (lit, shaded) = mono(&mut r, look);
        stereo(&mut r);
        if tier == Medium {
            assert!(!r.hdr());
            continue;
        }
        assert!(look.hdr && look.pixel_lights && look.ao != Ao::Off);
        let (vertex, ambient) = mono(
            &mut r,
            Look {
                pixel_lights: false,
                ..look
            },
        );
        let (_, unshaded) = mono(
            &mut r,
            Look {
                ao: Ao::Off,
                ..look
            },
        );
        eprintln!(
            "{tier:?}: floor R {vertex} -> {lit}, crease G {unshaded} -> {shaded}, AO alone {ambient}"
        );
        assert!(lit > vertex.saturating_add(20), "{tier:?}: point light");
        assert!(shaded.saturating_add(3) < unshaded, "{tier:?}: AO");
        assert!(ambient.saturating_add(3) < unshaded, "{tier:?}: AO alone");
    }
}
