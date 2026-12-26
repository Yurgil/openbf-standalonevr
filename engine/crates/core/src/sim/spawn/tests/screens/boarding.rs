//! Space transports have interior human spawns while flying and exterior
//! team spawns only after landing.
use super::*;
use crate::sim::ScreenPick;
use crate::vehicle::flyer::{FlightPhase, FlyerParams};
use crate::vehicle::{SeatKind, SeatSetup, VehicleHandle, VehicleKind, VehicleSpec};

fn transport() -> (Sim, VehicleHandle, crate::unit::UnitHandle) {
    let mut sim = screens_sim(27, false);
    sim.ground_rules = crate::soldier::GroundRules::Bf2;
    sim.landing_regions.push(Region::sphere(Vec3::ZERO, 30.0));
    sim.flyer_params = vec![Some(FlyerParams {
        command_flyer: true,
        spawn_points: vec![(Vec3::X * 5.0, 0.0)],
        ..Default::default()
    })];
    sim.seat_setup = vec![Some(SeatSetup {
        radius: 5.0,
        boardable: vec![true, true, true],
        body_active: vec![false; 3],
        exit_drop: 15.0,
        ai_size: 1,
        guns: vec![None; 3],
    })];
    let h = sim.spawn_vehicle(&VehicleSpec {
        kind: VehicleKind::Flyer,
        class: 0,
        home_team: Some(0),
        neutral_when_empty: false,
        spawn_pad: None,
        pos: Vec3::new(200.0, 80.0, 500.0),
        yaw: 0.0,
        max_health: 1000.0,
        health_type: crate::weapon::HealthType::Vehicle,
        seats: vec![SeatKind::Pilot, SeatKind::Gunner(0), SeatKind::Passenger(0)],
    });
    let mut bot = UnitSpec::trooper(0, Vec3::ZERO);
    bot.controller = Controller::Ai;
    let pilot = sim.spawn(&bot).unwrap();
    let gunner = sim.spawn(&bot).unwrap();
    assert!(sim.seat_unit(pilot, h, 0));
    assert!(sim.seat_unit(gunner, h, 1));
    let extra = sim.spawn(&bot).unwrap();
    assert_eq!(sim.enter_seat(extra, h), None, "last place is reserved");
    sim.vehicle_mut(h).unwrap().flyer.phase = FlightPhase::Flying;
    (sim, h, pilot)
}

fn choose(sim: &mut Sim, h: VehicleHandle) {
    let post = SpawnPost::Walker(h);
    assert_eq!(sim.spawn_stage[0], SpawnStage::Map);
    assert!(sim.player_spawn_posts(0).iter().any(|(p, _)| *p == post));
    assert!(!sim.player_spawn_posts(1).iter().any(|(p, _)| *p == post));
    assert!(sim.spawn_post_nodes(0, post).is_empty());
    assert!(!sim.spawn_posts(0).iter().any(|(p, _)| *p == post));
    sim.spawn_select(&[pick_accept(ScreenPick::post(post))]);
    assert_eq!(sim.spawn_stage[0], SpawnStage::Class);
    assert_eq!(sim.spawn_post_selected(0), Some(post));
    sim.spawn_select(&[PadState::default()]);
}

#[test]
fn boarding_uses_the_live_ship_and_swaps_with_the_ai_pilot() {
    let (mut sim, h, pilot) = transport();
    choose(&mut sim, h);
    let moved = Vec3::new(600.0, 88.0, -100.0);
    sim.vehicle_mut(h).unwrap().pos = moved;
    sim.spawn_select(&[pick_accept(ScreenPick::Class(1))]);
    let player = sim.players[0].unwrap();
    assert_eq!(sim.seat_of(player), Some((h, SeatKind::Passenger(0))));
    assert_eq!(slot0(&sim).soldier.pos, moved);
    assert_eq!(slot0(&sim).spec.class, 1);
    assert_eq!(sim.seat_of(pilot), Some((h, SeatKind::Pilot)));
    assert_eq!(sim.boarding_transports(0).count(), 0);
    assert_eq!(sim.next_seat(player), Some(0));
    let mut pads = vec![PadState::default(); sim.units.len()];
    pads[player.index as usize] = press(buttons::SWITCH_WEAPON);
    sim.switch_pass(&pads);
    assert_eq!(sim.seat_of(player), Some((h, SeatKind::Pilot)));
    assert_eq!(sim.seat_of(pilot), Some((h, SeatKind::Passenger(0))));
    let ship = sim.vehicle(h).unwrap();
    assert_eq!(ship.seats[0].occupant, Some(player));
    assert_eq!(ship.seats[2].occupant, Some(pilot));
    sim.vehicle_mut(h).unwrap().flyer.phase = FlightPhase::Landed;
    assert_eq!(sim.spawn_post_nodes(0, SpawnPost::Walker(h)).len(), 1);
    assert_eq!(sim.command_walkers(0).count(), 1);
}

#[test]
fn boarding_revalidates_the_choice_and_never_spawns_in_open_space() {
    for case in 0..10 {
        let (mut sim, h, _) = transport();
        choose(&mut sim, h);
        match case {
            0 => sim.vehicle_mut(h).unwrap().gen += 1,
            1 => sim.vehicle_mut(h).unwrap().team = Some(1),
            2 => sim.vehicle_mut(h).unwrap().health.cur = 0.0,
            3 => sim.vehicle_mut(h).unwrap().flyer.phase = FlightPhase::Falling,
            4 => sim.vehicle_mut(h).unwrap().flyer.phase = FlightPhase::Crashed,
            5 => sim.vehicle_mut(h).unwrap().disable = 2.0,
            6 => sim.seat_setup[0].as_mut().unwrap().boardable[2] = false,
            7 => sim.flyer_params[0].as_mut().unwrap().command_flyer = false,
            8 => sim.landing_regions.clear(),
            _ => {
                let other = sim
                    .spawn(&UnitSpec::player_in_slot(1, 0, Vec3::ZERO))
                    .unwrap();
                assert!(sim.seat_unit(other, h, 2));
            }
        }
        // A new vehicle reusing the index may be offered in its own
        // right, but the stale handle must not board it.
        assert!(
            sim.boarding_transports(0).all(|(v, _)| v != h),
            "case {case}"
        );
        sim.spawn_select(&[press(buttons::SPAWN_ACCEPT)]);
        assert!(
            slot0(&sim).alive && slot0(&sim).mount.is_none(),
            "case {case}"
        );
        assert!(slot0(&sim).soldier.pos.y < 1.0, "case {case}");
        assert!(matches!(sim.spawn_post_choice[0], Some(SpawnPost::Post(_))));
    }
}
