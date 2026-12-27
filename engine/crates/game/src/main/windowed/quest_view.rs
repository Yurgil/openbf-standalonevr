//! Translate OpenXR LOCAL eye poses into the gameplay camera's world space.

use core::fmath;
use core::sim::{buttons, PadState, TrackedArmReach, TrackedInfantry, TrackedWeapon, TrackedWeaponMount};
use core::vehicle::hover::quat_y;
use game::android::openxr::{XrFrame, XrPose, XrView};
use game::{
    soldier_vis::{SoldierVisuals, SupportGrip},
    walk::WalkSim,
};
use glam::{Mat4, Quat, Vec3};
use openbf_vr::tracking::{heading, Pose, World};
use render::{Camera, StereoView};

#[cfg(test)]
#[path = "quest_view/tests.rs"]
mod tests;

#[derive(Default)]
pub(super) struct QuestView {
    anchor: Option<TrackingAnchor>,
    trigger_armed: [bool; 2],
    cancel_pending: [bool; 2],
    pub(super) grenade: super::quest_grenade::Grenade,
    pub(super) support_grip: SupportGrip,
    pub(super) weapon_motion: super::quest_weapon::WeaponMotion,
    hand_status: Option<[bool; 2]>,
    timings: Vec<[f32; 4]>,
    last_size: Option<FrameSize>,
    previous_head: Option<Quat>,
    head_step_degrees: f32,
    // Frame counts in a timing window: still, head only, stick only, both.
    motion: [u16; 4],
    gpu_timings: [EyeGpuTiming; 2],
}

#[derive(Default)]
struct EyeGpuTiming {
    last_number: u64,
    count: u32,
    sections: game::bench::Sections,
}

#[derive(Clone, Copy)]
struct TrackingAnchor {
    epoch: u32,
    center: Vec3,
    align_yaw: Quat,
}

#[derive(Clone, Copy)]
pub(super) struct TrackingFrame {
    anchor: TrackingAnchor,
    views: [XrView; 2],
    head: Pose,
}

impl TrackingFrame {
    // In the same recentered, yaw-relative coordinates as the Touch grips.
    pub(super) fn left_belt(&self) -> Vec3 {
        let head = self.anchor.align_yaw * (self.head.position - self.anchor.center);
        let yaw = heading(self.anchor.align_yaw * self.head.orientation);
        head + quat_y(yaw) * Vec3::new(-0.21, -0.59, -0.06)
    }

    pub(super) fn grips(&self, hands: [[XrPose; 2]; 2]) -> [Option<Mat4>; 2] {
        let local = World::anchored(self.anchor.align_yaw, self.anchor.center, Vec3::ZERO);
        hands.map(|[grip, _]| {
            (grip.tracked != 0).then(|| {
                let pose = local.pose(Pose::new(grip.position, grip.orientation));
                Mat4::from_rotation_translation(pose.orientation, pose.position)
            })
        })
    }
}

struct WorldSpace {
    world: World,
    head: Pose,
    infantry: bool,
}

impl TrackingFrame {
    /// The same LOCAL-to-world space for both eyes and the audio listener.
    /// Clamp only the tracked soldier's head against geometry, preserving IPD.
    fn world_space(&self, base: &Camera, infantry: Option<&WalkSim>) -> WorldSpace {
        let anchor = self.anchor;
        let soldier = infantry.and_then(|walk| {
            let unit = walk.sim.unit(walk.player)?;
            let eye = walk.sim.tracked_infantry?.eye_origin(&walk.sim)?;
            Some((walk, unit.soldier.yaw, eye))
        });
        let world = if let Some((walk, yaw, eye)) = soldier {
            let rotation = quat_y(yaw) * anchor.align_yaw;
            World::anchored(rotation, anchor.center, eye).clip_head(self.head, |requested| {
                walk.sim.tracked_reach(walk.player, eye, requested, 0.08)
            })
        } else {
            World::anchored(base.orientation() * anchor.align_yaw, anchor.center, base.position)
        };
        WorldSpace { world, head: world.pose(self.head), infantry: soldier.is_some() }
    }

    fn listener(self, walk: &WalkSim) -> game::sounds::Listener {
        let space = self.world_space(
            &walk.camera(), walk.sim.tracks_infantry(walk.player).then_some(walk),
        );
        game::sounds::Listener::new(
            space.head.position,
            heading(space.head.orientation),
        )
    }
}

/// The ordinary camera-biased listener remains the fallback for flat, paused,
/// invalid tracking and non-Quest frames.
pub(super) fn listener(walk: &WalkSim, tracking: Option<TrackingFrame>) -> game::sounds::Listener {
    tracking.map_or_else(|| game::event_sounds::listener(walk), |head| head.listener(walk))
}

/// The two slots keep their own poses even when the draw switches hands.
pub(super) fn infantry(
    walk: &WalkSim,
    vis: Option<&SoldierVisuals>,
    tracking: Option<TrackingFrame>,
    hands: [[XrPose; 2]; 2],
    grips: [Option<Mat4>; 2],
) -> Option<(TrackedInfantry, [bool; 2])> {
    let u = walk.sim.unit(walk.player).filter(|u| u.can_use_first_person_view())?;
    if walk.sim.controlled_guided(walk.player).is_some()
        || walk.sim.controlled_droid(walk.player).is_some()
    {
        return None;
    }
    let slots = [
        Some((u.weapon_class, u.weapon_slot)),
        u.cur1.and_then(|i| u.held.get(usize::from(i))).map(|w| (w.class, w.slot)),
    ];
    let routed = slots.map(|slot| slot.is_some_and(|(class, _)| {
        walk.sim.weapon_classes[class].uses_tracked_aim()
    }));
    let mut input = TrackedInfantry {
        unit: walk.player,
        eye_offsets: vis.and_then(|vis| vis.tracked_eye_offsets(walk)),
        weapons: [None; 2],
        support_wrist: None,
        extra_spread_mdeg: [0; 2],
        trigger_enabled: [false; 2],
    };
    let eye = input.eye_origin(&walk.sim)?;
    let arms: [Option<TrackedArmReach>; 2] = if grips.iter().any(Option::is_some) {
        vis.map_or([None; 2], |vis| vis.tracked_arm_reaches(walk, eye))
    } else {
        [None; 2]
    };
    input.weapons = std::array::from_fn(|i| {
        let (class, slot) = slots[i].filter(|_| routed[i])?;
        let grip = grips[i]?.w_axis.truncate();
        let aim = hands[i][1];
        if aim.tracked == 0 {
            return None;
        }
        Some(TrackedWeapon {
            class,
            grip,
            aim: tracking?.anchor.align_yaw * Quat::from_array(aim.orientation).normalize(),
            mount: vis.map_or_else(TrackedWeaponMount::default, |vis| vis.tracked_mount(walk, class, slot, i)),
            arm: arms[i],
        })
    });
    Some((input, routed))
}

#[derive(Clone, Copy, PartialEq)]
struct FrameSize {
    atlas: (u32, u32),
    view: (u32, u32),
    world: (u32, u32),
    stereo: bool,
}

impl QuestView {
    pub(super) fn reset(&mut self) {
        self.anchor = None;
        self.release_triggers();
        self.hand_status = None;
        self.timings.clear();
        self.last_size = None;
        self.previous_head = None;
        self.head_step_degrees = 0.0;
        self.motion = [0; 4];
    }

    pub(super) fn tracking(&mut self, frame: Option<&XrFrame>, stereo: bool) -> Option<TrackingFrame> {
        if !stereo {
            self.anchor = None;
            self.previous_head = None;
            return None;
        }
        let frame = frame?;
        let epoch = frame.tracking_epoch();
        let Some(views) = frame.stereo_views() else {
            self.previous_head = None;
            return None;
        };
        if self.anchor.is_some_and(|anchor| anchor.epoch != epoch) {
            self.anchor = None;
            self.previous_head = None;
            self.release_triggers();
        }
        let head = Pose::midpoint(views.map(|eye| Pose::new(eye.position, eye.orientation)));
        let anchor = *self.anchor.get_or_insert_with(|| TrackingAnchor {
            epoch,
            center: head.position,
            align_yaw: quat_y(-heading(head.orientation)),
        });
        Some(TrackingFrame { anchor, views, head })
    }

    pub(super) fn eyes(
        &mut self,
        tracking: TrackingFrame,
        base: &Camera,
        infantry: Option<&WalkSim>,
        magnification: f32,
    ) -> (Camera, [StereoView; 2], f32) {
        let views = tracking.views;
        let head = tracking.head.orientation;
        self.head_step_degrees = self.previous_head.replace(head).map_or(0.0, |previous| {
            let dot = previous.dot(head).abs().clamp(0.0, 1.0);
            (2.0 * fmath::atan2((1.0 - dot * dot).sqrt(), dot)).to_degrees()
        });
        let mut base = *base;
        let space = tracking.world_space(&base, infantry);
        let head_rotation = space.head.orientation;
        let center = if space.infantry {
            base.near = 0.045;
            Camera {
                frustum_tangents: None,
                ..base.eye(space.head.position, head_rotation, [0.0; 4])
            }
        } else {
            base
        };
        let eyes = views.map(|view| {
            let pose = space.world.pose(Pose::new(view.position, view.orientation));
            StereoView {
                camera: super::quest_presentation::eye_camera(
                    &base, pose.position, pose.orientation, view.fov, magnification,
                ),
                rect: view.rect,
            }
        });
        (center, eyes, heading(head_rotation))
    }

    pub(super) fn release_triggers(&mut self) {
        self.cancel_weapon_actions();
        self.support_grip.invalidate();
        self.weapon_motion = Default::default();
    }

    fn cancel_weapon_actions(&mut self) {
        self.grenade.reset();
        self.trigger_armed = [false; 2];
        self.cancel_pending = [true; 2];
    }

    pub(super) fn consumed(&mut self, ticks: u32) {
        if ticks != 0 {
            self.grenade.consumed();
            self.cancel_pending = [false; 2];
        }
    }

    pub(super) fn infantry_pad(
        &mut self, mut pad: PadState, tracked: Option<[bool; 2]>, routed: [bool; 2],
        supporting: bool, campaign_popup_up: bool,
    ) -> (PadState, [bool; 2]) {
        if self.hand_status != tracked {
            if let Some([right, left]) = tracked {
                game::android_log(&format!("Quest first-person tracking right={right} left={left}"));
            }
            self.hand_status = tracked;
        }
        let Some(mut hands) = tracked else {
            self.release_triggers();
            return (pad, [false; 2]);
        };
        pad.ry = 0;
        pad.my = 0;
        pad.fire_lag = 0;
        if campaign_popup_up {
            // The resume gate masks a held trigger. Cancel charge and windup
            // on the next tick so that zero cannot release either action.
            self.cancel_weapon_actions();
            pad.buttons &= !(buttons::FIRE | buttons::SECONDARY_FIRE);
            return (pad, [false; 2]);
        }
        if supporting {
            hands[1] = false;
            pad.buttons &= !buttons::SECONDARY_FIRE;
        }
        let mut enabled = [false; 2];
        for (i, button) in [buttons::FIRE, buttons::SECONDARY_FIRE].into_iter().enumerate() {
            self.cancel_pending[i] |= !hands[i];
            self.trigger_armed[i] = hands[i] && (self.trigger_armed[i] || !pad.pressed(button));
            enabled[i] = self.trigger_armed[i] && !self.cancel_pending[i];
            if routed[i] && !enabled[i] {
                pad.buttons &= !button;
            }
        }
        (pad, enabled)
    }

    /// CPU-side intervals include OpenXR pacing. GPU timestamps are reported
    /// separately for each eye when the diagnostic flag is enabled.
    pub(super) fn timing(
        &mut self,
        atlas: (u32, u32),
        view: (u32, u32),
        world: (u32, u32),
        stereo: bool,
        scale: f32,
        samples: u32,
        anisotropy: u16,
        timings_ms: [f32; 4],
        stick_turn: bool,
        gpu_samples: Option<[render::GpuEyeSample<'_>; 2]>,
    ) {
        const SAMPLE_COUNT: usize = 240;
        let size = FrameSize { atlas, view, world, stereo };
        let mode = if stereo { "stereo" } else { "flat" };
        let (width, height) = view;
        let (world_width, world_height) = world;
        if self.last_size != Some(size) {
            self.timings.clear();
            self.motion = [0; 4];
            self.reset_gpu_timings(gpu_samples);
            self.last_size = Some(size);
            game::android_log(&format!(
                "Quest raster {mode} atlas={}x{} view={width}x{height} world={world_width}x{world_height} scale={scale:.2} MSAA={samples}x anisotropy={anisotropy}x",
                atlas.0, atlas.1,
            ));
            return;
        }
        if timings_ms[0] > 500.0 {
            self.timings.clear();
            self.motion = [0; 4];
            self.reset_gpu_timings(gpu_samples);
            return;
        }
        if stereo {
            let head_turn = self.head_step_degrees > 0.025 * timings_ms[0];
            self.motion[usize::from(head_turn) + 2 * usize::from(stick_turn)] += 1;
            if let Some(samples) = gpu_samples {
                self.record_gpu_timings(samples);
            }
        }
        self.timings.push(timings_ms);
        if self.timings.len() < SAMPLE_COUNT {
            return;
        }
        let mut percentiles = [[0.0; 2]; 4];
        for (metric, output) in percentiles.iter_mut().enumerate() {
            self.timings.sort_unstable_by(|a, b| a[metric].total_cmp(&b[metric]));
            *output = [self.timings[SAMPLE_COUNT / 2 - 1][metric], self.timings[SAMPLE_COUNT * 95 / 100 - 1][metric]];
        }
        self.timings.clear();
        let [interval, render, acquire, end] = percentiles;
        let [still, head, stick, both] = std::mem::take(&mut self.motion);
        game::android_log(&format!(
            "Quest frames {mode} n={SAMPLE_COUNT} atlas={}x{} view={width}x{height} world={world_width}x{world_height} scale={scale:.2} interval_ms_p50/p95={:.2}/{:.2} render_cpu_ms_p50/p95={:.2}/{:.2} image_wait_ms_p50/p95={:.2}/{:.2} xr_end_ms_p50/p95={:.2}/{:.2} motion_still/head/stick/both={still}/{head}/{stick}/{both}",
            atlas.0, atlas.1, interval[0], interval[1], render[0], render[1], acquire[0], acquire[1], end[0], end[1],
        ));
    }

    fn reset_gpu_timings(&mut self, samples: Option<[render::GpuEyeSample<'_>; 2]>) {
        if let Some(samples) = samples {
            for (eye, sample) in self.gpu_timings.iter_mut().zip(samples) {
                *eye = EyeGpuTiming { last_number: sample.number, ..Default::default() };
            }
        }
    }

    fn record_gpu_timings(&mut self, samples: [render::GpuEyeSample<'_>; 2]) {
        const REPORT_INTERVAL: u32 = 60;
        for (side, (eye, sample)) in ["left", "right"]
            .into_iter()
            .zip(self.gpu_timings.iter_mut().zip(samples))
        {
            if sample.number == eye.last_number || sample.sections.is_empty() {
                continue;
            }
            eye.last_number = sample.number;
            eye.sections.add(sample.sections);
            eye.count += 1;
            if eye.count == REPORT_INTERVAL {
                let (sections, count) = std::mem::take(&mut eye.sections).means();
                eye.count = 0;
                let total: f64 = sections.iter().map(|(_, ms)| ms).sum();
                let breakdown = sections.iter()
                    .map(|(label, ms)| format!("{label}={ms:.3}"))
                    .collect::<Vec<_>>().join("; ");
                game::android_log(&format!("Quest GPU eye={side} n={count} mean_ms={total:.3} {breakdown}"));
            }
        }
    }
}
