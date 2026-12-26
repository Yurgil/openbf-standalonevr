//! Quest adaptation of PC VR's arm-then-answer gesture. The response is a
//! normal pad button, not a screen pick, so it follows the same LAN pad path.

use std::time::{Duration, Instant};

use core::sim::buttons;
use core::unit::UnitHandle;
#[cfg(target_os = "android")]
use game::walk::WalkSim;
use gilrs::Button;

// [ours, measure: thumbrest hold that distinguishes a deliberate Quest answer.]
const HOLD: Duration = Duration::from_millis(300);
#[cfg(target_os = "android")]
pub(super) const PROMPT: &str =
    "Play as %s?\nHold left thumbrest, then A (accept) / B (decline)";
pub(super) const ACCEPT: Button = Button::South;
pub(super) const DECLINE: Button = Button::East;
const FACE_RELEASED: [Option<bool>; 2] = [Some(false); 2];

// The member, team, hero class and exact expiration identify a local offer.
// Once handed to the LAN clock, the response bit no longer carries this key.
type OfferKey = (UnitHandle, u8, u8, u64);

#[cfg(target_os = "android")]
pub(super) fn active_offer(walk: &WalkSim) -> Option<OfferKey> {
    let unit = walk.sim.unit(walk.player)?;
    let slot = usize::from(unit.spec.player_slot?);
    let (class, offer) = walk.sim.hero_offer_details(slot)?;
    (walk.sim.tick <= offer.expires).then_some((walk.player, unit.team, class, offer.expires))
}

#[derive(Clone, Copy, Default)]
enum Arm {
    #[default]
    Blocked,
    Ready,
    Holding(Instant),
    AwaitNeutral,
    Armed,
    Answered(u32),
}

#[derive(Default)]
pub(super) struct TouchHero {
    offer: Option<OfferKey>,
    arm: Arm,
    pending: u32,
    eaten: [bool; 2],
    spawn_accept_held: bool,
}

impl TouchHero {
    pub(super) fn cancel(&mut self) {
        self.offer = None;
        self.arm = Arm::Blocked;
        self.pending = 0;
        // Keep the face-button and spawn guards through the screen change.
    }

    pub(super) fn suspend(&mut self) {
        // Pausing (or losing XR input) cancels the gesture and anything
        // still buffered locally. An Answered state with no pending bits
        // has already reached the sim or LAN clock. Keep it for this offer,
        // so a subsequent combat A cannot confirm the spawn map in LAN.
        if self.pending != 0 || !matches!(self.arm, Arm::Answered(_)) {
            self.arm = Arm::Blocked;
        }
        self.pending = 0;
    }

    #[cfg(target_os = "android")]
    pub(super) fn sample_touch(
        &mut self,
        offer: Option<OfferKey>,
        enabled: bool,
        touch: game::android::openxr::TouchSample,
        spawn_layout: &input::Mapping,
        now: Instant,
    ) {
        // Track the raw button from the spawn layout before the current layout
        // maps it and before an offer change clears the Answered state.
        self.sample_spawn_accept(spawn_layout, |button| touch.button_state(button));
        self.sample(
            offer,
            enabled,
            touch.left_thumbrest_state(),
            [ACCEPT, DECLINE].map(|button| touch.button_state(button)),
            now,
        );
    }

    pub(super) fn sample(
        &mut self,
        offer: Option<OfferKey>,
        enabled: bool,
        rest: Option<bool>,
        face: [Option<bool>; 2],
        now: Instant,
    ) {
        for (eaten, down) in self.eaten.iter_mut().zip(face) {
            // An inactive action cannot release a press used by the gesture.
            *eaten &= down != Some(false);
        }
        if self.offer != offer {
            self.cancel();
            self.offer = offer;
        }
        if !enabled {
            self.suspend();
            return;
        }
        if offer.is_none() || matches!(self.arm, Arm::Answered(_)) {
            return;
        }
        match rest {
            Some(false) => {
                self.arm = Arm::Ready;
                return;
            }
            None => {
                // A gap breaks the hold. A still-touched sensor on recovery
                // cannot start another hold until we observe it untouched.
                self.arm = Arm::Blocked;
                return;
            }
            Some(true) => {}
        }
        self.arm = match self.arm {
            Arm::Ready => Arm::Holding(now),
            // A press or missing reading at the threshold is not neutral.
            Arm::Holding(at) if now.duration_since(at) >= HOLD => {
                if face == FACE_RELEASED {
                    Arm::Armed
                } else {
                    Arm::AwaitNeutral
                }
            }
            Arm::AwaitNeutral if face == FACE_RELEASED => Arm::Armed,
            Arm::Armed => match face {
                FACE_RELEASED => Arm::Armed,
                [Some(a), Some(b)] => {
                    self.eaten = [a, b];
                    self.pending = match (a, b) {
                        (true, false) => buttons::HERO_ACCEPT,
                        (false, true) => buttons::HERO_DECLINE,
                        _ => 0,
                    };
                    if self.pending == 0 {
                        Arm::Holding(now)
                    } else {
                        Arm::Answered(self.pending)
                    }
                }
                // After a gap, a reported press may have started during the
                // gap. Require observed neutral again before accepting it.
                _ => Arm::AwaitNeutral,
            },
            arm => arm,
        };
    }

    pub(super) fn passes(&self, button: Button) -> bool {
        match button {
            ACCEPT => !self.eaten[0],
            DECLINE => !self.eaten[1],
            _ => true,
        }
    }

    /// Observe real Touch input, including during a pause. The spawn layout's
    /// confirm button may only be a jump (or unbound) in the active layout.
    fn sample_spawn_accept(
        &mut self,
        spawn_layout: &input::Mapping,
        state: impl Fn(Button) -> Option<bool>,
    ) {
        let delivered_accept =
            self.pending == 0 && matches!(self.arm, Arm::Answered(buttons::HERO_ACCEPT));
        // A focused session can still report an individual action as inactive.
        // Keep protection until the confirm button is observed released.
        self.spawn_accept_held = (self.spawn_accept_held || delivered_accept)
            && spawn_layout.table.iter().any(|&(button, action)| {
                action & buttons::SPAWN_ACCEPT != 0 && state(button) != Some(false)
            });
    }

    pub(super) fn pad_buttons(&self, mut bits: u32) -> u32 {
        // A saved Touch binding can bundle an answer with a squad or spawn
        // action. Keep those other bits, but only send answers from the gesture.
        bits &= !(buttons::HERO_ACCEPT | buttons::HERO_DECLINE);
        if self.spawn_accept_held || matches!(self.arm, Arm::Answered(buttons::HERO_ACCEPT)) {
            bits &= !buttons::SPAWN_ACCEPT;
        }
        bits | self.pending
    }

    pub(super) fn consumed(&mut self, delivered_buttons: u32) {
        self.pending &= !delivered_buttons;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "android")]
    use game::android::openxr::TouchSample;

    const FIRST: OfferKey = (UnitHandle { index: 0, gen: 1 }, 0, 1, 100);
    const NEUTRAL: [Option<bool>; 2] = FACE_RELEASED;
    const A: [Option<bool>; 2] = [Some(true), Some(false)];
    const B: [Option<bool>; 2] = [Some(false), Some(true)];

    #[cfg(target_os = "android")]
    fn focused_touch(face: [Option<bool>; 2], rest: Option<bool>) -> TouchSample {
        // Match the action bits in openxr.c while keeping the session focused.
        let mut touch = TouchSample::default();
        touch.focused = 1;
        for (state, bit) in [(face[0], 1 << 6), (face[1], 1 << 7), (rest, 1 << 13)] {
            if let Some(down) = state {
                touch.active_buttons |= bit;
                if down {
                    touch.buttons |= bit;
                }
            }
        }
        touch
    }

    #[cfg(target_os = "android")]
    fn touch_pad(hero: &TouchHero, layout: &input::Mapping, touch: TouchSample) -> u32 {
        let map = super::super::touch_battle_map::TouchBattleMap::default();
        hero.pad_buttons(map.gameplay_buttons(layout, |button| {
            touch.pressed(button) && hero.passes(button)
        }))
    }

    #[test]
    fn hidden_hud_can_answer_a_hero_offer_on_the_battle_map() {
        use super::super::touch_battle_map::TouchBattleMap;

        let layout = input::Mapping::ps2_default();
        let now = Instant::now();
        for (face, button, answer) in [
            (A, ACCEPT, buttons::HERO_ACCEPT),
            (B, DECLINE, buttons::HERO_DECLINE),
        ] {
            let mut map = TouchBattleMap::default();
            let mut hero = TouchHero::default();
            map.sample(true, Some(true), Some(false), Some(0));
            assert!(map.shows_hero_offer(false));
            assert!(!map.shows_hero_offer(true));
            hero.sample(
                Some(FIRST),
                map.shows_hero_offer(true),
                Some(false),
                NEUTRAL,
                now,
            );
            map.sample(true, Some(true), Some(true), Some(1));
            for (rest, elapsed, face) in [
                (false, Duration::ZERO, NEUTRAL),
                (true, Duration::ZERO, NEUTRAL),
                (true, HOLD, NEUTRAL),
                (true, HOLD, face),
            ] {
                hero.sample(
                    Some(FIRST),
                    map.shows_hero_offer(true),
                    Some(rest),
                    face,
                    now + elapsed,
                );
            }
            let mapped = map.gameplay_buttons(&layout, |b| b == button && hero.passes(b));
            assert_eq!(mapped, 0);
            assert_eq!(hero.pad_buttons(mapped), answer);
            map.sample(true, Some(true), Some(false), Some(500_000_000));
            assert!(!map.shows_hero_offer(true));
        }
    }

    #[test]
    fn offer_requires_a_fresh_rest_and_neutral_buttons_after_the_hold() {
        let mut hero = TouchHero::default();
        let now = Instant::now();
        hero.sample(None, true, Some(true), A, now);
        hero.sample(Some(FIRST), true, Some(true), NEUTRAL, now);
        hero.sample(Some(FIRST), true, Some(true), A, now + HOLD);
        assert!(hero.passes(ACCEPT));
        assert_eq!(hero.pad_buttons(0), 0);
        let now = now + HOLD;
        hero.sample(Some(FIRST), true, Some(false), NEUTRAL, now);
        hero.sample(Some(FIRST), true, Some(true), NEUTRAL, now);
        hero.sample(Some(FIRST), true, Some(true), B, now + HOLD);
        assert!(hero.passes(DECLINE));
        assert_eq!(hero.pad_buttons(0), 0);
        hero.sample(Some(FIRST), true, Some(true), NEUTRAL, now + HOLD);
        hero.sample(Some(FIRST), true, Some(true), B, now + HOLD);
        assert!(!hero.passes(DECLINE));
        assert!(hero.passes(Button::LeftThumb) && hero.passes(Button::RightThumb));
        assert_eq!(hero.pad_buttons(0), buttons::HERO_DECLINE);
    }

    #[test]
    fn a_sent_accept_guards_combat_a_across_pause_and_layout_change() {
        use game::control_layout::{gamepad, gamepad_defaults};
        use ui::menu::ControlContext;

        let spawn = input::Mapping::ps2_default();
        let context = ControlContext::Infantry;
        let saved_layout: Vec<_> = gamepad_defaults(context, &spawn)
            .into_iter()
            .map(Option::unwrap)
            .collect();
        let infantry = gamepad(context, &saved_layout).unwrap();
        let map = super::super::touch_battle_map::TouchBattleMap::default();
        let now = Instant::now();
        let mut hero = TouchHero::default();
        hero.sample(Some(FIRST), true, Some(false), NEUTRAL, now);
        hero.sample(Some(FIRST), true, Some(true), NEUTRAL, now);
        let now = now + HOLD;
        hero.sample(Some(FIRST), true, Some(true), NEUTRAL, now);
        hero.sample(Some(FIRST), true, Some(true), A, now);
        let sent = hero.pad_buttons(0);
        assert_eq!(sent, buttons::HERO_ACCEPT);
        hero.consumed(sent); // guest input clock took the answer

        let raw_a = |button| button == ACCEPT;
        hero.sample(Some(FIRST), false, Some(false), NEUTRAL, now); // paused
        assert_eq!(hero.pad_buttons(0), 0, "do not resend the answer");
        hero.sample(Some(FIRST), true, Some(false), NEUTRAL, now); // resumed
        hero.sample(Some(FIRST), true, Some(false), A, now);
        hero.sample_spawn_accept(&spawn, |button| Some(raw_a(button)));
        assert!(hero.passes(ACCEPT));
        let combat_a = map.gameplay_buttons(&infantry, raw_a);
        assert_eq!(combat_a, buttons::JUMP);
        assert_eq!(hero.pad_buttons(combat_a), buttons::JUMP);

        hero.suspend(); // temporary loss of input is not an observed release
        assert_eq!(hero.pad_buttons(0), 0);
        hero.sample(None, false, Some(false), A, now); // host opened the map
        hero.sample_spawn_accept(&spawn, |button| Some(raw_a(button)));
        let map_a = map.gameplay_buttons(&spawn, raw_a);
        assert_eq!(map_a, buttons::JUMP | buttons::SPAWN_ACCEPT);
        assert_eq!(hero.pad_buttons(map_a), buttons::JUMP, "held combat A");

        hero.sample(None, false, Some(false), NEUTRAL, now);
        hero.sample_spawn_accept(&spawn, |_| Some(false));
        assert_eq!(hero.pad_buttons(0), 0);
        hero.sample(None, false, Some(false), A, now);
        hero.sample_spawn_accept(&spawn, |button| Some(raw_a(button)));
        assert_eq!(hero.pad_buttons(map_a), map_a, "fresh A confirms the post");
    }

    #[cfg(target_os = "android")]
    #[test]
    fn recovering_a_held_face_button_needs_neutral_before_a_hero_answer() {
        use game::control_layout::{gamepad, gamepad_defaults};
        use ui::menu::ControlContext;

        let spawn = input::Mapping::ps2_default();
        for (unavailable, held, button, answer, stock, squad, post) in [
            (
                [None, Some(false)],
                A,
                ACCEPT,
                buttons::HERO_ACCEPT,
                buttons::JUMP | buttons::SPAWN_ACCEPT,
                buttons::SQUAD_AT_EASE,
                buttons::SPAWN_POST_LEFT,
            ),
            (
                [Some(false), None],
                B,
                DECLINE,
                buttons::HERO_DECLINE,
                buttons::ROLL_STANCE,
                buttons::SQUAD_FOLLOW,
                buttons::SPAWN_POST_RIGHT,
            ),
        ] {
            let mut legacy = spawn.clone();
            let i = legacy
                .table
                .iter()
                .position(|&(_, action)| action & answer != 0)
                .unwrap();
            legacy.remap(i, button);
            assert!(legacy.is_valid());
            let context = ControlContext::Infantry;
            let saved = gamepad_defaults(context, &legacy)
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .unwrap();
            let infantry = gamepad(context, &saved).unwrap();
            assert!(infantry.table.contains(&(button, squad | answer)));

            for already_armed in [false, true] {
                let mut hero = TouchHero::default();
                let start = Instant::now();
                let up = focused_touch(NEUTRAL, Some(true));
                let rest_up = focused_touch(NEUTRAL, Some(false));
                let down = focused_touch(held, Some(true));
                hero.sample_touch(None, true, down, &spawn, start);
                assert_eq!(touch_pad(&hero, &infantry, down), squad);
                hero.sample_touch(Some(FIRST), true, rest_up, &spawn, start);
                hero.sample_touch(Some(FIRST), true, up, &spawn, start);
                let at = start + HOLD;
                if already_armed {
                    hero.sample_touch(Some(FIRST), true, up, &spawn, at);
                } else {
                    // The button was already held when its action went inactive.
                    hero.sample_touch(Some(FIRST), true, down, &spawn, start + HOLD / 2);
                }
                let gap = focused_touch(unavailable, Some(true));
                hero.sample_touch(Some(FIRST), true, gap, &spawn, at);
                assert_eq!(hero.pad_buttons(0), 0);
                hero.sample_touch(Some(FIRST), true, down, &spawn, at);
                // A recovered press still maps to ordinary actions. Neither
                // a saved infantry layout nor the fallback may send an answer.
                assert_eq!(touch_pad(&hero, &spawn, down), stock);
                assert_eq!(touch_pad(&hero, &infantry, down), squad);
                assert_eq!(touch_pad(&hero, &legacy, down), squad | post);

                hero.sample_touch(Some(FIRST), true, up, &spawn, at);
                assert_eq!(hero.pad_buttons(0), 0);
                hero.sample_touch(Some(FIRST), true, down, &spawn, at);
                for layout in [&spawn, &infantry, &legacy] {
                    assert_eq!(touch_pad(&hero, layout, down), answer, "fresh {button:?}");
                }
                assert!(!hero.passes(button));
            }
        }
    }

    #[cfg(target_os = "android")]
    #[test]
    fn thumbrest_signal_loss_requires_a_fresh_touch_and_a_full_hold() {
        let spawn = input::Mapping::ps2_default();
        let start = Instant::now();
        let up = focused_touch(NEUTRAL, Some(false));
        let touched = focused_touch(NEUTRAL, Some(true));
        let gap = focused_touch(NEUTRAL, None);
        let b = focused_touch(B, Some(true));
        let offer = Some(FIRST);
        assert_eq!(gap.left_thumbrest_state(), None);
        assert_eq!(up.left_thumbrest_state(), Some(false));
        assert_eq!(touched.left_thumbrest_state(), Some(true));
        assert_eq!(touched.button_bits(), 0, "not a loading or rearm button");

        for gap_at in [None, Some(HOLD / 2), Some(HOLD)] {
            let mut hero = TouchHero::default();
            let lost = if let Some(gap_at) = gap_at {
                hero.sample_touch(offer, true, up, &spawn, start);
                hero.sample_touch(offer, true, touched, &spawn, start);
                hero.sample_touch(offer, true, touched, &spawn, start + gap_at);
                start + gap_at // holding, or already armed
            } else {
                hero.sample_touch(None, true, touched, &spawn, start);
                start // first sample of the offer, with the sensor still touched
            };
            hero.sample_touch(offer, true, gap, &spawn, lost);
            hero.sample_touch(offer, true, touched, &spawn, lost + HOLD);
            let recovered = lost + HOLD * 2;
            hero.sample_touch(offer, true, touched, &spawn, recovered);
            hero.sample_touch(offer, true, b, &spawn, recovered);
            assert_eq!(touch_pad(&hero, &spawn, b), buttons::ROLL_STANCE);

            hero.sample_touch(offer, true, up, &spawn, recovered);
            hero.sample_touch(offer, true, touched, &spawn, recovered);
            hero.sample_touch(offer, true, b, &spawn, recovered + HOLD / 2);
            assert_eq!(touch_pad(&hero, &spawn, b), buttons::ROLL_STANCE);
            hero.sample_touch(offer, true, touched, &spawn, recovered + HOLD);
            hero.sample_touch(offer, true, b, &spawn, recovered + HOLD);
            assert_eq!(touch_pad(&hero, &spawn, b), buttons::HERO_DECLINE);
        }
    }

    #[cfg(target_os = "android")]
    #[test]
    fn held_decline_does_not_roll_when_b_becomes_active_again() {
        use game::control_layout::{gamepad, gamepad_defaults};
        use ui::menu::ControlContext;

        let spawn = input::Mapping::ps2_default();
        let context = ControlContext::Infantry;
        let saved_layout: Vec<_> = gamepad_defaults(context, &spawn)
            .into_iter()
            .map(Option::unwrap)
            .collect();
        let infantry = gamepad(context, &saved_layout).unwrap();
        let mut hero = TouchHero::default();
        let start = Instant::now();
        let up = focused_touch(NEUTRAL, Some(true));
        let down = focused_touch(B, Some(true));
        let rest_up = focused_touch(NEUTRAL, Some(false));
        hero.sample_touch(Some(FIRST), true, rest_up, &spawn, start);
        hero.sample_touch(Some(FIRST), true, up, &spawn, start);
        let at = start + HOLD;
        hero.sample_touch(Some(FIRST), true, up, &spawn, at);
        hero.sample_touch(Some(FIRST), true, down, &spawn, at);
        let sent = touch_pad(&hero, &infantry, down);
        assert_eq!(sent, buttons::HERO_DECLINE, "decline without rolling");
        hero.consumed(sent);

        let unavailable = focused_touch([Some(false), None], Some(false));
        let down = focused_touch(B, Some(false));
        hero.sample_touch(Some(FIRST), false, unavailable, &spawn, at); // paused
        hero.sample_touch(None, true, unavailable, &spawn, at); // offer closed
        assert_eq!(touch_pad(&hero, &infantry, unavailable), 0);
        hero.sample_touch(None, true, down, &spawn, at);
        assert_eq!(touch_pad(&hero, &infantry, down), 0, "B is still held");

        let up = focused_touch(NEUTRAL, Some(false));
        hero.sample_touch(None, true, up, &spawn, at);
        assert_eq!(touch_pad(&hero, &infantry, up), 0);
        hero.sample_touch(None, true, down, &spawn, at);
        assert_eq!(touch_pad(&hero, &infantry, down), buttons::ROLL_STANCE);
    }

    #[cfg(target_os = "android")]
    #[test]
    fn a_becoming_inactive_while_focused_does_not_release_the_spawn_guard() {
        use game::control_layout::{gamepad, gamepad_defaults};
        use ui::menu::ControlContext;

        let sample = |a, rest| focused_touch([a, Some(false)], rest);
        let up = sample(Some(false), Some(false));
        let down = sample(Some(true), Some(false));
        let unavailable = sample(None, Some(false));
        assert!(!unavailable.pressed(ACCEPT));
        assert_eq!(unavailable.button_state(ACCEPT), None);
        assert_eq!(up.button_state(ACCEPT), Some(false));

        let spawn = input::Mapping::ps2_default();
        let context = ControlContext::Infantry;
        let saved_layout: Vec<_> = gamepad_defaults(context, &spawn)
            .into_iter()
            .map(Option::unwrap)
            .collect();
        let infantry = gamepad(context, &saved_layout).unwrap();
        let now = Instant::now();
        let mut hero = TouchHero::default();
        hero.sample_touch(Some(FIRST), true, up, &spawn, now);
        hero.sample_touch(Some(FIRST), true, sample(Some(false), Some(true)), &spawn, now);
        let now = now + HOLD;
        hero.sample_touch(Some(FIRST), true, sample(Some(false), Some(true)), &spawn, now);
        hero.sample_touch(Some(FIRST), true, sample(Some(true), Some(true)), &spawn, now);
        let sent = touch_pad(&hero, &infantry, down);
        assert_eq!(sent, buttons::HERO_ACCEPT);
        hero.consumed(sent); // guest input clock took the answer

        hero.sample_touch(Some(FIRST), false, up, &spawn, now); // paused
        hero.sample_touch(Some(FIRST), true, down, &spawn, now); // resumed
        assert_eq!(touch_pad(&hero, &infantry, down), buttons::JUMP);

        // The host opens the map while A is unavailable, without focus loss.
        hero.sample_touch(None, false, unavailable, &spawn, now);
        assert_eq!(touch_pad(&hero, &spawn, unavailable), 0);
        hero.sample_touch(None, false, down, &spawn, now);
        assert_eq!(
            touch_pad(&hero, &spawn, down),
            buttons::JUMP,
            "A is still held",
        );

        hero.sample_touch(None, false, up, &spawn, now);
        assert_eq!(touch_pad(&hero, &spawn, up), 0);
        hero.sample_touch(None, false, down, &spawn, now);
        assert_eq!(
            touch_pad(&hero, &spawn, down),
            buttons::JUMP | buttons::SPAWN_ACCEPT,
            "a new press after an observed release confirms the post",
        );
    }

    #[test]
    fn pause_discards_an_accept_still_buffered_locally() {
        let mut hero = TouchHero::default();
        let now = Instant::now();
        hero.sample(Some(FIRST), true, Some(false), NEUTRAL, now);
        hero.sample(Some(FIRST), true, Some(true), NEUTRAL, now);
        let now = now + HOLD;
        hero.sample(Some(FIRST), true, Some(true), NEUTRAL, now);
        hero.sample(Some(FIRST), true, Some(true), A, now);
        assert_eq!(hero.pad_buttons(0), buttons::HERO_ACCEPT);

        hero.sample(Some(FIRST), false, Some(false), NEUTRAL, now);
        hero.sample(Some(FIRST), true, Some(false), NEUTRAL, now);
        let combat_a = buttons::JUMP | buttons::SPAWN_ACCEPT;
        hero.sample(Some(FIRST), true, Some(false), A, now);
        assert_eq!(hero.pad_buttons(combat_a), combat_a);
    }

    #[test]
    fn quick_answer_waits_for_delivery_and_a_new_offer_cancels_an_unsent_answer() {
        let mut hero = TouchHero::default();
        let now = Instant::now();
        hero.sample(Some(FIRST), true, Some(false), NEUTRAL, now);
        hero.sample(Some(FIRST), true, Some(true), NEUTRAL, now);
        hero.sample(Some(FIRST), true, Some(true), NEUTRAL, now + HOLD);
        hero.sample(Some(FIRST), true, Some(true), A, now + HOLD);
        hero.sample(Some(FIRST), true, None, NEUTRAL, now + HOLD);
        hero.sample(Some(FIRST), true, Some(false), NEUTRAL, now + HOLD); // no game tick yet
        let bits = buttons::JUMP | buttons::SPAWN_ACCEPT;
        assert_eq!(hero.pad_buttons(bits), buttons::JUMP | buttons::HERO_ACCEPT);
        hero.consumed(0);
        assert_eq!(hero.pad_buttons(0), buttons::HERO_ACCEPT);
        hero.consumed(buttons::HERO_ACCEPT);
        assert_eq!(hero.pad_buttons(bits), buttons::JUMP);
        assert_eq!(hero.pad_buttons(0), 0);

        // A delivered answer stays final for that offer. Start the unsent
        // answer on a different offer before replacing it as well.
        let second = (FIRST.0, FIRST.1, FIRST.2, FIRST.3 + 1);
        hero.sample(Some(second), true, Some(false), NEUTRAL, now + HOLD);
        hero.sample(Some(second), true, Some(true), NEUTRAL, now + HOLD);
        hero.sample(Some(second), true, Some(true), NEUTRAL, now + HOLD * 2);
        hero.sample(Some(second), true, Some(true), A, now + HOLD * 2);
        assert_eq!(hero.pad_buttons(0), buttons::HERO_ACCEPT);
        let next = (FIRST.0, FIRST.1, FIRST.2, FIRST.3 + 2);
        hero.sample(Some(next), true, Some(true), A, now + HOLD * 2);
        assert_eq!(hero.pad_buttons(0), 0);
        assert!(!hero.passes(ACCEPT), "the old A is still down");
        hero.sample(Some(next), true, Some(true), NEUTRAL, now + HOLD * 3);
        hero.sample(Some(next), true, Some(true), A, now + HOLD * 3);
        assert_eq!(hero.pad_buttons(bits), bits, "the new offer is not armed");
        assert!(hero.passes(ACCEPT));
    }
}
