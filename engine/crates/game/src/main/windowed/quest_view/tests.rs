use super::QuestView;
use core::heightfield::Heightfield;
use core::sim::{buttons, Event, HeldEat, PadState, Sim, TrackedInfantry, TrackedWeapon};
use core::soldier::GroundRules;
use core::sticky::StickyClass;
use core::unit::{SlotSpec, UnitSpec};
use core::weapon::{Thrown, WeaponClass};
use game::pause::{hold_for_resume, resume_pad};
use glam::{Quat, Vec3};
use std::sync::Arc;

#[test]
fn campaign_popup_cancels_a_held_charge_or_throw_until_the_next_press() {
    for secondary in [false, true] {
        let mut sim = Sim::empty(7);
        sim.ground_rules = GroundRules::Bf2;
        sim.heightfield = Some(Heightfield {
            size: 2,
            unit: 4000.0,
            offset_x: 2000.0,
            offset_z: 2000.0,
            heights: vec![0.0; 4],
        });
        sim.weapon_classes[0].max_pressed_time = 0.75;
        let mut grenade = WeaponClass::bf1_rifle();
        grenade.thrown = Some(Thrown {
            shot_elevate: 0.3,
            hide_on_fire: true,
            hand: None,
            native_thermal_hand: false,
        });
        grenade.initial_salvo_delay = 0.1;
        grenade.ordnance.sticky = Some(StickyClass::new(true));
        let grenade = sim.add_weapon_class(grenade);
        let unit = sim
            .spawn(&UnitSpec {
                slots: Arc::new([
                    SlotSpec { slot: 0, channel: 0, weapon_class: 0, clips: 4 },
                    SlotSpec { slot: 1, channel: 1, weapon_class: grenade, clips: 4 },
                ]),
                ..UnitSpec::player(0, Vec3::ZERO)
            })
            .unwrap();
        let mut pose = TrackedInfantry {
            unit,
            eye_offsets: None,
            weapons: [0, grenade].map(|class| Some(TrackedWeapon {
                class,
                grip: Vec3::new(0.35, -0.3, -0.2),
                aim: Quat::IDENTITY,
                arm: None,
                mount: Default::default(),
            })),
            support_wrist: None,
            extra_spread_mdeg: [0; 2],
            trigger_enabled: [true; 2],
        };
        let fire = if secondary { buttons::SECONDARY_FIRE } else { buttons::FIRE };
        let pad = |bits| PadState {
            buttons: bits | buttons::FIRST_PERSON,
            ..PadState::default()
        };
        let fired = |sim: &Sim| sim.events.iter().any(|event| match event {
            Event::Throw { unit: owner, .. } => secondary && *owner == unit,
            Event::Shot { unit: owner, .. } => !secondary && *owner == unit,
            _ => false,
        });

        let mut view = QuestView::default();
        let tracked = Some([true; 2]);
        let routed = [true; 2];
        view.infantry_pad(pad(0), tracked, routed, false, false);
        let (pressed, enabled) = view.infantry_pad(pad(fire), tracked, routed, false, false);
        pose.trigger_enabled = enabled;
        sim.tracked_infantry = Some(pose);
        sim.step(&[pressed]);
        view.consumed(1);
        assert!(!fired(&sim), "the action should still be pending when the popup opens");

        let mut resume_gate = HeldEat::default();
        for _ in 0..2 {
            hold_for_resume(&mut resume_gate);
            let (_, enabled) = view.infantry_pad(pad(0), tracked, routed, false, true);
            assert_eq!(enabled, [false; 2]);
        }
        // A display frame without a tick must leave the cancellation pending.
        let filtered = resume_pad(&mut resume_gate, pad(fire));
        view.infantry_pad(filtered, tracked, routed, false, false);
        view.consumed(0);

        for tick in 0..12 {
            let filtered = resume_pad(&mut resume_gate, pad(fire));
            assert!(!filtered.pressed(fire));
            let (live, enabled) = view.infantry_pad(filtered, tracked, routed, false, false);
            if tick == 0 {
                assert_eq!(enabled, [false; 2]);
            }
            pose.trigger_enabled = enabled;
            sim.tracked_infantry = Some(pose);
            sim.step(&[live]);
            view.consumed(1);
            assert!(!fired(&sim), "the popup resumed an old action on channel {}", u8::from(secondary));
        }
        let mut fired_again = false;
        for bits in [0, fire].into_iter().chain([0; 12]) {
            let filtered = resume_pad(&mut resume_gate, pad(bits));
            let (live, enabled) = view.infantry_pad(filtered, tracked, routed, false, false);
            pose.trigger_enabled = enabled;
            sim.tracked_infantry = Some(pose);
            sim.step(&[live]);
            view.consumed(1);
            fired_again |= fired(&sim);
        }
        assert!(fired_again, "a fresh press should work on channel {}", u8::from(secondary));
    }
}
