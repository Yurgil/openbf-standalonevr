//! Local tracked poses for the on-foot weapon and grenade channels.

use super::Sim;
use crate::soldier::Stance;
use crate::unit::UnitHandle;
use crate::vehicle::hover::quat_y;
use glam::{Mat3, Mat4, Quat, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct TrackedWeapon {
    pub class: usize,
    /// Palm offset and aim orientation in the soldier's yaw frame at eye height.
    pub grip: Vec3,
    pub aim: Quat,
    pub mount: TrackedWeaponMount,
    pub arm: Option<TrackedArmReach>,
}

impl TrackedWeapon {
    pub fn model_rotation(self, yaw: Quat) -> Mat3 {
        // Correct Touch roll while keeping the barrel along the aim pose's -Z.
        let to_aim = Mat3::from_cols(Vec3::X, Vec3::NEG_Y, Vec3::NEG_Z);
        Mat3::from_quat(yaw * self.aim) * to_aim * self.mount.bore.transpose()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TrackedArmReach {
    /// Shoulder in the soldier's yaw frame at eye height.
    pub shoulder: Vec3,
    /// Wrist joint in weapon space.
    pub wrist: Vec3,
    pub upper: f32,
    pub forearm: f32,
}

impl TrackedArmReach {
    /// Leave a tiny bend at the singularities of the two-joint chain.
    pub fn clamp_distance(upper: f32, forearm: f32, distance: f32) -> f32 {
        let margin = 0.01 * upper.min(forearm);
        distance.clamp((upper - forearm).abs() + margin, upper + forearm - margin)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TrackedWeaponMount {
    /// The controller grip and fire hardpoint in model space.
    pub grip: Vec3,
    pub muzzle: Vec3,
    /// The fire hardpoint's model-space basis, with its +Z along the barrel.
    pub bore: Mat3,
}

impl Default for TrackedWeaponMount {
    fn default() -> Self {
        Self { grip: Vec3::ZERO, muzzle: Vec3::ZERO, bore: Mat3::IDENTITY }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TrackedInfantry {
    pub unit: UnitHandle,
    /// Neutral stand, crouch and prone eye positions in the soldier's yaw
    /// frame, relative to the simulation root. Absent for an unrigged body.
    pub eye_offsets: Option<[Vec3; 3]>,
    pub weapons: [Option<TrackedWeapon>; 2],
    /// Left wrist in the primary weapon's model space during a two-handed grip.
    pub support_wrist: Option<Mat4>,
    /// Local angular dispersion per trigger in thousandths of a degree. Zero
    /// keeps the authored spread. Never part of a network pad or weapon state.
    pub extra_spread_mdeg: [u16; 2],
    pub trigger_enabled: [bool; 2],
}

impl TrackedInfantry {
    /// Common origin for the stereo cameras, hand poses and weapon rays.
    pub fn eye_origin(&self, sim: &Sim) -> Option<Vec3> {
        let unit = sim.unit(self.unit)?;
        let base = unit.tracked_eye_origin();
        let Some(offsets) = self.eye_offsets else {
            return Some(base);
        };
        let posture = match unit.soldier.stance {
            Stance::Crouch => 1,
            Stance::Prone => 2,
            _ => 0,
        };
        let target = unit.soldier.pos + quat_y(unit.soldier.yaw) * offsets[posture];
        Some(sim.tracked_reach(self.unit, base, target, 0.08))
    }
}

impl Sim {
    /// World point on the active first-person weapon's nominal shot ray.
    pub fn infantry_sight_point(&self, unit: UnitHandle) -> Option<Vec3> {
        let u = self.unit(unit).filter(|u| u.first_person_view())?;
        let (class, _, _) = u.active_weapon();
        let weapon = self.weapon_classes.get(class)?;
        if !weapon.uses_tracked_aim() || weapon.thrown.is_some() {
            return None;
        }
        let i = unit.index as usize;
        let (origin, (dir, _, _)) = if self.tracks_infantry(unit) {
            let channel = usize::from(u.active_channel == 1);
            self.tracked_infantry?.weapons[channel].filter(|pose| pose.class == class)?;
            self.tracked_shot(i, channel)?
        } else {
            self.shot_frame(i)
        };
        Some(self.sight_point(unit, origin, dir))
    }

    pub fn tracks_infantry(&self, unit: UnitHandle) -> bool {
        self.tracked_infantry.is_some_and(|input| input.unit == unit)
            && self.unit(unit).is_some_and(|u| u.first_person_view())
            && self.controlled_guided(unit).is_none()
            && self.controlled_droid(unit).is_none()
    }

    pub(super) fn tracked_trigger_blocked(&self, i: usize, channel: usize, class: usize) -> bool {
        self.tracked_infantry.is_some_and(|input| {
            self.tracks_infantry(self.handle(i))
                && self.weapon_classes[class].uses_tracked_aim()
                && (!input.trigger_enabled[channel]
                    || input.weapons[channel].is_none_or(|pose| pose.class != class))
        })
    }

    /// Convert a yaw-relative sample using the soldier's current simulation or
    /// interpolated pose. Keep the fire/release point on the near side of solid
    /// geometry if the player reaches through it.
    pub fn tracked_weapon_model(&self, unit: UnitHandle, pose: TrackedWeapon) -> Option<Mat4> {
        let u = self.unit(unit)?;
        let base = self
            .tracked_infantry
            .filter(|input| input.unit == unit)
            .and_then(|input| input.eye_origin(self))
            .unwrap_or_else(|| u.tracked_eye_origin());
        self.tracked_weapon_model_at(unit, pose, base)
    }

    pub fn tracked_weapon_model_at(&self, unit: UnitHandle, pose: TrackedWeapon, base: Vec3) -> Option<Mat4> {
        let yaw = quat_y(self.unit(unit)?.soldier.yaw);
        let mut grip = base + yaw * pose.grip;
        let rotation = pose.model_rotation(yaw);
        if let Some(arm) = pose.arm {
            let shoulder = base + yaw * arm.shoulder;
            let delta = grip + rotation * (arm.wrist - pose.mount.grip) - shoulder;
            let distance = delta.length();
            let dir = delta.try_normalize().unwrap_or(yaw * Vec3::NEG_Z);
            grip += dir * TrackedArmReach::clamp_distance(arm.upper, arm.forearm, distance) - delta;
        }
        let muzzle = grip + rotation * (pose.mount.muzzle - pose.mount.grip);
        let limited = self.tracked_reach(unit, base, muzzle, 0.03);
        Some(Mat4::from_cols(
            rotation.x_axis.extend(0.0),
            rotation.y_axis.extend(0.0),
            rotation.z_axis.extend(0.0),
            (limited - rotation * pose.mount.muzzle).extend(1.0),
        ))
    }

    /// Clip a tracked movement segment against terrain and ordnance collision.
    pub fn tracked_reach(&self, unit: UnitHandle, base: Vec3, to: Vec3, margin: f32) -> Vec3 {
        let delta = to - base;
        let len = delta.length();
        if len <= f32::EPSILON {
            return to;
        }
        let dir = delta / len;
        self.world_ray_hit(unit.index as usize, base, dir, len + margin)
            .map_or(to, |t| base + dir * (t - margin).clamp(0.0, len))
    }

    pub(super) fn tracked_shot(&self, i: usize, channel: usize) -> Option<(Vec3, (Vec3, Vec3, Vec3))> {
        let unit = self.handle(i);
        if !self.tracks_infantry(unit) {
            return None;
        }
        let pose = self.tracked_infantry?.weapons[channel]?;
        let model = self.tracked_weapon_model(unit, pose)?;
        let aim = quat_y(self.units[i].soldier.yaw) * pose.aim;
        Some((
            model.transform_point3(pose.mount.muzzle),
            (aim * Vec3::NEG_Z, aim * Vec3::X, aim * Vec3::Y),
        ))
    }

    pub(super) fn foot_aim_ray(&self, i: usize) -> (Vec3, Vec3) {
        if let Some((origin, (forward, _, _))) = self.tracked_shot(i, 0) {
            return (origin, forward);
        }
        self.units[i].aim_ray(self.ground_rules, self.views())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{buttons, tests::flat_ground, Event, PadState};
    use crate::soldier::GroundRules;
    use crate::unit::{SlotSpec, UnitSpec};
    use crate::weapon::{Thrown, WeaponClass};
    use std::sync::Arc;

    fn battle(rules: GroundRules) -> (Sim, UnitHandle, TrackedInfantry) {
        let mut sim = Sim::empty(7);
        sim.heightfield = Some(flat_ground());
        sim.ground_rules = rules;
        let mut grenade = WeaponClass::bf1_rifle();
        grenade.thrown = Some(Thrown {
            shot_elevate: 0.3,
            hide_on_fire: true,
            hand: None,
            native_thermal_hand: false,
        });
        grenade.initial_salvo_delay = 0.1;
        grenade.ordnance.sticky = Some(crate::sticky::StickyClass::new(rules == GroundRules::Bf2));
        let grenade = sim.add_weapon_class(grenade);
        let unit = sim.spawn(&UnitSpec {
            slots: Arc::new([
                SlotSpec { slot: 0, channel: 0, weapon_class: 0, clips: 4 },
                SlotSpec { slot: 1, channel: 1, weapon_class: grenade, clips: 4 },
            ]),
            ..UnitSpec::player(0, Vec3::ZERO)
        }).unwrap();
        let weapon = TrackedWeapon {
            class: 0,
            grip: Vec3::new(0.35, -0.3, -0.2),
            aim: quat_y(std::f32::consts::FRAC_PI_2),
            arm: None,
            mount: TrackedWeaponMount {
                grip: Vec3::new(0.02, -0.04, -0.15),
                muzzle: Vec3::new(0.0, 0.04, 0.2),
                ..TrackedWeaponMount::default()
            },
        };
        let throw_hand = TrackedWeapon {
            class: grenade,
            grip: Vec3::new(-0.3, -0.05, -0.4),
            aim: quat_y(-std::f32::consts::FRAC_PI_2),
            mount: TrackedWeaponMount::default(),
            arm: None,
        };
        let input = TrackedInfantry {
            unit,
            eye_offsets: None,
            weapons: [Some(weapon), Some(throw_hand)],
            support_wrist: None,
            extra_spread_mdeg: [0; 2],
            trigger_enabled: [true; 2],
        };
        (sim, unit, input)
    }

    fn pad(actions: u32) -> PadState {
        PadState { buttons: actions | buttons::FIRST_PERSON, ..PadState::default() }
    }

    #[test]
    fn tracked_spread_only_widens_the_selected_ray_and_reuses_the_seeded_draws() {
        for rules in [GroundRules::Bf1, GroundRules::Bf2] {
            let fire = |extra_spread_mdeg, first: bool| {
                let (mut sim, unit, mut input) = battle(rules);
                input.extra_spread_mdeg = extra_spread_mdeg;
                sim.tracked_infantry = Some(input);
                let mut pressed = pad(buttons::FIRE);
                if !first {
                    pressed.buttons &= !buttons::FIRST_PERSON;
                }
                sim.step(&[pressed]);
                let (origin, dir) = sim.events.iter().find_map(|event| match *event {
                    Event::Shot { unit: owner, origin, dir, .. } if owner == unit => Some((origin, dir)),
                    _ => None,
                }).unwrap();
                let state = &sim.unit(unit).unwrap().weapon;
                (origin, dir, state.clip, state.spread, sim.lcg.clone().step())
            };
            let stock = fire([0, 0], true);
            let wider = fire([2000, 0], true);
            assert_eq!(stock, fire([0, 2000], true));
            assert_eq!(wider, fire([2000, 0], true));
            assert_eq!(wider.0, stock.0);
            assert!(wider.1.distance(stock.1) > 1e-4);
            assert_eq!((wider.2, wider.3, wider.4), (stock.2, stock.3, stock.4));
            assert_eq!(fire([0, 0], false), fire([2000, 2000], false));
        }
    }

    #[test]
    fn rifle_uses_the_tracked_muzzle_and_aim_in_both_games() {
        for rules in [GroundRules::Bf1, GroundRules::Bf2] {
            let (mut sim, unit, input) = battle(rules);
            sim.tracked_infantry = Some(input);
            sim.unit_mut(unit).unwrap().soldier.yaw = 0.2;
            sim.step(&[pad(buttons::FIRE)]);
            let weapon = input.weapons[0].unwrap();
            let model = sim.tracked_weapon_model(unit, weapon).unwrap();
            let (origin, dir) = sim.events.iter().find_map(|event| match *event {
                Event::Shot { unit: owner, origin, dir, .. } if owner == unit => Some((origin, dir)),
                _ => None,
            }).expect("rifle fires in first person");
            assert!(origin.distance(model.transform_point3(weapon.mount.muzzle)) < 1e-5);
            assert!(dir.dot(model.z_axis.truncate()) > 0.999);
            let point = sim.infantry_sight_point(unit).expect("tracked rifle sight");
            assert!((point - origin).normalize().dot(dir) > 0.999);
            sim.tracked_infantry.as_mut().unwrap().weapons[0] = None;
            assert_eq!(sim.infantry_sight_point(unit), None);

            let (mut sim, unit, input) = battle(rules);
            sim.tracked_infantry = Some(input);
            sim.step(&[PadState { buttons: buttons::FIRE, ..PadState::default() }]);
            let expected = sim.unit(unit).unwrap().fire_point();
            assert!(sim.events.iter().any(|event| matches!(event,
                Event::Shot { origin, .. } if origin.distance(expected) < 1e-5
            )));
        }
    }

    #[test]
    fn grenade_uses_its_left_hand_and_losing_tracking_cancels_windup() {
        for rules in [GroundRules::Bf1, GroundRules::Bf2] {
            let (mut sim, unit, input) = battle(rules);
            sim.tracked_infantry = Some(input);
            let mut thrown = None;
            for _ in 0..12 {
                sim.step(&[pad(buttons::SECONDARY_FIRE)]);
                thrown = sim.events.iter().find_map(|event| match *event {
                    Event::Throw { unit: owner, origin, .. } if owner == unit => Some(origin),
                    _ => None,
                });
                if thrown.is_some() { break; }
            }
            let hand = input.weapons[1].unwrap();
            let model = sim.tracked_weapon_model(unit, hand).unwrap();
            assert!(thrown.expect("grenade released").distance(model.w_axis.truncate()) < 1e-5);
            assert!(sim.stickies.last().unwrap().vel.x > 0.0);

            let (mut sim, _, mut input) = battle(rules);
            sim.tracked_infantry = Some(input);
            sim.step(&[pad(buttons::SECONDARY_FIRE)]);
            assert!(sim.stickies.is_empty());
            input.trigger_enabled[1] = false;
            sim.tracked_infantry = Some(input);
            sim.step(&[pad(0)]);
            input.trigger_enabled[1] = true;
            sim.tracked_infantry = Some(input);
            for _ in 0..12 {
                sim.step(&[pad(0)]);
                assert!(sim.stickies.is_empty(), "cancelled windup released a grenade");
            }
        }
    }

    #[test]
    fn a_neutral_touch_grip_holds_the_weapon_upright_and_keeps_the_aim_line() {
        let (sim, unit, input) = battle(GroundRules::Bf1);
        let mut weapon = input.weapons[0].unwrap();
        // A neutral Touch grip had its aim-space up axis pointing down.
        weapon.aim = Quat::from_xyzw(0.0, 0.0, 1.0, 0.0);
        let eye = sim.unit(unit).unwrap().tracked_eye_origin();
        let yaw = quat_y(sim.unit(unit).unwrap().soldier.yaw);
        let grip = eye + yaw * weapon.grip;
        let aim = yaw * weapon.aim;
        for bore in [Mat3::IDENTITY, Mat3::from_cols(Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z)] {
            weapon.mount.bore = bore;
            let model = sim.tracked_weapon_model(unit, weapon).unwrap();
            assert!(model.transform_point3(weapon.mount.grip).distance(grip) < 1e-5);
            assert!(model.transform_vector3(bore.z_axis).distance(aim * Vec3::NEG_Z) < 1e-5);
            assert!(model.transform_vector3(bore.y_axis).distance(Vec3::Y) < 1e-5);
        }
    }

    #[test]
    fn reaching_through_a_wall_keeps_the_fire_point_on_the_near_side() {
        use crate::collision::{Body, CollisionWorld, Shape};
        let (mut sim, unit, _) = battle(GroundRules::Bf2);
        sim.collision = CollisionWorld::new(vec![Body::new(
            Mat4::from_translation(Vec3::new(0.0, 1.5, -0.3)),
            Shape::Box { half: Vec3::new(2.0, 2.0, 0.03) },
        )], Vec::new());
        let hand = TrackedWeapon {
            class: 0,
            grip: Vec3::new(0.0, -0.3, -0.6),
            aim: Quat::IDENTITY,
            arm: None,
            mount: TrackedWeaponMount {
                muzzle: Vec3::Z * 0.2,
                ..TrackedWeaponMount::default()
            },
        };
        let model = sim.tracked_weapon_model(unit, hand).unwrap();
        let origin = model.transform_point3(hand.mount.muzzle);
        assert!(origin.z > -0.27 && origin.z < -0.15, "{origin}");
    }

    #[test]
    fn weapon_and_shot_share_the_wrist_limited_transform() {
        let (mut sim, unit, mut input) = battle(GroundRules::Bf2);
        input.eye_offsets = Some([Vec3::new(0.0, 2.3, -0.10); 3]);
        let mut weapon = input.weapons[0].unwrap();
        let arm = TrackedArmReach {
            shoulder: Vec3::new(0.22, -0.22, 0.04),
            wrist: Vec3::new(-0.02, -0.08, -0.12),
            upper: 0.24,
            forearm: 0.30,
        };
        weapon.grip = Vec3::new(0.3, -0.2, -1.5);
        weapon.aim = Quat::IDENTITY;
        weapon.arm = Some(arm);
        input.weapons[0] = Some(weapon);
        sim.unit_mut(unit).unwrap().first_person = true;
        sim.tracked_infantry = Some(input);
        let model = sim.tracked_weapon_model(unit, weapon).unwrap();
        let wrist = model.transform_point3(arm.wrist);
        let shoulder = input.eye_origin(&sim).unwrap() + arm.shoulder;
        assert!((wrist.distance(shoulder) - 0.5376).abs() < 1e-5);
        let (muzzle, (forward, _, _)) = sim.tracked_shot(unit.index as usize, 0).unwrap();
        assert_eq!(muzzle, model.transform_point3(weapon.mount.muzzle));
        assert_eq!(forward, Vec3::NEG_Z);
    }

    #[test]
    fn tall_eye_offset_turns_with_the_player_and_rises_with_the_simulated_jump() {
        let (mut sim, unit, mut input) = battle(GroundRules::Bf2);
        input.eye_offsets = Some([
            Vec3::new(0.0, 2.30, -0.12),
            Vec3::new(0.0, 1.60, -0.12),
            Vec3::new(0.0, 0.65, -0.45),
        ]);
        let soldier = &mut sim.unit_mut(unit).unwrap().soldier;
        soldier.pos = Vec3::new(3.0, 0.0, 4.0);
        soldier.yaw = std::f32::consts::FRAC_PI_2;
        let stand = input.eye_origin(&sim).unwrap();
        assert!(stand.abs_diff_eq(Vec3::new(2.88, 2.30, 4.0), 1e-5));
        let soldier = &mut sim.unit_mut(unit).unwrap().soldier;
        soldier.stance = Stance::Jump;
        soldier.pos.y += 0.7;
        let jump = input.eye_origin(&sim).unwrap();
        assert!(jump.abs_diff_eq(stand + Vec3::Y * 0.7, 1e-5));
        let soldier = &mut sim.unit_mut(unit).unwrap().soldier;
        soldier.stance = Stance::Crouch;
        soldier.pos.y = 0.0;
        assert!(input.eye_origin(&sim).unwrap().abs_diff_eq(Vec3::new(2.88, 1.60, 4.0), 1e-5));
    }
}
