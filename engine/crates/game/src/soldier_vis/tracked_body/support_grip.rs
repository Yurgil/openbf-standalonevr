//! Quest's optional left-hand grip on a right-hand weapon.

use super::{Body, Move, SoldierVisuals, PALM};
use crate::soldier_vis::weapon_in_hand;
use crate::walk::WalkSim;
use core::sim::{TrackedInfantry, TrackedWeapon, TrackedWeaponMount};
use core::unit::UnitHandle;
use core::vehicle::hover::quat_y;
use glam::{Mat3, Mat4, Quat, Vec3};

// PROVISIONAL: measure: successful and missed grabs with Touch Plus on Quest 3.
const GRAB_RADIUS: f32 = 0.13;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WeaponInHand(UnitHandle, usize, u8);

#[derive(Clone, Copy)]
struct Attachment {
    weapon: WeaponInHand,
    wrist: Mat4,
}

#[derive(Default)]
pub struct SupportGrip {
    pressed: bool,
    consumed: bool,
    attachment: Option<Attachment>,
}

impl SupportGrip {
    pub fn consumes_press(&self) -> bool {
        self.consumed
    }

    pub fn invalidate(&mut self) {
        self.attachment = None;
    }

    fn sample(&mut self, pressed: bool, grab: impl FnOnce() -> Option<Attachment>) {
        if !pressed {
            *self = Self::default();
        } else if !std::mem::replace(&mut self.pressed, true) {
            self.attachment = grab();
            self.consumed = self.attachment.is_some();
        }
    }

    /// Run once for each Touch sample, before mapping the grip to a pad action.
    pub fn update(
        &mut self,
        pressed: bool,
        walk: &WalkSim,
        vis: Option<&SoldierVisuals>,
        input: Option<&mut TrackedInfantry>,
        left: Option<Vec3>,
        displayed: Option<TrackedWeapon>,
    ) {
        self.sample(pressed, || {
            let input = input.as_deref()?;
            let (key, weapon) = primary(walk, input)?;
            let left = left?;
            let wrist = vis?.support_wrist(walk, key, weapon.mount)?;
            let palm = wrist.transform_point3(PALM);
            let eye = input.eye_origin(&walk.sim)?;
            let unit = walk.sim.unit(input.unit)?;
            // Test the fore-end that the player can see. Steering below still
            // uses the two live controllers, without filtering the hand twice.
            let visible = displayed.filter(|pose| pose.class == key.1).unwrap_or(*weapon);
            let model = walk.sim.tracked_weapon_model_at(input.unit, visible, eye)?;
            let left_world = eye + quat_y(unit.soldier.yaw) * left;
            (left_world.distance_squared(model.transform_point3(palm)) <= GRAB_RADIUS * GRAB_RADIUS
                && supported_aim(*weapon, palm, left).is_some())
                .then_some(Attachment { weapon: key, wrist })
        });
        if let Some(input) = input {
            self.apply(walk, input, left);
        } else {
            self.invalidate();
        }
    }

    /// Reuse the latch after stepping/interpolating the soldier, without
    /// treating the same controller sample as another button press.
    pub fn apply(&mut self, walk: &WalkSim, input: &mut TrackedInfantry, left: Option<Vec3>) {
        let Some(grip) = self.attachment else { return };
        let aim = primary(walk, input)
            .filter(|(key, _)| *key == grip.weapon)
            .and_then(|(_, weapon)| {
                supported_aim(*weapon, grip.wrist.transform_point3(PALM), left?)
            });
        if let Some(aim) = aim {
            input.weapons[0].as_mut().unwrap().aim = aim;
            input.support_wrist = Some(grip.wrist);
        } else {
            self.invalidate();
        }
    }
}

fn primary<'a>(walk: &WalkSim, input: &'a TrackedInfantry) -> Option<(WeaponInHand, &'a TrackedWeapon)> {
    let unit = walk.sim.unit(input.unit)?;
    let weapon = input.weapons[0].as_ref()?;
    let hand = weapon_in_hand(unit, &walk.sim.weapon_classes);
    (unit.active_channel == 0 && hand.class == weapon.class && !hand.hidden)
        .then_some((WeaponInHand(input.unit, hand.class, hand.slot), weapon))
}

fn supported_aim(weapon: TrackedWeapon, palm: Vec3, left: Vec3) -> Option<Quat> {
    let hands = left - weapon.grip;
    // A nearly overlapping or reversed pair cannot define a stable pointing direction.
    let separation = hands.length();
    if separation < 0.08 {
        return None;
    }
    let expected = (weapon.model_rotation(Quat::IDENTITY) * (palm - weapon.mount.grip))
        .try_normalize()?;
    let direction = hands / separation;
    if expected.dot(direction) < -0.5 {
        return None;
    }
    Some((Quat::from_rotation_arc(expected, direction) * weapon.aim).normalize())
}

fn long_weapon(bank: Option<&str>, class: &str) -> bool {
    match bank.map(|bank| bank.split_once('_').map_or(bank, |(_, stem)| stem)) {
        Some("rifle" | "bazooka" | "bdroid") => true,
        // These BF1 classes have a long-gun model and no authored animation bank.
        None => matches!(class, "tat_weap_inf_tuskenrifle" | "gar_weap_inf_rifle"
            | "gar_weap_inf_torpedo_launcher"),
        _ => false,
    }
}

impl SoldierVisuals {
    fn support_wrist(&self, walk: &WalkSim, key: WeaponInHand, mount: TrackedWeaponMount) -> Option<Mat4> {
        let WeaponInHand(unit, class, slot) = key;
        let unit = walk.sim.unit(unit)?;
        let weapon = &walk.sim.weapon_classes[class];
        if !weapon.uses_tracked_aim() || weapon.thrown.is_some() || unit.weapon.melee.is_some() {
            return None;
        }
        let animations = self.native.get(&unit.team)
            .map_or(&self.anim[usize::from(unit.team.min(1))], |side| &side.anim);
        let anim = animations.get(usize::from(unit.spec.class))?;
        let bank = anim.banks.iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&weapon.name))
            .map(|(_, bank)| bank.as_str());
        if !long_weapon(bank, &weapon.name) {
            return None;
        }

        let (min, max) = self.weapon_for(unit.team, unit.spec.class, slot)?.bounds?;
        let asset = self.asset_for(unit.team, unit.spec.class)?;
        let rig = asset.tracked_rig.as_ref()?;
        let skel = &asset.asset.skeleton;
        let authored = asset.rig.as_ref().and_then(|animations| {
            let set = animations.weapon_set(&anim.family, bank.unwrap_or("rifle"));
            let (upper, lower) = animations.body_slots(set, Body::Feet(0, Move::Idle), false);
            let clip = asset.asset.clips.get(upper.or(lower)?.clip)?;
            let joints = skel.posed_globals(&clip.sample_frame(skel, 0));
            let attachment = skel.index_of("hp_weapons")?;
            Some(joints[attachment].inverse() * joints[rig.arms[1].wrist])
        });
        front_wrist(mount, min, max, authored)
    }
}

fn front_wrist(mount: TrackedWeaponMount, min: Vec3, max: Vec3, authored: Option<Mat4>) -> Option<Mat4> {
    let forward = mount.bore.z_axis;
    // PROVISIONAL: measure: palm alignment on Quest 3 for each long-gun pose.
    let behind = min - Vec3::splat(0.06);
    let ahead = max + Vec3::splat(0.06);
    let fits = |palm: Vec3| {
        palm.cmpge(behind).all() && palm.cmple(ahead).all()
            && (palm - mount.grip).dot(forward) >= 0.13
    };
    if let Some(wrist) = authored.filter(|wrist| fits(wrist.transform_point3(PALM))) {
        return Some(wrist);
    }

    // Some launcher clips leave the left arm down. Place an underhand grip
    // below the bore at the fore-end of the actual model.
    let length = (mount.muzzle - mount.grip).dot(forward);
    let depth = (length * 0.5).clamp(0.18, 0.34);
    let palm = (mount.muzzle + forward * (depth - length) - mount.bore.y_axis * 0.09)
        .clamp(min, max);
    if !fits(palm) {
        return None;
    }
    let axes = mount.bore * Mat3::from_cols(Vec3::Z, Vec3::NEG_X, Vec3::NEG_Y);
    Some(Mat4::from_rotation_translation(Quat::from_mat3(&axes), palm - axes * PALM))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grip_requires_a_fresh_press_and_consumes_it_until_release() {
        let candidate = Attachment {
            weapon: WeaponInHand(UnitHandle { index: 0, gen: 0 }, 1, 2),
            wrist: Mat4::IDENTITY,
        };
        let mut grip = SupportGrip::default();
        grip.sample(true, || None);
        grip.sample(true, || panic!("moving into range while held cannot grab"));
        assert!(!grip.consumes_press());
        grip.sample(false, || None);
        grip.sample(true, || Some(candidate));
        assert_eq!(grip.attachment.unwrap().weapon, candidate.weapon);
        assert!(grip.consumes_press());
        grip.invalidate();
        grip.sample(true, || panic!("switching weapon while held cannot grab again"));
        assert!(grip.attachment.is_none());
        assert!(grip.consumes_press());
        grip.sample(false, || None);
        assert!(!grip.consumes_press());
        grip.sample(true, || Some(candidate));
        assert!(grip.attachment.is_some());
    }

    #[test]
    fn only_known_long_gun_banks_allow_a_grip() {
        for bank in ["rifle", "human_rifle", "bazooka", "bdroid"] {
            assert!(long_weapon(Some(bank), "weapon"));
        }
        for bank in ["pistol", "human_sabre", "lightsabre", "grenade", "tool", "unknown"] {
            assert!(!long_weapon(Some(bank), "weapon"));
        }
        assert!(!long_weapon(None, "unknown"));
        assert!(long_weapon(None, "tat_weap_inf_tuskenrifle"));
    }

    #[test]
    fn second_hand_rotates_the_bore_around_the_primary_palm() {
        let mut weapon = TrackedWeapon {
            class: 0,
            grip: Vec3::new(0.23, -0.41, -0.21),
            aim: Quat::from_rotation_z(0.25),
            arm: None,
            mount: TrackedWeaponMount {
                grip: Vec3::new(0.0, -0.07, -0.1),
                muzzle: Vec3::Z,
                ..TrackedWeaponMount::default()
            },
        };
        let palm = Vec3::new(0.05, 0.03, 0.28);
        let span = weapon.model_rotation(Quat::IDENTITY) * (palm - weapon.mount.grip);
        let turn = Quat::from_axis_angle(span.cross(Vec3::Y).normalize(), 0.4);
        let left = weapon.grip + turn * span;
        let barrel = turn * (weapon.aim * Vec3::NEG_Z);
        weapon.aim = supported_aim(weapon, palm, left).unwrap();
        let rotation = weapon.model_rotation(Quat::IDENTITY);
        assert!((weapon.aim * Vec3::NEG_Z).distance(barrel) < 1e-5);
        assert!((weapon.grip + rotation * (palm - weapon.mount.grip)).distance(left) < 1e-5);
        assert!(supported_aim(weapon, palm, weapon.grip).is_none());
        assert!(supported_aim(weapon, palm, 2.0 * weapon.grip - left).is_none());
    }

    #[test]
    #[ignore = "requires a headless GPU and both games' baked classes, soldiers and weapons"]
    fn baked_rifles_and_launchers_accept_a_real_fore_end_grip() {
        use crate::{roster, walk::TeamTemplate};
        let root = std::path::PathBuf::from(std::env::var_os("OPENBF_ASSETS_DIR").unwrap());
        // Only the renderer path reads the mesh bounds used for a grab.
        let mut renderer = render::Renderer::new_headless(64, 64).unwrap();
        for game in ["bf1", "bf2"] {
            let db = roster::load_classdb(&root.join("classes"), game, &["all", "imp", "rep", "cis"]).unwrap();
            for faction in ["all", "imp", "rep", "cis"] {
                let classes = roster::default_classes(game, faction).unwrap();
                let heavy = match (game, faction) {
                    ("bf2", "rep") => Some("rep_inf_ep3_officer"),
                    ("bf2", "all") => Some("all_inf_engineer"),
                    _ => None,
                };
                for name in classes[..2].iter().copied().chain(heavy) {
                    let kit = roster::ClassRoster::build(&db, name, 0, None).unwrap();
                    // The Super Battle Droid's primary is on its wrist.
                    if kit.weapon.name.contains("_wrist_") {
                        continue;
                    }
                    let mut team = TeamTemplate::default_trooper();
                    team.classes[0].geometry = kit.geometry;
                    team.classes[0].weapon_geometry = kit.weapon_geometry;
                    team.classes[0].anim = kit.anim;
                    let vis = SoldierVisuals::load(&mut renderer, &root, game, &[team.clone(), team]);
                    let mut walk = WalkSim::new(7, Vec3::ZERO, None);
                    let class = walk.sim.add_weapon_class(kit.weapon);
                    let unit = walk.sim.unit_mut(walk.player).unwrap();
                    unit.weapon_class = class;
                    unit.weapon_slot = kit.weapon_slot;
                    unit.first_person = true;
                    let key = WeaponInHand(walk.player, class, kit.weapon_slot);
                    let mount = vis.tracked_mount(&walk, class, kit.weapon_slot, 0);
                    let wrist = vis.support_wrist(&walk, key, mount)
                        .unwrap_or_else(|| panic!("missing fore-end on {game} {name}"));
                    let span = wrist.transform_point3(PALM) - mount.grip;
                    let gun = TrackedWeapon {
                        class, mount, arm: None, aim: Quat::IDENTITY, grip: Vec3::new(0.2, -0.2, -0.25),
                    };
                    let left = gun.grip + gun.model_rotation(Quat::IDENTITY) * span;
                    let mut input = TrackedInfantry {
                        unit: walk.player, weapons: [Some(gun), None], eye_offsets: None,
                        support_wrist: None, trigger_enabled: [true; 2], extra_spread_mdeg: [0; 2],
                    };
                    let mut grip = SupportGrip::default();
                    grip.update(true, &walk, Some(&vis), Some(&mut input), Some(left), None);
                    assert!(input.support_wrist.is_some(), "{game} {name}");
                    // A quick controller sweep has moved the raw gun away.
                    // The palm still touches the gun in the last stereo frame.
                    input.weapons[0].as_mut().unwrap().grip.x += 0.16;
                    input.support_wrist = None;
                    let mut moving = SupportGrip::default();
                    moving.update(true, &walk, Some(&vis), Some(&mut input), Some(left), Some(gun));
                    assert!(input.support_wrist.is_some(), "{game} {name} during turn");
                    println!("{game} {name}: fore-end at {:.0} mm", span.length() * 1000.0);
                }
            }
        }
    }

    #[test]
    fn fore_end_uses_the_authored_hand_or_a_point_on_the_model() {
        let mount = TrackedWeaponMount { muzzle: Vec3::Z, ..TrackedWeaponMount::default() };
        let min = Vec3::new(-0.07, -0.1, -0.4);
        let max = Vec3::new(0.07, 0.12, 1.0);
        let wrist = Mat4::from_translation(Vec3::new(0.0, -0.1, 0.25));
        assert_eq!(front_wrist(mount, min, max, Some(wrist)), Some(wrist));
        let far = Mat4::from_translation(Vec3::new(0.7, -0.3, 0.8));
        let palm = front_wrist(mount, min, max, Some(far)).unwrap().transform_point3(PALM);
        assert!(palm.z > 0.13 && palm.z < 0.5);
        assert!(palm.cmpge(min).all() && palm.cmple(max).all());
        assert!(front_wrist(mount, min, Vec3::new(0.07, 0.12, 0.08), None).is_none());
    }
}
