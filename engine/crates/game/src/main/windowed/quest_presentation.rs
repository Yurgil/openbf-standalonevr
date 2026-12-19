//! Quest menu buttons and tracking resets for the shared VR pointer.

use glam::{Quat, Vec3};
use openbf_vr::tracking::{self, PanelTrigger};

/// Touch holds, before the shared edge detector and stick repeat. The right
/// trigger already clicks the panel, so the stick clicks control galaxy zoom.
pub(super) fn menu_buttons(mut pressed: impl FnMut(gilrs::Button) -> bool) -> u32 {
    use game::kbm::*;
    use gilrs::Button::*;
    let mut held = 0;
    for (button, bit) in [
        (South, 16),
        (East, 32),
        (Start, 64),
        (LeftTrigger, MENU_L1),
        (RightTrigger, MENU_R1),
        (West, MENU_SQUARE),
        // Keep the shop bit held across screen changes. Only the overview
        // consumes it, so closing a tab with Y down cannot reopen it.
        (North, MENU_NORTH | MENU_SHOP),
        (LeftThumb, MENU_ZOOM_OUT),
        (RightThumb, MENU_ZOOM_IN),
    ] {
        if pressed(button) {
            held |= bit;
        }
    }
    held
}

/// Apply gameplay magnification to the rendered eye. The compositor still
/// receives the original tracking pose and optical FOV from the runtime.
pub(super) fn eye_camera(
    base: &render::Camera,
    position: Vec3,
    orientation: Quat,
    fov: [f32; 4],
    magnification: f32,
) -> render::Camera {
    let mut camera = base.eye(position, orientation, fov);
    let magnification = magnification.max(1.0);
    camera.frustum_tangents = camera
        .frustum_tangents
        .map(|tangents| tangents.map(|tangent| tangent / magnification));
    camera
}

/// Top-left UV in the exact quad submitted by OpenXR. The backing atlas and its
/// vertical-flip workaround are transparent to the menu, which uses mono pixels.
pub(super) fn panel_hit(
    panel: (Vec3, Quat, [f32; 2]),
    aim: (Vec3, Quat),
) -> Option<[f32; 2]> {
    let (position, orientation, extent) = panel;
    tracking::panel_hit(position, orientation, extent, aim.0, aim.1 * Vec3::NEG_Z)
}

#[derive(Default)]
pub(super) struct MenuRay {
    epoch: Option<u32>,
    trigger: PanelTrigger,
}

impl MenuRay {
    pub(super) fn click(&mut self, hit: bool, trigger: bool, epoch: Option<u32>) -> bool {
        if epoch != self.epoch {
            *self = Self { epoch, ..Self::default() };
        }
        self.trigger.sample(hit, trigger).1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_narrows_both_asymmetric_eye_frusta_without_moving_the_eyes() {
        let base = render::Camera::default();
        let rotation = Quat::from_rotation_y(0.3);
        for (x, fov) in [
            (-0.032, [-0.8, 0.6, 0.7, -0.5]),
            (0.032, [-0.6, 0.8, 0.7, -0.5]),
        ] {
            let position = Vec3::new(x, 1.5, 0.0);
            let standard = base.eye(position, rotation, fov);
            let normal = eye_camera(&base, position, rotation, fov, 1.0);
            let zoomed = eye_camera(&base, position, rotation, fov, 2.0);
            assert_eq!(normal.view_proj(1.0), standard.view_proj(1.0));
            assert_eq!(zoomed.position, normal.position);
            assert_eq!(zoomed.orientation(), normal.orientation());
            assert_eq!(
                zoomed.frustum_tangents.unwrap(),
                normal.frustum_tangents.unwrap().map(|tangent| tangent * 0.5),
            );
            assert_ne!(zoomed.view_proj(1.0), normal.view_proj(1.0));
        }
    }

    #[test]
    fn ray_uses_rotated_panel_and_top_left_uv() {
        let rotation = Quat::from_rotation_y(0.8);
        let center = Vec3::new(1.0, 2.0, -3.0);
        let panel = (center, rotation, [2.4, 1.35]);
        let point = |x, y, z| center + rotation * Vec3::new(x, y, z);
        let uv = panel_hit(panel, (point(-0.6, 0.3375, 1.0), rotation)).unwrap();
        assert!(uv.into_iter().all(|v| (v - 0.25).abs() < 1e-5));
        assert_eq!(panel_hit(panel, (point(1.3, 0.0, 1.0), rotation)), None);
        assert_eq!(panel_hit(panel, (point(0.0, 0.0, -1.0), rotation)), None);
        let away = rotation * Quat::from_rotation_y(std::f32::consts::PI);
        assert_eq!(panel_hit(panel, (point(0.0, 0.0, 1.0), away)), None);
    }

    #[test]
    fn yaw_follows_the_head_and_is_stable_looking_straight_up() {
        for pitch in [0.0, 0.8, std::f32::consts::FRAC_PI_2] {
            let q = Quat::from_rotation_y(0.9) * Quat::from_rotation_x(pitch);
            assert!((tracking::heading(q) - 0.9).abs() < 1e-4);
        }
    }

    #[test]
    fn a_release_on_the_panel_arms_one_click_and_misses_clear_it() {
        let mut ray = MenuRay::default();
        assert!(!ray.click(true, true, Some(1)));
        assert!(!ray.click(true, false, Some(1)));
        assert!(ray.click(true, true, Some(1)));
        assert!(!ray.click(true, true, Some(1)));
        assert!(!ray.click(false, true, Some(1)));
        assert!(!ray.click(true, true, Some(1)));
        assert!(!ray.click(true, false, Some(1)));
        assert!(!ray.click(true, true, Some(2)));
        assert!(!ray.click(true, false, Some(2)));
        assert!(ray.click(true, true, Some(2)));
        assert!(!ray.click(false, false, None));
        assert!(!ray.click(true, true, Some(2)));
    }
}
