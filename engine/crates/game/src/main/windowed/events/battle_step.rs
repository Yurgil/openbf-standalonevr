//! Per-frame battle simulation stepping, audio/effects updates, round end, HUD models, and camera.

use super::{
    note_sounds, rain_splashes, record_round, spawn_model, start_take,
    stats_pages, walk_draws, App, DrawCmd, PadState, TickHook, TickState,
};
use super::super::hud_title;
use core::fmath::FloatExt;
use extensions::runtime::StereoView;
use render::Camera;

pub(super) struct BattleStepArgs<'a> {
    pub quest: &'a mut super::QuestFrame,
    pub round_end_can_advance: bool,
    pub battle_frozen: bool,
    pub dt: f32,
    pub elapsed: f32,
    pub edges: u32,
    pub seat_edges: &'a [u32],
    pub icons: ui::input_icons::Icons,
    pub band_aspect: Option<f32>,
    pub view_aspect: Option<f32>,
    pub keyboard_seat: usize,
    pub split_cells: &'a Option<Vec<game::split_layout::Cell>>,
    pub split_keyboard: bool,
    pub split_on: bool,
    pub popup_up: bool,
    pub pad: PadState,
    pub paused: bool,
    pub extra: Vec<DrawCmd>,
    pub skinned: Vec<render::SkinnedDrawCmd>,
    pub credits_handoff: bool,
    pub split_models: Vec<Option<ui::hud::HudModel>>,
    pub split_spawn_up: Vec<bool>,
    pub stereo_view: Option<StereoView>,
    pub view_away: Vec<bool>,
}

pub(super) struct BattleStepOut {
    pub camera: Camera,
    pub extra: Vec<DrawCmd>,
    pub skinned: Vec<render::SkinnedDrawCmd>,
    pub see: game::camera_collide::SeeThrough,
    pub hud: Option<ui::hud::HudModel>,
    pub spawn: Option<ui::spawn::SpawnModel>,
    pub credits_handoff: bool,
    pub split_models: Vec<Option<ui::hud::HudModel>>,
    pub split_spawn_up: Vec<bool>,
    pub stereo_view: Option<StereoView>,
    pub view_away: Vec<bool>,
}

impl App {
    pub(super) fn step_battle_sim(&mut self, args: BattleStepArgs<'_>) -> BattleStepOut {
        let BattleStepArgs {
            quest,
            round_end_can_advance,
            battle_frozen,
            dt,
            elapsed,
            edges,
            seat_edges,
            icons,
            band_aspect,
            view_aspect,
            keyboard_seat,
            split_cells,
            split_keyboard,
            split_on,
            popup_up,
            pad,
            paused,
            mut extra,
            mut skinned,
            mut credits_handoff,
            mut split_models,
            mut split_spawn_up,
            mut stereo_view,
            view_away,
        } = args;
        let see;
        let mut hud;
        let spawn;
        let camera = {
            let (walk, cube) = self.walk.as_mut().unwrap();
            let mut stuck_alarm = false;
            let mut look = PadState::default();
            // A LAN round steps on under its pause menu (issue #168).
            if !battle_frozen {
                // Each stepped tick's events are read in the hook,
                // once: a frame steps no tick (every other one at
                // 60 Hz), one or several, and `Sim::events` keeps
                // only the last tick's (card EVTK).
                // The world holds still under a popup; only the
                // voice and music frames below run on.
                let world_dt = if popup_up { 0.0 } else { dt };
                self.bolts.age(walk, world_dt);
                let aspect = self.renderer.as_ref().map_or(16.0 / 9.0, |r| {
                    let (w, h) = r.size();
                    w as f32 / h.max(1) as f32
                });
                if self.netplay.is_none() {
                    // The class screen's unlocks read the player's
                    // points as the feed has scored them (card SSELB,
                    // re-spawn-flow §4.3) and its career's costs
                    // (UNLK3). A LAN round gates every slot itself
                    // (`netplay::gate`).
                    let points = self.feed.stats(&walk.sim, walk.player).points;
                    // Split: the first player's points carried over a dropped
                    // controller, as the others' (`WalkSim::first_gate_points`).
                    let points = match split_on {
                        true => walk.first_gate_points(points),
                        false => points,
                    };
                    game::unlocks::set_player_gate(walk, points, &self.profile.career);
                    // Split: every further player's gate from their own seat profile
                    // (issue #194); nothing with one local player.
                    if split_on {
                        game::netplay::gate_locals(walk, Some(self.feed.round()));
                    }
                }
                // Station serving is observed for every sim tick, even when a
                // frame catches up several ticks before posing the scene.
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.step_stations(&walk.sim);
                }
                // Split: every player's pad, by slot (`SplitState::finish_pads`).
                let split_pads: Vec<PadState> = match self.split.as_ref() {
                    Some(s) if split_on => s.finish_pads(pad, walk),
                    _ => Vec::new(),
                };
                let pads_now: &[PadState] = if split_pads.is_empty() {
                    std::slice::from_ref(&pad)
                } else {
                    &split_pads
                };
                let mut st = TickState::new(walk, self.profile.career.medals, pad, aspect);
                // Split: each cell's aspect, for the foley's views (issue #194 B12).
                if let Some(cells) = split_cells.as_ref() {
                    st.view_aspects = cells
                        .iter()
                        .map(|c| c[2] as f32 / c[3].max(1) as f32)
                        .collect();
                }
                // Split: the first player's rumble goes to their own pad.
                let split_pad0 = self.split.as_ref().filter(|_| split_on).map(|s| {
                    let mut a = input::ActivePad::default();
                    a.id = s.seats.pad_of(0);
                    a
                });
                let split_feeds = &mut self.split_feeds;
                let split_rumble = &mut self.split_rumble;
                let split_pads_ids: Vec<Option<gilrs::GamepadId>> = match &self.split {
                    Some(s) if split_on => {
                        (0..walk.local_count()).map(|i| s.seats.pad_of(i)).collect()
                    }
                    _ => Vec::new(),
                };
                if split_on {
                    split_rumble.resize_with(walk.local_count() - 1, Default::default);
                }
                // Each player's own rumble settings, from their seat's profile.
                let split_rumble_cfg: Vec<(f32, bool)> = match &self.split {
                    Some(s) if split_on => (0..walk.local_count())
                        .map(|i| {
                            let p = super::split::seat_settings(
                                &self.profile,
                                &self.split_profiles,
                                &s.seats,
                                i,
                            );
                            (p.rumble_strength, p.rumble_on_fire)
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                let mut hook = TickHook {
                    gpu: self.gpu.as_mut(),
                    fx: &mut self.fx,
                    soldier_vis: self.soldier_vis.as_mut(),
                    deka_vis: &mut self.deka_vis,
                    bolts: &mut self.bolts,
                    audio: self.audio.as_mut(),
                    sounds: self.sounds.as_mut(),
                    foley: self.foley.as_mut(),
                    engines: &mut self.engines,
                    ambience: &self.ambience,
                    #[cfg(target_os = "android")]
                    tracking: quest.tracking,
                    blackbox: self.blackbox.as_mut(),
                    rumble_strength: self.profile.settings.rumble_strength,
                    rumble_on_fire: self.profile.settings.rumble_on_fire,
                    rumble_tick: &mut self.rumble_tick,
                    gilrs: self.gilrs.as_mut(),
                    active_pad: split_pad0.as_ref().unwrap_or(&self.active_pad),
                    rumble_effect: match self.split.as_mut().filter(|_| split_on) {
                        Some(s) => &mut s.inputs[0].rumble_effect,
                        None => &mut self.rumble_effect,
                    },
                    #[cfg(target_os = "android")]
                    xr: self.xr.as_deref().filter(|_| self.touch_armed),
                    #[cfg(target_os = "android")]
                    touch_fire_hands: quest.fire_hands,
                    #[cfg(target_os = "android")]
                    weapon_motion: &mut self.quest_view.weapon_motion,
                    matchlog: self.matchlog.as_mut(),
                    session_stats: self.session_stats.as_mut(),
                    frame_profile: self.frame_profile.as_mut(),
                    display_ext: self.display_ext.as_deref(),
                };
                let feed = &mut self.feed;
                match self.netplay.as_mut() {
                    Some(n) => {
                        let catching_up = n.catching_up();
                        if catching_up {
                            n.banner = Some((
                                format!("Catching up with the battle: tick {}", n.peer.next_tick()),
                                std::time::Instant::now(),
                            ));
                        }
                        // Every frame's pad joins the input clock's
                        // open tick: the mouse's motion and the
                        // presses are taken now, and a FIRE press's
                        // lag is the open input tick's share.
                        // Sim first (LAN §8b.1): the frame's whole
                        // wall time, so a late frame steps every
                        // bundle that came due before it draws.
                        // Split (issue #194 B20): every local's own pad, in the
                        // session's local order; one local keeps the frame as it was.
                        let local_pads: Vec<PadState> = if split_on {
                            game::local_seats::lan_pads(&n.peer, walk, &split_pads)
                        } else {
                            Vec::new()
                        };
                        let report = if local_pads.is_empty() {
                            n.view.frame(
                                &mut n.peer,
                                &mut n.link,
                                elapsed.fmin(1.0),
                                net::bundle::strip_tracked_inputs(pad),
                                walk,
                                Some(feed),
                                |w, _, f, muted| {
                                    if let Some(f) = f.filter(|_| !catching_up) {
                                        hook.tick(w, f, &mut st, true, u8::from(muted));
                                    }
                                },
                            )
                        } else {
                            n.view.frame_locals(
                                &mut n.peer,
                                &mut n.link,
                                elapsed.fmin(1.0),
                                &local_pads,
                                walk,
                                Some(feed),
                                |w, _, f, muted| {
                                    let Some(f) = f.filter(|_| !catching_up) else {
                                        return;
                                    };
                                    hook.tick(w, f, &mut st, true, muted);
                                    // Each further player's own feed reads their unit
                                    // for their messages; the round's one feed scored
                                    // every human (`netplay::score`), so nothing here
                                    // writes the sim. Their own pads rumble.
                                    for k in 1..w.local_count() {
                                        if w.is_suspended(k) {
                                            continue;
                                        }
                                        let unit = w.local_unit(k);
                                        if let Some(sf) = split_feeds.get_mut(k - 1) {
                                            sf.tick(&w.sim, unit);
                                        }
                                        if let Some(r) = split_rumble.get_mut(k - 1) {
                                            let cfg = split_rumble_cfg
                                                .get(k)
                                                .copied()
                                                .unwrap_or_default();
                                            r.tick(w, k, &mut hook, &split_pads_ids, cfg);
                                        }
                                    }
                                    super::split::note_split_medals(
                                        w,
                                        f,
                                        &mut st.medals_seen,
                                        split_feeds,
                                        &mut st.views_seen,
                                    );
                                },
                            )
                        };
                        // The LAN input clock owns the press from here, even
                        // if it did not close a tick yet. Waiting and catch-up
                        // frames may not have sampled the pad at all.
                        #[cfg(target_os = "android")]
                        if report.sampled_input {
                            self.touch_orders.consumed(pad.buttons);
                            self.touch_hero.consumed(pad.buttons);
                        }
                        if let Some(at) = report.corrected {
                            // The host's game was replaced by its
                            // replay (LAN §4.7): the prediction and
                            // the render blend started over in the
                            // view; the drawn bolts were the old
                            // game's.
                            self.bolts.clear();
                            println!("lan: the game was corrected from the check at tick {at}");
                        }
                        // Split: the keyboard player's own pad gives back their
                        // mouse look (as offline below).
                        let fed = match self.split.as_ref() {
                            Some(s) if split_on => {
                                super::split::keyboard_pad(s.seats.keyboard_player(), &s.pads, pad)
                            }
                            _ => pad,
                        };
                        self.kbm.consumed(&fed, 1);
                        walk.blend.consumed(1);
                        n.update_meter(Some(walk), report.ticks);
                        if let Some(bb) = self.blackbox.as_mut() {
                            bb.net(walk.sim.tick, &n.meter);
                        }
                        // Own shot feedback from the prediction, at once: every
                        // local player's of this machine (issue #194 B20), each
                        // muted in the confirmed bundle's sounds (`hook.tick`).
                        let mut shots = n.view.shots().to_vec();
                        for k in 1..walk.local_count() {
                            if !walk.is_suspended(k) {
                                shots
                                    .extend_from_slice(n.view.shots_of_slot(walk.local_slot_of(k)));
                            }
                        }
                        let shots = &shots[..];
                        if !shots.is_empty() {
                            if let (Some(psim), Some(audio), Some(sl)) = (
                                n.view.predictor.sim(),
                                self.audio.as_mut(),
                                self.sounds.as_mut(),
                            ) {
                                let events: Vec<core::sim::Event> = shots
                                    .iter()
                                    .map(|s| core::sim::Event::Shot {
                                        unit: s.unit,
                                        weapon_class: s.weapon_class,
                                        origin: s.origin,
                                        dir: s.dir,
                                        trigger: None,
                                    })
                                    .collect();
                                let mut asks = Vec::new();
                                game::event_sounds::weapon_asks_of(psim, &events, |a| asks.push(a));
                                let listener = game::event_sounds::listeners(walk);
                                #[cfg(target_os = "android")]
                                let listener =
                                    if self.xr.is_some() && walk.local_count() == 1 {
                                        super::super::quest_view::listener(walk, quest.tracking)
                                    } else {
                                        listener
                                    };
                                sl.play_weapon_voices(audio, &asks, &listener);
                            }
                            if let Some(vis) = self.soldier_vis.as_mut() {
                                for s in shots {
                                    let wc = s.weapon_class as usize;
                                    if !walk.sim.is_item_gun(wc) {
                                        vis.predicted_shot(
                                            s.unit.index,
                                            s.unit.gen,
                                            walk.sim.tick,
                                            wc,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    None if popup_up => {}
                    None => {
                        let ticks = walk.advance_while(dt, pads_now, |walk| {
                            hook.tick(walk, feed, &mut st, false, 0);
                            // Split: the other players' feeds read their own unit for
                            // their messages, and the positive points each returns feed
                            // that player's medal career (as `heroes::tick` does the
                            // first's; issue #194). The round's scores stay `feed`'s.
                            for k in 1..walk.local_count() {
                                if let (Some(f), false) =
                                    (split_feeds.get_mut(k - 1), walk.is_suspended(k))
                                {
                                    let unit = walk.local_unit(k);
                                    let points = f.tick(&walk.sim, unit);
                                    walk.sim.score_medal_points(unit, points);
                                }
                                // Each seated player's own pad rumbles for their unit.
                                if let Some(r) = split_rumble.get_mut(k - 1) {
                                    if !walk.is_suspended(k) {
                                        let cfg =
                                            split_rumble_cfg.get(k).copied().unwrap_or_default();
                                        r.tick(walk, k, &mut hook, &split_pads_ids, cfg);
                                    }
                                }
                            }
                            // Every view's medal lines, after all the points are in:
                            // a later player's medal reaches the earlier views this
                            // tick (issue #194 B4).
                            if walk.local_count() > 1 {
                                super::split::note_split_medals(
                                    walk,
                                    feed,
                                    &mut st.medals_seen,
                                    split_feeds,
                                    &mut st.views_seen,
                                );
                            }
                            !walk.campaign.as_ref().is_some_and(|c| c.has_movies())
                        });
                        // The keyboard player's own pad gives back their mouse look.
                        let fed = match self.split.as_ref() {
                            Some(s) if split_on => {
                                super::split::keyboard_pad(s.seats.keyboard_player(), &s.pads, pad)
                            }
                            _ => pad,
                        };
                        self.kbm.consumed(&fed, ticks);
                        walk.blend.consumed(ticks);
                        #[cfg(target_os = "android")]
                        {
                            self.quest_view.consumed(ticks);
                            if ticks != 0 {
                                self.touch_orders.consumed(pad.buttons);
                                self.touch_hero.consumed(pad.buttons);
                            }
                        }
                        if let Some(ext) = self.display_ext.as_mut() {
                            ext.on_sim_ticks_consumed(ticks);
                        }
                    }
                }
                stuck_alarm |= st.stuck_alarm;
                if walk.flush_career_progress(&mut self.profile) {
                    if let Err(e) = self.profile.save() {
                        eprintln!("profile autosave failed: {e:#}");
                    }
                }
                // A LAN round's further players flush into their own lent profiles even
                // on one view (issue #194 B20).
                if split_on || (self.netplay.is_some() && walk.local_count() > 1) {
                    let seats = super::split::round_seat_numbers(
                        self.split.as_ref(),
                        self.netplay.as_ref(),
                        self.split_party.as_ref(),
                        walk,
                    );
                    super::career::flush_split_careers(&mut self.split_profiles, walk, &seats);
                }
                if let Some(c) = walk.campaign.as_mut() {
                    for msg in c.take_messages() {
                        let text = feed.localize_or_raw(&msg);
                        feed.say(text, ui::hud::message_color::YELLOW, walk.sim.tick);
                    }
                    let _ = c.take_sounds();
                    let calls = c.take_music();
                    if let Some(m) = walk.music.as_mut() {
                        m.script_calls.extend(calls);
                    }
                }
                let my_team = walk.player_team();
                if let Some(events) = walk.world_events.as_mut() {
                    for msg in events.take_messages(my_team) {
                        let text = feed.localize_or_raw(&msg);
                        feed.say(text, ui::hud::message_color::YELLOW, walk.sim.tick);
                    }
                }
                look = if popup_up || (split_on && !split_keyboard) {
                    self.kbm.clear_look();
                    PadState::default()
                } else if split_on && keyboard_seat != 0 {
                    // The mouse is a later player's: their pad took its look.
                    PadState::default()
                } else {
                    self.kbm.look()
                };
                // A controller's preview is its held stick (the
                // next tick's turn, `Sim::look_preview`).
                if !popup_up && !look.has_look() && !look.mouse_aim() {
                    look = PadState {
                        mx: 0,
                        my: 0,
                        ..pad
                    };
                }
                if let Some(p) = self.frame_profile.as_mut() {
                    p.lap("sim_ms");
                }
                self.fx
                    .advance_frame(self.soldier_vis.as_mut(), walk, &look, world_dt);
                if let Some(w) = self.weather.as_mut() {
                    w.update(world_dt);
                    rain_splashes(
                        w,
                        &mut self.fx,
                        walk,
                        aspect,
                        split_cells.as_deref(),
                        world_dt,
                    );
                }
                if let (Some(audio), Some(sl)) = (self.audio.as_mut(), self.sounds.as_mut()) {
                    // The commander: this frame's requests join the
                    // voice queue, and an idle voice starts its head.
                    // A squad answer plays the take drawn for it,
                    // at its unit.
                    // Every awake local player's ears; the voice follows the first
                    // awake one (issue #194 B12; `first_awake_unit` is the walk's own
                    // player with one local player, and `None` while everyone is away:
                    // the voice keeps its last side). OpenBF VR: the headset's ears.
                    let ears = self
                        .display_ext
                        .as_ref()
                        .filter(|_| self.netplay.is_none() && walk.local_count() == 1)
                        .and_then(|ext| ext.stereo_view(&super::xr::sim_view(walk)))
                        .map(|view| super::xr::listener(&view))
                        .unwrap_or_else(|| game::event_sounds::listeners(walk));
                    let voice_unit = walk.first_awake_unit();
                    #[cfg(target_os = "android")]
                    let ears = if self.xr.is_some() && walk.local_count() == 1 {
                        super::super::quest_view::listener(walk, quest.tracking)
                    } else {
                        ears
                    };
                    if let Some(v) = walk.voice.as_mut() {
                        let tick = walk.sim.tick;
                        // The units' combat calls through the
                        // bank's gates join the queue first.
                        v.gate_calls(sl, &ears);
                        // A sample-bank unit line that passed the
                        // gates: a 3-D one-shot at its speaker, on
                        // no voice slot.
                        for line in std::mem::take(&mut v.shots) {
                            let (Some(take), Some(at)) = (line.take, line.at) else {
                                continue;
                            };
                            let at = if line.mode_3d { at } else { ears.pos };
                            let take = usize::from(take);
                            if sl.play_take(audio, &line.name, take, at, &ears).is_some() {
                                if let Some(bb) = self.blackbox.as_mut() {
                                    bb.voice(tick, &line.name);
                                }
                            }
                        }
                        for name in v.gate_script_sounds(sl) {
                            sl.play_voice(audio, &name);
                        }
                        v.frame(&walk.sim, voice_unit, dt, |line| {
                            let played = match (line.take, line.at) {
                                (Some(take), Some(at)) => sl.play_take(
                                    audio,
                                    &line.name,
                                    usize::from(take),
                                    if line.mode_3d { at } else { ears.pos },
                                    &ears,
                                ),
                                _ => sl.play_voice(audio, &line.name),
                            };
                            // The black box's row is what played, not what was asked.
                            if played.is_some() {
                                if let Some(bb) = self.blackbox.as_mut() {
                                    bb.voice(tick, &line.name);
                                }
                            }
                            played
                        });
                    }
                    if let Some(bb) = self.blackbox.as_mut() {
                        note_sounds(bb, Some(sl), walk.sim.tick);
                    }
                }
                // The music: the script's Musics by the
                // reinforcements, one streamed take at a time. The
                // frame runs with or without a sound device (card
                // MUSV: the dev log is the window's referee); only
                // the voice needs one.
                // Split: the music follows the first local player who is not away
                // (issue #194 B12); the walk's own player with one local player. With
                // everyone away (`None`) it keeps the last side heard.
                let music_unit = walk.first_awake_unit();
                if let (Some(m), Some(sl)) = (walk.music.as_mut(), self.sounds.as_ref()) {
                    if !m.bound() {
                        let missing = m.bind(sl);
                        if !missing.is_empty() {
                            eprintln!("music: not in the bank: {missing:?}");
                        }
                    }
                    let missing = m.apply_script(sl);
                    if !missing.is_empty() {
                        eprintln!("music: not in the bank: {missing:?}");
                    }
                    let db = game::sounds::level_db;
                    let tickets = [0, 1].map(|t| walk.sim.battle.teams[t].tickets());
                    for c in m.frame(&walk.sim, music_unit, dt) {
                        if game::dev::on() {
                            eprintln!("{}", m.log_line(&c, tickets));
                        }
                        self.music_voice = match (c, self.audio.as_mut()) {
                            (core::music::Change::Started { music, take }, Some(audio)) => {
                                start_take(audio, m, music, take, db(0.0))
                            }
                            _ => None,
                        };
                    }
                    if let (Some(v), Some((_, level))) = (self.music_voice.as_mut(), m.level()) {
                        v.set_volume(db(level), dt);
                    }
                }
            }
            // The black box: this frame's time, and a snapshot when
            // F9 was pressed or the stuck alarm fired — written on its
            // own thread. F9 reports the outcome above the menus.
            if let Some(bb) = self.blackbox.as_mut() {
                if let Some(saved) = bb.poll_hotkey_write() {
                    self.snapshot_notice = Some((saved, std::time::Instant::now()));
                }
                let size = self.renderer.as_ref().map_or((0, 0), |r| r.size());
                bb.frame(dt, [size.0, size.1]);
                let reason = if std::mem::take(&mut self.snapshot_requested) {
                    Some("hotkey")
                } else {
                    stuck_alarm.then_some("stuck")
                };
                if let Some(reason) = reason {
                    bb.write(reason, Some(walk), false);
                    if reason == "stuck" {
                        self.feed.say(
                            format!(
                                "snapshot saved ({reason}, {:.1} s)",
                                walk.sim.tick as f32 * core::TICK_DT
                            ),
                            ui::hud::message_color::YELLOW,
                            walk.sim.tick,
                        );
                    }
                }
            }
            if let Some(p) = self.frame_profile.as_mut() {
                p.lap("update_ms");
            }
            // From here to the draw lists' end the walk holds the
            // pose blended between its last two ticks (card RINT):
            // the camera, units and vehicles drawn at the display's
            // rate. Restored below, before anything else reads it.
            match self.netplay.as_mut() {
                // Issue #168: the look over every pending input, then
                // the predicted local pose (`netplay::view`).
                Some(n) => n.view.draw_in(walk),
                None => game::render_blend::blend_in_looking(walk, &look),
            }
            if !self.paused && self.netplay.is_none() && !split_on && super::xr::live_view(walk) {
                stereo_view = self
                    .display_ext
                    .as_ref()
                    .and_then(|ext| ext.stereo_view(&super::xr::sim_view(walk)));
            }
            let pending = walk
                .class_picker
                .as_mut()
                .map(|p| std::mem::take(&mut p.pending_assets))
                .unwrap_or_default();
            for request in pending {
                self.feed.extend_class_names(walk);
                if let Some(bb) = self.blackbox.as_mut() {
                    bb.extend_class_names(walk);
                }
                if let Some(log) = self.matchlog.as_mut() {
                    log.extend_class_names(walk);
                }
                if let Some(picker) = walk.class_picker.as_ref() {
                    self.fx.extend_test_classes(
                        &self.assets_dir,
                        &picker.scene.dir,
                        request.game,
                        walk,
                    );
                }
                if let (Some(r), Some(scene)) = (
                    self.renderer.as_mut(),
                    walk.class_picker.as_ref().map(|p| &p.scene),
                ) {
                    if let Some(vis) = self.soldier_vis.as_mut() {
                        vis.append_test_class(r, &self.assets_dir, walk, &request);
                    }
                    let lit_chunks = self.vehicle_vis.load_chunks(
                        r,
                        scene,
                        &self.assets_dir,
                        &self.fx.chunk_models(),
                    );
                    self.fx.set_lit_chunks(lit_chunks);
                    self.deka_vis
                        .append_test_class(r, scene, &self.assets_dir, walk, &request);
                }
            }
            walk_draws(*cube, walk, &mut extra, self.soldier_vis.as_ref());
            // The props and vehicles in the camera's way are drawn
            // see-through (`game::camera_collide`).
            see = walk.camera_see_through();
            let soldier_camera = walk.camera();
            if let Some(r) = self.renderer.as_mut() {
                r.set_look(&game::graphics_tier::look_for(
                    &self.profile.settings,
                    self.tiers.down,
                ));
                self.vehicle_vis
                    .set_tick_share(game::render_blend::share(walk));
                super::split::set_ctf_viewer(&mut self.vehicle_vis, walk);
                self.vehicle_vis.set_flag_ribcage(
                    walk.sim
                        .ctf
                        .as_ref()
                        .and(self.soldier_vis.as_ref())
                        .map(|v| v.flag_ribcage_frames(walk)),
                );
                extra.extend(self.vehicle_vis.draws(r, &walk.sim, &see.vehicles));
                extra.extend(self.vehicle_vis.campaign_flags(walk));
                extra.extend(self.vehicle_vis.chunk_draws(self.fx.lit_chunk_poses()));
                self.deka_vis.eye =
                    Some(stereo_view.map_or_else(|| walk.camera().position, |v| v.camera.position));
                extra.extend(self.deka_vis.draws(r, &walk.sim));
            }
            self.frames += 1;
            if self.frames.is_multiple_of(10) {
                if let Some(w) = &self.window {
                    w.set_title(&hud_title(walk));
                }
            }
            // The end of the round (issue #33): its camera shot and
            // banner, then BF2's stats pages (issue #50), made once
            // the banner is down; when they are left, the next
            // playlist map or the shell.
            if walk.sim.outcome.is_some() && round_end_can_advance {
                // Split: each player's pages follow their own pad (issue #194 B9); the
                // first player's shared round end takes P1's own presses, not any pad's.
                let seat_pads: Vec<ui::stats::Pad> = seat_edges
                    .iter()
                    .map(|&e| super::split::stats_pad(e))
                    .collect();
                let pad = match seat_pads.first() {
                    Some(&p0) if split_on => p0,
                    _ => super::split::stats_pad(edges),
                };
                let pad = super::xr::stats_pointer(
                    pad,
                    walk,
                    self.display_ext.as_deref().filter(|_| !split_on),
                    self.renderer.as_ref(),
                    self.hud_view.as_ref(),
                    &mut self.shell_pointer,
                );
                // Any player may skip the end movie.
                let skip = seat_pads
                    .iter()
                    .chain(std::iter::once(&pad))
                    .any(|p| p.cross || p.triangle);
                let music_secs = walk.music.as_ref().and_then(|m| {
                    let team = walk.sim.units.get(walk.player.index as usize)?.team;
                    m.end_music_secs(usize::from(team), walk.sim.outcome?)
                });
                let credits_after_outro = self.netplay.is_none()
                    && self.active_campaign == Some(ui::campaign::RISE_OF_THE_EMPIRE.len() - 1)
                    && walk.sim.outcome == Some(0);
                let (mut done, mut cue) =
                    walk.follow_round_end(dt, pad, music_secs, !credits_after_outro);
                let first_away = split_on && walk.is_suspended(0);
                if let (true, Some(r), Some(split)) =
                    (split_on, walk.round_end.as_mut(), self.split.as_mut())
                {
                    let n = split.stats.len().min(seat_pads.len());
                    if n > 1 {
                        let views =
                            r.step_views(&seat_pads[1..n], &mut split.stats[1..n], first_away);
                        cue = cue.or(views);
                        done |= r.done();
                    }
                }
                if let (Some(cue), Some(sounds)) = (cue, self.sounds.as_mut()) {
                    sounds.play_2d(self.audio.as_mut(), cue.name());
                }
                if let Some(r) = walk.round_end.as_mut() {
                    let frame = game::round_end::step_end_movie(
                        r,
                        self.front.as_mut().and_then(|f| f.movie.as_mut()),
                        self.audio.as_mut(),
                        &mut self.end_movie_voice,
                        self.profile.settings.dialogue_volume,
                        dt,
                        skip,
                    );
                    if let (Some((rgba, w, h)), Some(v)) = (frame, self.hud_view.as_mut()) {
                        v.set_movie_frame(rgba, w, h);
                    }
                    done |= r.done();
                }
                credits_handoff = done && credits_after_outro;
                if done && self.netplay.is_some() {
                    // A LAN round: the lobby's ready check (issue #168).
                    self.net_round_over = true;
                } else if done {
                    self.quit_clicked = true;
                    self.round_over = true;
                }
                if walk.round_end.as_ref().is_some_and(|r| r.wants_stats()) {
                    let pages = stats_pages(walk, &self.feed, &self.profile.career);
                    let players = walk.local_count();
                    if let Some(r) = walk.round_end.as_mut() {
                        r.stats = Some(pages);
                        // Split: the stats end once every player has left their own
                        // pages, not on the first Done (issue #194).
                        if split_on {
                            r.hold_for_players(players);
                        }
                    }
                    // Split: every further player's own pages (issue #194 B9).
                    if let (true, Some(split)) = (split_on, self.split.as_mut()) {
                        split.stats = vec![None; players];
                    }
                }
                // Split, pages up: make any further player's that are missing (made
                // now, or that player was away and is back) (issue #194 B9).
                if let (true, Some(split), true) = (
                    split_on,
                    self.split.as_mut(),
                    walk.round_end
                        .as_ref()
                        .is_some_and(|r| r.stats.is_some() && !r.done()),
                ) {
                    let seats: Vec<usize> = (0..walk.local_count())
                        .map(|k| split.seats.seat_number(k))
                        .collect();
                    super::split::fill_split_stats_pages(
                        walk,
                        &self.split_feeds,
                        &self.split_profiles,
                        &seats,
                        &mut split.stats,
                    );
                }
            }
            if walk.sim.outcome.is_some() && !self.outcome_reported {
                self.outcome_reported = true;
                if let Some(n) = self.netplay.as_mut() {
                    n.peer.remember_guest_medals(walk);
                    n.round_decided();
                } else if let Some(sounds) = self.sounds.as_mut() {
                    // The held world stops updating its loop voices.
                    sounds.stop_loops();
                }
                println!("{}", hud_title(walk));
                #[cfg(target_os = "android")]
                game::android_log(&format!("Round ended: {}", hud_title(walk)));
            }
            #[cfg(target_os = "android")]
            if !self.android_spawn_logged
                && walk.sim.unit(walk.player).is_some_and(|u| u.alive)
            {
                self.android_spawn_logged = true;
                game::android_log(&format!("Player spawned at tick {}", walk.sim.tick));
            }
            if walk.sim.outcome.is_some() && !self.round_recorded {
                self.round_recorded = true;
                record_round(&mut self.profile, walk, self.feed.battle_stats());
                let seats = super::split::round_seat_numbers(
                    self.split.as_ref(),
                    self.netplay.as_ref(),
                    self.split_party.as_ref(),
                    walk,
                );
                super::career::record_split_rounds(
                    &mut self.split_profiles,
                    walk,
                    &self.split_feeds,
                    &seats,
                );
                // A LAN round: the next round seats each further player on their
                // profile as this one left it (issue #194 B20).
                if let Some(n) = self.netplay.as_mut() {
                    n.refresh_local_profiles(&self.split_profiles);
                }
            }
            // The tick hook above has read the events; the model
            // carries the new lines to the HUD's message box.
            let hud_aspect = band_aspect.unwrap_or_else(|| {
                self.renderer.as_ref().map_or(16.0 / 9.0, |r| {
                    let (w, h) = r.size();
                    w as f32 / h.max(1) as f32
                })
            });
            #[cfg(target_os = "android")]
            let hero_prompt = self.xr.is_some().then_some(super::super::touch_hero::PROMPT);
            #[cfg(not(target_os = "android"))]
            let hero_prompt = None;
            // A suspended first player's handle may name a bot: no HUD model reads it.
            hud = Some(if view_away.first().copied().unwrap_or(false) {
                ui::hud::HudModel::default()
            } else {
                let stereo_cam = stereo_view.as_ref().map(|v| (&v.camera, v.aspect));
                super::super::battle::hud_model_impl(
                    walk,
                    &mut self.feed,
                    hud_aspect,
                    stereo_cam,
                    hero_prompt,
                )
            });
            if split_on {
                let feeds = &mut self.split_feeds;
                split_models.push(
                    hud.clone()
                        .filter(|_| !view_away.first().copied().unwrap_or(false)),
                );
                split_spawn_up.push(false);
                let stats = self.split.as_ref().map(|s| &s.stats[..]);
                for (model, spawn_up) in super::split::further_view_models(
                    walk,
                    feeds,
                    &view_away,
                    hud_aspect,
                    stats.unwrap_or(&[]),
                ) {
                    split_models.push(model);
                    split_spawn_up.push(spawn_up);
                }
            }
            #[cfg(target_os = "android")]
            if let Some(model) = hud.as_mut().filter(|m| {
                self.touch_battle_map.open()
                    && !self.paused
                    && !popup_up
                    && m.popup.is_none()
                    && m.spawn.is_none()
                    && walk.sim.outcome.is_none()
                    && walk.sim.unit(walk.player).is_some_and(|unit| unit.alive)
            }) {
                if let Some(source) = &walk.minimap {
                    let map = model.map.take().unwrap_or_else(|| source.model(walk));
                    model.map = Some(game::minimap::battle_view(walk, map));
                    model.reticle = None;
                }
            }
            // Issue #182: the teammate view's hint names the device in use.
            if let Some(sp) = hud.as_mut().and_then(|m| m.spectate.as_mut()) {
                if !sp.hint.is_empty() {
                    if let game::input_icons::Device::Pad(family) = self.icon_device.device() {
                        use input::PadFamily as F;
                        let xbox = matches!(family, F::XboxOriginal | F::XboxOne);
                        let set = self.icon_device.set(self.profile.settings.input_icons);
                        sp.hint = game::input_icons::spectate_pad_hint(
                            set,
                            &self.profile.settings.controller_bindings,
                        )
                        .unwrap_or_else(|| super::super::battle::pad_spectate_hint(xbox).to_owned());
                    }
                }
            }
            // The capture icon is off under the pause menu, as the
            // PS2's (card CPBAR, re-capture-display 3.4).
            if let Some(m) = hud.as_mut().filter(|_| paused) {
                m.capture = None;
            }
            for m in split_models.iter_mut().flatten().filter(|_| paused) {
                m.capture = None;
            }
            // Spawn screen while dead: the post and class it shows
            // are the sim's (card SPSEL), moved by the pad bits.
            spawn = spawn_model(walk, &self.feed).map(|s| ui::spawn::SpawnModel { icons, ..s });
            if let Some(up) = split_spawn_up.first_mut() {
                *up = spawn.is_some();
            }
            let base_camera = walk.camera();
            #[cfg(target_os = "android")]
            let mut center_camera = None;
            #[cfg(not(target_os = "android"))]
            let center_camera: Option<render::Camera> = None;
            #[cfg(target_os = "android")]
            {
                let stereo = self.profile.settings.quest_stereo
                    && self.touch.focused != 0
                    && !self.paused
                    && walk.sim.outcome.is_none()
                    && spawn.is_none()
                    && walk.sim.unit(walk.player).is_some_and(|unit| unit.alive);
                let tracking = if stereo {
                    quest.tracking
                        .or_else(|| self.quest_view.tracking(quest.xr_frame.as_ref(), true))
                } else {
                    self.quest_view.tracking(None, false)
                };
                if let Some(tracking) = tracking {
                    // The campaign can open a popup during this frame's tick.
                    let campaign_popup_visible =
                        hud.as_ref().is_some_and(|model| model.popup.is_some());
                    let grips = tracking.grips(quest.hands);
                    if walk.sim.tracks_infantry(walk.player) {
                        let enabled = walk.sim.tracked_infantry.unwrap().trigger_enabled;
                        let input = super::super::quest_view::infantry(
                            walk,
                            self.soldier_vis.as_ref(),
                            Some(tracking),
                            quest.hands,
                            grips,
                        )
                        .map(|(mut input, _)| {
                            input.trigger_enabled = enabled;
                            self.quest_view.support_grip.apply(
                                walk,
                                &mut input,
                                grips[1].map(|grip| grip.w_axis.truncate()),
                            );
                            self.quest_view.weapon_motion.apply(&walk.sim, &mut input);
                            input
                        });
                        walk.sim.tracked_infantry = input;
                    } else {
                        self.quest_view.support_grip.invalidate();
                    }
                    let tracked = walk.sim.tracks_infantry(walk.player);
                    let infantry = tracked.then_some(&**walk);
                    let (center, views, head_yaw) =
                        self.quest_view.eyes(tracking, &base_camera, infantry, walk.zoom_s);
                    if let Some(map) = hud.as_mut().and_then(|model| model.map.as_mut()) {
                        map.set_minimap_camera_yaw(head_yaw);
                    }
                    let infantry_view = walk.sim.unit(walk.player)
                        .is_some_and(|unit| unit.first_person_view());
                    let peripheral_view = infantry_view
                        || walk.sim.unit(walk.player).is_some_and(|unit| {
                            unit
                                .mount
                                .and_then(|mount| walk.sim.vehicle(mount.vehicle))
                                .is_some_and(|vehicle| {
                                    vehicle.kind == core::vehicle::VehicleKind::Flyer
                                })
                    });
                    if !campaign_popup_visible && self.campaign_map.is_none() {
                        // The visor layout depends on the seat. World markers
                        // always use the actual eye projections, including the
                        // third-person chase camera and stationary turrets.
                        if peripheral_view
                            && walk.sim.controlled_droid(walk.player).is_none()
                            && walk.sim.controlled_guided(walk.player).is_none()
                        {
                            let [_, _, width, height] = views[0].rect;
                            quest.peripheral_size = Some([width, height]);
                        }
                        if self.hud_view.is_some()
                            && !self.cheats.hud_hidden
                            && !quest.touch_hud_hidden
                            && !hud
                                .as_ref()
                                .and_then(|m| m.map.as_ref())
                                .is_some_and(|m| m.view == ui::hud_map::MapView::Battle)
                        {
                            let markers = views.each_ref().map(|eye| {
                                super::super::battle::stereo_markers(walk, &self.feed, eye)
                            });
                            if let Some(lock) =
                                hud.as_mut().and_then(|model| model.lock.as_mut())
                            {
                                lock.on_screen = markers.iter().any(|eye| {
                                    eye.lock.as_ref().is_some_and(|lock| lock.on_screen)
                                });
                            }
                            quest.eye_markers = Some(markers);
                            quest.first_person = infantry_view && quest.peripheral_size.is_some();
                        }
                    }
                    quest.eyes = Some(views);
                    if !campaign_popup_visible
                        && self.hud_view.is_some()
                        && !self.cheats.hud_hidden
                        && !quest.touch_hud_hidden
                        && hud.as_ref().is_some_and(|model| model.reticle.is_some())
                        && walk.sim.controlled_droid(walk.player).is_none()
                        && walk.sim.controlled_guided(walk.player).is_none()
                    {
                        // Both queries use the aim pose blended for this draw.
                        quest.aim = walk.sim.unit(walk.player).and_then(|unit| {
                            if unit.mount.is_some() {
                                walk.sim.seat_reticle_hit(walk.player)
                            } else if quest.first_person {
                                walk.sim.infantry_sight_point(walk.player)
                            } else if !unit.first_person && !unit.eye_view() {
                                Some(walk.sim.aim_hit(walk.player.index as usize))
                            } else {
                                None
                            }
                        });
                    }
                    if tracked {
                        quest.grips = Some(grips);
                        // Channel 0 is the weapon in the right hand.
                        if !campaign_popup_visible {
                            quest.magazine = walk.sim.unit(walk.player).and_then(|unit| {
                                let class = walk.sim.weapon_classes.get(unit.weapon_class)?;
                                (!class.infinite_ammo())
                                    .then_some((unit.weapon.clip, class.rounds_per_clip))
                            });
                        }
                    }
                    // A popup uses the standard panel. Keep its fixed reticle
                    // hidden even if the weapon pose is lost while it is up.
                    if tracked || quest.first_person || campaign_popup_visible {
                        if let Some(model) = hud.as_mut() {
                            if !quest.first_person || quest.aim.is_none() {
                                model.reticle = None;
                            }
                            if campaign_popup_visible {
                                model.scope = None;
                            }
                        }
                    }
                    center_camera = Some(center);
                }
            }
            if let Some(vis) = self.soldier_vis.as_mut() {
                if let Some(views) = quest.eyes.as_ref() {
                    vis.prepare_quest_stereo_view(walk, views);
                } else if let Some(view) = stereo_view {
                    super::xr::prepare_soldiers(&view, walk, vis);
                } else {
                    let aspect = view_aspect.unwrap_or_else(|| {
                        self.renderer.as_ref().map_or(16.0 / 9.0, |r| {
                            let (w, h) = r.size();
                            w as f32 / h.max(1) as f32
                        })
                    });
                    vis.prepare_view(walk, &soldier_camera, aspect);
                }
                skinned = vis.draws(walk);
                extra.extend(vis.weapon_draws(walk));
                if let Some(r) = self.renderer.as_mut() {
                    extra.extend(vis.cloth_draws(r, walk));
                }
            }
            let mut camera =
                center_camera.unwrap_or_else(|| self.fx.shake.apply(base_camera));
            if let Some(aspect) = view_aspect {
                camera.fov_y = game::split_layout::fit_fov_y(camera.fov_y, aspect);
            }
            let camera = stereo_view.map_or(camera, |view| view.camera);
            if let (Some(p), Some(me)) = (self.frame_profile.as_mut(), walk.sim.unit(walk.player)) {
                p.drawn(camera.position, me.soldier.pos);
            }
            camera
        };
        BattleStepOut {
            camera,
            extra,
            skinned,
            see,
            hud,
            spawn,
            credits_handoff,
            split_models,
            split_spawn_up,
            stereo_view,
            view_away,
        }
    }
}
