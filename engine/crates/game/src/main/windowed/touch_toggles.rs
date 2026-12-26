use gilrs::Button;

struct ChordInput {
    rest: Option<bool>,
    down: Option<bool>,
    changed_at: Option<i64>,
}

#[derive(Default)]
struct Chord {
    ready: bool,
    down_at: Option<i64>,
    captured: bool,
}

impl Chord {
    fn sample(&mut self, enabled: bool, input: ChordInput) -> bool {
        match input.down {
            None => {
                self.ready = false;
                self.down_at = None;
            }
            Some(false) => {
                self.ready = true;
                self.down_at = None;
                self.captured = false;
            }
            Some(true) => {
                // A fresh down timestamp can identify a press even between redraws.
                let fresh = matches!(
                    (self.down_at, input.changed_at),
                    (Some(previous), Some(now)) if now > previous
                );
                self.down_at = input.changed_at.or(self.down_at);
                if std::mem::take(&mut self.ready) || fresh {
                    self.captured = enabled && input.rest == Some(true);
                    return self.captured;
                }
            }
        }
        false
    }
}

#[derive(Default)]
pub(super) struct TouchToggles {
    viewpoint: Chord,
    hud: Chord,
    pub(super) hud_hidden: bool,
}

impl TouchToggles {
    /// Returns the viewpoint toggle edge. HUD visibility is independent of input focus.
    #[cfg(target_os = "android")]
    pub(super) fn sample_touch(
        &mut self,
        enabled: bool,
        touch: game::android::openxr::TouchSample,
    ) -> bool {
        self.sample(
            enabled,
            ChordInput {
                rest: touch.left_thumbrest_state(),
                down: touch.button_state(Button::RightThumb),
                changed_at: touch.r3_changed_at_ns(),
            },
            ChordInput {
                rest: touch.right_thumbrest_state(),
                down: touch.button_state(Button::West),
                changed_at: touch.x_changed_at_ns(),
            },
        )
    }

    fn sample(&mut self, enabled: bool, viewpoint: ChordInput, hud: ChordInput) -> bool {
        if self.hud.sample(enabled, hud) {
            self.hud_hidden = !self.hud_hidden;
        }
        self.viewpoint.sample(enabled, viewpoint)
    }

    pub(super) fn passes(&self, button: Button) -> bool {
        match button {
            Button::RightThumb => !self.viewpoint.captured,
            Button::West => !self.hud.captured,
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::touch_battle_map::TouchBattleMap;
    use super::super::touch_orders::{OrderMode, TouchOrders};
    use core::sim::buttons;
    use game::viewpoint::Viewpoint;

    const X: u32 = 1 << 8;
    const Y: u32 = 1 << 9;
    const R3: u32 = 1 << 11;
    const LEFT_REST: u32 = 1 << 13;
    const RIGHT_REST: u32 = 1 << 14;

    fn sample(toggles: &mut TouchToggles, enabled: bool, pressed: Option<u32>) -> bool {
        let chord = |rest, button| ChordInput {
            rest: pressed.map(|bits| bits & rest != 0),
            down: pressed.map(|bits| bits & button != 0),
            changed_at: None,
        };
        toggles.sample(enabled, chord(LEFT_REST, R3), chord(RIGHT_REST, X))
    }

    fn gameplay(toggles: &TouchToggles, map: &TouchBattleMap, pressed: u32) -> u32 {
        map.gameplay_buttons(&input::Mapping::ps2_default(), |button| {
            let mask = match button {
                Button::West => X,
                Button::North => Y,
                Button::RightThumb => R3,
                _ => 0,
            };
            pressed & mask != 0 && toggles.passes(button)
        })
    }

    #[test]
    fn chords_toggle_both_ways_and_capture_until_button_release() {
        let mut toggles = TouchToggles::default();
        let map = TouchBattleMap::default();
        let mut view = Viewpoint::Third;
        for (want_view, want_hidden) in [(Viewpoint::First, true), (Viewpoint::Third, false)] {
            assert!(!sample(&mut toggles, true, Some(LEFT_REST | RIGHT_REST)));
            for pressed in [
                LEFT_REST | RIGHT_REST | R3 | X,
                LEFT_REST | RIGHT_REST | R3 | X,
                R3 | X,
            ] {
                if sample(&mut toggles, true, Some(pressed)) {
                    view = view.toggled();
                }
                assert_eq!(view, want_view);
                assert_eq!(toggles.hud_hidden, want_hidden);
                assert_eq!(gameplay(&toggles, &map, pressed), 0);
            }
        }
    }

    #[test]
    fn ordinary_r3_and_x_pass_and_the_wrong_rest_cannot_claim_them() {
        let mut toggles = TouchToggles::default();
        let map = TouchBattleMap::default();
        for (button, wrong_rest, action) in [
            (R3, RIGHT_REST, buttons::ZOOM),
            (X, LEFT_REST, buttons::RELOAD),
        ] {
            assert!(!sample(&mut toggles, true, Some(0)));
            for pressed in [button | wrong_rest, button | LEFT_REST | RIGHT_REST] {
                assert!(!sample(&mut toggles, true, Some(pressed)));
                assert!(!toggles.hud_hidden);
                assert_eq!(gameplay(&toggles, &map, pressed), action);
            }
        }
    }

    #[test]
    fn a_held_chord_does_not_leak_into_menus_or_retrigger_after_focus_loss() {
        let mut toggles = TouchToggles::default();
        assert!(!sample(&mut toggles, true, Some(0)));
        let held = Some(LEFT_REST | RIGHT_REST | R3 | X);
        assert!(sample(&mut toggles, true, held));
        assert!(!sample(&mut toggles, false, held));
        assert!(!sample(&mut toggles, false, None));
        assert!(!sample(&mut toggles, true, held));
        assert!(!toggles.passes(Button::West));
        assert!(!toggles.passes(Button::RightThumb));
        assert!(toggles.hud_hidden);
        assert!(!sample(&mut toggles, true, Some(0)));
        assert!(toggles.passes(Button::West));
        assert!(toggles.passes(Button::RightThumb));
        assert!(sample(&mut toggles, true, held));
        assert!(!toggles.hud_hidden);
    }

    #[test]
    fn map_holds_and_latches_independently_of_hud_toggle() {
        let mut toggles = TouchToggles::default();
        let mut map = TouchBattleMap::default();
        for (pressed, ms, open, hidden) in [
            (0, 0, false, false),
            (X | Y, 10, true, true),
            (X, 50, false, true),
            (X | Y, 100, true, true),
            (0, 150, true, true),
            (X, 160, true, false),
            (Y, 500, true, false),
            (0, 550, true, false),
            (Y, 600, false, false),
        ] {
            assert!(!sample(&mut toggles, true, Some(pressed | RIGHT_REST)));
            map.sample(
                true,
                Some(true),
                Some(pressed & Y != 0),
                Some(ms * 1_000_000),
            );
            assert_eq!(map.open(), open);
            assert_eq!(toggles.hud_hidden, hidden);
            assert_eq!(gameplay(&toggles, &map, pressed), 0);
        }
    }

    #[test]
    fn a_camera_press_leaves_squad_orders_and_stick_ownership_intact() {
        let mut toggles = TouchToggles::default();
        let mut orders = TouchOrders::default();
        let mode = Some(OrderMode::Infantry);
        assert!(!sample(&mut toggles, true, Some(LEFT_REST)));
        orders.sample(mode, Some(true), Some([0.0, 0.0]));

        let pressed = LEFT_REST | R3;
        assert!(sample(&mut toggles, true, Some(pressed)));
        orders.sample(mode, Some(true), Some([0.0, 1.0]));
        let buttons = orders.buttons() | gameplay(&toggles, &TouchBattleMap::default(), pressed);
        assert_eq!(buttons, buttons::SQUAD_MOVE_OUT);
        assert_eq!(orders.axes([0.0, 0.0, 0.0, 1.0]), [0.0; 4]);
    }

    #[test]
    fn a_new_down_timestamp_rearms_without_a_sampled_release() {
        let mut chord = Chord::default();
        for (down, time, edge) in [
            (false, 10, false),
            (true, 20, true),
            (true, 20, false),
            (true, 30, true),
            (true, 30, false),
        ] {
            let input = ChordInput {
                rest: Some(true),
                down: Some(down),
                changed_at: Some(time),
            };
            assert_eq!(chord.sample(true, input), edge);
        }
    }
}
