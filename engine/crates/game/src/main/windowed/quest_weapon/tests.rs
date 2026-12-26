use super::*;
use core::{
    heightfield::Heightfield,
    sim::{buttons, PadState, TrackedWeaponMount},
    unit::{SlotSpec, UnitSpec},
    weapon::Thrown,
};
use glam::Mat4;

// Same neutral Touch pose as core's tracked_infantry upright model test.
// Its aim-space Y points down, even though the visible gun is upright.
const TOUCH_AIM: Quat = Quat::from_xyzw(0.0, 0.0, 1.0, 0.0);

fn rig(name: &str, supported: bool) -> (Sim, TrackedInfantry) {
    let mut sim = Sim::empty(7);
    sim.heightfield = Some(Heightfield {
        size: 2, unit: 4000.0, offset_x: 2000.0, offset_z: 2000.0, heights: vec![0.0; 4],
    });
    sim.weapon_classes[0].name = name.to_owned();
    let unit = sim.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
    sim.unit_mut(unit).unwrap().first_person = true;
    let raw = TrackedInfantry {
        unit,
        eye_offsets: None,
        weapons: [Some(TrackedWeapon {
            class: 0,
            grip: Vec3::new(0.22, -0.23, -0.31),
            aim: TOUCH_AIM,
            arm: None,
            mount: TrackedWeaponMount {
                muzzle: Vec3::new(0.0, 0.0, 0.4),
                ..Default::default()
            },
        }), None],
        support_wrist: supported.then_some(Mat4::IDENTITY),
        extra_spread_mdeg: [0; 2],
        trigger_enabled: [true; 2],
    };
    sim.tracked_infantry = Some(raw);
    (sim, raw)
}

fn pad(fire: bool) -> PadState {
    PadState {
        buttons: buttons::FIRST_PERSON | if fire { buttons::FIRE } else { 0 },
        ..Default::default()
    }
}

fn primary(sim: &Sim) -> TrackedWeapon {
    sim.tracked_infantry.unwrap().weapons[0].unwrap()
}

fn pitch(pose: TrackedWeapon) -> f32 {
    (pose.aim * Vec3::NEG_Z).y.asin().to_degrees()
}

#[test]
fn class_data_selects_guns_and_leaves_hand_throws_alone() {
    let (sim, _) = rig("all_weap_inf_rifle", false);
    let pose = primary(&sim);
    let mut weapon = WeaponClass::bf1_rifle();
    for (name, kind) in [
        ("all_weap_inf_pistol", Kind::Pistol),
        ("imp_weap_hero_targetpistol", Kind::Pistol),
        ("cis_weap_inf_wrist_blaster", Kind::Pistol),
        ("com_weap_award_rifle", Kind::Rifle),
        ("rep_weap_inf_chaingun", Kind::Heavy),
        ("all_weap_inf_shotgun", Kind::Heavy),
        ("gar_weap_inf_torpedo_launcher", Kind::Launcher),
        ("rep_weap_inf_rocket_launcher", Kind::Launcher),
    ] {
        weapon.name = name.into();
        assert_eq!(Kind::of(&weapon, pose), Some(kind), "{name}");
    }
    weapon.name = "unknown".into();
    weapon.medals_type = Some(2);
    assert_eq!(Kind::of(&weapon, pose), Some(Kind::Launcher));
    weapon.medals_type = None;
    weapon.ordnance.kind = OrdKind::Missile;
    assert_eq!(Kind::of(&weapon, pose), Some(Kind::Launcher));
    weapon.thrown = Some(Thrown {
        shot_elevate: 0.0, hide_on_fire: false, hand: None, native_thermal_hand: false,
    });
    assert_eq!(Kind::of(&weapon, pose), None);
}

#[test]
#[ignore = "requires both games' locally baked class tables in OPENBF_ASSETS_DIR"]
fn baked_infantry_guns_fire_and_select_the_expected_profile() {
    let dir = std::path::PathBuf::from(std::env::var_os("OPENBF_ASSETS_DIR").unwrap()).join("classes");
    for game in ["bf1", "bf2"] {
        let db = game::roster::load_classdb(&dir, game, &["all", "imp", "rep", "cis"]).unwrap();
        let rocket = if game == "bf1" { "torpedo_launcher" } else { "rocket_launcher" };
        for faction in ["all", "imp", "rep", "cis"] {
            let standard = [("pistol", Kind::Pistol), ("rifle", Kind::Rifle), (rocket, Kind::Launcher)];
            let heavy = match (game, faction) {
                ("bf2", "rep") => Some(("chaingun", Kind::Heavy)),
                ("bf2", "all") => Some(("shotgun", Kind::Heavy)),
                _ => None,
            };
            for (suffix, kind) in standard.into_iter().chain(heavy) {
                let name = format!("{faction}_weap_inf_{suffix}");
                let weapon = game::roster::weapon_from_db(&db, &name).unwrap();
                let (mut sim, mut raw) = rig(&name, false);
                sim.ground_rules = if game == "bf1" {
                    core::soldier::GroundRules::Bf1
                } else {
                    core::soldier::GroundRules::Bf2
                };
                let state = core::weapon::WeaponState::new(&weapon, true, 3);
                let class = sim.add_weapon_class(weapon);
                let unit = sim.unit_mut(raw.unit).unwrap();
                unit.weapon_class = class;
                unit.weapon = state;
                raw.weapons[0].as_mut().unwrap().class = class;
                let mut motion = WeaponMotion::default();
                let mut shot = false;
                for _ in 0..60 {
                    sim.tracked_infantry = Some(raw);
                    motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
                    assert_eq!(motion.guns[0].as_ref().map(|g| g.kind), Some(kind), "{game} {name}");
                    sim.step(&[pad(true)]);
                    if motion.after_tick(&mut sim, core::TICK_DT)[0].is_some() {
                        assert!(pitch(primary(&sim)) > 0.0);
                        shot = true;
                        break;
                    }
                }
                let bank = db.prop(&name, "AnimationBank");
                println!("{game} {name} {bank:?} {kind:?} fired={shot}");
                assert!(shot, "{game} {name}");
            }
        }
    }
}

#[test]
fn hand_turn_is_heaviest_on_an_unsupported_long_gun_and_settles_at_all_rates() {
    let turn = |name, supported, hz| {
        let (mut sim, mut raw) = rig(name, supported);
        let mut motion = WeaponMotion::default();
        let dt = 1.0 / hz as f32;
        motion.begin_frame(&mut sim, 0.0, dt, true);
        let start = primary(&sim);
        let goal = Quat::from_rotation_x(10.0_f32.to_radians()) * TOUCH_AIM;
        raw.weapons[0].as_mut().unwrap().aim = goal;
        raw.weapons[0].as_mut().unwrap().grip.x += 0.02;
        let mut lag = 0.0;
        for frame in 1..=hz * 2 {
            sim.tracked_infantry = Some(raw);
            motion.begin_frame(&mut sim, 0.0, dt, true);
            let now = primary(&sim);
            if frame == hz / 12 {
                lag = 10.0 - pitch(now);
                assert!((start.grip.x..=start.grip.x + 0.02).contains(&now.grip.x));
            }
        }
        assert!(primary(&sim).aim.abs_diff_eq(goal, 1e-5));
        lag
    };
    let pistol = turn("all_weap_inf_pistol", false, 72);
    let rifle = turn("all_weap_inf_rifle", false, 72);
    let braced = turn("all_weap_inf_rifle", true, 72);
    let launcher = turn("all_weap_inf_rocket_launcher", false, 72);
    assert!(pistol < 0.25 && rifle > 3.0 && braced < 0.8 && launcher > rifle);
    for hz in [60, 120, 144] {
        assert!((turn("all_weap_inf_rifle", false, hz) - rifle).abs() < 0.01);
    }
    println!("10 degree turn, residual after 83 ms: pistol {pistol:.2}, rifle {rifle:.2}, braced {braced:.2}, launcher {launcher:.2}");
}

#[test]
fn kick_is_post_shot_and_shared_with_the_draw_and_sight() {
    let (mut sim, mut raw) = rig("all_weap_inf_rifle", true);
    let mut motion = WeaponMotion::default();
    motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
    let before = primary(&sim);
    let model = sim.tracked_weapon_model(raw.unit, before).unwrap();
    sim.step(&[pad(true)]);
    let origin = sim.events.iter().find_map(|e| match e {
        Event::Shot { unit, origin, .. } if *unit == raw.unit => Some(*origin),
        _ => None,
    }).expect("live round");
    assert!(origin.distance(model.transform_point3(before.mount.muzzle)) < 1e-5);
    let pulses = motion.after_tick(&mut sim, core::TICK_DT);
    let strength = |i: usize| pulses[i].as_ref().unwrap().touch_vibration(1.0).unwrap().0;
    assert_eq!(pulses[0].as_ref().unwrap().hands, TouchHands::Right);
    assert_eq!(pulses[1].as_ref().unwrap().hands, TouchHands::Left);
    assert_eq!(strength(1), strength(0) * 0.5);
    let kicked = primary(&sim);
    assert!(pitch(kicked) > 0.5 && kicked.grip.z > before.grip.z);
    let after = sim.tracked_weapon_model(raw.unit, kicked).unwrap();
    let muzzle = after.transform_point3(kicked.mount.muzzle);
    let sight = sim.infantry_sight_point(raw.unit).unwrap();
    assert!((sight - muzzle).normalize().dot(kicked.aim * Vec3::NEG_Z) > 0.99999);
    // Rebuilding the draw pose from the same hand sample is idempotent.
    for _ in 0..2 {
        motion.apply(&sim, &mut raw);
        assert_eq!(raw.weapons[0].unwrap().aim, kicked.aim);
        assert_eq!(raw.weapons[0].unwrap().grip, kicked.grip);
    }
}

#[test]
fn both_eyes_see_the_grip_muzzle_and_sight_rise() {
    for (name, length, supported) in [
        ("all_weap_inf_pistol", 0.12, false),
        ("all_weap_inf_rifle", 0.40, false),
        ("all_weap_inf_rifle", 0.40, true),
        ("all_weap_inf_shotgun", 0.34, false),
        ("all_weap_inf_rocket_launcher", 0.55, false),
    ] {
        let (mut sim, mut input) = rig(name, supported);
        input.weapons[0].as_mut().unwrap().mount.muzzle = Vec3::new(0.0, 0.04, length);
        sim.tracked_infantry = Some(input);
        let mut motion = WeaponMotion::default();
        motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
        let points = |sim: &Sim| {
            let pose = primary(sim);
            let model = sim.tracked_weapon_model(input.unit, pose).unwrap();
            [model.transform_point3(pose.mount.grip), model.transform_point3(pose.mount.muzzle),
                sim.infantry_sight_point(input.unit).unwrap()]
        };
        let before = points(&sim);
        sim.step(&[pad(true)]);
        motion.after_tick(&mut sim, core::TICK_DT);
        let after = points(&sim);
        for offset in [-0.032, 0.032] {
            let eye = input.eye_origin(&sim).unwrap() + Vec3::X * offset;
            let vp = render::Camera::default().eye(eye, Quat::IDENTITY, [-0.85, 0.85, 0.85, -0.85])
                .view_proj(1.0);
            let dy = [0, 1, 2].map(|i| vp.project_point3(after[i]).y - vp.project_point3(before[i]).y);
            assert!(dy.iter().all(|&y| y > 0.0), "{name} braced={supported} eye={offset} dy={dy:?}");
        }
    }
}

#[test]
fn the_grip_sight_and_next_shot_follow_the_top_of_the_rolled_weapon() {
    use std::f32::consts::{FRAC_PI_2, PI};
    for supported in [false, true] {
        let mut upright = None;
        for roll in [0.0, FRAC_PI_2, -FRAC_PI_2, PI, 0.8, -0.8] {
            let (mut sim, mut input) = rig("all_weap_inf_rifle", supported);
            let turn = Quat::from_rotation_z(roll);
            input.weapons[0].as_mut().unwrap().aim = turn * TOUCH_AIM;
            let raw = input.weapons[0].unwrap();
            let model = sim.tracked_weapon_model(input.unit, raw).unwrap();
            let up = model.transform_vector3(raw.mount.bore.y_axis);
            assert!(up.abs_diff_eq(turn * Vec3::Y, 1e-5));
            // Isolate the direction of recoil from random dispersion.
            let rifle = &mut sim.weapon_classes[0];
            rifle.posture_spread = [[0.0; 3]; 3];
            rifle.spread_per_shot = 0.0;
            rifle.pitch_spread = 0.0;
            rifle.yaw_spread = 0.0;
            let mut motion = WeaponMotion::default();
            let mut hits = Vec::new();
            for _ in 0..30 {
                sim.tracked_infantry = Some(input);
                motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
                sim.tracked_infantry.as_mut().unwrap().extra_spread_mdeg = [0; 2];
                sim.step(&[pad(true)]);
                for event in &sim.events {
                    if let &Event::Shot { origin, dir, .. } = event {
                        hits.push(origin + dir * ((-10.0 - origin.z) / dir.z));
                    }
                }
                motion.after_tick(&mut sim, core::TICK_DT);
                if hits.len() == 1 {
                    let pose = primary(&sim);
                    let model = sim.tracked_weapon_model(input.unit, pose).unwrap();
                    let muzzle = model.transform_point3(pose.mount.muzzle);
                    let sight = sim.infantry_sight_point(input.unit).unwrap();
                    assert!((pose.grip - raw.grip).dot(up) > 0.0);
                    assert!((sight - muzzle).dot(up) > 0.0);
                }
                if hits.len() >= 2 { break; }
            }
            assert_eq!(hits.len(), 2);
            let delta = hits[1] - hits[0];
            println!("braced={supported} roll={:.0} deg, second shot at 10 m: {delta:?}", roll.to_degrees());
            assert!(delta.dot(up) > 0.0);
            // Even the small sideways kick rotates with the weapon.
            assert!(delta.abs_diff_eq(turn * *upright.get_or_insert(delta), 1e-5));
        }
    }
}

#[test]
fn shot_profiles_have_distinct_peak_rise_travel_and_touch_pulses() {
    let measure = |name, supported| {
        let (mut sim, raw) = rig(name, supported);
        let mut motion = WeaponMotion::default();
        motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
        sim.step(&[pad(true)]);
        let pulses = motion.after_tick(&mut sim, core::TICK_DT);
        let (strength, duration) = pulses[0].as_ref().unwrap().touch_vibration(1.0).unwrap();
        assert_eq!(pulses[1].is_some(), supported);
        let mut peak = 0.0_f32;
        let mut travel = 0.0_f32;
        for _ in 0..144 {
            let pose = primary(&sim);
            peak = peak.max(pitch(pose));
            travel = travel.max(pose.grip.distance(raw.weapons[0].unwrap().grip));
            sim.tracked_infantry = Some(raw);
            motion.begin_frame(&mut sim, 0.0, 1.0 / 72.0, true);
        }
        assert!(pitch(primary(&sim)).abs() < 0.001);
        println!("{name} supported={supported}: peak {peak:.2} deg, travel {:.1} mm, vibration {strength:.2} for {} ms",
            travel * 1000.0, duration / 1_000_000);
        (peak, travel, strength, duration)
    };
    let pistol = measure("all_weap_inf_pistol", false);
    let one = measure("all_weap_inf_rifle", false);
    let two = measure("all_weap_inf_rifle", true);
    let heavy = measure("all_weap_inf_shotgun", false);
    let launcher = measure("all_weap_inf_rocket_launcher", false);
    let braced_launcher = measure("all_weap_inf_rocket_launcher", true);
    assert!(pistol.0 < one.0 && one.0 > 3.0 * two.0);
    assert!(one.1 > 3.0 * two.1 && one.2 > two.2);
    assert!(heavy.0 > one.0 && launcher.0 > 1.8 * heavy.0);
    assert!(braced_launcher.0 > one.0 && launcher.0 > 1.75 * braced_launcher.0);
    assert!(launcher.1 > 0.075 && launcher.2 > heavy.2 && launcher.3 > heavy.3);
}

#[test]
fn burst_moves_real_rounds_and_support_tightens_the_group_without_changing_cadence() {
    let run = |supported, enabled, frames_per_second| {
        let (mut sim, raw) = rig("all_weap_inf_rifle", supported);
        let mut motion = WeaponMotion::default();
        let mut accum = 0.0;
        let dt = 1.0 / frames_per_second as f32;
        let mut shots = Vec::new();
        let mut max_spread = 0;
        // Six seconds of fixed hand input. Use the actual 30 Hz cycle, even
        // on a deliberately slow client that steps several ticks per frame.
        for _ in 0..6 * frames_per_second {
            sim.tracked_infantry = Some(raw);
            motion.begin_frame(&mut sim, accum, dt, enabled);
            accum += dt;
            while accum >= core::TICK_DT {
                let shot_pose = primary(&sim);
                let extra = sim.tracked_infantry.unwrap().extra_spread_mdeg[0];
                sim.step(&[pad(true)]);
                for e in &sim.events {
                    if let Event::Shot { unit, dir, .. } = *e {
                        if unit == raw.unit {
                            let aim = shot_pose.aim * Vec3::NEG_Z;
                            let error = dir.angle_between(aim).to_degrees();
                            max_spread = max_spread.max(extra);
                            shots.push((sim.tick, dir, pitch(shot_pose), error));
                        }
                    }
                }
                motion.after_tick(&mut sim, accum);
                accum -= core::TICK_DT;
            }
        }
        assert!(shots.len() >= 25);
        let count = shots.len() as f32;
        let average_rise = shots.iter().map(|s| s.2).sum::<f32>() / count;
        let rms = (shots.iter().map(|s| s.3 * s.3).sum::<f32>() / count).sqrt();
        println!("{} shots at {frames_per_second} Hz, enabled={} supported={supported}: mean rise {average_rise:.3} deg, RMS scatter {rms:.3} deg, max extra {max_spread} mdeg",
            shots.len(), enabled);
        (shots, average_rise, rms, max_spread)
    };
    let one = run(false, true, 72);
    let two = run(true, true, 72);
    let stock = run(false, false, 72);
    assert_eq!(one.0.len(), two.0.len());
    assert_eq!(one.0.len(), stock.0.len());
    for (i, round) in one.0.iter().enumerate() {
        assert_eq!(round.0, two.0[i].0);
        assert_eq!(round.0, stock.0[i].0);
    }
    assert_eq!(two.0[0].1, stock.0[0].1, "braced opener uses original spread");
    assert!(one.1 > two.1 * 3.0 && one.1 > 0.3);
    assert!(one.2 > two.2 * 1.5 && one.3 > two.3 * 3 && stock.3 == 0);
    for rate in [15, 60, 90, 120] {
        let other = run(false, true, rate);
        for (a, b) in one.0.iter().zip(other.0.iter()).take(25) {
            assert_eq!(a.0, b.0);
            assert!(a.1.distance(b.1) < 1e-5, "rate {rate}, tick {}", a.0);
        }
    }
}

#[test]
fn sustained_chaingun_fire_keeps_a_distinct_kick_for_each_round() {
    // The BF2 chaingun can fire on each of the 30 simulation ticks per second.
    // Check the response to 90 successive confirmed shots in isolation.
    for supported in [false, true] {
        let (mut sim, raw) = rig("rep_weap_inf_chaingun", supported);
        let mut motion = WeaponMotion::default();
        sim.events.push(Event::Shot {
            unit: raw.unit, weapon_class: 0, trigger: Some(ShotTrigger::Primary),
            origin: Vec3::ZERO, dir: Vec3::NEG_Z,
        });
        for tick in 0..90 {
            sim.tracked_infantry = Some(raw);
            motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
            let before = primary(&sim);
            motion.after_tick(&mut sim, core::TICK_DT);
            let after = primary(&sim);
            if tick >= 60 {
                assert!(pitch(after) > pitch(before) + 0.5, "pitch at tick {tick}, supported={supported}");
                assert!(after.grip.z > before.grip.z + 0.002, "travel at tick {tick}, supported={supported}");
            }
        }
        for _ in 0..30 {
            sim.tracked_infantry = Some(raw);
            motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
        }
        assert!(pitch(primary(&sim)).abs() < 0.01);
    }
}

#[test]
fn firing_a_left_hand_gun_only_kicks_that_gun() {
    let (mut sim, mut raw) = rig("all_weap_inf_rifle", false);
    let mut pistol = WeaponClass::bf1_rifle();
    pistol.name = "all_weap_inf_pistol".into();
    let class = sim.add_weapon_class(pistol);
    raw.unit = sim.spawn(&UnitSpec {
        slots: std::sync::Arc::new([
            SlotSpec { slot: 0, channel: 0, weapon_class: 0, clips: 4 },
            SlotSpec { slot: 1, channel: 1, weapon_class: class, clips: 4 },
        ]),
        ..UnitSpec::player_in_slot(1, 0, Vec3::X * 4.0)
    }).unwrap();
    sim.unit_mut(raw.unit).unwrap().first_person = true;
    let right = raw.weapons[0].unwrap();
    let left = TrackedWeapon { class, grip: right.grip * Vec3::new(-1.0, 1.0, 1.0), ..right };
    raw.weapons[1] = Some(left);
    sim.tracked_infantry = Some(raw);
    let mut motion = WeaponMotion::default();
    motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
    let before = sim.tracked_infantry.unwrap().extra_spread_mdeg;
    let mut fire = pad(false);
    fire.buttons |= buttons::SECONDARY_FIRE;
    sim.step(&[PadState::default(), fire]);
    assert!(sim.events.iter().any(|event| matches!(
        event, Event::Shot { unit, trigger: Some(ShotTrigger::Secondary), .. } if *unit == raw.unit
    )));
    let pulses = motion.after_tick(&mut sim, core::TICK_DT);
    assert!(pulses[0].is_none());
    assert_eq!(pulses[1].as_ref().unwrap().hands, TouchHands::Left);
    let fired = sim.tracked_infantry.unwrap();
    assert_eq!(primary(&sim).aim, right.aim);
    assert_eq!(primary(&sim).grip, right.grip);
    assert!(pitch(fired.weapons[1].unwrap()) > 0.0);
    assert_eq!(fired.extra_spread_mdeg[0], before[0]);
    assert!(fired.extra_spread_mdeg[1] > before[1]);
}

#[test]
fn pellets_share_a_kick_and_empty_or_unrelated_events_give_none() {
    let (mut sim, raw) = rig("all_weap_inf_shotgun", false);
    let mut motion = WeaponMotion::default();
    motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
    let origin = Vec3::ZERO;
    let mut other = raw.unit;
    other.gen += 1;
    let shot = |unit, weapon_class, trigger| Event::Shot {
        unit, weapon_class, trigger, origin, dir: Vec3::NEG_Z,
    };
    let primary_fire = Some(ShotTrigger::Primary);
    sim.events = vec![
        Event::FireEmpty { unit: raw.unit, weapon_class: 0, pos: origin },
        shot(other, 0, primary_fire),
        shot(raw.unit, 1, primary_fire),
        shot(raw.unit, 0, None),
        shot(raw.unit, 0, Some(ShotTrigger::Secondary)),
    ];
    assert!(motion.after_tick(&mut sim, core::TICK_DT).iter().all(Option::is_none));
    assert_eq!(primary(&sim).grip, raw.weapons[0].unwrap().grip);
    sim.events = vec![shot(raw.unit, 0, primary_fire); 12];
    let pulses = motion.after_tick(&mut sim, core::TICK_DT);
    assert!(pulses[0].is_some() && pulses[1].is_none());
    let gun = motion.guns[0].as_ref().unwrap();
    assert_eq!(gun.shot, 1);
    assert_eq!(gun.burst, 1.0);
}

#[test]
fn toggling_tracking_loss_slot_change_and_frame_gap_clear_motion() {
    for mode in 0..5 {
        let (mut sim, mut raw) = rig("all_weap_inf_rifle", false);
        let mut motion = WeaponMotion::default();
        motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
        sim.step(&[pad(true)]);
        motion.after_tick(&mut sim, core::TICK_DT);
        assert!(pitch(primary(&sim)) > 1.0);
        assert_eq!(motion.displayed_primary(&sim, 0.01).unwrap().grip, primary(&sim).grip);
        assert!(motion.displayed_primary(&sim, 0.1).is_none());
        raw.weapons[0].as_mut().unwrap().aim = Quat::from_rotation_y(0.7) * TOUCH_AIM;
        let mut sample = raw;
        let mut dt = 0.01;
        let mut enabled = true;
        match mode {
            0 => enabled = false,
            1 => sample.weapons[0] = None,
            2 => sim.unit_mut(raw.unit).unwrap().weapon_slot += 1,
            3 => dt = 0.1,
            _ => sim.unit_mut(raw.unit).unwrap().first_person = false,
        }
        sim.tracked_infantry = Some(sample);
        motion.begin_frame(&mut sim, 0.0, dt, enabled);
        if !enabled {
            assert_eq!(sim.tracked_infantry.unwrap().extra_spread_mdeg, [0; 2]);
            assert_eq!(primary(&sim).aim, raw.weapons[0].unwrap().aim);
        }
        sim.unit_mut(raw.unit).unwrap().first_person = true;
        sim.tracked_infantry = Some(raw);
        motion.begin_frame(&mut sim, 0.0, 0.01, true);
        assert!(primary(&sim).aim.abs_diff_eq(raw.weapons[0].unwrap().aim, 1e-6));
        assert_eq!(primary(&sim).grip, raw.weapons[0].unwrap().grip);
        assert_eq!(motion.guns[0].as_ref().unwrap().burst, 0.0);
    }
}

#[test]
fn switching_immersive_weapons_off_restores_raw_tracking_and_clears_the_kick() {
    let (mut sim, mut raw) = rig("all_weap_inf_rifle", true);
    let eye = raw.eye_origin(&sim).unwrap();
    let mut motion = WeaponMotion::default();
    motion.begin_frame(&mut sim, 0.0, core::TICK_DT, true);
    sim.step(&[pad(true)]);
    let pulses = motion.after_tick(&mut sim, core::TICK_DT);
    assert!(pulses.iter().all(Option::is_some));
    assert!(pitch(primary(&sim)) > 0.0);
    let fired = sim.tracked_infantry.unwrap();
    assert!(fired.weapons[1].is_none());
    assert!(fired.extra_spread_mdeg[0] > 0);
    assert_eq!(fired.eye_origin(&sim).unwrap(), eye);

    // Pause and disable the effect while the barrel is still rising.
    raw.weapons[0].as_mut().unwrap().aim = Quat::from_rotation_z(0.6) * TOUCH_AIM;
    sim.tracked_infantry = Some(raw);
    motion.begin_frame(&mut sim, 0.0, 0.01, false);
    assert!(motion.displayed_primary(&sim, 0.01).is_none());
    assert!(motion.after_tick(&mut sim, core::TICK_DT).iter().all(Option::is_none));
    for enabled in [false, true] {
        sim.tracked_infantry = Some(raw);
        motion.begin_frame(&mut sim, 0.0, 0.01, enabled);
        assert!(primary(&sim).aim.abs_diff_eq(raw.weapons[0].unwrap().aim, 1e-6));
        assert_eq!(primary(&sim).grip, raw.weapons[0].unwrap().grip);
        assert_eq!(sim.tracked_infantry.unwrap().extra_spread_mdeg, [0; 2]);
        assert_eq!(raw.eye_origin(&sim).unwrap(), eye);
    }
}
