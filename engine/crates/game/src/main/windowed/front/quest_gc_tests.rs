//! Quest controller mapping and an opt-in CPU run against a campaign pack.
//! The pack mount is process-wide. Run the ignored test alone (docs/quest-android.md).

use super::super::super::super::{round_setup, BattleSetup};
use super::super::super::{quest_presentation, round_prep::RoundJob};
use super::super::{gc_save_name, FrontShell};
use super::{gc_extra_input, saves_dir, GcCommandResult, GcSession};
use core::sim::PadState;
use gilrs::Button;
use std::path::{Path, PathBuf};
use ui::menu::MenuInput;
use ui::shell_ps2::galactic::{GcScreen, GcUiCommand};
use ui::shell_ps2::{Page, ShellCommand, ShellMenus};

fn touch(button: Button) -> u32 {
    let held = quest_presentation::menu_buttons(|b| b == button);
    assert_eq!(game::kbm::menu_edges(held, held, 0, false), 0);
    game::kbm::menu_edges(held, 0, 0, false)
}

fn step(menus: &mut ShellMenus, edges: u32) -> Option<ShellCommand> {
    let input = MenuInput {
        up: edges & 1 != 0,
        down: edges & 2 != 0,
        left: edges & 4 != 0,
        right: edges & 8 != 0,
        confirm: edges & 16 != 0,
        back: edges & 32 != 0,
    };
    if menus.page == Page::GalacticConquest {
        menus.step_galactic_with_extra(input, edges & 64 != 0, gc_extra_input(edges))
    } else {
        menus.step(input, edges & 64 != 0, 0.1)
    }
}

fn open_gc(menus: &mut ShellMenus) {
    step(menus, touch(Button::Start));
    step(menus, touch(Button::South));
    assert_eq!(menus.page, Page::Singleplayer);
    step(menus, input::stick_arms(0.0, -1.0, 0));
    assert_eq!(
        step(menus, touch(Button::South)),
        Some(ShellCommand::OpenGalacticConquest)
    );
}

fn load_slot(gc: &mut GcSession, menus: &mut ShellMenus, dir: &Path, id: &str) {
    open_gc(menus);
    gc.sync_ui(&mut menus.galactic);
    // Open saves from the last row of the scenario list.
    step(menus, input::stick_arms(0.0, 1.0, 0));
    let Some(ShellCommand::Galactic(open)) = step(menus, touch(Button::South)) else {
        panic!("cannot open saves");
    };
    gc.handle_command(open, &mut menus.galactic, dir, "Quest");
    assert_eq!(menus.galactic.screen, GcScreen::Saves);
    let index = menus
        .galactic
        .saves
        .iter()
        .position(|s| s.id == id)
        .unwrap();
    for _ in 0..index {
        step(menus, input::stick_arms(0.0, -1.0, 0));
    }
    step(menus, touch(Button::South));
    let Some(ShellCommand::Galactic(load)) = step(menus, touch(Button::South)) else {
        panic!("cannot confirm load");
    };
    gc.handle_command(load, &mut menus.galactic, dir, "Quest");
    assert_eq!(gc.save_id.as_deref(), Some(id));
}

#[test]
fn quest_gc_touch_shop_zoom_pause_and_pointer_are_independent() {
    let mut menus = ShellMenus::new(&|_, en| en.into());
    menus.set_galactic_available(true);
    open_gc(&mut menus);
    menus.galactic.set_screen(GcScreen::GalaxyOverview);
    menus.galactic.galaxy_zoom_out = false;
    step(&mut menus, touch(Button::LeftThumb));
    assert!(menus.galactic.galaxy_zoom_out);
    // The trigger belongs to the OpenXR panel ray, never to zoom.
    assert_eq!(touch(Button::RightTrigger2), 0);
    step(&mut menus, touch(Button::RightThumb));
    assert!(!menus.galactic.galaxy_zoom_out);
    step(&mut menus, touch(Button::North));
    assert_eq!(menus.galactic.screen, GcScreen::Purchase);
    step(&mut menus, touch(Button::East));
    assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
    step(&mut menus, touch(Button::Start));
    assert_eq!(menus.galactic.screen, GcScreen::GcPause);
    assert!(gc_extra_input(touch(Button::West)).end_turn);
}

fn start(job: &RoundJob) -> (BattleSetup, game::walk::WalkSim) {
    let script = job
        .campaign_index
        .map(|i| ui::campaign::RISE_OF_THE_EMPIRE[i].script);
    let layers = round_setup::mission_layers_for(
        &job.missions_dir,
        &job.name,
        &job.mode,
        Some(&job.row_armies),
        job.mission_era(),
        script,
    );
    let (mut scene, load) = game::assets::load_battle_scene_with_layers(
        &job.assets_dir.join(&job.name),
        &job.mode,
        &layers,
    )
    .unwrap();
    if let Some((path, Err(e))) = load.common {
        panic!("{}: {e}", path.display());
    }
    scene.kill_objects(&game::mission::scene_kills(
        &job.missions_dir,
        &job.name,
        &job.mode,
        Some([job.row_armies[0].as_str(), job.row_armies[1].as_str()]),
        job.mission_era(),
    ));
    let (setup, mut walk) = job.walk(&scene).unwrap();
    assert!(setup.mission.is_some());
    walk.step_tick(&[PadState::default()]);
    assert_eq!(walk.sim.tick, 1);
    println!(
        "started {} {} (GC={})",
        job.name,
        job.mode,
        setup.gc.is_some()
    );
    (setup, walk)
}

#[test]
#[ignore = "needs the player's Quest campaign pack and quest-galactic output"]
fn quest_gc_packed_round_trip() {
    let pack = PathBuf::from(std::env::var_os("OPENBF_QUEST_PACK").unwrap());
    let supplement = PathBuf::from(std::env::var_os("OPENBF_QUEST_GC").unwrap());
    let tmp = std::env::temp_dir().join(format!("quest_gc_{}", std::process::id()));
    std::fs::create_dir(&tmp).unwrap();
    let assets = tmp.join("assets_baked");
    let missions = tmp.join("missions");
    pak::select_archive(&pack, &["assets_baked", "missions"]).unwrap();
    assert!(pak::mount(&assets, "assets_baked") && pak::mount(&missions, "missions"));
    assert!(!galactic::is_baked(&assets));
    assert!(!galactic::mount_quest_supplement(&assets, &tmp).unwrap());
    std::fs::write(tmp.join("galaxy.ron"), "invalid").unwrap();
    assert!(galactic::mount_quest_supplement(&assets, &tmp).is_err());
    assert!(!galactic::is_baked(&assets));
    for _ in 0..2 {
        assert!(galactic::mount_quest_supplement(&assets, &supplement).unwrap());
        assert!(galactic::is_baked(&assets));
        for name in manifest::galactic::GC_SHELL_TEXTURES {
            assert!(
                game::shell_movie::shell_sheet_exists(&assets, name),
                "{name}"
            );
        }
    }
    game::assets::load_scene(&assets.join("bf2_gal1")).unwrap();
    let mut menus = FrontShell::menus(&assets);
    open_gc(&mut menus);
    let new_session = || GcSession::load_from_assets_with_data_dir(&assets, &tmp, false).unwrap();
    let mut gc = new_session();
    gc.seed_counter = 42;
    gc.sync_ui(&mut menus.galactic);
    assert_eq!(menus.galactic.scenarios.len(), 4);
    let dir = saves_dir(&tmp, "Quest");
    let Some(ShellCommand::Galactic(cmd)) = step(&mut menus, touch(Button::South)) else {
        panic!("scenario not selectable");
    };
    gc.handle_command(cmd, &mut menus.galactic, &dir, "Quest");
    assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
    let state = gc.state.as_ref().unwrap();
    let (to_body, site) = galactic::move_actions(state)
        .into_iter()
        .find_map(|action| match action {
            galactic::GcAction::Move {
                to,
                land: Some(site),
                ..
            } if !state.has_fleet(&to, 1 - state.active_side)
                && !state.galaxy.is_base_site(&site) =>
            {
                Some((to, site))
            }
            _ => None,
        })
        .expect("a first-turn ground battle");
    let cmd = GcUiCommand::MoveFleet {
        to_body,
        land_site: Some(site.clone()),
    };
    gc.handle_command(cmd, &mut menus.galactic, &dir, "Quest");
    assert_eq!(menus.galactic.screen, GcScreen::CardPick);
    let Some(ShellCommand::Galactic(pick)) = step(&mut menus, touch(Button::South)) else {
        panic!("card selection did not finish");
    };
    assert_eq!(
        gc.handle_command(pick, &mut menus.galactic, &dir, "Quest"),
        GcCommandResult::LaunchBattle
    );
    let battle = gc.next_battle().unwrap();
    let mut job = RoundJob {
        missions_dir: missions,
        assets_dir: assets.clone(),
        name: game::gc_battle::catalog_key_for_map(&assets, &battle.map),
        mode: "con".into(),
        row_armies: battle.era_sides.clone(),
        era: Some(battle.era_id.clone()),
        session: Default::default(),
        seed: 42,
        difficulty: Default::default(),
        net: None,
        campaign_index: None,
        gc_battle: Some(battle),
    };
    let (setup, mut walk) = start(&job);
    // As in sim_trace --no-human, let the bots decide the outcome.
    walk.sim.players.fill(None);
    for _ in 0..54_000 {
        walk.sim.step(&[PadState::default()]);
        if walk.sim.outcome.is_some() {
            break;
        }
    }
    let team = walk.sim.outcome.expect("battle finished");
    let winner = setup.gc.unwrap().gc_winner_for_team(team);
    println!(
        "battle tick {}, winner {winner}, site {site}",
        walk.sim.tick
    );
    gc.apply_battle_outcome(winner, &mut menus.galactic, &dir)
        .unwrap();
    assert_eq!(menus.galactic.screen, GcScreen::BattleResult);
    assert_eq!(
        menus.galactic.battle_result.as_ref().unwrap().winner_side,
        winner
    );
    let state = gc.state.as_ref().unwrap();
    assert_eq!(state.sites[&site].owner, galactic::SiteOwner::Side(winner));
    assert_eq!(state.log.last().unwrap().winner, winner);
    // Restart before Continue, when the autosave belongs to the AI.
    assert_eq!(
        &galactic::read_save(&dir.join("all_auto.gcs")).unwrap(),
        state
    );
    assert!(state.pending.is_none() && state.winner.is_none());
    assert_eq!(
        state.sides[state.active_side as usize].controller,
        galactic::SideController::Ai
    );
    let mut restarted = new_session();
    restarted.show_ai_turns = true;
    let mut restart_menus = FrontShell::menus(&assets);
    load_slot(&mut restarted, &mut restart_menus, &dir, "all_auto");
    assert!(restart_menus.galactic.replaying && !restart_menus.galactic.can_act);
    assert_eq!(restarted.shown_state(), Some(state));
    assert_eq!(
        step(&mut restart_menus, touch(Button::West)),
        Some(ShellCommand::Galactic(GcUiCommand::HurryReplay))
    );
    let Some(ShellCommand::Galactic(continue_cmd)) = step(&mut menus, touch(Button::South)) else {
        panic!("cannot leave the result screen");
    };
    gc.show_ai_turns = true;
    gc.handle_command(continue_cmd, &mut menus.galactic, &dir, "Quest");
    assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
    assert_eq!(restarted.state, gc.state);
    assert_eq!(
        gc.shown_state().unwrap().sites[&site].owner,
        galactic::SiteOwner::Side(winner)
    );
    drop(walk);
    // Pause and select Save As New. Supply the keyboard's result.
    step(&mut menus, touch(Button::Start));
    for _ in 0..3 {
        step(&mut menus, input::stick_arms(0.0, -1.0, 0));
    }
    let Some(ShellCommand::Galactic(GcUiCommand::NameSave { replace: None })) =
        step(&mut menus, touch(Button::South))
    else {
        panic!("cannot name a new save");
    };
    gc_save_name::save_named(&mut gc, &mut menus.galactic, &dir, "Quest", None, "Quest1").unwrap();
    assert_eq!(gc.save_id.as_deref(), Some("Quest1"));
    let disk = galactic::read_save(&dir.join("Quest1.gcs")).unwrap();
    assert_eq!(&disk, gc.state.as_ref().unwrap());
    // Quest1 already contains the completed AI move. If the AI queued a battle,
    // entering CardPick draws its card and advances the campaign RNG.
    // Advance uninterrupted play to the same decision before comparing.
    step(&mut menus, touch(Button::East));
    for (session, ui) in [
        (&mut gc, &mut menus.galactic),
        (&mut restarted, &mut restart_menus.galactic),
    ] {
        for _ in 0..200 {
            if !ui.replaying {
                break;
            }
            session.hurry_replay();
            session.tick_replay(ui, 0.0, &dir);
        }
        assert!(!ui.replaying);
    }
    let resumed_screen = menus.galactic.screen;
    assert_eq!(restart_menus.galactic.screen, resumed_screen);
    assert_eq!(restarted.state, gc.state);
    println!("all_auto matches Continue through {resumed_screen:?}");
    let mut menus = FrontShell::menus(&assets);
    let mut restored = new_session();
    load_slot(&mut restored, &mut menus, &dir, "Quest1");
    assert_eq!(menus.galactic.screen, resumed_screen);
    assert_eq!(restored.state, gc.state);
    println!("saved and reloaded Quest1");
    let mut menus = FrontShell::menus(&assets);
    step(&mut menus, touch(Button::Start));
    step(&mut menus, touch(Button::South));
    step(&mut menus, touch(Button::South));
    assert_eq!(menus.page, Page::AskTraining);
    step(&mut menus, input::stick_arms(0.0, -1.0, 0));
    step(&mut menus, touch(Button::South));
    assert_eq!(
        step(&mut menus, touch(Button::South)),
        Some(ShellCommand::StartCampaignNewGame)
    );
    job.gc_battle = None;
    job.campaign_index = Some(1);
    job.name = ui::campaign::RISE_OF_THE_EMPIRE[1].map.into();
    job.mode = "campaign".into();
    assert!(start(&job).0.gc.is_none());
    let mut menus = FrontShell::menus(&assets);
    step(&mut menus, touch(Button::Start));
    step(&mut menus, touch(Button::South));
    step(&mut menus, input::stick_arms(0.0, 1.0, 0));
    assert_eq!(
        step(&mut menus, touch(Button::South)),
        Some(ShellCommand::InstantAction)
    );
    job.campaign_index = None;
    job.name = "bf2_nab2".into();
    job.mode = "con".into();
    job.row_armies = ["rep".into(), "cis".into()];
    job.era = Some("cw".into());
    assert!(start(&job).0.gc.is_none());
    std::fs::remove_dir_all(tmp).unwrap();
}
