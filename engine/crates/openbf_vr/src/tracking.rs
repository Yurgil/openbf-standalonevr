//! Tracking and panel interaction in OpenXR coordinates. No session or window required.

use glam::{Quat, Vec3};

#[derive(Clone, Copy)]
pub struct Pose {
    pub position: Vec3,
    pub orientation: Quat,
}

impl Pose {
    pub fn new(position: [f32; 3], xyzw: [f32; 4]) -> Self {
        Self {
            position: position.into(),
            orientation: Quat::from_array(xyzw).normalize(),
        }
    }

    /// For runtimes supplying a stereo pair instead of a separate VIEW sample.
    pub fn midpoint([left, right]: [Self; 2]) -> Self {
        Self {
            position: left.position.lerp(right.position, 0.5),
            orientation: left.orientation.slerp(right.orientation, 0.5),
        }
    }
}

#[derive(Clone, Copy)]
pub struct World {
    pub(crate) rotation: Quat,
    pub(crate) translation: Vec3,
}

impl World {
    pub fn vector(self, v: Vec3) -> Vec3 {
        self.rotation * v
    }

    pub fn pose(self, pose: Pose) -> Pose {
        Pose {
            position: self.translation + self.rotation * pose.position,
            orientation: self.rotation * pose.orientation,
        }
    }

    /// Map the LOCAL anchor to the camera origin.
    pub fn anchored(rotation: Quat, anchor: Vec3, origin: Vec3) -> Self {
        Self {
            rotation,
            translation: origin - rotation * anchor,
        }
    }

    /// Clip the head once. The same translation moves both eyes, the
    /// listener and any other poses in this space, preserving eye spacing.
    pub fn clip_head(mut self, head: Pose, clip: impl FnOnce(Vec3) -> Vec3) -> Self {
        let requested = self.pose(head).position;
        self.translation += clip(requested) - requested;
        self
    }
}

/// Use the right axis when the forward vector is nearly vertical.
pub fn heading(rotation: Quat) -> f32 {
    let forward = rotation * Vec3::NEG_Z;
    if forward.x * forward.x + forward.z * forward.z > 1e-4 {
        aim_angles(forward).0
    } else {
        let right = rotation * Vec3::X;
        core::fmath::atan2(-right.z, right.x)
    }
}

pub(crate) fn aim_angles(direction: Vec3) -> (f32, f32) {
    (
        core::fmath::atan2(-direction.x, -direction.z),
        core::fmath::atan2(direction.y, direction.with_y(0.0).length()),
    )
}

/// Ray hit in normalized top-left coordinates of a physical OpenXR quad.
pub fn panel_hit(
    position: Vec3,
    orientation: Quat,
    extent: [f32; 2],
    origin: Vec3,
    direction: Vec3,
) -> Option<[f32; 2]> {
    let inverse = orientation.conjugate();
    let origin = inverse * (origin - position);
    let direction = inverse * direction;
    if origin.z <= 0.0 || direction.z >= -1e-5 || !extent.iter().all(|v| v.is_finite() && *v > 0.0)
    {
        return None;
    }
    let hit = origin - direction * (origin.z / direction.z);
    let uv = [0.5 + hit.x / extent[0], 0.5 - hit.y / extent[1]];
    uv.iter().all(|v| (0.0..1.0).contains(v)).then_some(uv)
}

#[derive(Default)]
pub struct PanelTrigger {
    armed: bool,
    down: bool,
}

impl PanelTrigger {
    /// Return (down, click). Entering or reacquiring a panel with a held
    /// trigger needs a release on the panel before another press can click.
    pub fn sample(&mut self, hit: bool, trigger: bool) -> (bool, bool) {
        let down = self.armed && hit && trigger;
        let click = down && !self.down;
        self.armed = hit && (!trigger || down);
        self.down = down;
        (down, click)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_anchor_moves_both_eyes_and_listener_with_the_same_roll() {
        let origin = Vec3::new(3.0, 1.7, -5.0);
        let turn = Quat::from_rotation_y(0.9);
        let roll = Quat::from_rotation_z(0.25);
        let eyes = [-0.032, 0.032].map(|x| Pose {
            position: origin + roll * Vec3::X * x,
            orientation: roll,
        });
        let head = Pose::midpoint(eyes);
        let clipped = Vec3::new(0.4, 0.7, -1.0);
        let camera = Vec3::new(0.0, 0.7, -1.0);
        let world = World::anchored(turn, origin - Vec3::X, camera).clip_head(head, |requested| {
            assert!(requested.distance(camera + turn * Vec3::X) < 1e-5);
            clipped
        });
        let [left, right] = eyes.map(|eye| world.pose(eye));
        let listener = world.pose(head);
        assert!(listener.position.distance(clipped) < 1e-5);
        assert!(
            listener
                .position
                .distance(left.position.lerp(right.position, 0.5))
                < 1e-5
        );
        assert!(
            (right.position - left.position).distance(listener.orientation * Vec3::X * 0.064)
                < 1e-5
        );
        assert!((heading(listener.orientation) - 0.9).abs() < 1e-5);
    }

    #[test]
    fn invalid_panel_extents_never_accept_a_click() {
        for width in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(
                panel_hit(
                    Vec3::ZERO,
                    Quat::IDENTITY,
                    [width, 1.0],
                    Vec3::Z,
                    Vec3::NEG_Z
                ),
                None
            );
        }
    }
}
