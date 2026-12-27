//! Solo Touch throws. Feed the PC VR release path exactly once, even with
//! several display frames between simulation ticks.
use core::{
    sim::{buttons, PadState, Sim, TrackedThrow, TrackedWeapon},
    unit::UnitHandle,
    vehicle::hover::quat_y,
};
use glam::{Mat4, Vec3};

// OURS, measure: short toss accuracy and belt reach on seated/standing Quest.
const AIM_DELAY: f32 = 0.35;
const RAMP: f32 = 1.0;
const SHORT_SPEED: f32 = 3.0;
const BELT_RADIUS: f32 = 0.28;
// Same motion gain as openbf_vr::gesture. Use LOCAL displacement so walking
// and stick turns cannot impart a spurious impulse.
const THROW_GAIN: f32 = 2.4;

#[derive(Clone, Copy, PartialEq)]
struct Selection {
    unit: UnitHandle,
    class: usize,
    slot: u8,
    physical: bool,
}

#[derive(Default)]
pub(super) struct Grenade {
    held: Option<Selection>,
    pending: Option<(Selection, TrackedThrow)>,
    wait_up: bool,
    elapsed: f32,
    previous: Vec3,
    velocity: Vec3,
    arc: Vec<Vec3>,
}

fn speed(limit: f32, elapsed: f32) -> f32 {
    let low = SHORT_SPEED.min(limit * 0.35);
    low + (limit - low) * ((elapsed - AIM_DELAY) / RAMP).clamp(0.0, 1.0)
}

impl Grenade {
    pub(super) fn reset(&mut self) {
        self.held = None;
        self.pending = None;
        self.wait_up = true;
    }

    pub(super) fn consumed(&mut self) {
        self.pending = None;
    }

    fn selection(sim: &Sim, physical: bool) -> Option<(Selection, TrackedWeapon)> {
        let input = sim.tracked_infantry?;
        let unit = input.unit;
        let (class, slot, true) = sim.tracked_grenade_slot(unit)? else {
            return None;
        };
        let pose = input.weapons[1]?;
        (input.trigger_enabled[1]
            && input.support_wrist.is_none()
            && pose.class == class
            && pose.grip.is_finite()
            && pose.aim.is_finite())
        .then_some((
            Selection {
                unit,
                class,
                slot,
                physical,
            },
            pose,
        ))
    }

    fn launch(
        &self,
        sim: &Sim,
        key: Selection,
        pose: TrackedWeapon,
    ) -> Option<(TrackedThrow, Mat4)> {
        let soldier = &sim.unit(key.unit)?.soldier;
        let yaw = quat_y(soldier.yaw);
        let model = sim.tracked_weapon_model(key.unit, pose)?;
        let origin = model.transform_point3(pose.mount.muzzle);
        let velocity = if key.physical {
            self.velocity * THROW_GAIN
        } else {
            let limit = sim.weapon_classes[key.class].ordnance.charged(1.0).velocity;
            pose.aim * Vec3::NEG_Z * speed(limit, self.elapsed)
        };
        let release = TrackedThrow::new(
            key.class as u32,
            key.slot,
            origin - soldier.pos,
            yaw * velocity,
        );
        Some((
            release,
            Mat4 {
                w_axis: origin.extend(1.0),
                ..model
            },
        ))
    }

    pub(super) fn sample(
        &mut self,
        sim: &Sim,
        pad: &mut PadState,
        dt: f32,
        belt: Option<Vec3>,
        physical: bool,
    ) {
        // Only eligible throwables take over the secondary trigger. Detpacks,
        // timed charges, dispensers and mines keep their own input.
        let down = pad.pressed(buttons::SECONDARY_FIRE);
        if belt.is_some()
            && sim
                .tracked_infantry
                .is_some_and(|input| sim.tracked_grenade_slot(input.unit).is_some())
        {
            pad.buttons &= !buttons::SECONDARY_FIRE;
        }
        let Some(((key, pose), belt)) = Self::selection(sim, physical).zip(belt) else {
            self.reset();
            self.wait_up = down;
            return;
        };
        if !(0.0..0.1).contains(&dt)
            || self.held.is_some_and(|held| held != key)
            || self.pending.is_some_and(|(old, _)| old != key)
        {
            self.reset();
        }
        if self.held.is_some() {
            self.elapsed += dt;
            if physical && dt > 0.0 {
                let v = (pose.grip - self.previous) / dt;
                // Reject discontinuities and smooth the last ~30 ms of motion.
                if v.length_squared() > 15.0 * 15.0 {
                    self.reset();
                    return;
                }
                self.velocity = self.velocity.lerp(v, 1.0 - (-dt / 0.03).exp());
            }
            self.previous = pose.grip;
            if !down {
                self.pending = self
                    .launch(sim, key, pose)
                    .map(|(release, _)| (key, release));
                self.held = None;
            }
        } else if down && !self.wait_up && self.pending.is_none() {
            if !physical || pose.grip.distance(belt) <= BELT_RADIUS {
                self.held = Some(key);
                self.elapsed = 0.0;
                self.previous = pose.grip;
                self.velocity = Vec3::ZERO;
            }
            self.wait_up = true;
        }
        if !down {
            self.wait_up = false;
        }
        if let Some((_, release)) = self.pending {
            pad.tracked_combat
                .get_or_insert_with(Default::default)
                .grenade = Some(release);
        }
    }

    /// Draw the available grenade at the same point used for pickup.
    pub(super) fn holstered(&self, sim: &Sim, belt: Vec3) -> Option<(usize, Mat4)> {
        if self.held.is_some() || self.pending.is_some() {
            return None;
        }
        let input = sim.tracked_infantry?;
        let unit = input.unit;
        let (class, _, true) = sim.tracked_grenade_slot(unit)? else {
            return None;
        };
        if !sim.tracks_infantry(unit) {
            return None;
        }
        let yaw = quat_y(sim.unit(unit)?.soldier.yaw);
        let eye = input.eye_origin(sim)?;
        let at = eye + yaw * belt;
        Some((class, Mat4::from_rotation_translation(yaw, at)))
    }

    pub(super) fn preview(&mut self, sim: &Sim) -> Option<(usize, Mat4, &[Vec3])> {
        let held = self.held?;
        let (key, pose) = Self::selection(sim, held.physical)?;
        if key != held || !sim.tracks_infantry(key.unit) {
            return None;
        }
        let (release, at) = self.launch(sim, key, pose)?;
        self.arc.clear();
        if !key.physical {
            sim.tracked_grenade_arc(key.unit, release, &mut self.arc);
        }
        Some((key.class, at, &self.arc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sim::TrackedInfantry;
    use core::sticky::StickyClass;
    use core::unit::{SlotSpec, UnitSpec};
    use core::weapon::{Thrown, WeaponClass};
    use glam::Quat;

    const HIP: Vec3 = Vec3::new(-0.2, -0.59, -0.06);
    fn setup() -> Sim {
        let mut sim = Sim::empty(9);
        let mut g = WeaponClass::bf1_rifle();
        g.thrown = Some(Thrown {
            shot_elevate: 0.3,
            hide_on_fire: true,
            hand: None,
            native_thermal_hand: false,
        });
        g.ordnance.sticky = Some(StickyClass::new(true));
        g.ordnance.velocity = 24.0;
        g.ordnance.life_span = 5.0;
        let class = sim.add_weapon_class(g);
        let unit = sim
            .spawn(&UnitSpec {
                slots: vec![SlotSpec {
                    slot: 1,
                    channel: 1,
                    weapon_class: class,
                    clips: 3,
                }]
                .into(),
                ..UnitSpec::player(0, Vec3::ZERO)
            })
            .unwrap();
        sim.step(&[PadState {
            buttons: buttons::FIRST_PERSON,
            ..Default::default()
        }]);
        sim.tracked_infantry = Some(TrackedInfantry {
            unit,
            eye_offsets: None,
            support_wrist: None,
            extra_spread_mdeg: [0; 2],
            trigger_enabled: [true; 2],
            weapons: [
                None,
                Some(TrackedWeapon {
                    class,
                    grip: HIP,
                    aim: Quat::IDENTITY,
                    arm: None,
                    mount: Default::default(),
                }),
            ],
        });
        sim
    }

    fn sample(g: &mut Grenade, sim: &Sim, down: bool, physical: bool) -> PadState {
        let mut pad = PadState {
            buttons: buttons::FIRST_PERSON | if down { buttons::SECONDARY_FIRE } else { 0 },
            ..Default::default()
        };
        g.sample(sim, &mut pad, 0.02, Some(HIP), physical);
        assert!(!pad.pressed(buttons::SECONDARY_FIRE));
        pad
    }

    #[test]
    fn short_window_then_charge_and_one_left_aimed_release() {
        let mut sim = setup();
        sim.tracked_infantry.as_mut().unwrap().weapons[1]
            .as_mut()
            .unwrap()
            .aim = Quat::from_rotation_y(-1.57);
        let mut g = Grenade::default();
        let step = |g: &mut Grenade| {
            sample(g, &sim, true, false);
            let (_, _, path) = g.preview(&sim).unwrap();
            path[1].x - path[0].x
        };
        let short = step(&mut g);
        assert!((short - 3.0 * core::TICK_DT).abs() < 0.001);
        for _ in 0..17 {
            assert_eq!(step(&mut g), short);
        }
        let medium = step(&mut g);
        assert!(medium > short);
        for _ in 0..55 {
            step(&mut g);
        }
        let full = step(&mut g);
        assert!(full > medium);
        assert_eq!(full, step(&mut g));
        let launch = sample(&mut g, &sim, false, false);
        assert_eq!(sample(&mut g, &sim, false, false), launch);
        sim.step(&[launch]);
        assert_eq!(sim.stickies.len(), 1);
        assert!((sim.stickies[0].vel.x - 24.0).abs() < 0.01);
        g.consumed();
        assert!(!sample(&mut g, &sim, false, false).has_once());
    }

    #[test]
    fn hand_throw_requires_a_fresh_belt_press_and_uses_motion() {
        let mut sim = setup();
        let mut g = Grenade::default();
        let grip = |s: &mut Sim, p| {
            s.tracked_infantry.as_mut().unwrap().weapons[1]
                .as_mut()
                .unwrap()
                .grip = p
        };
        assert!(g.holstered(&sim, HIP).is_some());
        grip(&mut sim, Vec3::ZERO);
        sample(&mut g, &sim, true, true);
        grip(&mut sim, HIP);
        sample(&mut g, &sim, true, true);
        assert!(g.preview(&sim).is_none());
        assert!(!sample(&mut g, &sim, false, true).has_once());
        sample(&mut g, &sim, true, true);
        assert!(g.preview(&sim).unwrap().2.is_empty());
        assert!(g.holstered(&sim, HIP).is_none());
        for i in 1..=4 {
            grip(&mut sim, HIP + Vec3::X * (i as f32 * 0.08));
            let pad = sample(&mut g, &sim, i < 4, true);
            if i == 4 {
                sim.step(&[pad]);
            }
        }
        assert_eq!(sim.stickies.len(), 1);
        assert!(sim.stickies[0].vel.x > 8.0);
        assert!(sim.stickies[0].vel.z.abs() < 1e-4);
    }

    #[test]
    fn losing_tracking_or_pausing_cancels_without_releasing() {
        for physical in [false, true] {
            let mut sim = setup();
            let mut g = Grenade::default();
            sample(&mut g, &sim, true, physical);
            sim.tracked_infantry.as_mut().unwrap().trigger_enabled[1] = false;
            sample(&mut g, &sim, true, physical);
            sim.tracked_infantry.as_mut().unwrap().trigger_enabled[1] = true;
            sample(&mut g, &sim, true, physical);
            assert!(!sample(&mut g, &sim, false, physical).has_once());
            sample(&mut g, &sim, true, physical);
            assert!(sample(&mut g, &sim, false, physical).has_once());
            g.reset();
            assert!(!sample(&mut g, &sim, false, physical).has_once());
        }
    }
}
