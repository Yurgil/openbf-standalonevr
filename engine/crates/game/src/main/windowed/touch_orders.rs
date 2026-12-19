//! Left thumbrest + right stick sends ordinary squad-order bits.

use core::sim::buttons;
#[cfg(target_os = "android")]
use core::vehicle::{SeatKind, VehicleKind};
#[cfg(target_os = "android")]
use game::walk::WalkSim;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum OrderMode {
    Infantry,
    GroundPilot,
}

#[cfg(target_os = "android")]
impl OrderMode {
    pub(super) fn current(walk: &WalkSim) -> Option<Self> {
        let unit = walk.sim.unit(walk.player)?;
        let Some(mount) = unit.mount else {
            return Some(Self::Infantry);
        };
        let vehicle = walk.sim.vehicle(mount.vehicle)?;
        let seat = vehicle.seats.get(usize::from(mount.seat))?;
        (matches!(vehicle.kind, VehicleKind::Hover | VehicleKind::Walker)
            && seat.kind == SeatKind::Pilot)
            .then_some(Self::GroundPilot)
    }
}

#[derive(Default)]
pub(super) struct TouchOrders {
    mode: Option<OrderMode>,
    ready: bool,
    owns_stick: bool,
    pending: u32,
    last_sent: u32,
}

impl TouchOrders {
    pub(super) fn sample(
        &mut self,
        mode: Option<OrderMode>,
        rest: Option<bool>,
        stick: Option<[f32; 2]>,
    ) {
        if self.mode != mode || rest.is_none() || stick.is_none() {
            self.pending = 0;
            self.ready = false;
        }
        self.mode = mode;
        let Some([x, y]) = stick else { return };
        let magnitude = x.abs().max(y.abs());
        let centered = magnitude < input::STICK_ARM_OFF;
        let chord = mode.is_some() && rest == Some(true);
        // Keep look/steering suppressed until center after a command. Lifting
        // the thumb while the stick is still out must not snap the view.
        self.owns_stick = chord || (self.owns_stick && magnitude >= input::DEADZONE);
        if !chord {
            self.ready = centered && mode.is_some() && rest == Some(false);
        } else if centered {
            self.ready = true;
        } else if self.ready {
            let order = match (mode, input::stick_arms(x, y, 0)) {
                (Some(OrderMode::Infantry), 1) => buttons::SQUAD_MOVE_OUT,
                (Some(OrderMode::Infantry), 2) => buttons::SQUAD_HOLD,
                (_, 4) => buttons::SQUAD_AT_EASE,
                (_, 8) => buttons::SQUAD_FOLLOW,
                (_, 1 | 2) => {
                    self.ready = false;
                    0
                }
                _ => 0,
            };
            if order != 0 {
                self.ready = false;
                if self.pending == 0 {
                    self.pending = order;
                }
            }
        }
    }

    pub(super) fn axes(&self, mut axes: [f32; 4]) -> [f32; 4] {
        if self.owns_stick {
            axes[2..].fill(0.0);
        }
        axes
    }

    pub(super) fn buttons(&self) -> u32 {
        // Two identical commands need a sampled neutral level between them.
        if self.pending == self.last_sent {
            0
        } else {
            self.pending
        }
    }

    pub(super) fn consumed(&mut self, buttons: u32) {
        self.last_sent = buttons
            & (buttons::SQUAD_MOVE_OUT
                | buttons::SQUAD_HOLD
                | buttons::SQUAD_AT_EASE
                | buttons::SQUAD_FOLLOW);
        if self.pending == self.last_sent {
            self.pending = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CENTER: [f32; 2] = [0.0, 0.0];
    const LEFT: [f32; 2] = [-1.0, 0.0];
    const RIGHT: [f32; 2] = [1.0, 0.0];
    const UP: [f32; 2] = [0.0, 1.0];
    const DOWN: [f32; 2] = [0.0, -1.0];

    #[test]
    fn infantry_and_pilot_send_only_their_order_bits() {
        for (mode, cases) in [
            (
                OrderMode::Infantry,
                [
                    (UP, buttons::SQUAD_MOVE_OUT),
                    (DOWN, buttons::SQUAD_HOLD),
                    (LEFT, buttons::SQUAD_AT_EASE),
                    (RIGHT, buttons::SQUAD_FOLLOW),
                ],
            ),
            (
                OrderMode::GroundPilot,
                [
                    (UP, 0),
                    (DOWN, 0),
                    (LEFT, buttons::SQUAD_AT_EASE),
                    (RIGHT, buttons::SQUAD_FOLLOW),
                ],
            ),
        ] {
            let mut orders = TouchOrders::default();
            for (stick, bit) in cases {
                orders.sample(Some(mode), Some(true), Some(CENTER));
                orders.sample(Some(mode), Some(true), Some(stick));
                assert_eq!(orders.buttons(), bit);
                orders.consumed(bit);
                orders.sample(Some(mode), Some(true), Some(stick));
                assert_eq!(orders.buttons(), 0, "a held direction must not repeat");
            }
        }
    }

    #[test]
    fn only_the_right_axes_are_reserved_until_the_stick_recenters() {
        let mut orders = TouchOrders::default();
        let mode = Some(OrderMode::Infantry);
        let axes = [0.4, 0.6, LEFT[0], LEFT[1]];
        orders.sample(mode, Some(false), Some(LEFT));
        assert_eq!(orders.axes(axes), axes);
        assert_eq!(orders.buttons(), 0);
        orders.sample(mode, Some(true), Some(LEFT));
        assert_eq!(
            orders.buttons(),
            0,
            "do not give an order from a turn in progress"
        );
        orders.sample(mode, Some(true), Some(CENTER));
        orders.sample(mode, Some(true), Some(LEFT));
        assert_eq!(orders.buttons(), buttons::SQUAD_AT_EASE);
        orders.sample(mode, Some(false), Some(LEFT));
        assert_eq!(orders.axes(axes), [0.4, 0.6, 0.0, 0.0]);
        orders.sample(mode, Some(false), Some(CENTER));
        assert_eq!(orders.axes(axes), axes);
        assert_eq!(
            orders.buttons(),
            buttons::SQUAD_AT_EASE,
            "keep a flick until sampled"
        );
    }

    #[test]
    fn releasing_the_modifier_cannot_leak_turning_or_steering_before_the_gameplay_deadzone() {
        for mode in [Some(OrderMode::Infantry), Some(OrderMode::GroundPilot)] {
            let mut orders = TouchOrders::default();
            orders.sample(mode, Some(true), Some(CENTER));
            orders.sample(mode, Some(true), Some(LEFT));
            let pad = |orders: &TouchOrders, [x, y]: [f32; 2]| {
                input::pad_from_axes(
                    orders.axes([0.0, 0.0, x, y]),
                    0,
                    0,
                    1.0,
                    [input::STICK_FULL; 2],
                )
                .0
            };
            for stick in [
                [-0.30, 0.0],
                [0.0, 0.30],
                [-input::DEADZONE, 0.0],
                [-0.14, 0.0],
            ] {
                orders.sample(mode, Some(false), Some(stick));
                let pad = pad(&orders, stick);
                assert_eq!((pad.rx, pad.ry), (0, 0), "{mode:?}, {stick:?}");
            }
            orders.sample(mode, Some(false), Some(LEFT));
            assert!(pad(&orders, LEFT).rx < 0);
        }
    }

    #[test]
    fn one_excursion_uses_the_dominant_axis_and_identical_orders_get_a_release() {
        let mut orders = TouchOrders::default();
        let mode = Some(OrderMode::Infantry);
        orders.sample(mode, Some(true), Some(CENTER));
        orders.sample(mode, Some(true), Some([-0.8, 0.7]));
        assert_eq!(orders.buttons(), buttons::SQUAD_AT_EASE);
        orders.consumed(orders.buttons());
        orders.sample(mode, Some(true), Some(UP));
        assert_eq!(orders.buttons(), 0);
        orders.sample(mode, Some(true), Some(CENTER));
        orders.sample(mode, Some(true), Some(LEFT));
        assert_eq!(orders.buttons(), 0);
        orders.consumed(0);
        assert_eq!(orders.buttons(), buttons::SQUAD_AT_EASE);
    }

    #[test]
    fn interruption_or_seat_change_discards_an_unsampled_order() {
        let mut orders = TouchOrders::default();
        let infantry = Some(OrderMode::Infantry);
        let pilot = Some(OrderMode::GroundPilot);
        orders.sample(infantry, Some(true), Some(CENTER));
        orders.sample(infantry, Some(true), Some(LEFT));
        orders.sample(pilot, Some(true), Some(LEFT));
        assert_eq!(orders.buttons(), 0);
        orders.sample(pilot, Some(true), Some(CENTER));
        orders.sample(pilot, Some(true), Some(RIGHT));
        assert_eq!(orders.buttons(), buttons::SQUAD_FOLLOW);
        orders.sample(pilot, None, None);
        orders.sample(pilot, Some(true), Some(RIGHT));
        assert_eq!(orders.buttons(), 0);
        orders.sample(None, Some(true), Some(CENTER));
        orders.sample(None, Some(true), Some(UP));
        assert_eq!(
            orders.axes([0.0, 0.0, UP[0], UP[1]]),
            [0.0, 0.0, UP[0], UP[1]]
        );
    }
}
