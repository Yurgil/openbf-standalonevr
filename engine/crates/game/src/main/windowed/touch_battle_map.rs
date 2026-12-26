//! Right thumbrest + Y shows the battle map. Two quick presses toggle it.

use gilrs::Button;

const MAP_BUTTON: Button = Button::North;
// [ours, measure: comfortable double-press interval on Quest.]
const DOUBLE_PRESS_NS: i64 = 300_000_000;

#[derive(Default)]
pub(super) struct TouchBattleMap {
    y_ready: bool,
    y_down_at: Option<i64>,
    captured: bool,
    holding: bool,
    latched: bool,
    press_at: Option<i64>,
    first_tap_at: Option<i64>,
}

impl TouchBattleMap {
    pub(super) fn sample(
        &mut self,
        enabled: bool,
        rest: Option<bool>,
        y: Option<bool>,
        changed_at: Option<i64>,
    ) {
        if !enabled {
            self.latched = false;
        }
        if !enabled || rest != Some(true) || y.is_none() {
            self.holding = false;
            self.press_at = None;
            self.first_tap_at = None;
        }
        match y {
            None => {
                self.y_ready = false;
                self.y_down_at = None;
            }
            Some(false) => {
                if let Some(press) = self.press_at.take() {
                    self.first_tap_at = within_window(press, changed_at).then_some(press);
                }
                self.y_ready = true;
                self.y_down_at = None;
                self.captured = false;
                self.holding = false;
            }
            Some(true) => {
                // A newer down timestamp also proves a release occurred between samples.
                let newer_press = matches!(
                    (self.y_down_at, changed_at),
                    (Some(previous), Some(current)) if current > previous
                );
                self.y_down_at = changed_at.or(self.y_down_at);
                if !std::mem::take(&mut self.y_ready) && !newer_press {
                    return;
                }
                let first = self.first_tap_at.take().or(self.press_at.take());
                self.captured = enabled && rest == Some(true);
                self.holding = false;
                if self.captured {
                    if first.is_some_and(|time| within_window(time, changed_at)) {
                        self.latched = !self.latched;
                    } else {
                        self.holding = true;
                        self.press_at = changed_at;
                    }
                }
            }
        }
    }

    pub(super) fn open(&self) -> bool {
        self.latched || self.holding
    }

    pub(super) fn shows_hero_offer(&self, hud_hidden: bool) -> bool {
        !hud_hidden || self.open()
    }

    /// A captured Y cannot become Use or Back when the thumb leaves the rest
    /// or the screen changes while Y is still down.
    pub(super) fn passes(&self, button: Button) -> bool {
        button != MAP_BUTTON || !self.captured
    }

    pub(super) fn gameplay_buttons(
        &self,
        mapping: &input::Mapping,
        mut pressed: impl FnMut(Button) -> bool,
    ) -> u32 {
        mapping.table.iter().fold(0, |bits, &(button, action)| {
            if self.passes(button) && pressed(button) {
                bits | action
            } else {
                bits
            }
        })
    }
}

fn within_window(start: i64, end: Option<i64>) -> bool {
    end.and_then(|end| end.checked_sub(start))
        .is_some_and(|elapsed| (1..=DOUBLE_PRESS_NS).contains(&elapsed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sim::{buttons, PadState};

    fn sample(map: &mut TouchBattleMap, rest: bool, y: bool, changed_ms: i64) {
        map.sample(true, Some(rest), Some(y), Some(changed_ms * 1_000_000));
    }

    fn face_and_stick(map: &TouchBattleMap) -> u32 {
        map.gameplay_buttons(&input::Mapping::ps2_default(), |button| {
            matches!(button, Button::North | Button::RightThumb)
        })
    }

    #[test]
    fn y_shows_map_for_the_duration_of_a_single_press() {
        let mut map = TouchBattleMap::default();
        sample(&mut map, true, false, 0);
        sample(&mut map, true, true, 10);
        assert!(map.open());
        assert_eq!(face_and_stick(&map), buttons::ZOOM);
        sample(&mut map, true, true, 10);
        assert!(map.open());
        sample(&mut map, true, false, 501);
        assert!(!map.open());
        sample(&mut map, true, true, 550);
        assert!(map.open());
        sample(&mut map, true, false, 590);
        assert!(!map.open(), "a long first hold cannot start a double tap");
    }

    #[test]
    fn two_quick_presses_toggle_on_and_off() {
        let mut map = TouchBattleMap::default();
        sample(&mut map, true, false, 0);
        for (first, latched) in [(10, true), (700, false)] {
            sample(&mut map, true, true, first);
            assert!(map.open());
            sample(&mut map, true, false, first + 40);
            assert_eq!(map.open(), !latched);
            sample(&mut map, true, true, first + 120);
            assert_eq!(map.open(), latched);
            assert!(!map.passes(Button::North));
            sample(&mut map, true, false, first + 170);
            assert_eq!(map.open(), latched);
        }
    }

    #[test]
    fn two_down_timestamps_toggle_even_when_the_release_was_not_sampled() {
        let mut map = TouchBattleMap::default();
        sample(&mut map, true, false, 0);
        for (first, latched) in [(10, true), (500, false)] {
            sample(&mut map, true, true, first);
            assert!(map.open());
            sample(&mut map, true, true, first + 90);
            assert_eq!(map.open(), latched);
            sample(&mut map, true, true, first + 90);
            assert_eq!(
                map.open(),
                latched,
                "a repeated sample is still the same press"
            );
            sample(&mut map, true, false, first + 110);
            assert_eq!(map.open(), latched);
        }
    }

    #[test]
    fn a_new_down_after_a_long_gap_starts_another_single_hold() {
        let mut map = TouchBattleMap::default();
        sample(&mut map, true, false, 0);
        sample(&mut map, true, true, 10);
        sample(&mut map, true, true, 350);
        assert!(map.open());
        sample(&mut map, true, false, 400);
        assert!(!map.open());
    }

    #[test]
    fn slow_presses_do_not_latch_and_y_without_the_rest_passes_through() {
        let mut map = TouchBattleMap::default();
        sample(&mut map, false, false, 0);
        sample(&mut map, false, true, 10);
        sample(&mut map, true, true, 10);
        assert!(!map.open(), "touching the rest cannot steal a held Y");
        assert_eq!(
            face_and_stick(&map),
            buttons::ACTION | buttons::SPAWN_BACK | buttons::ZOOM
        );
        sample(&mut map, true, false, 50);
        for first in [100, 401] {
            sample(&mut map, true, true, first);
            assert!(map.open());
            sample(&mut map, true, false, first + 40);
            assert!(!map.open());
        }
    }

    #[test]
    fn captured_y_stays_captured_through_pause_and_modifier_release() {
        let mut map = TouchBattleMap::default();
        sample(&mut map, true, false, 0);
        sample(&mut map, true, true, 10);
        sample(&mut map, false, true, 10);
        assert!(!map.open());
        assert!(!map.passes(Button::North));
        map.sample(false, None, None, None);
        sample(&mut map, true, true, 10);
        assert!(!map.open());
        assert!(!map.passes(Button::North));
        sample(&mut map, true, false, 40);
        assert!(map.passes(Button::North));
        sample(&mut map, true, true, 50);
        sample(&mut map, true, false, 60);
        assert!(!map.open(), "interrupted press must not start a double tap");
        sample(&mut map, true, true, 70);
        assert!(map.open());
        map.sample(false, Some(true), Some(true), None);
        assert!(!map.open(), "leaving combat closes a latched map");
        assert!(!map.passes(Button::North));
    }

    #[test]
    fn r3_toggles_zoom_on_press_even_while_map_is_open() {
        use core::heightfield::Heightfield;
        use game::walk::WalkSim;

        let mut map = TouchBattleMap::default();
        sample(&mut map, true, false, 0);
        sample(&mut map, true, true, 5);
        let mapping = input::Mapping::ps2_default();
        let mut walk = WalkSim::new(
            42,
            glam::Vec3::ZERO,
            Some(Heightfield {
                size: 2,
                unit: 4000.0,
                offset_x: 2000.0,
                offset_z: 2000.0,
                heights: vec![0.0; 4],
            }),
        );
        for (down, zoomed) in [
            (false, false),
            (true, true),
            (true, true),
            (false, true),
            (true, false),
        ] {
            let pad = PadState {
                buttons: map.gameplay_buttons(&mapping, |button| {
                    button == Button::North || (button == Button::RightThumb && down)
                }),
                ..PadState::default()
            };
            walk.advance_while(core::TICK_DT, &[pad], |_| true);
            assert_eq!(walk.sim.unit(walk.player).unwrap().zoom.is_some(), zoomed);
            assert!(map.open());
        }
    }
}
