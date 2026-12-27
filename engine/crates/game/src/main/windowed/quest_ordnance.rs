//! Depth-tested world geometry shared by both Quest eyes.
use core::sim::Sim;
use glam::Vec3;
use render::{Camera, ParticleDraw, ParticleShape};

type Triangles = Vec<(Vec3, [f32; 2], [u8; 4])>;

fn quad(out: &mut Triangles, p: Vec3, x: Vec3, y: Vec3, color: [u8; 4]) {
    let corners = [p - x + y, p + x + y, p - x - y, p + x - y];
    out.extend([0, 1, 2, 2, 1, 3].map(|i| (corners[i], [0.0; 2], color)));
}

fn draw(key: Vec3, tris: Triangles) -> ParticleDraw {
    ParticleDraw {
        shape: ParticleShape::UntexturedShaded { tris },
        key,
        texture: None,
        color: [255; 4],
        additive: false,
    }
}

pub(super) fn arc(path: &[Vec3], camera: &Camera, out: &mut Vec<ParticleDraw>) {
    if path.len() < 2 {
        return;
    }
    let mut tris = Vec::with_capacity(6 * (path.len() + 1));
    for pair in path.windows(2) {
        let mid = (pair[0] + pair[1]) * 0.5;
        let delta = pair[1] - pair[0];
        let side = delta
            .cross(mid - camera.position)
            .try_normalize()
            .unwrap_or_else(|| camera.right());
        let width = (0.002 * mid.distance(camera.position)).max(0.006);
        quad(
            &mut tris,
            mid,
            delta * 0.51,
            side * width,
            [78, 225, 255, 220],
        );
    }
    let end = *path.last().unwrap();
    let size = (end.distance(camera.position) * 0.006).max(0.035);
    let r = camera.right() * size;
    let u = r.cross(camera.forward());
    quad(&mut tris, end, r + u, u - r, [255, 220, 107, 255]);
    out.push(draw(path[0], tris));
}

/// Bitmap glyphs from the same BF2 atlas as the weapon HUD. Handles live
/// for one battle, just like the meshes they accompany.
pub(super) struct TimerFont {
    page: render::TextureHandle,
    digits: Vec<manifest::hud::HudGlyph>,
}

impl TimerFont {
    pub(super) fn load(r: &mut render::Renderer, root: &std::path::Path) -> anyhow::Result<Self> {
        let dir = root.join("common_bf2/fonts");
        let face = ui::typography::Face::Large.role();
        let font: manifest::hud::HudFont =
            ron::from_str(&pak::read_to_string(dir.join(format!("{face}.ron")))?)?;
        let mut digits = Vec::with_capacity(10);
        for code in b'0'..=b'9' {
            let g = font
                .glyphs
                .iter()
                .find(|g| g.code == u16::from(code) && g.page == 0)
                .ok_or_else(|| anyhow::anyhow!("missing BF2 timer glyph {code}"))?;
            digits.push(g.clone());
        }
        let name = font
            .pages
            .first()
            .ok_or_else(|| anyhow::anyhow!("missing BF2 font page"))?;
        let page = game::viewer::upload_texture_file(r, &dir, name)?
            .ok_or_else(|| anyhow::anyhow!("missing {name}"))?;
        Ok(Self { page, digits })
    }

    fn timer(&self, pos: Vec3, seconds: u8, camera: &Camera) -> ParticleDraw {
        let height = (camera.position.distance(pos) * 0.046).clamp(0.075, 0.26);
        let right = camera.right();
        let up = right.cross(camera.forward());
        // Keep the text clear of the body even when looking down at a floor charge.
        let center = pos + up * (core::mine::RADIUS + height * 0.6);
        let numbers = [seconds / 10, seconds % 10];
        let glyphs = numbers[usize::from(seconds < 10)..]
            .iter()
            .map(|&n| &self.digits[n as usize]);
        let scale = height / f32::from(self.digits[0].y1 - self.digits[0].y0);
        let width: f32 = glyphs.clone().map(|g| f32::from(g.advance)).sum();
        let mut pen = -width * 0.5;
        let mut tris = Vec::with_capacity(12 * glyphs.len());
        for g in glyphs {
            let [u0, u1, v0, v1] = g.uv;
            let left = (pen + f32::from(g.x0)) * scale;
            let end = (pen + f32::from(g.x1)) * scale;
            let top = 0.5 * height;
            let bottom = top - f32::from(g.y1 - g.y0) * scale;
            let corners = [
                (left, top, [u0, v0]),
                (end, top, [u1, v0]),
                (left, bottom, [u0, v1]),
                (end, bottom, [u1, v1]),
            ];
            // A one-texel shadow keeps white strokes visible against the beam.
            for (offset, color) in [(scale, [0, 0, 0, 220]), (0.0, [255; 4])] {
                tris.extend([0, 1, 2, 2, 1, 3].map(|i| {
                    let (x, y, uv) = corners[i];
                    (center + right * (x + offset) + up * (y - offset), uv, color)
                }));
            }
            pen += f32::from(g.advance);
        }
        ParticleDraw {
            shape: ParticleShape::Shaded { tris },
            key: center,
            texture: Some(self.page),
            color: [255; 4],
            additive: false,
        }
    }

    pub(super) fn timers(&self, sim: &Sim, camera: &Camera, out: &mut Vec<ParticleDraw>) {
        out.extend(countdowns(sim, camera).map(|(pos, seconds)| self.timer(pos, seconds, camera)));
    }
}

fn countdowns<'a>(sim: &'a Sim, camera: &'a Camera) -> impl Iterator<Item = (Vec3, u8)> + 'a {
    sim.mines.iter().filter_map(move |mine| {
        let g = &mine.flight;
        let class = sim.weapon_classes[g.weapon_class].mine.as_ref()?;
        // Same short fuse as Sim::tick_mines. Never count down a remote pack.
        (!class.item.remote
            && class.item.life_span < 60.0
            && g.life > 0.0
            && g.pos.distance_squared(camera.position) < 25.0 * 25.0)
            .then(|| (g.pos, g.life.ceil() as u8))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timed_charge_counts_down_but_detpack_and_mine_do_not() {
        let root = std::env::var_os("OPENBF_CAMPAIGN_BAKED")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(game::assets::baked_root);
        let path = root.join("classes/bf2_rep.ron");
        if !path.exists() {
            eprintln!("SKIP: BF2 REP classes not baked");
            return;
        }
        let mut db = game::classdb::ClassDb::default();
        db.load(&path).unwrap();
        let mut sim = Sim::empty(7);
        let owner = sim
            .spawn(&core::unit::UnitSpec::player(0, Vec3::ZERO))
            .unwrap();
        let pos = Vec3::new(0.0, 1.0, -2.0);
        for name in ["timebomb", "detpack", "mine_dispenser"] {
            let wc = game::roster::weapon_from_db(&db, &format!("rep_weap_inf_{name}")).unwrap();
            let class = sim.add_weapon_class(wc);
            let item = &sim.weapon_classes[class].mine.as_ref().unwrap().item;
            sim.mines.push(core::mine::Mine::new(
                class as u64,
                pos,
                Vec3::ZERO,
                item,
                owner,
                0,
                class,
            ));
        }
        assert_eq!(sim.mines[0].flight.life, 5.0);
        let camera = Camera::default();
        for (life, digit) in [(5.0, 5), (4.01, 5), (4.0, 4), (1.5, 2), (0.03, 1)] {
            sim.mines[0].flight.life = life;
            assert!(countdowns(&sim, &camera).eq([(pos, digit)]));
        }
        sim.mines.remove(0);
        assert!(countdowns(&sim, &camera).next().is_none());
    }

    #[test]
    fn arc_is_a_single_depth_tested_batch() {
        let camera = Camera::default();
        let mut out = Vec::new();
        arc(
            &[Vec3::NEG_Z, Vec3::NEG_Z * 2.0, Vec3::new(0.0, -1.0, -3.0)],
            &camera,
            &mut out,
        );
        let ParticleShape::UntexturedShaded { tris } = &out[0].shape else {
            panic!()
        };
        assert_eq!(out.len(), 1);
        assert_eq!(tris.len(), 18);
        assert!(tris.iter().all(|(p, _, _)| p.is_finite()));
    }
}

#[test]
#[ignore = "GPU and baked BF2 Space Yavin"]
fn quest_yavin_stereo() {
    use render::{Renderer, StereoView};
    let root = std::path::PathBuf::from(std::env::var_os("OPENBF_CAMPAIGN_BAKED").unwrap());
    let map = root.join("bf2_spa1");
    let (scene, _) = game::assets::load_battle_scene(&map, "ass").unwrap();
    let mut walk = game::walk::WalkSim::new(1, Vec3::ZERO, None);
    let sim = &mut walk.sim;
    scene.install_collision(sim);
    game::vehicle_pads::install(
        sim,
        &scene.manifest,
        &map,
        &root.join("classes"),
        &["all".into(), "imp".into()],
    )
    .unwrap();
    let base = Vec3::from(
        scene
            .manifest
            .instances
            .iter()
            .find(|i| i.name.eq_ignore_ascii_case("shieldgenimp"))
            .unwrap()
            .translation,
    );
    let cam = Camera {
        position: base + Vec3::new(0.42, 1.16, 3.5),
        pitch: -0.21,
        ..Default::default()
    };
    const SIZE: u32 = 896;
    let eyes = [0, 1].map(|i| StereoView {
        camera: Camera {
            position: cam.position + Vec3::X * (0.064 * i as f32 - 0.032),
            ..cam
        },
        rect: [i * SIZE, 0, SIZE, SIZE],
    });
    let mut r = Renderer::new_test_quest(SIZE, SIZE).unwrap();
    let mut gpu = game::viewer::upload_scene(&mut r, &scene).unwrap();
    gpu.pose_stations(sim);
    let capture = |r: &mut Renderer, draws: &[render::DrawCmd], name: &str| {
        assert!(r
            .render_stereo_frame(&cam, &eyes, draws, &[], gpu.clear, None)
            .unwrap());
        let pixels = r.capture_rgba().unwrap().0;
        if let Some(dir) = std::env::var_os("OPENBF_VISUAL_OUT") {
            image::save_buffer(
                std::path::Path::new(&dir).join(format!("yavin-{name}.png")),
                &pixels,
                SIZE * 2,
                SIZE,
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
        pixels
    };
    let changed = |a: &[u8], b: &[u8], min: usize, label: &str| {
        for eye in 0..2 {
            let count = a
                .chunks_exact(4)
                .zip(b.chunks_exact(4))
                .enumerate()
                .filter(|(i, (a, b))| {
                    i / SIZE as usize % 2 == eye && (0..3).any(|k| a[k].abs_diff(b[k]) > 24)
                })
                .count();
            assert!(
                count > min,
                "{label}, eye {eye}: only {count} changed pixels"
            );
        }
    };
    let before = capture(&mut r, &gpu.draws, "room");
    let mut fx = game::fx::Fx::load(&root, &map, "bf2", &["all", "imp"]);
    fx.ingest_sim(sim);
    for _ in 0..10 {
        fx.update(core::TICK_DT);
    }
    fx.submit(&mut r, &cam);
    let active = capture(&mut r, &gpu.draws, "generator");
    changed(&before, &active, 1000, "shield");

    let mut db = game::classdb::ClassDb::default();
    db.load(&root.join("classes/bf2_all.ron")).unwrap();
    let class =
        sim.add_weapon_class(game::roster::weapon_from_db(&db, "all_weap_inf_timebomb").unwrap());
    let item = &sim.weapon_classes[class].mine.as_ref().unwrap().item;
    let mut charge = core::mine::Mine::new(
        1,
        base + Vec3::new(0.42, 0.64, 2.32),
        Vec3::ZERO,
        item,
        walk.player,
        0,
        class,
    );
    charge.anchor(Vec3::Z, core::sticky::Anchor::World, None);
    let vis = game::soldier_vis::SoldierVisuals::for_walk(&mut r, &root, &scene, &walk);
    let font = TimerFont::load(&mut r, &root).unwrap();
    let mut draws = gpu.draws.clone();
    draws.extend(vis.weapon_draws(&walk));
    fx.submit(&mut r, &cam);
    let empty = capture(&mut r, &draws, "empty");
    walk.sim.mines.push(charge);
    let mut previous: Option<Vec<u8>> = None;
    for seconds in [5, 3, 1] {
        while walk.sim.mines[0].flight.life > seconds as f32 - 0.1 {
            walk.sim.step(&[]);
        }
        assert_eq!(countdowns(&walk.sim, &cam).next().unwrap().1, seconds);
        let mut draws = gpu.draws.clone();
        draws.extend(vis.weapon_draws(&walk));
        fx.submit(&mut r, &cam);
        let model = capture(&mut r, &draws, "model");
        changed(&empty, &model, 300, "bomb");
        let mut extra = Vec::new();
        font.timers(&walk.sim, &cam, &mut extra);
        fx.submit_with(&mut r, &cam, extra);
        let frame = capture(&mut r, &draws, &format!("bomb-{seconds}"));
        changed(&model, &frame, 80, "timer");
        if let Some(last) = &previous {
            changed(last, &frame, 30, "countdown");
        }
        previous = Some(frame);
    }
}
