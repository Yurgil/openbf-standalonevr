//! Console controller feedback from the local pilot's or soldier's tick.

use core::fmath::FloatExt;
use core::sim::{buttons, Event, ShotTrigger, Sim};
use core::{unit::UnitHandle, vehicle::Mount};
use gilrs::Button;
use input::RumbleMotor;

#[derive(Default)]
pub struct TickFeedback {
    next_fire: u64,
    impact_until: u64,
}

impl TickFeedback {
    /// OpenXR replaces an actuator's current pulse on each new request.
    /// Keep hit feedback intact even when a tracked gun fires every tick.
    pub fn impact_active(&self, tick: u64) -> bool {
        tick < self.impact_until
    }

    pub fn pulse(
        &mut self,
        sim: &Sim,
        player: UnitHandle,
        prior_mount: Option<Mount>,
        on_fire: bool,
        touch_fire_hands: TouchFireHands,
    ) -> Option<Feedback> {
        if let Some(impact) = for_tick(sim, player, prior_mount) {
            let ms = impact[0].duration_ms.max(impact[1].duration_ms);
            self.next_fire = sim.tick + (u64::from(ms) * u64::from(core::TICK_HZ)).div_ceil(1000);
            self.impact_until = self.next_fire;
            return Some(Feedback {
                pulse: impact,
                hands: TouchHands::Both,
            });
        }
        if !on_fire || sim.tick < self.next_fire {
            return None;
        }
        let mut hands: Option<TouchHands> = None;
        for event in &sim.events {
            let Event::Shot {
                unit, weapon_class, trigger, ..
            } = *event
            else {
                continue;
            };
            let local_shot = unit == player
                && sim
                    .weapon_classes
                    .get(weapon_class as usize)
                    .is_some_and(|w| {
                        w.ordnance.max_damage > 0.0
                            && w.ordnance.sticky.is_none()
                            && w.ordnance.tow.is_none()
                            && w.force.is_none()
                            && w.saber.is_none()
                            && w.saber_throw.is_none()
                    });
            if local_shot {
                let hand = touch_fire_hands.for_shot(trigger);
                hands = Some(match hands {
                    Some(previous) if previous != hand => TouchHands::Both,
                    _ => hand,
                });
                if hands == Some(TouchHands::Both) {
                    break;
                }
            }
        }
        let hands = hands?;
        // PROVISIONAL (ours): a short, rate-limited firing cue.
        // measure: refine with authored weapon vibration and controller playtests.
        self.next_fire = sim.tick + u64::from(core::TICK_HZ).div_ceil(8);
        Some(Feedback {
            pulse: [motor(0.42, 55), motor(0.20, 45)],
            hands,
        })
    }
}

/// Weak and strong motor magnitude and duration in milliseconds.
pub type Pulse = [RumbleMotor; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TouchHands {
    Left = 1,
    Right = 2,
    Both = 3,
}

/// The hands associated with logical fire channels in the sampled Touch layout.
#[derive(Clone, Copy)]
pub struct TouchFireHands {
    primary: TouchHands,
    secondary: TouchHands,
}

impl Default for TouchFireHands {
    fn default() -> Self {
        Self {
            primary: TouchHands::Both,
            secondary: TouchHands::Both,
        }
    }
}

impl TouchFireHands {
    pub fn from_mapping(mapping: &input::Mapping) -> Self {
        let hand_for = |channel| {
            mapping
                .table
                .iter()
                .filter(|(_, actions)| actions & channel != 0)
                // Physical controls exposed by the OpenXR Touch sample.
                .filter_map(|(button, _)| match button {
                    Button::LeftTrigger
                    | Button::LeftTrigger2
                    | Button::LeftThumb
                    | Button::West
                    | Button::North
                    | Button::Start => Some(TouchHands::Left),
                    Button::RightTrigger
                    | Button::RightTrigger2
                    | Button::RightThumb
                    | Button::South
                    | Button::East => Some(TouchHands::Right),
                    _ => None,
                })
                .reduce(|a, b| if a == b { a } else { TouchHands::Both })
                .unwrap_or(TouchHands::Both)
        };
        Self {
            primary: hand_for(buttons::FIRE),
            secondary: hand_for(buttons::SECONDARY_FIRE),
        }
    }

    fn for_shot(self, trigger: Option<ShotTrigger>) -> TouchHands {
        match trigger {
            Some(ShotTrigger::Primary) => self.primary,
            Some(ShotTrigger::Secondary) => self.secondary,
            None => TouchHands::Both,
        }
    }
}

pub struct Feedback {
    pub pulse: Pulse,
    pub hands: TouchHands,
}

impl Feedback {
    pub fn touch_shot(hands: TouchHands, magnitude: f32, duration_ms: u32) -> Self {
        Self {
            hands,
            pulse: [motor(magnitude, duration_ms), motor(0.0, 0)],
        }
    }

    /// Touch has one actuator per hand. Use the strongest active motor
    /// and the longest active duration from the existing gamepad pulse.
    pub fn touch_vibration(&self, strength: f32) -> Option<(f32, i64)> {
        let (amplitude, ms) = self
            .pulse
            .into_iter()
            .filter(|m| m.duration_ms != 0 && m.magnitude > 0.0)
            .fold((0.0_f32, 0), |(a, ms), m| {
                (a.max(m.magnitude), ms.max(m.duration_ms))
            });
        let amplitude = (amplitude * strength).clamp(0.0, 1.0);
        (amplitude > 0.0).then_some((amplitude, i64::from(ms) * 1_000_000))
    }
}

fn motor(magnitude: f32, duration_ms: u32) -> RumbleMotor {
    RumbleMotor {
        magnitude,
        duration_ms,
        fade_ms: 0,
    }
}

/// [ours] A short two-motor pulse to audition a controller setting.
pub fn preview(
    g: Option<&mut gilrs::Gilrs>,
    active: &input::ActivePad<gilrs::GamepadId>,
    effect: &mut Option<gilrs::ff::Effect>,
    strength: f32,
) {
    *effect = None;
    if strength <= 0.0 {
        return;
    }
    let Some(g) = g else { return };
    let Some((id, _)) = input::active_gamepad(g, active) else {
        return;
    };
    *effect = input::rumble(g, id, [motor(1.0, 280), motor(1.0, 280)], strength);
}

/// [`preview`] on a given pad (issue #194 B10: a split player's own, from their Game Menu);
/// nothing when `id` is `None`.
pub fn preview_pad(
    g: Option<&mut gilrs::Gilrs>,
    id: Option<gilrs::GamepadId>,
    effect: &mut Option<gilrs::ff::Effect>,
    strength: f32,
) {
    *effect = None;
    if strength <= 0.0 {
        return;
    }
    let (Some(g), Some(id)) = (g, id) else { return };
    if g.connected_gamepad(id).is_none() {
        return;
    }
    *effect = input::rumble(g, id, [motor(1.0, 280), motor(1.0, 280)], strength);
}

fn damage_pulse(damage: f32, remaining: f32, maximum: f32) -> Option<Pulse> {
    if damage <= 0.0 || damage <= 0.02 * remaining || maximum <= 0.0 {
        return None;
    }
    // B2 FUN_001dfb38, 91413–91420 and FUN_00433b28. The small
    // DualShock motor is binary (FUN_0059e950); the large one is analog.
    let share = (damage / maximum).fmin(2.0);
    Some([
        motor(1.0, (1000.0 * share).round() as u32),
        motor(
            (1.4 * share).fmin(1.0),
            (1000.0 * share / 1.2).round() as u32,
        ),
    ])
}

pub fn for_tick(sim: &Sim, player: UnitHandle, prior_mount: Option<Mount>) -> Option<Pulse> {
    let unit = sim
        .units
        .get(player.index as usize)
        .filter(|u| u.gen == player.gen)?;
    let occupies = |vehicle| {
        [unit.mount, prior_mount]
            .into_iter()
            .flatten()
            .any(|m| m.vehicle == vehicle)
    };
    sim.events.iter().rev().find_map(|event| match *event {
        Event::FlyerImpact { vehicle, .. } if occupies(vehicle) => {
            // B2 FUN_0020bff8 calls FUN_00432b68 with 0.6 and 0.3 s
            // (122512, 122606). The analog channel is scaled by 0.7.
            Some([
                motor(1.0, 600),
                RumbleMotor {
                    fade_ms: 300,
                    ..motor(0.28, 300)
                },
            ])
        }
        Event::Hit {
            victim,
            damage,
            health_left,
            ..
        } if victim == player => damage_pulse(damage, health_left, unit.health.max),
        Event::VehicleHit {
            vehicle, damage, ..
        } if occupies(vehicle) => {
            let hull = sim
                .vehicles
                .get(vehicle.index as usize)
                .filter(|v| v.gen == vehicle.gen)?;
            damage_pulse(damage, hull.health.cur, hull.health.max)
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damage_rumble_has_the_original_threshold_and_separate_motor_times() {
        assert!(damage_pulse(2.0, 100.0, 120.0).is_none());
        assert_eq!(
            damage_pulse(30.0, 90.0, 120.0),
            Some([motor(1.0, 250), motor(0.35, 208)])
        );
        assert_eq!(
            damage_pulse(500.0, 0.0, 100.0),
            Some([motor(1.0, 2000), motor(1.0, 1667)])
        );
    }

    #[test]
    fn a_fatal_hit_still_reaches_the_local_controllers_motors() {
        let mut sim = Sim::empty(42);
        let player = sim
            .spawn(&core::unit::UnitSpec::player(0, glam::Vec3::ZERO))
            .unwrap();
        sim.units[player.index as usize].alive = false;
        sim.events.push(Event::Hit {
            direct: true,
            shooter: player,
            victim: player,
            damage: 30.0,
            age: 0.0,
            health_left: 0.0,
            dir: glam::Vec3::ZERO,
            dealt: 1.0,
            taken: 1.0,
        });
        assert!(for_tick(&sim, player, None).is_some());
        sim.units[player.index as usize].gen += 1;
        assert!(for_tick(&sim, player, None).is_none());
    }

    #[test]
    fn firing_feedback_is_optional_and_does_not_interrupt_impact_feedback() {
        use glam::Vec3;
        let mut sim = Sim::new(42);
        let player = sim.players[0].unwrap();
        let unit = sim.unit(player).unwrap();
        let class = unit.weapon_class;
        assert!(sim.weapon_classes[class].ordnance.max_damage > 0.0);
        let shot = Event::Shot {
            unit: player,
            weapon_class: class as u32,
            origin: Vec3::ZERO,
            dir: Vec3::NEG_Z,
            trigger: None,
        };
        sim.events.push(shot);
        let mut feedback = TickFeedback::default();
        let hands = TouchFireHands::default();
        assert!(feedback.pulse(&sim, player, None, false, hands).is_none());
        assert!(feedback.pulse(&sim, player, None, true, hands).is_some());
        assert!(feedback.pulse(&sim, player, None, true, hands).is_none());
        sim.events.push(Event::Hit {
            direct: true,
            shooter: player,
            victim: player,
            damage: 100.0,
            age: 0.0,
            health_left: 150.0,
            dir: Vec3::ZERO,
            dealt: 1.0,
            taken: 1.0,
        });
        let impact = feedback.pulse(&sim, player, None, true, hands).unwrap();
        assert!(impact.pulse[0].duration_ms > 55);
        assert_eq!(impact.hands, TouchHands::Both);
        let duration = impact.pulse[0].duration_ms.max(impact.pulse[1].duration_ms);
        let end = sim.tick + (u64::from(duration) * u64::from(core::TICK_HZ)).div_ceil(1000);
        assert!(feedback.impact_active(sim.tick));
        sim.tick += 1;
        sim.events = vec![shot];
        assert!(feedback.pulse(&sim, player, None, true, hands).is_none());
        assert!(feedback.impact_active(end - 1));
        assert!(!feedback.impact_active(end));
    }

    #[test]
    fn actual_pilot_shots_follow_stock_and_swapped_touch_triggers() {
        use crate::control_layout;
        use core::sim::PadState;
        use ui::menu::ControlContext::Starfighter;

        let stock = input::Mapping::default();
        let mut layout: Vec<_> = control_layout::gamepad_defaults(Starfighter, &stock)
            .into_iter()
            .map(Option::unwrap)
            .collect();
        assert_eq!(layout[..2], [Button::RightTrigger2, Button::LeftTrigger2]);

        // Test the legacy fallback, a saved stock layout, and the same layout
        // with Fire moved left and Secondary fire moved right.
        let saved_stock = control_layout::gamepad(Starfighter, &layout).unwrap();
        layout.swap(0, 1);
        let swapped = control_layout::gamepad(Starfighter, &layout).unwrap();
        for (mapping, [left, right]) in [
            (stock, [ShotTrigger::Secondary, ShotTrigger::Primary]),
            (saved_stock, [ShotTrigger::Secondary, ShotTrigger::Primary]),
            (swapped, [ShotTrigger::Primary, ShotTrigger::Secondary]),
        ] {
            let hands = TouchFireHands::from_mapping(&mapping);
            for (button, trigger, hand) in [
                (Button::LeftTrigger2, left, TouchHands::Left),
                (Button::RightTrigger2, right, TouchHands::Right),
            ] {
                let (mut sim, pilot) = armed_starfighter();
                let buttons = mapping
                    .table
                    .iter()
                    .find_map(|&(key, bits)| (key == button).then_some(bits))
                    .unwrap();
                sim.step(&[PadState {
                    buttons,
                    ..PadState::default()
                }]);
                assert!(sim.events.iter().any(|event| matches!(
                    event,
                    Event::Shot { unit, trigger: Some(channel), .. }
                        if *unit == pilot && *channel == trigger
                )));
                let mut feedback = TickFeedback::default();
                let result = feedback.pulse(&sim, pilot, None, true, hands).unwrap();
                // An exact match rules out a pulse on the opposite hand too.
                assert_eq!(result.hands, hand, "{button:?} fired {trigger:?}");
                assert_eq!(result.pulse, [motor(0.42, 55), motor(0.20, 45)]);
                assert_eq!(result.touch_vibration(0.5), Some((0.21, 55_000_000)));
                assert!(feedback.pulse(&sim, pilot, None, true, hands).is_none());
            }
        }
    }

    fn armed_starfighter() -> (Sim, UnitHandle) {
        use core::vehicle::flyer::FlightPhase;
        use core::vehicle::gun::{GunSetup, GunWeapon};
        use core::vehicle::{SeatKind, SeatSetup, VehicleKind, VehicleSpec};
        use core::weapon::{HealthType, WeaponClass};
        use glam::{Quat, Vec3};

        let mut sim = Sim::empty(42);
        sim.add_weapon_class(WeaponClass::bf1_rifle());
        let weapon = GunWeapon {
            class: 0,
            infinite: true,
            reserve_clips: 0,
            fire_points: vec![Vec3::Z * 2.0],
            fire_limits: vec![],
            fire_pivots: vec![],
        };
        sim.seat_setup = vec![Some(SeatSetup {
            radius: 1.0,
            boardable: vec![true],
            body_active: vec![],
            exit_drop: 10.0,
            ai_size: 0x20,
            guns: vec![Some(GunSetup {
                weapons: vec![weapon.clone(), weapon],
                fire_point: Vec3::Z * 2.0,
                pivot: Vec3::ZERO,
                eye: Vec3::Y,
                aimer: Default::default(),
                pilot: true,
                turn: None,
                framed: false,
                aimer_bind: Quat::IDENTITY,
                weapon_aimer: None,
                follows_owner: false,
                gunner: None,
            })],
        })];
        let vehicle = sim.spawn_vehicle(&VehicleSpec {
            kind: VehicleKind::Flyer,
            class: 0,
            home_team: None,
            neutral_when_empty: true,
            spawn_pad: None,
            pos: Vec3::Y * 10.0,
            yaw: 0.0,
            max_health: 1000.0,
            health_type: HealthType::Vehicle,
            seats: vec![SeatKind::Pilot],
        });
        sim.vehicle_mut(vehicle).unwrap().flyer.phase = FlightPhase::Flying;
        let pilot = sim
            .spawn(&core::unit::UnitSpec::player(0, Vec3::ZERO))
            .unwrap();
        assert!(sim.seat_unit(pilot, vehicle, 0));
        (sim, pilot)
    }

    #[test]
    fn simultaneous_shots_reach_both_hands_and_silent_motors_are_ignored() {
        let mut sim = Sim::new(42);
        let player = sim.players[0].unwrap();
        let weapon_class = sim.unit(player).unwrap().weapon_class as u32;
        sim.events = [ShotTrigger::Primary, ShotTrigger::Secondary]
            .into_iter()
            .map(|trigger| Event::Shot {
                unit: player,
                weapon_class,
                origin: glam::Vec3::ZERO,
                dir: glam::Vec3::NEG_Z,
                trigger: Some(trigger),
            })
            .collect();
        let mut feedback = TickFeedback::default();
        let hands = TouchFireHands::from_mapping(&input::Mapping::default());
        assert_eq!(
            feedback.pulse(&sim, player, None, true, hands).unwrap().hands,
            TouchHands::Both
        );
        let effect = Feedback {
            pulse: [motor(1.0, 0), motor(0.8, 250)],
            hands: TouchHands::Both,
        };
        assert_eq!(effect.touch_vibration(2.0), Some((1.0, 250_000_000)));
        assert!(effect.touch_vibration(0.0).is_none());
    }
}
