//! First-person soldier visual state, model loading, and draw lists.
//!
//! Renders the player's FPM arms and 1st-person weapon model (`re-first-person-arms.md`).

use super::{fire_point, intern_model, SoldierVisuals, TrackedBodyDraws, UnitVisual, WeaponAsset};
use crate::assets::{load_skinned_glb, SkinnedAsset};
use crate::first_person::{
    bone_global, clip_name, frame_scale, model_matrix, run_rate, Chooser, Fire, Input, Motion,
    Playback, CAMERA_BONE, WEAPON_BONE,
};
use crate::walk::{TeamTemplate, WalkSim};
use core::sim::TrackedWeaponMount;
use glam::{Mat3, Mat4, Vec3};
use render::{Camera, Renderer, SkinnedDrawCmd, SkinnedMeshHandle, TextureHandle};
use std::collections::HashMap;
use std::path::Path;

pub struct FpArms {
    pub asset: SkinnedAsset,
    pub meshes: Vec<(SkinnedMeshHandle, Option<TextureHandle>, render::DrawLayer)>,
    pub camera: usize,
    pub weapon: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct FpClass {
    /// The class assets own their clip table and arm offset, even on another game's map.
    pub bf2: bool,
    pub arms: Option<usize>,
    pub primary: (Option<usize>, usize),
    pub held: Vec<(u8, Option<usize>, usize)>,
}

impl FpClass {
    pub fn weapon_of(&self, slot: u8) -> (Option<usize>, usize) {
        self.held
            .iter()
            .find(|(s, _, _)| *s == slot)
            .map_or(self.primary, |(_, g, r)| (*g, *r))
    }
}

struct FpState {
    unit: (usize, u32),
    arms: usize,
    chooser: Chooser,
    playback: Playback,
    shot_seen: Option<u64>,
    palette: Vec<Mat4>,
}

#[derive(Default)]
pub struct FirstPersonVisuals {
    pub arms: Vec<FpArms>,
    pub weapons: Vec<WeaponAsset>,
    pub classes: [Vec<FpClass>; 2],
    state: Option<FpState>,
}

impl FirstPersonVisuals {
    pub fn load(
        mut r: Option<&mut Renderer>,
        assets_dir: &Path,
        game: &str,
        teams: &[TeamTemplate; 2],
        cache: &mut HashMap<String, Option<TextureHandle>>,
        pc_addon: bool,
    ) -> Self {
        let mut models = Vec::new();
        let mut model_games = Vec::new();
        let mut guns = Vec::new();
        let mut gun_games = Vec::new();
        let mut classes: [Vec<FpClass>; 2] = Default::default();
        for (team, t) in teams.iter().enumerate() {
            for c in &t.classes {
                let game = c.asset_game(game);
                let primary = &c.first_person_weapon;
                classes[team].push(FpClass {
                    bf2: game.eq_ignore_ascii_case("bf2"),
                    arms: intern_model(
                        &mut models,
                        &mut model_games,
                        game,
                        c.first_person.as_deref(),
                    ),
                    primary: (
                        intern_model(&mut guns, &mut gun_games, game, primary.geometry.as_deref()),
                        primary.row,
                    ),
                    held: c
                        .first_person_held
                        .iter()
                        .map(|(s, w)| {
                            (
                                *s,
                                intern_model(
                                    &mut guns,
                                    &mut gun_games,
                                    game,
                                    w.geometry.as_deref(),
                                ),
                                w.row,
                            )
                        })
                        .collect(),
                });
            }
        }
        let mut arms = Vec::new();
        let mut loaded: Vec<Option<usize>> = Vec::new();
        for (model, game) in models.iter().zip(&model_games) {
            let side = assets_dir.join(format!("side_{game}"));
            loaded.push(
                Self::load_arms(r.as_deref_mut(), &side, model, cache).map(|a| {
                    arms.push(a);
                    arms.len() - 1
                }),
            );
        }
        for row in classes.iter_mut() {
            for c in row.iter_mut() {
                c.arms = c.arms.and_then(|k| loaded[k]);
            }
        }
        let mut pc_textures = HashMap::new();
        let weapons = guns
            .iter()
            .zip(&gun_games)
            .map(|(g, game)| {
                let (variant, textures) = if pc_addon
                    && game == "bf2"
                    && crate::assets::texture_tier() == crate::assets::TextureTier::Pc
                    && pak::is_file(
                        assets_dir
                            .join("side_bf2/pc_first_person/weapons")
                            .join(format!("{g}.glb")),
                    ) {
                    ("bf2/pc_first_person", &mut pc_textures)
                } else {
                    (game.as_str(), &mut *cache)
                };
                SoldierVisuals::load_weapon(r.as_deref_mut(), assets_dir, variant, g, textures)
            })
            .collect();
        Self {
            arms,
            weapons,
            classes,
            state: None,
        }
    }

    /// Add a class loaded by the testing picker, retaining its source game and remapping its caches.
    pub fn append_class(&mut self, team: usize, class: usize, mut added: Self) {
        let arms = self.arms.len();
        let weapons = self.weapons.len();
        for c in &mut added.classes[team] {
            c.arms = c.arms.map(|i| i + arms);
            c.primary.0 = c.primary.0.map(|i| i + weapons);
            for (_, gun, _) in &mut c.held {
                *gun = gun.map(|i| i + weapons);
            }
        }
        self.arms.extend(added.arms);
        self.weapons.extend(added.weapons);
        self.classes[team].resize_with(class, FpClass::default);
        self.classes[team].append(&mut added.classes[team]);
    }

    fn load_arms(
        r: Option<&mut Renderer>,
        side: &Path,
        model: &str,
        cache: &mut HashMap<String, Option<TextureHandle>>,
    ) -> Option<FpArms> {
        let (own, by_model) = manifest::fpm::arms_path(side, model);
        let glb = own.filter(|path| pak::is_file(path)).unwrap_or(by_model);
        let asset = match load_skinned_glb(&glb) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("first-person arms {model}: {e:#}");
                return None;
            }
        };
        let Some(camera) = asset.skeleton.index_of(CAMERA_BONE) else {
            eprintln!("first-person arms {model}: no {CAMERA_BONE}");
            return None;
        };
        let mut meshes = Vec::new();
        if let Some(r) = r {
            let parts = match crate::viewer::upload_skinned(r, &asset.mesh) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("first-person arms {model}: {e:#}");
                    return None;
                }
            };
            meshes = parts
                .into_iter()
                .map(|(mesh, mat, layer)| {
                    (
                        mesh,
                        SoldierVisuals::texture(r, side, mat, [0.0; 2], cache),
                        layer,
                    )
                })
                .collect();
        }
        let weapon = asset.skeleton.index_of(WEAPON_BONE);
        println!(
            "first-person arms {model}: {} bones, {} clips",
            asset.skeleton.len(),
            asset.clips.len()
        );
        Some(FpArms {
            asset,
            meshes,
            camera,
            weapon,
        })
    }

    fn class(&self, team: u8, class: u8) -> Option<&FpClass> {
        self.classes.get(usize::from(team))?.get(usize::from(class))
    }

    /// Advance first-person arm animation state machine for the player.
    pub fn update(&mut self, walk: &WalkSim, dt: f32, units: &[UnitVisual]) {
        let i = walk.player.index as usize;
        let Some(u) = walk
            .sim
            .unit(walk.player)
            .filter(|_| walk.shows_first_person_arms() || walk.sim.tracks_infantry(walk.player))
        else {
            self.state = None;
            return;
        };
        let Some(class) = self.class(u.team, u.spec.class).cloned() else {
            self.state = None;
            return;
        };
        let Some(arms) = class.arms else {
            self.state = None;
            return;
        };
        let hand = super::in_hand(&walk.sim.weapon_classes, u.active_weapon());
        let (_, row) = class.weapon_of(hand.slot);
        let shot_tick = units.get(i).and_then(|v| v.shot_tick);
        let fresh = self
            .state
            .as_ref()
            .is_none_or(|s| s.unit != (i, u.gen) || s.arms != arms);
        if fresh {
            let mut chooser = Chooser::default();
            chooser.spawned();
            self.state = Some(FpState {
                unit: (i, u.gen),
                arms,
                chooser,
                playback: Playback::default(),
                shot_seen: shot_tick,
                palette: Vec::new(),
            });
        }
        let state = self.state.as_mut().expect("first-person state");
        let shot = shot_tick.is_some() && shot_tick != state.shot_seen;
        state.shot_seen = shot_tick;
        let (_, _, weapon_state) = u.active_weapon();
        let input = Input {
            weapon: hand.class,
            row,
            fire: if shot {
                Fire::Shooting
            } else if weapon_state.reloading() {
                Fire::Reloading
            } else {
                Fire::Idle
            },
            shot,
            motion: Motion::of(u.soldier.stance),
            speed2: u.soldier.vel.length_squared(),
        };
        let a = &self.arms[arms];
        let clips = &a.asset.clips;
        let finished = state.playback.finished(clips);
        let blending = state.playback.blend > 0.0;
        if let Some(play) = state.chooser.step(&input, finished, blending, dt) {
            let name = clip_name(class.bf2, play.row, play.column);
            let clip = clips.iter().position(|c| c.name.eq_ignore_ascii_case(name));
            state.playback.play(clip, play.looping, play.snap);
        }
        let rate = run_rate(state.chooser.column, input.speed2);
        let skel = &a.asset.skeleton;
        let pose = state.playback.advance(skel, clips, rate, dt);
        state.palette = skel.palette(&pose.locals());
    }

    /// The player's first-person weapon fire point in world coordinates.
    pub fn muzzle(&self, walk: &WalkSim) -> Option<(usize, Vec3)> {
        let i = walk.player.index as usize;
        let u = walk.sim.unit(walk.player)?;
        if !walk.shows_first_person_arms() {
            return None;
        }
        let state = self.state.as_ref()?;
        let a = self.arms.get(state.arms)?;
        let bone = a.weapon?;
        let class = self.class(u.team, u.spec.class)?;
        let hand = super::in_hand(&walk.sim.weapon_classes, u.active_weapon());
        let (gun, _) = class.weapon_of(hand.slot);
        let weapon = gun.and_then(|g| self.weapons.get(g))?;
        let camera = walk.camera();
        let eye = camera.view().inverse();
        let model = model_matrix(
            eye,
            bone_global(&a.asset.skeleton, &state.palette, a.camera),
            class.bf2,
            frame_scale(camera.fov_y, class.bf2),
        );
        let at: Mat4 = model * bone_global(&a.asset.skeleton, &state.palette, bone);
        let name = walk
            .sim
            .weapon_classes
            .get(hand.class)
            .and_then(|w| w.flash.as_ref())
            .map_or(core::flash::DEFAULT_FIRE_POINT, |f| f.fire_point.as_str());
        Some((i, fire_point(at, &weapon.nodes, name)))
    }
}

impl SoldierVisuals {
    /// The main window's local avatar. Native Quest eyes share this draw list,
    /// while display extensions submit their own tracked meshes separately.
    pub fn window_first_person_draws(
        &self,
        walk: &WalkSim,
        camera: &Camera,
        quest_stereo: bool,
        tracked_body: Option<TrackedBodyDraws>,
    ) -> (Vec<SkinnedDrawCmd>, Vec<render::DrawCmd>) {
        if quest_stereo {
            if let Some(body) = tracked_body {
                // The caller has already submitted the saber blades with particles.
                return (body.body, body.held);
            }
            let tracked = walk.sim.tracked_infantry.filter(|_| {
                walk.sim.tracks_infantry(walk.player)
                    && walk.sim.unit(walk.player).is_some_and(|u| {
                        walk.sim.weapon_classes[u.active_weapon().0].uses_tracked_aim()
                    })
            });
            if let Some(input) = tracked {
                return self.tracked_first_person_draws(walk, input.weapons);
            }
        }
        self.first_person_draws(walk, camera, quest_stereo)
    }

    pub fn tracked_mount(&self, walk: &WalkSim, class: usize, slot: u8, channel: usize) -> TrackedWeaponMount {
        let weapon = &walk.sim.weapon_classes[class];
        let Some(u) = walk.sim.unit(walk.player) else {
            return TrackedWeaponMount::default();
        };
        let mut mount = TrackedWeaponMount::default();
        let rig = self.asset_for(u.team, u.spec.class).and_then(|asset| asset.tracked_rig.as_ref());
        let sticky = weapon.thrown.is_some() && weapon.ordnance.sticky.is_some();
        if let Some(rig) = rig {
            mount.grip = rig.palm_in_weapon(channel);
        } else if let Some(arms) = self.fp.class(u.team, u.spec.class)
            .and_then(|class| class.arms)
            .and_then(|index| self.fp.arms.get(index))
            .filter(|_| !sticky)
        {
            let skeleton = &arms.asset.skeleton;
            if let Some((attachment, wrist)) = arms.weapon
                .zip(skeleton.index_of("bone_r_wrist"))
            {
                mount.grip = skeleton.global_bind[attachment].inverse()
                    .transform_point3(skeleton.global_bind[wrist].w_axis.truncate());
            }
        }
        if sticky {
            mount.muzzle = mount.grip;
            return mount;
        }
        let name = weapon.flash.as_ref()
            .map_or(core::flash::DEFAULT_FIRE_POINT, |f| f.fire_point.as_str());
        if let Some(node) = self
            .weapon_for(u.team, u.spec.class, slot)
            .and_then(|asset| asset.nodes.iter().find(|node| node.name.eq_ignore_ascii_case(name)))
        {
            mount.muzzle = Vec3::from(node.pos);
            if let Some([_, up, forward]) = node.axes {
                let forward = Vec3::from(forward).normalize_or_zero();
                let right = Vec3::from(up).cross(forward).normalize_or_zero();
                if forward != Vec3::ZERO && right != Vec3::ZERO {
                    mount.bore = Mat3::from_cols(right, forward.cross(right), forward);
                }
            }
        }
        mount
    }

    pub fn tracked_first_person_draws(
        &self, walk: &WalkSim, poses: [Option<core::sim::TrackedWeapon>; 2],
    ) -> (Vec<SkinnedDrawCmd>, Vec<render::DrawCmd>) {
        let Some(u) = walk.sim.unit(walk.player) else { return Default::default() };
        let hand = super::in_hand(&walk.sim.weapon_classes, u.active_weapon());
        let Some(pose) =
            poses[usize::from(u.active_channel == 1)].filter(|pose| pose.class == hand.class)
        else {
            return Default::default();
        };
        let Some(at) = walk.sim.tracked_weapon_model(walk.player, pose) else {
            return Default::default();
        };
        let mut draws = Vec::new();
        if let Some(gun) = self
            .weapon_for(u.team, u.spec.class, hand.slot)
            .filter(|_| !hand.hidden)
        {
            gun.part_draws(at, &mut draws);
        }
        let mut skinned = Vec::new();
        if let Some(state) = self.fp.state.as_ref()
            .filter(|s| s.unit == (walk.player.index as usize, u.gen))
        {
            let arms = &self.fp.arms[state.arms];
            if let Some(bone) = arms.weapon {
                let attach = bone_global(&arms.asset.skeleton, &state.palette, bone);
                let model = at * attach.inverse();
                Self::push_arms(&mut skinned, arms, state, model, false);
            }
        }
        (skinned, draws)
    }

    fn push_arms(skinned: &mut Vec<SkinnedDrawCmd>, arms: &FpArms, state: &FpState, model: Mat4, framed: bool) {
        for (mesh, tex, layer) in &arms.meshes {
            skinned.push(SkinnedDrawCmd {
                mesh: *mesh,
                texture: *tex,
                color: [1.0; 4],
                model,
                palette: state.palette.clone().into(),
                layer: *layer,
                framed,
                light: render::LightPath::Character,
                lit: Some(crate::point_light::soldier_sphere(
                    model.transform_point3(Vec3::ZERO),
                )),
            });
        }
    }

    pub fn first_person_draws(
        &self,
        walk: &WalkSim,
        camera: &Camera,
        stereo: bool,
    ) -> (Vec<SkinnedDrawCmd>, Vec<render::DrawCmd>) {
        let mut skinned = Vec::new();
        let mut draws = Vec::new();
        let Some(u) = walk
            .sim
            .unit(walk.player)
            .filter(|_| walk.shows_first_person_arms())
        else {
            return (skinned, draws);
        };
        let Some(state) = self.fp.state.as_ref() else {
            return (skinned, draws);
        };
        let Some(a) = self.fp.arms.get(state.arms) else {
            return (skinned, draws);
        };
        let Some(class) = self.fp.class(u.team, u.spec.class) else {
            return (skinned, draws);
        };
        let hand = self.hand_of(u, &walk.sim.weapon_classes);
        let weapon = if stereo {
            self.weapon_for(u.team, u.spec.class, hand.slot)
        } else {
            class
                .weapon_of(hand.slot)
                .0
                .and_then(|gun| self.fp.weapons.get(gun))
        };
        let skel = &a.asset.skeleton;
        let eye = camera.view().inverse();
        let model = model_matrix(
            eye,
            bone_global(skel, &state.palette, a.camera),
            class.bf2,
            frame_scale(camera.fov_y, class.bf2),
        );
        Self::push_arms(&mut skinned, a, state, model, true);
        if let (Some(bone), Some(weapon)) = (a.weapon, weapon) {
            let at: Mat4 = model * bone_global(skel, &state.palette, bone);
            if !hand.hidden {
                weapon.part_draws(at, &mut draws);
            }
            // The frame scale is the view's, not the shape's: lit unstretched.
            for d in &mut draws {
                d.framed = true;
            }
        }
        (skinned, draws)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first_person_fixture() -> (SoldierVisuals, WalkSim) {
        let mut team = TeamTemplate::default_trooper();
        team.classes[0].weapon_geometry = Some("world_rifle".into());
        team.classes[0].held_models = vec![(1, Some("world_pistol".into())), (2, None)];
        let mut vis = SoldierVisuals::load_cpu(
            Path::new("missing_weapon_assets"),
            "bf2",
            &[team.clone(), team],
        );
        let part = (
            render::MeshHandle::default(),
            None,
            render::DrawLayer::Opaque,
            None,
        );
        for (weapon, muzzle_z) in vis.weapons.iter_mut().zip([0.6, 0.3]) {
            weapon.parts.push(part);
            weapon.nodes.push(manifest::ManifestHardpoint {
                name: core::flash::DEFAULT_FIRE_POINT.into(),
                pos: [0.0, 0.0, muzzle_z],
                axes: None,
            });
        }
        vis.fp.weapons.push(WeaponAsset {
            parts: vec![part; 2],
            ..Default::default()
        });
        let mut arms = arms();
        arms.weapon = Some(0);
        vis.fp.arms.push(arms);
        vis.fp.classes[0][0].arms = Some(0);
        vis.fp.classes[0][0].primary.0 = Some(0);

        let ground = core::heightfield::Heightfield {
            size: 2,
            unit: 200.0,
            offset_x: 100.0,
            offset_z: 100.0,
            heights: vec![0.0; 4],
        };
        let mut walk = WalkSim::new(7, Vec3::ZERO, Some(ground));
        let player = walk.player.index as usize;
        walk.sim.units[player].first_person = true;
        (vis, walk)
    }

    #[test]
    fn stereo_draws_and_tracked_muzzle_use_the_active_world_weapon() {
        let (mut vis, mut walk) = first_person_fixture();
        let player = walk.player.index as usize;
        for (slot, muzzle_z, draws) in [(0, 0.6, 1), (1, 0.3, 1), (2, 0.0, 0)] {
            walk.sim.units[player].weapon_slot = slot;
            vis.fp.update(&walk, core::TICK_DT, &[]);
            let mount = vis.tracked_mount(&walk, 0, slot, 0);
            assert_eq!(mount.muzzle.z, muzzle_z);
            let pose = core::sim::TrackedWeapon {
                class: 0,
                grip: Vec3::ZERO,
                aim: glam::Quat::IDENTITY,
                mount,
                arm: None,
            };
            let camera = walk.camera();
            let (_, tracked) = vis.tracked_first_person_draws(&walk, [Some(pose), None]);
            assert_eq!(tracked.len(), draws);
            assert_eq!(vis.first_person_draws(&walk, &camera, true).1.len(), draws);
            assert_eq!(vis.first_person_draws(&walk, &camera, false).1.len(), 2);
        }
    }

    #[test]
    #[ignore = "requires a headless GPU to allocate a skinned mesh"]
    fn quest_frame_uses_the_prepared_body_and_held_weapon_instead_of_flat_arms() {
        let (mut vis, walk) = first_person_fixture();
        let mut renderer = Renderer::new_headless(32, 32).expect("headless GPU");
        let mesh = renderer
            .add_skinned_mesh(&render::SkinnedMeshData {
                positions: &[[0.0, 0.0, 0.0], [0.2, 0.0, 0.0], [0.0, 0.2, 0.0]],
                normals: &[[0.0, 0.0, 1.0]; 3],
                uvs: &[[0.0; 2]; 3],
                colors: None,
                joints: &[[0; 4]; 3],
                weights: &[[1.0, 0.0, 0.0, 0.0]; 3],
                indices: &[0, 1, 2],
            })
            .unwrap();
        vis.fp.arms[0]
            .meshes
            .push((mesh, None, render::DrawLayer::Opaque));
        vis.fp.update(&walk, core::TICK_DT, &[]);
        let camera = walk.camera();
        let (mut body, _) = vis.first_person_draws(&walk, &camera, false);
        let (_, mut held) = vis.first_person_draws(&walk, &camera, true);
        let body_at = Mat4::from_translation(Vec3::new(5.0, 1.0, 0.0));
        let held_at = Mat4::from_translation(Vec3::new(5.5, 1.5, 0.0));
        body[0].model = body_at;
        held[0].model = held_at;
        let tracked = TrackedBodyDraws {
            body,
            held,
            ..Default::default()
        };
        let (body, held) = vis.window_first_person_draws(&walk, &camera, true, Some(tracked));
        assert_eq!(body.len(), 1);
        assert_eq!(body[0].model, body_at);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].model, held_at);
    }

    #[test]
    fn quest_unrigged_weapon_uses_the_tracked_muzzle_not_the_camera() {
        use core::sim::{buttons, Event, PadState, TrackedInfantry, TrackedWeapon};
        use glam::Quat;

        let (mut vis, mut walk) = first_person_fixture();
        vis.fp.update(&walk, core::TICK_DT, &[]);
        let player = walk.player;
        let eye = walk.sim.unit(player).unwrap().tracked_eye_origin();
        let rifle = &mut walk.sim.weapon_classes[0];
        rifle.posture_spread = [[0.0; 3]; 3];
        rifle.spread_per_shot = 0.0;
        rifle.spread_threshold = 0.0;
        rifle.spread_limit = 0.0;
        rifle.pitch_spread = 0.0;
        rifle.yaw_spread = 0.0;
        rifle.shot_tilts.clear();
        let pose = TrackedWeapon {
            class: 0,
            // The horizontal test ray runs through the target's standing body.
            grip: Vec3::new(0.25, 1.0 - eye.y, -0.18),
            aim: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            mount: vis.tracked_mount(&walk, 0, 0, 0),
            arm: None,
        };
        walk.sim.tracked_infantry = Some(TrackedInfantry {
            unit: player,
            eye_offsets: None,
            weapons: [Some(pose), None],
            support_wrist: None,
            extra_spread_mdeg: [0; 2],
            trigger_enabled: [true, false],
        });
        let camera = walk.camera();
        let (_, flat) = vis.window_first_person_draws(&walk, &camera, false, None);
        let (_, tracked) = vis.window_first_person_draws(&walk, &camera, true, None);
        let input = walk.sim.tracked_infantry.take();
        let (_, untracked) = vis.window_first_person_draws(&walk, &camera, true, None);

        // Restore the same input and shoot at a target off the camera's axis.
        walk.sim.tracked_infantry = input;
        let model = walk.sim.tracked_weapon_model(player, pose).unwrap();
        let muzzle = model.transform_point3(pose.mount.muzzle);
        let target = walk
            .sim
            .spawn(&core::unit::UnitSpec::trooper(1, muzzle.with_y(0.0) - Vec3::X * 6.0))
            .unwrap();
        let pad = PadState {
            buttons: buttons::FIRST_PERSON | buttons::FIRE,
            ..PadState::default()
        };
        let neutral = PadState {
            buttons: buttons::FIRST_PERSON,
            ..PadState::default()
        };
        let clip = walk.sim.unit(player).unwrap().weapon.clip;
        walk.sim.tracked_infantry.as_mut().unwrap().trigger_enabled[0] = false;
        walk.sim.step(&[pad]);
        assert_eq!(walk.sim.unit(player).unwrap().weapon.clip, clip);
        assert!(!walk.sim.events.iter().any(|e| {
            matches!(e, Event::Shot { unit, .. } if *unit == player)
        }));
        walk.sim.step(&[neutral]);
        walk.sim.tracked_infantry.as_mut().unwrap().trigger_enabled[0] = true;
        walk.sim.step(&[pad]);
        assert_eq!(walk.sim.unit(player).unwrap().weapon.clip, clip - 1);
        let (origin, dir) = walk
            .sim
            .events
            .iter()
            .find_map(|event| match *event {
                Event::Shot { unit, origin, dir, .. } if unit == player => Some((origin, dir)),
                _ => None,
            })
            .expect("the tracked trigger emitted a shot");
        assert!(origin.abs_diff_eq(muzzle, 1e-4));
        assert!(dir.dot(model.z_axis.truncate()) > 0.999);
        assert!(
            walk.sim.unit(target).unwrap().bolt_hit(origin, dir, 8.0).is_some(),
            "test shot from {origin} along {dir} must intersect the target's bolt prims"
        );
        let hit = |sim: &core::sim::Sim| {
            sim.events.iter().any(|e| matches!(e,
                Event::Hit { shooter, victim, direct: true, .. }
                    if *shooter == player && *victim == target
            ))
        };
        for _ in 0..20 {
            if hit(&walk.sim) {
                break;
            }
            walk.sim.step(&[neutral]);
        }
        assert!(
            hit(&walk.sim),
            "the tracked shot must hit the off-axis target at tick {}",
            walk.sim.tick
        );
        assert_eq!(flat.len(), 2);
        assert_eq!(tracked.len(), 1);
        assert_eq!(
            untracked.len(), 1,
            "Quest stereo without tracking uses the world weapon"
        );
        assert_eq!(tracked[0].model, model);
        assert_ne!(tracked[0].model, untracked[0].model);
    }

    fn arms() -> FpArms {
        FpArms {
            asset: SkinnedAsset {
                name: "arms".into(),
                mesh: crate::assets::CpuSkinnedMesh {
                    positions: Vec::new(),
                    normals: Vec::new(),
                    uvs: Vec::new(),
                    colors: Vec::new(),
                    joints: Vec::new(),
                    weights: Vec::new(),
                    indices: Vec::new(),
                    submeshes: Vec::new(),
                    spec: Vec::new(),
                },
                skeleton: crate::skin::Skeleton::new(
                    vec![CAMERA_BONE.into()],
                    vec![None],
                    vec![Mat4::IDENTITY],
                ),
                clips: [false, true]
                    .into_iter()
                    .map(|bf2| crate::skin::Clip {
                        name: clip_name(bf2, 0, crate::first_person::column::HANDSDOWN).into(),
                        fps: 30.0,
                        frames: 2,
                        tracks: vec![None],
                    })
                    .collect(),
            },
            meshes: Vec::new(),
            camera: 0,
            weapon: None,
        }
    }

    #[test]
    fn clips_follow_the_class_source_game_after_a_cross_game_append() {
        let mut walk = WalkSim::new(7, Vec3::ZERO, None);
        walk.sim.units[walk.player.index as usize].first_person = true;
        for bf2 in [false, true] {
            let mut visuals = FirstPersonVisuals::default();
            let mut added = FirstPersonVisuals::default();
            added.arms.push(arms());
            added.classes[0].push(FpClass {
                bf2,
                arms: Some(0),
                ..Default::default()
            });
            visuals.append_class(0, 0, added);
            visuals.update(&walk, 1.0 / 30.0, &[]);
            assert_eq!(
                visuals.state.as_ref().unwrap().playback.clip,
                Some(usize::from(bf2))
            );
            let teams = [
                TeamTemplate::default_trooper(),
                TeamTemplate::default_trooper(),
            ];
            let loaded = FirstPersonVisuals::load(
                None,
                Path::new("missing_fp_assets"),
                if bf2 { "bf2" } else { "bf1" },
                &teams,
                &mut HashMap::new(),
                false,
            );
            assert_eq!(loaded.classes[0][0].bf2, bf2);
        }
    }

    #[test]
    fn appended_classes_keep_all_first_person_cache_indices_and_source_game() {
        let mut visuals = FirstPersonVisuals::default();
        visuals.arms.push(arms());
        visuals.weapons.push(WeaponAsset::default());
        visuals.classes[1].push(FpClass {
            bf2: true,
            arms: Some(0),
            primary: (Some(0), 2),
            ..Default::default()
        });
        let mut added = FirstPersonVisuals::default();
        added.arms.push(arms());
        added
            .weapons
            .extend([WeaponAsset::default(), WeaponAsset::default()]);
        added.classes[1].push(FpClass {
            bf2: false,
            arms: Some(0),
            primary: (Some(0), 0),
            held: vec![(2, Some(1), 4)],
        });
        visuals.append_class(1, 1, added);
        assert_eq!(visuals.arms.len(), 2);
        assert_eq!(visuals.weapons.len(), 3);
        assert_eq!(visuals.classes[1].len(), 2);
        assert!(visuals.classes[1][0].bf2);
        assert_eq!(visuals.classes[1][0].arms, Some(0));
        let picked = &visuals.classes[1][1];
        assert!(!picked.bf2);
        assert_eq!(picked.arms, Some(1));
        assert_eq!(picked.weapon_of(0), (Some(1), 0));
        assert_eq!(picked.weapon_of(2), (Some(2), 4));
    }

    // The frame scale stretches the camera's x and y; the weapon is lit as if
    // unstretched (render::DrawCmd::framed).
    #[test]
    fn first_person_weapon_draws_are_framed() {
        let mut walk = WalkSim::new(7, Vec3::ZERO, None);
        walk.sim.units[walk.player.index as usize].first_person = true;
        let mut vis = SoldierVisuals::default();
        let mut a = arms();
        a.weapon = Some(0);
        vis.fp.arms.push(a);
        vis.fp.weapons.push(WeaponAsset {
            parts: vec![(
                render::MeshHandle::default(),
                None,
                render::DrawLayer::Opaque,
                None,
            )],
            ..Default::default()
        });
        let class = FpClass {
            arms: Some(0),
            primary: (Some(0), 0),
            ..Default::default()
        };
        vis.fp.classes[0].push(class.clone());
        vis.fp.classes[1].push(class);
        vis.fp.update(&walk, 1.0 / 30.0, &[]);
        let camera = Camera {
            fov_y: 1.2,
            ..Camera::default()
        };
        assert!((frame_scale(camera.fov_y, false) - 1.0).abs() > 0.1);
        let (_, gun) = vis.first_person_draws(&walk, &camera, false);
        assert!(!gun.is_empty());
        assert!(gun.iter().all(|d| d.framed));
    }
}
