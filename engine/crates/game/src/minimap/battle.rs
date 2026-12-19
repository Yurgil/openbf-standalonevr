use super::{ctf_marker, MapIcon, MapModel, Vec3, WalkSim, ENEMY, FRIEND};

/// Turn the live HUD feed into the battle overlay. Unlike the minimap,
/// the player wedge marks the controlled entity, not a trailing camera.
pub fn battle_view(walk: &WalkSim, mut map: MapModel) -> MapModel {
    use core::sim::{CtfMode, FlagStatus, SPENT_MAX_HEALTH};
    let sim = &walk.sim;
    let me = &sim.units[walk.player.index as usize];
    let pos = if let Some(droid) = sim.controlled_droid(walk.player) {
        droid.pos
    } else if let Some(vehicle) = me.mount.and_then(|m| sim.vehicle(m.vehicle)) {
        vehicle.pos
    } else {
        me.soldier.pos
    };

    if walk.campaign.is_none() {
        let mut mark = |pos: Vec3, texture: &str, color| {
            map.markers.push(MapIcon {
                pos: [pos.x, pos.z],
                texture: texture.into(),
                scale: 2.0,
                color,
                ..MapIcon::default()
            });
        };
        if let Some(ctf) = &sim.ctf {
            for flag in &ctf.flags {
                let carried = match flag.status {
                    FlagStatus::Carried { carrier } => Some(carrier),
                    _ => None,
                };
                // One-Flag already has pickup and friendly delivery markers.
                // When the enemy holds it, show the carrier, as the world HUD does.
                if ctf.mode == CtfMode::OneFlag && ctf_marker(sim, flag, me.team).is_some() {
                    continue;
                }
                if ctf.mode == CtfMode::TwoFlag && carried == Some(walk.player) {
                    if let Some(goal) = ctf.capture_regions.get(usize::from(me.team)) {
                        mark(goal.pos, "hud_objective_icon_circle", [223, 223, 32]);
                        continue;
                    }
                }
                let color = match ctf.mode {
                    CtfMode::OneFlag => [223, 223, 32],
                    CtfMode::TwoFlag if sim.allied(me.team, flag.team) => FRIEND,
                    CtfMode::TwoFlag => ENEMY,
                };
                mark(flag.current_pos, "hud_target_flag_onscreen", color);
            }
        }
        if let Some(assault) = &sim.space_assault {
            // One marker per active objective. Keep its authored anchor
            // when alive, otherwise use the first surviving eligible part.
            let mut anchors: Vec<Option<(Vec3, bool)>> = vec![None; assault.objectives_left.len()];
            for system in &assault.critical {
                let Some(objective) = system.objective.map(usize::from) else {
                    continue;
                };
                if !assault
                    .objectives_left
                    .get(objective)
                    .is_some_and(|&left| left > 0)
                {
                    continue;
                }
                let Some(station) = sim.stations.get(usize::from(system.station)).filter(|s| {
                    !s.destroyed
                        && s.health.alive()
                        && s.health.max != SPENT_MAX_HEALTH
                        && s.team.is_none_or(|team| sim.hostile(me.team, team))
                }) else {
                    continue;
                };
                let anchor = &mut anchors[objective];
                if anchor.is_none_or(|(_, shown)| system.shown && !shown) {
                    *anchor = Some((station.pos, system.shown));
                }
            }
            for (pos, _) in anchors.into_iter().flatten() {
                mark(pos, "hud_objective_icon_circle", [223, 223, 32]);
            }
        }
    }
    map.battle_view([pos.x, pos.z])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classdb::ClassDb;
    use crate::minimap::{ClassIcon, MapStatic};

    #[test]
    fn battle_view_tracks_the_player_and_ctf_goals_without_changing_the_minimap() {
        use core::sim::{CtfState, FlagStatus};
        let pos = Vec3::new(32.0, 8.0, 64.0);
        let mut walk = WalkSim::new(3, pos, None);
        let team = usize::from(walk.sim.unit(walk.player).unwrap().team);
        let home0 = Vec3::new(-40.0, 0.0, -80.0);
        let home1 = -home0;
        let goal0 = home0 * 2.0;
        let goal1 = home1 * 2.0;
        walk.sim.ctf = Some(CtfState::new_two_flag(5, home0, goal0, home1, goal1));
        let source = MapStatic {
            bounds: Some(([10.0, 20.0], 300.0)),
            soldiers: vec![ClassIcon::of(&ClassDb::default(), "x"); 2],
            ..MapStatic::default()
        };
        let small = source.model(&walk);
        assert!(small.markers.is_empty(), "two-flag minimap stays unchanged");
        let large = battle_view(&walk, small.clone());
        assert_eq!(large.player, Some([pos.x, pos.z]));
        assert_eq!((large.eye, large.radius), (small.centre, small.extent));
        assert_eq!(
            large.markers.iter().map(|m| m.pos).collect::<Vec<_>>(),
            [[home0.x, home0.z], [home1.x, home1.z]]
        );
        walk.sim.ctf.as_mut().unwrap().flags[1 - team].status = FlagStatus::Carried {
            carrier: walk.player,
        };
        let goal = [goal0, goal1][team];
        let large = battle_view(&walk, source.model(&walk));
        let marker = &large.markers[1 - team];
        assert_eq!(marker.pos, [goal.x, goal.z]);
        assert_eq!(marker.texture, "hud_objective_icon_circle");
    }

    #[test]
    fn battle_view_shows_only_live_enemy_space_objectives() {
        use core::sim::{CriticalSystem, SpaceAssault, Station};
        let mut walk = WalkSim::new(3, Vec3::ZERO, None);
        let mut mode = SpaceAssault::new(180);
        mode.objectives_left = vec![1, 0, 1];
        for (team, objective, destroyed) in [
            (1, Some(0), false),
            (1, Some(1), true),
            (1, None, false),
            (0, Some(2), false),
        ] {
            let index = walk.sim.stations.len() as u16;
            let mut station = Station::new(0, Vec3::new(20.0 * f32::from(index), 6.0, 40.0), 0.0);
            station.team = Some(team);
            station.destroyed = destroyed;
            walk.sim.stations.push(station);
            mode.critical.push(CriticalSystem {
                station: index,
                points: 10,
                full_health: 80.0,
                objective,
                shown: objective.is_some(),
            });
        }
        walk.sim.space_assault = Some(mode);
        let view = battle_view(&walk, MapModel::default());
        assert_eq!(view.markers.len(), 1);
        assert_eq!(view.markers[0].pos, [0.0, 40.0]);
    }

    #[test]
    fn battle_view_moves_the_grouped_objective_marker_until_its_last_part_dies() {
        use core::sim::{CriticalSystem, SpaceAssault, Station, StationClass};
        let mut walk = WalkSim::new(3, Vec3::ZERO, None);
        let mut mode = SpaceAssault::new(180);
        mode.objectives_left = vec![2];
        let class = walk
            .sim
            .add_station_class(StationClass::soldier("engine", 1.0, 0.0, 0));
        for x in [20.0, 40.0] {
            let mut station = Station::new(class, Vec3::new(x, 6.0, 40.0), 0.0);
            station.team = Some(1);
            walk.sim.stations.push(station);
        }
        // The preferred anchor still wins when encountered after its sibling.
        for station in [1, 0] {
            mode.critical.push(CriticalSystem {
                station,
                points: 10,
                full_health: 80.0,
                objective: Some(0),
                shown: station == 0,
            });
        }
        walk.sim.install_space_assault(mode);

        let markers = |walk: &WalkSim| {
            battle_view(walk, MapModel::default())
                .markers
                .into_iter()
                .map(|m| m.pos)
                .collect::<Vec<_>>()
        };
        assert_eq!(markers(&walk), [[20.0, 40.0]]);
        walk.sim.kill_station(0, None);
        assert_eq!(walk.sim.space_assault.as_ref().unwrap().objectives_left, [1]);
        assert_eq!(markers(&walk), [[40.0, 40.0]]);
        walk.sim.kill_station(1, None);
        assert_eq!(walk.sim.space_assault.as_ref().unwrap().objectives_left, [0]);
        assert!(markers(&walk).is_empty());
    }
}
