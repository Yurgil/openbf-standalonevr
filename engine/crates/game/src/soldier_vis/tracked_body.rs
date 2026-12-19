//! First-person VR pose of the same rig used by the world soldier.

use super::{in_hand, model_of, SoldierAsset, SoldierVisuals};
use crate::animator::{AnimInput, Animator, Body, Move, Rig};
use crate::assets::CpuSkinnedMesh;
use crate::skin::{Clip, Pose, Skeleton};
use crate::walk::WalkSim;
use core::sim::TrackedArmReach;
use core::soldier::Stance;
use core::vehicle::hover::quat_y;
use glam::{Mat3, Mat4, Quat, Vec3};
use render::{DrawCmd, ParticleDraw, Renderer, SkinnedDrawCmd};

mod support_grip;
pub use support_grip::SupportGrip;

#[derive(Default)]
pub struct TrackedBodyDraws {
    pub body: Vec<SkinnedDrawCmd>,
    pub held: Vec<DrawCmd>,
    pub blades: Vec<ParticleDraw>,
}

// OpenXR samples the center of the grip, ahead of the model's wrist joint.
const PALM: Vec3 = Vec3::new(0.07, 0.0, 0.0);

#[derive(Clone, Copy)]
struct Arm {
    shoulder: usize,
    elbow: usize,
    wrist: usize,
    pole: Vec3,
    wrist_in_weapon: Mat4,
}

impl Arm {
    fn reach(self, joints: &[Mat4]) -> TrackedArmReach {
        let shoulder = joints[self.shoulder].w_axis.truncate();
        let elbow = joints[self.elbow].w_axis.truncate();
        let wrist = joints[self.wrist].w_axis.truncate();
        TrackedArmReach {
            shoulder,
            wrist: self.wrist_in_weapon.w_axis.truncate(),
            upper: shoulder.distance(elbow),
            forearm: elbow.distance(wrist),
        }
    }

    fn solve(self, pose: &mut Pose, skel: &Skeleton, joints: &[Mat4], target: Mat4) -> Vec3 {
        let reach = self.reach(joints);
        let shoulder = reach.shoulder;
        let elbow = joints[self.elbow].w_axis.truncate();
        let wrist = joints[self.wrist].w_axis.truncate();
        let (_, hand_rotation, target_wrist) = target.to_scale_rotation_translation();
        let upper = elbow - shoulder;
        let lower = wrist - elbow;
        if reach.upper < 1e-4 || reach.forearm < 1e-4 {
            return wrist;
        }

        let delta = target_wrist - shoulder;
        let dir = delta.try_normalize().unwrap_or(Vec3::Z);
        let distance = TrackedArmReach::clamp_distance(reach.upper, reach.forearm, delta.length());
        let project = |v: Vec3| (v - dir * dir.dot(v)).try_normalize();
        let bend = project(self.pole)
            .or_else(|| project(upper))
            .unwrap_or_else(|| dir.any_orthonormal_vector());
        let along = (reach.upper.powi(2) - reach.forearm.powi(2) + distance.powi(2))
            / (2.0 * distance);
        let height = (reach.upper.powi(2) - along.powi(2)).max(0.0).sqrt();
        let upper_target = dir * along + bend * height;
        let lower_target = dir * distance - upper_target;

        let upper_turn = Quat::from_rotation_arc(upper.normalize(), upper_target.normalize());
        let lower_turn = Quat::from_rotation_arc(
            (upper_turn * lower).normalize(),
            lower_target.normalize(),
        ) * upper_turn;
        let rotation = |i: usize| joints[i].to_scale_rotation_translation().1;
        let shoulder_parent = skel.parents[self.shoulder].map_or(Quat::IDENTITY, rotation);
        let shoulder_rotation = upper_turn * rotation(self.shoulder);
        let elbow_rotation = lower_turn * rotation(self.elbow);
        pose.0[self.shoulder].rotation = (shoulder_parent.inverse() * shoulder_rotation).normalize();
        pose.0[self.elbow].rotation = (shoulder_rotation.inverse() * elbow_rotation).normalize();
        pose.0[self.wrist].rotation = (elbow_rotation.inverse() * hand_rotation).normalize();
        shoulder + dir * distance
    }
}

struct TrackedHead {
    bone: usize,
    eye: Vec3,
    /// Neutral stand, crouch and prone, in the yaw frame used by OpenXR.
    eye_offsets: [Vec3; 3],
}

impl TrackedHead {
    fn new(skel: &Skeleton, anim: Option<(&Rig, &[Clip])>) -> Option<Self> {
        let bone = skel.index_of("bone_head")?;
        let head = skel.global_bind[bone];
        // Match the authored eye hardpoint when available. The fallback
        // moves from the head pivot toward the face in model coordinates.
        let bind_eye = skel.index_of("hp_camera").map_or_else(
            || head.w_axis.truncate() + Vec3::new(0.0, 0.13, 0.11),
            |camera| skel.global_bind[camera].w_axis.truncate(),
        );
        let eye = skel.inverse_bind[bone].transform_point3(bind_eye);
        let neutral_eye = |posture: usize, stance: Stance| -> Option<Vec3> {
            let (rig, clips) = anim?;
            let set = rig.weapon_set("human", "rifle");
            let (upper, lower) = rig.body_slots(set, Body::Feet(posture, Move::Idle), false);
            upper.or(lower)?;
            let mut animator = Animator::default();
            animator.step(
                rig,
                clips,
                skel,
                &AnimInput {
                    stance,
                    vel: glam::Vec2::ZERO,
                    yaw: 0.0,
                    mouse_aim: false,
                    max_speed: 1.0,
                    root_scale: 1.0,
                    dead: false,
                    hero_dead: false,
                    hard_lock: false,
                    set,
                    fired: false,
                    throw: None,
                    reloading: false,
                    reload_time: 0.0,
                    alert: false,
                    aim: (0.0, 0.0),
                },
                0.0,
            );
            let joints = skel.posed_globals(&animator.pose(skel));
            Some(joints[bone].transform_point3(eye))
        };
        let stand = neutral_eye(0, Stance::Stand).unwrap_or(bind_eye);
        let crouch = neutral_eye(1, Stance::Crouch)
            .unwrap_or(Vec3::new(stand.x, stand.y * 0.71, stand.z));
        let prone = neutral_eye(2, Stance::Prone)
            .unwrap_or(Vec3::new(stand.x, stand.y * 0.35, stand.z + 0.4));
        // The baked model faces +Z, while a yaw-zero soldier faces -Z.
        let eye_offsets = [stand, crouch, prone].map(|p| Vec3::new(-p.x, p.y, -p.z));
        Some(Self { bone, eye, eye_offsets })
    }

    fn body_at_eye(&self, body: Mat4, joints: &[Mat4], eye: Vec3) -> Mat4 {
        let eye_in_body = body.inverse().transform_point3(eye);
        let animated_eye = joints[self.bone].transform_point3(self.eye);
        let excess = animated_eye - eye_in_body;
        // Keep the simulated jump trajectory and joint rotations. Take the
        // excess rise and forward travel out of the local avatar's pose.
        let correction = Vec3::new(0.0, -excess.y.max(0.0), -excess.z.max(0.0));
        body * Mat4::from_translation(correction)
    }
}

pub(super) struct TrackedRig {
    arms: [Arm; 2],
    head: TrackedHead,
    hidden_bones: Vec<bool>,
}

impl TrackedRig {
    pub(super) fn new(skel: &Skeleton, anim: Option<(&Rig, &[Clip])>) -> Option<Self> {
        let neck = skel.index_of("bone_neck")?;
        let weapon = skel.index_of("hp_weapons")?;
        let arm = |side: &str, outward: f32| -> Option<Arm> {
            let shoulder = skel.index_of(&format!("bone_{side}_upperarm"))?;
            let elbow = skel.index_of(&format!("bone_{side}_forearm"))?;
            let wrist = skel.index_of(&format!("bone_{side}_hand"))?;
            if skel.parents[elbow] != Some(shoulder) || skel.parents[wrist] != Some(elbow) {
                return None;
            }
            Some(Arm {
                shoulder,
                elbow,
                wrist,
                pole: Vec3::new(outward, -1.0, -0.5),
                wrist_in_weapon: Mat4::IDENTITY,
            })
        };
        let mut right = arm("r", -0.65)?;
        let mut left = arm("l", 0.65)?;
        right.wrist_in_weapon = skel.inverse_bind[weapon] * skel.global_bind[right.wrist];
        // The left wrist mirrors the right about the weapon's centerline.
        // Its local Z (palm normal) has the opposite sign in the baked skeleton.
        left.wrist_in_weapon = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0))
            * right.wrist_in_weapon
            * Mat4::from_scale(Vec3::new(1.0, 1.0, -1.0));
        let hidden_bones = (0..skel.len())
            .map(|bone| {
                let mut joint = Some(bone);
                while let Some(index) = joint {
                    if index == neck {
                        return true;
                    }
                    joint = skel.parents[index];
                }
                false
            })
            .collect();
        Some(Self {
            arms: [right, left],
            head: TrackedHead::new(skel, anim)?,
            hidden_bones,
        })
    }

    pub(super) fn palm_in_weapon(&self, channel: usize) -> Vec3 {
        self.arms[channel].wrist_in_weapon.transform_point3(PALM)
    }

    fn head_vertices(&self, mesh: &CpuSkinnedMesh) -> Vec<bool> {
        mesh.joints
            .iter()
            .zip(&mesh.weights)
            .map(|(joints, weights)| {
                let head_weight = joints
                    .iter()
                    .zip(weights)
                    .filter(|(joint, _)| {
                        self.hidden_bones.get(usize::from(**joint)) == Some(&true)
                    })
                    .map(|(_, weight)| weight)
                    .sum::<f32>();
                head_weight >= 0.5
            })
            .collect()
    }
}

fn without_head(indices: &[u32], hidden: &[bool]) -> Vec<u32> {
    indices
        .chunks_exact(3)
        .filter(|tri| tri.iter().all(|&i| !hidden[i as usize]))
        .flatten()
        .copied()
        .collect()
}

impl SoldierAsset {
    fn prepare_tracked_parts(&mut self, renderer: &mut Renderer) {
        if self.tracked_parts.is_some() {
            return;
        }
        let Some(rig) = &self.tracked_rig else {
            return;
        };
        let cpu = &self.asset.mesh;
        let head = rig.head_vertices(cpu);
        let parts = self.meshes.iter().zip(&cpu.submeshes).map(|(part, submesh)| {
            let (start, count, ..) = *submesh;
            let original = &cpu.indices[start as usize..(start + count) as usize];
            let indices = without_head(original, &head);
            if indices.len() == original.len() {
                Some(part.0)
            } else if indices.is_empty() {
                None
            } else {
                match renderer.add_skinned_mesh_indices(part.0, &indices) {
                    Ok(mesh) => Some(mesh),
                    Err(error) => {
                        eprintln!("tracked body {}: {error}", self.asset.name);
                        None
                    }
                }
            }
        });
        self.tracked_parts = Some(parts.collect());
    }
}

impl SoldierVisuals {
    pub fn tracked_eye_offsets(&self, walk: &WalkSim) -> Option<[Vec3; 3]> {
        let unit = walk.sim.unit(walk.player)?;
        let asset = self.asset_for(unit.team, unit.spec.class)?;
        Some(asset.tracked_rig.as_ref()?.head.eye_offsets)
    }

    pub fn tracked_arm_reaches(&self, walk: &WalkSim, eye: Vec3) -> [Option<TrackedArmReach>; 2] {
        let Some(unit) = walk.sim.unit(walk.player) else {
            return [None; 2];
        };
        let Some(index) = self.asset_index(unit.team, unit.spec.class) else {
            return [None; 2];
        };
        let asset = &self.assets[index];
        let Some(rig) = &asset.tracked_rig else {
            return [None; 2];
        };
        let Some(visual) = self.units.get(walk.player.index as usize).filter(|v| {
            v.gen == unit.gen && v.body == Some((unit.team, unit.spec.class, Some(index)))
        }) else {
            return [None; 2];
        };
        let skel = &asset.asset.skeleton;
        let joints = skel.posed_globals(&visual.animator.pose(skel));
        let yaw = quat_y(-unit.soldier.yaw);
        let model = rig.head.body_at_eye(model_of(&unit.soldier), &joints, eye);
        rig.arms.map(|arm| {
            let mut reach = arm.reach(&joints);
            reach.shoulder = yaw * (model.transform_point3(reach.shoulder) - eye);
            (reach.upper > 1e-4 && reach.forearm > 1e-4).then_some(reach)
        })
    }

    /// Grip transforms are in the soldier's yaw frame, relative to eye height.
    pub fn tracked_body_draws(
        &mut self,
        renderer: &mut Renderer,
        walk: &WalkSim,
        grips: [Option<Mat4>; 2],
    ) -> Option<TrackedBodyDraws> {
        let unit = walk.sim.unit(walk.player)?;
        let index = self.asset_index(unit.team, unit.spec.class)?;
        self.assets[index].prepare_tracked_parts(renderer);
        let asset = &self.assets[index];
        let rig = asset.tracked_rig.as_ref()?;
        let parts = asset.tracked_parts.as_ref()?;
        let visual = self.units.get(walk.player.index as usize).filter(|v| {
            v.gen == unit.gen && v.body == Some((unit.team, unit.spec.class, Some(index)))
        })?;
        let input = walk.sim.tracked_infantry?;
        let active = in_hand(&walk.sim.weapon_classes, unit.active_weapon());
        let channel = usize::from(unit.active_channel == 1);
        let tracked_class = walk.sim.weapon_classes[active.class].uses_tracked_aim();
        let mut tracked_weapon = input.weapons[channel]
            .filter(|weapon| weapon.class == active.class)
            .and_then(|weapon| walk.sim.tracked_weapon_model(walk.player, weapon));

        let skel = &asset.asset.skeleton;
        let mut pose = visual.animator.pose(skel);
        let joints = skel.posed_globals(&pose);
        let eye = input.eye_origin(&walk.sim)?;
        let body = rig.head.body_at_eye(model_of(&unit.soldier), &joints, eye);
        let world_to_body = body.inverse();
        let to_world = Mat4::from_rotation_translation(quat_y(unit.soldier.yaw), eye);
        let grip_to_wrist = Mat4::from_mat3(Mat3::from_cols(Vec3::NEG_Y, Vec3::Z, Vec3::NEG_X));
        // Solve the weapon hand first. Wall clipping can fold it closer than
        // the chain allows, so move the model and support hand together.
        for i in [channel, 1 - channel] {
            let arm = rig.arms[i];
            let armed = tracked_weapon.filter(|_| i == channel);
            let support = (i == 1 && channel == 0)
                .then_some(tracked_weapon.zip(input.support_wrist))
                .flatten();
            let wrist = armed
                .map(|weapon| weapon * arm.wrist_in_weapon)
                .or_else(|| support.map(|(weapon, wrist)| weapon * wrist))
                .or_else(|| {
                    let grip = to_world * grips[i]?;
                    let mut wrist = grip * grip_to_wrist * Mat4::from_translation(-PALM);
                    wrist.w_axis = walk
                        .sim
                        .tracked_reach(walk.player, eye, wrist.w_axis.truncate(), 0.03)
                        .extend(1.0);
                    Some(wrist)
                });
            if let Some(wrist) = wrist {
                let solved = arm.solve(&mut pose, skel, &joints, world_to_body * wrist);
                if let Some(at) = armed {
                    let correction = body.transform_point3(solved) - wrist.w_axis.truncate();
                    tracked_weapon = Some(Mat4::from_translation(correction) * at);
                }
            }
        }

        let posed = skel.posed_globals(&pose);
        let mut out = TrackedBodyDraws::default();
        if unit.cloak.visible() {
            let palette = skel.palette_from_globals(&posed).into();
            self.body_draws(
                asset,
                (unit.team, unit.spec.class),
                body,
                &palette,
                |i, _| parts[i],
                &mut out.body,
            );
        }
        if self.saber_visual(unit.team, unit.spec.class).is_some() {
            let right = rig.arms[0];
            let at = |bone: &str| {
                if bone.eq_ignore_ascii_case("hp_weapons") {
                    Some(body * posed[right.wrist] * right.wrist_in_weapon.inverse())
                } else {
                    skel.index_of(bone).map(|i| body * posed[i])
                }
            };
            let index = walk.player.index as usize;
            self.held_saber_hilts(walk, index, at, &mut out.held);
            self.held_saber_edges(walk, index, at, &mut out.blades);
            return Some(out);
        }
        if let Some(gun) = self
            .weapon_for(unit.team, unit.spec.class, active.slot)
            .filter(|_| !active.hidden)
        {
            let arm = rig.arms[channel];
            if let Some(at) = tracked_weapon {
                gun.part_draws(at, &mut out.held);
            } else if !tracked_class {
                gun.part_draws(
                    body * posed[arm.wrist] * arm.wrist_in_weapon.inverse(),
                    &mut out.held,
                );
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skeleton() -> Skeleton {
        let joints = [
            ("root", None, Vec3::ZERO),
            ("bone_r_upperarm", Some(0), Vec3::new(-0.20, 1.4, 0.0)),
            ("bone_r_forearm", Some(1), Vec3::NEG_X * 0.25),
            ("bone_r_hand", Some(2), Vec3::NEG_X * 0.30),
            ("bone_l_upperarm", Some(0), Vec3::new(0.20, 1.4, 0.0)),
            ("bone_l_forearm", Some(4), Vec3::X * 0.25),
            ("bone_l_hand", Some(5), Vec3::X * 0.30),
            ("hp_weapons", Some(3), Vec3::new(0.0, -0.04, 0.12)),
            ("bone_neck", Some(0), Vec3::Y * 1.55),
            ("bone_head", Some(8), Vec3::Y * 0.14),
            ("helmet", Some(9), Vec3::Y * 0.1),
            ("foot", Some(0), Vec3::Z * 0.1),
        ];
        Skeleton::new(
            joints.iter().map(|(name, ..)| (*name).into()).collect(),
            joints.iter().map(|(_, parent, _)| *parent).collect(),
            joints.iter().map(|(_, _, at)| Mat4::from_translation(*at)).collect(),
        )
    }

    #[test]
    fn each_wrist_tracks_position_and_rotation_with_its_own_elbow() {
        let skel = skeleton();
        let rig = TrackedRig::new(&skel, None).unwrap();
        let mut pose = Pose::bind(&skel);
        pose.0[11].translation += Vec3::X * 0.11;
        let base = skel.posed_globals(&pose);
        let targets = [
            Mat4::from_rotation_translation(Quat::from_rotation_y(0.7), Vec3::new(-0.16, 1.2, 0.4)),
            Mat4::from_rotation_translation(Quat::from_rotation_z(-0.9), Vec3::new(0.14, 1.55, 0.25)),
        ];
        for (arm, target) in rig.arms.into_iter().zip(targets) {
            arm.solve(&mut pose, &skel, &base, target);
        }
        let result = skel.posed_globals(&pose);
        for (arm, target) in rig.arms.into_iter().zip(targets) {
            assert!(result[arm.wrist].abs_diff_eq(target, 1e-5));
            assert_eq!(result[arm.shoulder].w_axis, base[arm.shoulder].w_axis);
            assert!(result[arm.elbow].w_axis.y < 1.4);
            let lengths = arm.reach(&result);
            assert!((lengths.upper - 0.25).abs() < 1e-5);
            assert!((lengths.forearm - 0.30).abs() < 1e-5);
        }
        assert_eq!(result[11], base[11]);
    }

    #[test]
    fn unreachable_target_keeps_arm_lengths() {
        let skel = skeleton();
        let rig = TrackedRig::new(&skel, None).unwrap();
        let arm = rig.arms[0];
        let mut pose = Pose::bind(&skel);
        let base = skel.posed_globals(&pose);
        let target = Mat4::from_translation(Vec3::new(-0.4, 1.3, 3.0));
        arm.solve(&mut pose, &skel, &base, target);
        let result = skel.posed_globals(&pose);
        let reach = arm.reach(&result);
        assert!((reach.upper - 0.25).abs() < 1e-5);
        assert!((reach.forearm - 0.30).abs() < 1e-5);
        let distance = result[arm.wrist].w_axis.truncate().distance(reach.shoulder);
        assert!((distance - 0.5475).abs() < 1e-5);
        assert_eq!(result[rig.arms[1].wrist], base[rig.arms[1].wrist]);
    }

    #[test]
    fn head_subtree_is_cut_while_torso_and_arms_keep_their_triangles() {
        let rig = TrackedRig::new(&skeleton(), None).unwrap();
        let mesh = CpuSkinnedMesh {
            positions: vec![],
            normals: vec![],
            uvs: vec![],
            colors: vec![],
            joints: vec![
                [0, 0, 0, 0],
                [1, 9, 0, 0],
                [6, 0, 0, 0],
                [0, 8, 9, 0],
                [10, 0, 0, 0],
            ],
            weights: vec![
                [1.0, 0.0, 0.0, 0.0],
                [0.9, 0.1, 0.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
                [0.4, 0.3, 0.3, 0.0],
                [1.0, 0.0, 0.0, 0.0],
            ],
            indices: vec![0, 1, 2, 0, 2, 3, 0, 1, 4],
            submeshes: vec![],
            spec: vec![],
        };
        assert_eq!(without_head(&mesh.indices, &rig.head_vertices(&mesh)), [0, 1, 2]);
    }

    #[test]
    fn rising_jump_pose_cannot_move_the_body_over_the_eye_anchor() {
        let skel = skeleton();
        let head = TrackedHead::new(&skel, None).unwrap();
        let mut joints = skel.global_bind.clone();
        let eye_in_model = joints[head.bone].transform_point3(head.eye);
        let body = Mat4::from_rotation_translation(
            Quat::from_rotation_y(0.9),
            Vec3::new(3.0, 1.0, 6.0),
        );
        let eye = body.transform_point3(eye_in_model);
        assert!(head.body_at_eye(body, &joints, eye).abs_diff_eq(body, 1e-5));
        joints[head.bone].w_axis += Vec3::new(0.0, 0.26, 0.13).extend(0.0);
        let stabilized = head.body_at_eye(body, &joints, eye);
        let animated_eye = (stabilized * joints[head.bone]).transform_point3(head.eye);
        assert!(animated_eye.abs_diff_eq(eye, 1e-5));
        assert_eq!(stabilized.y_axis, body.y_axis);
    }

    #[test]
    #[ignore = "requires locally baked assets"]
    fn baked_wookiee_and_clone_keep_their_own_eye_height_and_jump_clearance() {
        use crate::animator::Special;
        use crate::assets::load_visual_skinned_glb;
        use std::path::PathBuf;

        let root = PathBuf::from(std::env::var_os("OPENBF_ASSETS_DIR").unwrap());
        for (game, clone) in [("bf1", "rep_inf_trooper"), ("bf2", "rep_inf_ep3trooper")] {
            let side = root.join(format!("side_{game}"));
            let mut eye_heights = Vec::new();
            for name in [clone, "all_inf_wookie"] {
                let asset = load_visual_skinned_glb(&side.join("soldiers").join(format!("{name}.glb"))).unwrap();
                let rig = SoldierVisuals::load_rig(&side, name, &asset).unwrap();
                let skel = &asset.skeleton;
                let head = TrackedHead::new(skel, Some((&rig, &asset.clips))).unwrap();
                let [stand, crouch, _] = head.eye_offsets;
                eye_heights.push(stand.y);
                assert!(stand.z < -0.03 && stand.y > crouch.y + 0.20, "{game}/{name}: {stand:?}, {crouch:?}");
                let eye = Vec3::new(-stand.x, stand.y, -stand.z);
                let set = rig.weapon_set("human", "rifle");
                let (upper, lower) = rig.body_slots(set, Body::Special(Special::Jump), false);
                let raw_jump = crate::animator::find_clip(&asset.clips, "human_rifle_jump").unwrap();
                let neck = skel.index_of("bone_neck").unwrap();
                let mut jump_clips = vec![raw_jump];
                jump_clips.extend([upper, lower].into_iter().flatten().map(|slot| slot.clip));
                jump_clips.sort_unstable();
                jump_clips.dedup();
                let mut jump_frames = 0;
                for clip in jump_clips {
                    let jump = &asset.clips[clip];
                    for frame in 0..jump.frames {
                        let joints = skel.posed_globals(&jump.sample_frame(skel, frame));
                        let body = head.body_at_eye(Mat4::IDENTITY, &joints, eye);
                        let posed_eye = (body * joints[head.bone]).transform_point3(head.eye);
                        let posed_neck = (body * joints[neck]).w_axis.truncate();
                        assert!(posed_eye.y <= eye.y + 1e-5 && posed_eye.z <= eye.z + 1e-5);
                        assert!(eye.y - posed_neck.y > 0.10, "{game}/{name} {}:{frame}", jump.name);
                        jump_frames += 1;
                    }
                }
                println!("{game}/{name}: stand={stand:?}, crouch={crouch:?}, jump frames={jump_frames}");
            }
            assert!(eye_heights[1] > eye_heights[0] + 0.20, "{game}: {eye_heights:?}");
        }
    }
}
