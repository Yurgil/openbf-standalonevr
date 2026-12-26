//! Rise of the Empire, cor1c_c. Drive the translated script through all six
//! stages and let its own OnObjectKillTeam callback finish the last one.
use super::*;

fn dispatch_death(walk: &mut WalkSim, rt: &mut CampaignRuntime, h: core::unit::UnitHandle) {
    walk.sim.events.clear();
    walk.sim.kill_unit_by(h, Some(walk.player));
    rt.dispatch_sim_events(&mut walk.sim);
}

fn clear_knights(walk: &mut WalkSim, rt: &mut CampaignRuntime) {
    for i in 0..walk.sim.units.len() {
        let u = &walk.sim.units[i];
        if u.team == 2 && u.alive {
            let h = walk.sim.handle(i);
            dispatch_death(walk, rt, h);
        }
    }
}

#[test]
fn knightfall_finale_counts_only_three_distinct_masters() {
    let Some((missions_dir, baked_dir)) = baked() else {
        eprintln!("SKIP: cor1c_c mission and baked assets required");
        return;
    };
    let (def, mut walk, mut rt) = setup_baked_campaign_full(&missions_dir, &baked_dir, "cor1c_c");
    assert_eq!(walk.sim.script_skill_delta(0), 2);
    assert_eq!(walk.sim.script_skill_delta(2), -2);
    walk.sim.cheats.invincible = true;
    let ambushes = |rt: &CampaignRuntime| {
        rt.w.handlers
            .iter()
            .filter_map(|h| match h.filter {
                Filter::Region(r)
                    if !h.released
                        && rt.interp.function_name(&h.func) == Some("SetupAmbushTrigger.1") =>
                {
                    Some(r)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for (label, goal, cp) in [
        ("1", "Objective1", Some("Consul_CP")),
        ("2.a", "Objective2a", Some("Library_CP")),
        ("2.c", "Objective2c", None),
        ("4", "Objective4", None),
        ("5", "Objective5", None),
        ("6", "Objective6", None),
    ] {
        let text = format!("level.cor1.objectives.campaign.{label}");
        let active = |rt: &CampaignRuntime| {
            rt.objectives()
                .iter()
                .any(|o| o.state == 2 && o.text.eq_ignore_ascii_case(&text))
        };
        for _ in 0..8 * core::TICK_HZ {
            rt.close_popup();
            tick(&mut walk, &mut rt, &def);
            if active(&rt) {
                break;
            }
        }
        assert!(active(&rt), "expected {label}: {:?}", rt.objectives());
        if let Some(cp) = cp {
            let ci = rt.w.find_cp(&walk.sim, cp).unwrap();
            walk.sim.cps[ci].owner = Some(0);
        }
        if label == "6" {
            break;
        }
        assert_eq!(walk.sim.native_reinforcements(2), Some(0));
        if label == "2.c" {
            // Two more scripted waves must reuse the same ten characters.
            for _ in 0..2 {
                assert_eq!(
                    walk.sim
                        .units
                        .iter()
                        .filter(|u| u.team == 2 && u.alive)
                        .count(),
                    10
                );
                clear_knights(&mut walk, &mut rt);
                call_script(
                    &mut rt,
                    &mut walk.sim,
                    "Ambush",
                    vec![
                        Value::str("JediLibraryDefenders"),
                        Value::Num(10.0),
                        Value::Num(3.0),
                    ],
                );
                assert_eq!(walk.sim.units.iter().filter(|u| u.team == 2).count(), 10);
            }
            // Skip the rest of the defence, including the initial minute's
            // class reservation, the same way as the holocron test.
            walk.sim.tick = walk.sim.tick.max(60 * u64::from(core::TICK_HZ));
        }
        if label == "5" {
            let regions = ambushes(&rt);
            for name in ["Coom_Room_Trigger", "Library_SideDoor_Trigger"] {
                let id = rt.w.region_id(name).unwrap();
                assert_eq!(regions.iter().filter(|&&r| r == id).count(), 1, "{name}");
            }
            clear_knights(&mut walk, &mut rt);
        }
        assert!(rt.complete_objective(&mut walk.sim, goal));
        // Objective.Complete schedules OnComplete. Read the exact pre-award
        // count it saved so losses during that delay do not hide the award.
        let saved = format!("OBJ{}_ReinforcementCount", label.replace('.', ""));
        for _ in 0..6 * core::TICK_HZ {
            if rt.interp.global(&saved).num().is_some() {
                break;
            }
            rt.close_popup();
            tick(&mut walk, &mut rt, &def);
        }
        assert_eq!(
            walk.sim.battle.teams[0].reinforcements - rt.interp.global(&saved).num().unwrap(),
            if label == "5" { 50.0 } else { 30.0 }
        );
    }
    assert!(ambushes(&rt).is_empty());
    let boss_count = |rt: &CampaignRuntime| rt.interp.global("boss_count").num().unwrap() as usize;
    let marked = |rt: &CampaignRuntime, walk: &WalkSim| {
        rt.objective_markers(&walk.sim)
            .iter()
            .filter(|m| m.icon == "hud_objective_icon_circle" && m.scale == 3.5)
            .count()
    };
    let runner = walk.sim.alive_units().find(|(_, u)| u.team == 4).unwrap().0;
    let masters: Vec<_> = walk
        .sim
        .alive_units()
        .filter(|(_, u)| u.team == 5)
        .map(|(h, _)| h)
        .collect();
    assert_eq!(masters.len(), 3);
    assert_eq!(
        marked(&rt, &walk),
        3,
        "a surviving runner is not a fourth master"
    );
    dispatch_death(&mut walk, &mut rt, runner);
    walk.sim.populate_native_teams();
    assert_eq!(walk.sim.native_reinforcements(2), Some(3));
    assert_eq!(
        walk.sim.alive_units().filter(|(_, u)| u.team == 2).count(),
        3
    );
    clear_knights(&mut walk, &mut rt);
    assert_eq!(walk.sim.native_reinforcements(2), Some(0));
    assert_eq!(boss_count(&rt), 3);
    for (i, h) in masters.into_iter().enumerate() {
        assert_eq!(walk.sim.outcome, None);
        dispatch_death(&mut walk, &mut rt, h);
        assert_eq!(boss_count(&rt), 2 - i);
        assert_eq!(walk.sim.native_reinforcements(5), Some(2 - i as u32));
        assert_eq!(marked(&rt, &walk), 2 - i);
    }
    for _ in 0..15 * core::TICK_HZ {
        rt.close_popup();
        tick(&mut walk, &mut rt, &def);
        if walk.sim.outcome.is_some() {
            break;
        }
    }
    assert_eq!(walk.sim.outcome, Some(0));
    assert_eq!(rt.errors().count(), 0);
}
