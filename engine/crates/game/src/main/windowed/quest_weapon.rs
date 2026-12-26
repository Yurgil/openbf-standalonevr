//! Local Quest gun handling. Filter one Touch sample per display frame, kick
//! only after a confirmed shot, and publish the same bore to the next tick,
//! the player's arms, muzzle effects and the stereo sight.

use core::{
    sim::{Event, ShotTrigger, Sim, TrackedInfantry, TrackedWeapon},
    unit::UnitHandle,
    weapon::{OrdKind, WeaponClass},
};
use game::rumble::{Feedback, TouchHands};
use glam::{Quat, Vec3};

#[cfg(test)]
#[path = "quest_weapon/tests.rs"]
mod tests;

// events.rs caps elapsed time at 100 ms. A sample at this limit can be
// arbitrarily old, including when testing a grab before begin_frame.
const FRAME_GAP: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Pistol,
    Rifle,
    Heavy,
    Launcher,
}

#[derive(Clone, Copy)]
struct Response {
    lag_ms: f32,
    max_lag_deg: f32,
    rise_deg: f32,
    push_mm: f32,
    return_ms: f32,
    rest_deg: f32,
    burst_deg: f32,
    vibration: f32,
    pulse_ms: u32,
}

impl Kind {
    fn of(weapon: &WeaponClass, pose: TrackedWeapon) -> Option<Self> {
        if !weapon.uses_tracked_aim() || weapon.thrown.is_some()
            || weapon.ordnance.sticky.is_some() || weapon.emitter.is_some()
        {
            return None;
        }
        let name = &weapon.name;
        Some(if weapon.rocket_launcher() || weapon.ordnance.kind == OrdKind::Missile {
            Self::Launcher
        } else if name.ends_with("pistol") || name.contains("_wrist_") {
            Self::Pistol
        } else if weapon.is_sniper_rifle()
            || ["shotgun", "chaingun", "bowcaster", "launcher", "blunderbuss"]
                .iter().any(|suffix| name.ends_with(suffix))
        {
            Self::Heavy
        } else if name.ends_with("rifle") || !weapon.trigger_single
            || (pose.mount.muzzle - pose.mount.grip).dot(pose.mount.bore.z_axis) > 0.30
        {
            Self::Rifle
        } else {
            Self::Pistol
        })
    }

    // OURS: measure: compare turn lag, ten-shot groups, recovery and Touch
    // pulses for each grip on Quest 3. Distances are in controller space.
    fn response(self, supported: bool) -> Response {
        let mut r = match self {
            Self::Pistol => Response {
                lag_ms: 17.0, max_lag_deg: 4.0, rise_deg: 1.8, push_mm: 16.0,
                return_ms: 36.0, rest_deg: 0.0, burst_deg: 0.21, vibration: 0.36, pulse_ms: 38,
            },
            Self::Rifle => Response {
                lag_ms: 86.0, max_lag_deg: 14.0, rise_deg: 3.9, push_mm: 36.0,
                return_ms: 62.0, rest_deg: 0.42, burst_deg: 0.95, vibration: 0.67, pulse_ms: 56,
            },
            Self::Heavy => Response {
                lag_ms: 118.0, max_lag_deg: 17.0, rise_deg: 5.6, push_mm: 49.0,
                return_ms: 76.0, rest_deg: 0.56, burst_deg: 1.15, vibration: 0.81, pulse_ms: 72,
            },
            Self::Launcher => Response {
                lag_ms: 152.0, max_lag_deg: 20.0, rise_deg: 11.5, push_mm: 86.0,
                return_ms: 98.0, rest_deg: 0.62, burst_deg: 1.25, vibration: 1.0, pulse_ms: 112,
            },
        };
        if supported && self != Self::Pistol {
            let kick = if self == Self::Launcher { 0.52 } else { 0.28 };
            r.lag_ms *= 0.30;
            r.max_lag_deg *= 0.42;
            r.rise_deg *= kick;
            r.push_mm *= kick;
            r.return_ms *= 0.68;
            r.rest_deg = 0.0;
            r.burst_deg *= 0.18;
            r.vibration *= 0.78;
        }
        r
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    unit: UnitHandle,
    class: usize,
    slot: u8,
}

impl Key {
    fn selected(sim: &Sim, input: &TrackedInfantry, channel: usize) -> Option<Self> {
        let unit = sim.unit(input.unit)?;
        let (class, slot) = if channel == 0 {
            (unit.weapon_class, unit.weapon_slot)
        } else {
            let held = unit.held.get(usize::from(unit.cur1?))?;
            (held.class, held.slot)
        };
        (input.weapons[channel]?.class == class).then_some(Self { unit: input.unit, class, slot })
    }
}

struct Gun {
    key: Key,
    kind: Kind,
    grip: Vec3,
    aim: Quat,
    // Pitch and yaw in radians, grip displacement in metres. Neither
    // recoil nor the last drawn pose feeds back into the controller filter.
    kick: Vec3,
    rise: Vec3,
    burst: f32,
    shot: usize,
}

impl Gun {
    // OURS: measure: check rapid fire, hand separation and the closest
    // position of a recoiling launcher to the headset on Quest 3.
    const MAX_PITCH: f32 = 18.0_f32.to_radians();
    const MAX_TRAVEL: f32 = 0.105;

    fn new(key: Key, kind: Kind, pose: TrackedWeapon) -> Self {
        Self {
            key, kind, grip: pose.grip, aim: pose.aim,
            kick: Vec3::ZERO, rise: Vec3::ZERO, burst: 0.0, shot: 0,
        }
    }

    fn follow(&mut self, raw: TrackedWeapon, r: Response, dt: f32) {
        // Rotation lags more than the hand. Cap both errors even on a whip
        // turn. Work before soldier yaw so a snap turn cannot wind the gun up.
        let t = dt * 1000.0 / r.lag_ms;
        let delta = (self.grip - raw.grip) * (-2.0 * t).exp();
        let limit = r.max_lag_deg * 0.003;
        self.grip = raw.grip + delta.clamp_length_max(limit);
        let angle = 2.0 * self.aim.dot(raw.aim).abs().min(1.0).acos();
        let cap = r.max_lag_deg.to_radians();
        let remain = (-t).exp().min(cap / angle.max(1e-6));
        self.aim = raw.aim.slerp(self.aim, remain).normalize();
    }

    fn fire(&mut self, r: Response) {
        // One impulse per salvo, including a shotgun's many pellets. A small
        // lateral component alternates without consuming simulation RNG.
        const SIDE: [f32; 8] = [0.10, -0.18, 0.21, 0.07, -0.14, 0.16, -0.08, -0.14];
        // Leave room for the next impulse instead of pinning a fast gun at
        // its stop. In settle(), x * exp(-x) peaks at 1/e, so this bounds
        // the travel still due from earlier shots, even before the peak.
        let used = self.kick + self.rise / std::f32::consts::E;
        let pitch = r.rise_deg.to_radians() * (1.0 - used.x / Self::MAX_PITCH).max(0.0);
        let push = r.push_mm * 0.001 * (1.0 - used.z / Self::MAX_TRAVEL).max(0.0);
        let impulse = Vec3::new(pitch, pitch * SIDE[self.shot], push);
        self.shot = (self.shot + 1) % SIDE.len();
        self.kick += impulse * 0.55;
        self.rise += impulse * 2.0;
        self.burst = (self.burst + 1.0).min(3.0);
    }

    fn settle(&mut self, r: Response, dt: f32) {
        // Closed-form critically damped return. Splitting a display frame
        // at a simulation tick does not change the spring's trajectory.
        let x = dt * 1000.0 / r.return_ms;
        let decay = (-x).exp();
        self.kick = (self.kick + x * self.rise) * decay;
        self.rise *= decay;
        self.burst *= (-dt / 0.19).exp();
    }

    fn apply(&self, pose: &mut TrackedWeapon, r: Response) -> u16 {
        let k = self.kick;
        let pitch = k.x.min(Self::MAX_PITCH);
        let yaw = k.y.clamp(-0.06, 0.06);
        // TrackedWeapon::model_rotation maps the bore to aim -Z and the
        // top of the weapon to aim -Y. Both motions must roll with the gun.
        // A purely rearward slide makes a low grip drop in the stereo view.
        let travel = k.z.min(Self::MAX_TRAVEL) * std::f32::consts::FRAC_1_SQRT_2;
        pose.grip = self.grip + self.aim * Vec3::new(0.0, -travel, travel);
        pose.aim = (self.aim * Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch)).normalize();
        let degrees = r.rest_deg + self.burst * r.burst_deg;
        (degrees.min(5.0) * 1000.0).round() as u16
    }
}

#[derive(Default)]
pub(super) struct WeaponMotion {
    guns: [Option<Gun>; 2],
}

impl WeaponMotion {
    /// A fast turn can leave the visible fore-end more than a grab radius
    /// from its unfiltered position. Never borrow a previous slot's pose.
    pub(super) fn displayed_primary(&self, sim: &Sim, dt: f32) -> Option<TrackedWeapon> {
        if !(0.0..FRAME_GAP).contains(&dt) {
            return None;
        }
        let gun = self.guns[0].as_ref()?;
        let input = sim.tracked_infantry.as_ref().filter(|input| sim.tracks_infantry(input.unit))?;
        (Key::selected(sim, input, 0)? == gun.key).then_some(input.weapons[0]?)
    }

    /// The raw input already includes the actual latched support wrist.
    /// Consume controller motion once, then advance recoil only as far as
    /// the first fixed step (or the display time if this frame has no step).
    pub(super) fn begin_frame(
        &mut self,
        sim: &mut Sim,
        accum: f32,
        dt: f32,
        enabled: bool,
    ) {
        let Some(mut input) = sim.tracked_infantry
            .filter(|input| enabled && sim.tracks_infantry(input.unit) && dt.is_finite() && dt >= 0.0)
        else {
            *self = Self::default();
            return;
        };
        for (channel, state) in self.guns.iter_mut().enumerate() {
            let Some(key) = Key::selected(sim, &input, channel) else {
                *state = None;
                continue;
            };
            let raw = input.weapons[channel].unwrap();
            let supported = channel == 0 && input.support_wrist.is_some();
            if state.as_ref().is_none_or(|gun| gun.key != key || dt >= FRAME_GAP) {
                *state = Kind::of(&sim.weapon_classes[key.class], raw)
                    .map(|kind| Gun::new(key, kind, raw));
            }
            if let Some(gun) = state {
                let r = gun.kind.response(supported);
                gun.follow(raw, r, dt);
                gun.settle(r, dt.min((core::TICK_DT - accum).max(0.0)));
            }
        }
        self.apply(sim, &mut input);
        sim.tracked_infantry = Some(input);
    }

    /// Reuse the filtered pose with the current animation's mount and reach.
    /// Rebuilding the interpolated draw pose must not advance motion again.
    pub(super) fn apply(&self, sim: &Sim, input: &mut TrackedInfantry) {
        for (channel, state) in self.guns.iter().enumerate() {
            let Some(gun) = state else { continue };
            if Key::selected(sim, input, channel) == Some(gun.key) {
                let r = gun.kind.response(channel == 0 && input.support_wrist.is_some());
                let pose = input.weapons[channel].as_mut().unwrap();
                input.extra_spread_mdeg[channel] = gun.apply(pose, r);
            }
        }
    }

    /// Called after recording this tick's bolt origins, never from a draw.
    /// Each hand gets at most one kick per tick even for multi-pellet shots.
    pub(super) fn after_tick(&mut self, sim: &mut Sim, remaining: f32) -> [Option<Feedback>; 2] {
        let mut pulses = [None, None];
        if self.guns.iter().all(Option::is_none) {
            return pulses;
        }
        let Some(mut input) = sim.tracked_infantry.filter(|i| sim.tracks_infantry(i.unit)) else {
            self.guns = [None, None];
            return pulses;
        };
        let mut fired = [false; 2];
        for event in &sim.events {
            let Event::Shot { unit, weapon_class, trigger: Some(trigger), .. } = *event else {
                continue;
            };
            let channel = usize::from(trigger == ShotTrigger::Secondary);
            let Some(gun) = &self.guns[channel] else { continue };
            let root = gun.key.class;
            let class = weapon_class as usize;
            if unit == gun.key.unit && (root == class
                || sim.weapon_classes[root].stages.iter().any(|s| s.index == class))
            {
                fired[channel] = true;
            }
        }
        for (channel, state) in self.guns.iter_mut().enumerate() {
            let Some(gun) = state else { continue };
            if Key::selected(sim, &input, channel) != Some(gun.key) {
                *state = None;
                input.extra_spread_mdeg[channel] = 0;
                continue;
            }
            let supported = channel == 0 && input.support_wrist.is_some();
            let r = gun.kind.response(supported);
            if fired[channel] {
                gun.fire(r);
                let hand = [TouchHands::Right, TouchHands::Left][channel];
                pulses[channel] = Some(Feedback::touch_shot(hand, r.vibration, r.pulse_ms));
                if supported {
                    pulses[1] = Some(Feedback::touch_shot(TouchHands::Left, r.vibration * 0.5, r.pulse_ms));
                }
            }
            // The accumulator still includes the tick that just fired. On a
            // slow frame the following tick must already see this impulse.
            let dt = (remaining - core::TICK_DT).clamp(0.0, core::TICK_DT);
            gun.settle(r, dt);
        }
        self.apply(sim, &mut input);
        sim.tracked_infantry = Some(input);
        pulses
    }
}
