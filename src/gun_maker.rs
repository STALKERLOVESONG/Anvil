//! Gun Maker: build a custom Footlong (H3VR2) gun in Anvil and export it as a
//! `.mustard` item pack for H3VR2Lib.
//!
//! A gun is an ordinary Anvil map with a [`GunSpec`] attached. In a gun map
//! **1 stud = 1 cm**, the gun's origin is the world origin, the muzzle points
//! along **+Z** and **+Y** is up. The map holds:
//!
//! - **parts**: any objects (blockout brushes, meshes, imported models) given a
//!   role (frame, slide, bolt, trigger, hammer, magazine...). Parts with the same
//!   role export together as one model.
//! - **points**: small arrow markers (the arrow is the point's forward, the fin
//!   its up) for where things are: grips and their hand poses, the muzzle, the
//!   sights, the ejection port, and the two ends of every moving part's motion
//!   (slide rest / back, trigger rest / pulled, magazine going in / seated...).
//!
//! The game supplies the mechanics: a custom gun is built on a gun the player
//! owns (its action, magazines, rounds and sounds). The pack holds only data
//! (JSON and glTF models), never code or game assets.
//!
//! ```text
//! <id>.mustard (zip)
//!   manifest.json             type "items", the item files
//!   items/<id>.json           roles, points, moving parts, grips + hand poses
//!   models/<id>/<role>.glb    one model per part role, in its pivot's space
//! ```
//! Item files use glTF space: meters, Y up, right-handed, quaternions [x, y, z, w].

use crate::map::{Kind, Map, Material, Object, Shape};
use crate::mesh::ModelCache;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write as _;
use std::path::Path;

/// Meters per stud in a gun map.
pub const METERS_PER_STUD: f32 = 0.01;

/// Bumped when items/<id>.json changes in a way old loaders can't read.
pub const ITEM_FORMAT: u32 = 2;

// ------------------------------------------------------------------ spec

/// What a part does. Parts with a moving role ride on the base gun's matching mechanism.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    Frame,
    Slide,
    Bolt,
    ChargingHandle,
    Trigger,
    Hammer,
    Magazine,
    MagRelease,
    Safety,
    Selector,
    Barrel,
    Stock,
    Sight,
    Foregrip,
    Decor,
}

impl Role {
    pub const ALL: [Role; 15] = [
        Role::Frame,
        Role::Slide,
        Role::Bolt,
        Role::ChargingHandle,
        Role::Trigger,
        Role::Hammer,
        Role::Magazine,
        Role::MagRelease,
        Role::Safety,
        Role::Selector,
        Role::Barrel,
        Role::Stock,
        Role::Sight,
        Role::Foregrip,
        Role::Decor,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Role::Frame => "Frame / receiver",
            Role::Slide => "Slide",
            Role::Bolt => "Bolt / bolt carrier",
            Role::ChargingHandle => "Charging handle",
            Role::Trigger => "Trigger",
            Role::Hammer => "Hammer / striker",
            Role::Magazine => "Magazine",
            Role::MagRelease => "Magazine release",
            Role::Safety => "Safety",
            Role::Selector => "Fire selector",
            Role::Barrel => "Barrel",
            Role::Stock => "Stock",
            Role::Sight => "Sights / optic",
            Role::Foregrip => "Handguard / foregrip",
            Role::Decor => "Other (fixed)",
        }
    }

    /// File-name and JSON key.
    pub fn key(self) -> &'static str {
        match self {
            Role::Frame => "frame",
            Role::Slide => "slide",
            Role::Bolt => "bolt",
            Role::ChargingHandle => "charging_handle",
            Role::Trigger => "trigger",
            Role::Hammer => "hammer",
            Role::Magazine => "magazine",
            Role::MagRelease => "mag_release",
            Role::Safety => "safety",
            Role::Selector => "selector",
            Role::Barrel => "barrel",
            Role::Stock => "stock",
            Role::Sight => "sight",
            Role::Foregrip => "foregrip",
            Role::Decor => "decor",
        }
    }

    /// Which of the base gun's moving pieces this part rides on ("root" = the gun itself).
    pub fn follow(self) -> &'static str {
        match self {
            Role::Slide => "slide",
            Role::Bolt => "bolt",
            Role::ChargingHandle => "charging_handle",
            Role::Trigger => "trigger",
            Role::Hammer => "hammer",
            Role::Magazine => "magazine",
            Role::MagRelease => "mag_release",
            Role::Safety => "safety",
            Role::Selector => "selector",
            _ => "root",
        }
    }

    /// The points that pivot this part (rest) and show its other end of travel, if it moves.
    pub fn motion(self) -> Option<(Point, Point)> {
        match self {
            Role::Slide => Some((Point::SlideRest, Point::SlideBack)),
            Role::Bolt => Some((Point::BoltRest, Point::BoltBack)),
            Role::ChargingHandle => Some((Point::ChargingRest, Point::ChargingBack)),
            Role::Trigger => Some((Point::TriggerRest, Point::TriggerPulled)),
            Role::Hammer => Some((Point::HammerRest, Point::HammerCocked)),
            Role::Magazine => Some((Point::MagSeated, Point::MagStart)),
            Role::Safety => Some((Point::SafetyOff, Point::SafetyOn)),
            Role::Selector => Some((Point::SelectorSafe, Point::SelectorAuto)),
            _ => None,
        }
    }
}

/// A named place on the gun.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Point {
    GripMain,
    GripSupport,
    GripSlide,
    Muzzle,
    SightRear,
    SightFront,
    EjectPort,
    StockEnd,
    SlideRest,
    SlideBack,
    BoltRest,
    BoltBack,
    ChargingRest,
    ChargingBack,
    TriggerRest,
    TriggerPulled,
    HammerRest,
    HammerCocked,
    MagSeated,
    MagStart,
    MagEject,
    SafetyOff,
    SafetyOn,
    SelectorSafe,
    SelectorAuto,
    /// The base gun's attachment mounts (rails, muzzle threads) in its own order: mount_0..mount_3.
    Mount0,
    Mount1,
    Mount2,
    Mount3,
    Sling,
}

impl Point {
    pub const ALL: [Point; 30] = [
        Point::GripMain,
        Point::GripSupport,
        Point::GripSlide,
        Point::Muzzle,
        Point::SightRear,
        Point::SightFront,
        Point::EjectPort,
        Point::StockEnd,
        Point::SlideRest,
        Point::SlideBack,
        Point::BoltRest,
        Point::BoltBack,
        Point::ChargingRest,
        Point::ChargingBack,
        Point::TriggerRest,
        Point::TriggerPulled,
        Point::HammerRest,
        Point::HammerCocked,
        Point::MagSeated,
        Point::MagStart,
        Point::MagEject,
        Point::SafetyOff,
        Point::SafetyOn,
        Point::SelectorSafe,
        Point::SelectorAuto,
        Point::Mount0,
        Point::Mount1,
        Point::Mount2,
        Point::Mount3,
        Point::Sling,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Point::GripMain => "grip_main",
            Point::GripSupport => "grip_support",
            Point::GripSlide => "grip_slide",
            Point::Muzzle => "muzzle",
            Point::SightRear => "sight_rear",
            Point::SightFront => "sight_front",
            Point::EjectPort => "eject_port",
            Point::StockEnd => "stock_end",
            Point::SlideRest => "slide_rest",
            Point::SlideBack => "slide_back",
            Point::BoltRest => "bolt_rest",
            Point::BoltBack => "bolt_back",
            Point::ChargingRest => "charging_rest",
            Point::ChargingBack => "charging_back",
            Point::TriggerRest => "trigger_rest",
            Point::TriggerPulled => "trigger_pulled",
            Point::HammerRest => "hammer_rest",
            Point::HammerCocked => "hammer_cocked",
            Point::MagSeated => "mag_seated",
            Point::MagStart => "mag_start",
            Point::MagEject => "mag_eject",
            Point::SafetyOff => "safety_off",
            Point::SafetyOn => "safety_on",
            Point::SelectorSafe => "selector_safe",
            Point::SelectorAuto => "selector_auto",
            Point::Mount0 => "mount_0",
            Point::Mount1 => "mount_1",
            Point::Mount2 => "mount_2",
            Point::Mount3 => "mount_3",
            Point::Sling => "sling",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Point::GripMain => "Main grip (shooting hand)",
            Point::GripSupport => "Support grip (other hand)",
            Point::GripSlide => "Slide / bolt grab (racking)",
            Point::Muzzle => "Muzzle (bullets leave here, forward)",
            Point::SightRear => "Rear sight",
            Point::SightFront => "Front sight",
            Point::EjectPort => "Ejection port (casings leave here, forward)",
            Point::StockEnd => "Stock end (shoulder)",
            Point::SlideRest => "Slide: closed (pivot)",
            Point::SlideBack => "Slide: fully back",
            Point::BoltRest => "Bolt: closed (pivot)",
            Point::BoltBack => "Bolt: fully back",
            Point::ChargingRest => "Charging handle: forward (pivot)",
            Point::ChargingBack => "Charging handle: pulled",
            Point::TriggerRest => "Trigger: at rest (pivot)",
            Point::TriggerPulled => "Trigger: pulled",
            Point::HammerRest => "Hammer: down (pivot)",
            Point::HammerCocked => "Hammer: cocked",
            Point::MagSeated => "Magazine: seated (pivot)",
            Point::MagStart => "Magazine: starts going in",
            Point::MagEject => "Magazine: drops out to",
            Point::SafetyOff => "Safety: off (pivot)",
            Point::SafetyOn => "Safety: on",
            Point::SelectorSafe => "Selector: safe (pivot)",
            Point::SelectorAuto => "Selector: full auto",
            Point::Mount0 => "Rail / mount 1 (base gun's 1st)",
            Point::Mount1 => "Rail / mount 2 (base gun's 2nd)",
            Point::Mount2 => "Rail / mount 3 (base gun's 3rd)",
            Point::Mount3 => "Rail / mount 4 (base gun's 4th)",
            Point::Sling => "Sling swivel",
        }
    }

    /// A short code drawn on the point's label in the 3D view.
    pub fn icon(self) -> &'static str {
        match self {
            Point::GripMain => "G1",
            Point::GripSupport => "G2",
            Point::GripSlide => "RK",
            Point::Muzzle => "MZ",
            Point::SightRear => "RS",
            Point::SightFront => "FS",
            Point::EjectPort => "EJ",
            Point::StockEnd => "ST",
            Point::SlideRest | Point::SlideBack => "SL",
            Point::BoltRest | Point::BoltBack => "BO",
            Point::ChargingRest | Point::ChargingBack => "CH",
            Point::TriggerRest | Point::TriggerPulled => "TR",
            Point::HammerRest | Point::HammerCocked => "HM",
            Point::MagSeated | Point::MagStart | Point::MagEject => "MW",
            Point::SafetyOff | Point::SafetyOn => "SF",
            Point::SelectorSafe | Point::SelectorAuto => "FM",
            Point::Mount0 | Point::Mount1 | Point::Mount2 | Point::Mount3 => "RL",
            Point::Sling => "SG",
        }
    }

    /// What the point does in the game, in a sentence or two (tooltips and the help panel).
    pub fn help(self) -> &'static str {
        match self {
            Point::GripMain => "Where your shooting hand holds the gun. The hand shows here in the game pose it will use: the arrow runs along the fingers' wrap (toward the muzzle), the fin is the back of the hand. Required.",
            Point::GripSupport => "Where the other hand holds (handguard, foregrip, pump, or the pistol's support hand). Optional but needed for two-handed guns.",
            Point::GripSlide => "Where the hand grabs to rack the slide, bolt or charging handle. Optional.",
            Point::Muzzle => "Bullets, flash and suppressors come out here, along the arrow. Required.",
            Point::SightRear | Point::SightFront => "The iron sights: the aiming line runs from the rear through the front sight. Saved in the pack for reference; the game aims down the base gun's sights for now.",
            Point::EjectPort => "Spent casings fly out here, along the arrow. Recommended.",
            Point::StockEnd => "Where the stock meets the shoulder. Saved for reference; the base gun's stock is used.",
            Point::SlideRest | Point::BoltRest | Point::ChargingRest => "The part's pivot when it's closed / forward. With the 'fully back' point it sets how far it travels.",
            Point::SlideBack | Point::BoltBack | Point::ChargingBack => "Where the part is when it's pulled fully back: the other end of its travel.",
            Point::TriggerRest | Point::HammerRest | Point::SafetyOff | Point::SelectorSafe => "The part's pivot at rest: it turns or slides around this point.",
            Point::TriggerPulled | Point::HammerCocked | Point::SafetyOn | Point::SelectorAuto => "The part's pose at its other end: turn (or move) this arrow to how far it goes.",
            Point::MagSeated => "The magazine well: where the magazine sits when it's in (its pivot). Line the magazine part up with it. Required if the gun takes magazines.",
            Point::MagStart => "Where the magazine starts sliding in: it travels from here to the seated point as it goes in.",
            Point::MagEject => "Where a released magazine slides out to before it falls free.",
            Point::Mount0 | Point::Mount1 | Point::Mount2 | Point::Mount3 => "Moves one of the base gun's attachment mounts (rail, muzzle thread...) here, so scopes, lights and suppressors sit on your model. Numbered in the base gun's own order (the Game reference lists them).",
            Point::Sling => "Where a sling attaches. Saved in the pack for later; the game doesn't read it yet.",
        }
    }

    pub fn is_grip(self) -> bool {
        matches!(self, Point::GripMain | Point::GripSupport | Point::GripSlide)
    }

    pub fn color(self) -> [u8; 3] {
        if self.is_grip() {
            [255, 170, 60]
        } else {
            match self {
                Point::Muzzle | Point::EjectPort => [255, 70, 70],
                Point::SightRear | Point::SightFront => [80, 230, 120],
                Point::MagSeated | Point::MagStart | Point::MagEject => [90, 170, 255],
                Point::Mount0 | Point::Mount1 | Point::Mount2 | Point::Mount3 => [60, 220, 220],
                Point::StockEnd | Point::Sling => [200, 200, 120],
                _ => [230, 90, 230],
            }
        }
    }
}

/// A hand pose for one grip: a game pose (or the base gun's own) with each finger curled more or less.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HandPose {
    /// "" = the base gun's pose for this grip; otherwise a game pose's name.
    pub base: String,
    /// Thumb, index, middle, ring, little: -1 open .. 0 as the pose has it .. +1 fist.
    pub curl: [f32; 5],
    /// The index finger rests on the trigger (blends with the trigger pull).
    pub trigger_finger: bool,
    /// "both", "right" or "left" (the other hand mirrors).
    pub hand: String,
}

impl Default for HandPose {
    fn default() -> Self {
        HandPose { base: String::new(), curl: [0.0; 5], trigger_finger: true, hand: "both".into() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartTag {
    pub object: u64,
    pub role: Role,
    /// "none", "box" or "mesh" (convex).
    #[serde(default = "box_collider")]
    pub collider: String,
}

fn box_collider() -> String {
    "box".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PointTag {
    pub object: u64,
    pub point: Point,
    #[serde(default)]
    pub pose: Option<HandPose>,
}

/// Where an object was when its moving part was set to rest (for "Capture moved").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RestSnap {
    pub object: u64,
    pub pos: [f32; 3],
    /// Object rotation as Anvil stores it (degrees).
    pub rot: [f32; 3],
}

/// Everything that makes a map a gun.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GunSpec {
    pub id: String,
    pub display_name: String,
    /// The game gun it works like: a spawner name ("Glock 17") or a RefId (extref://...).
    pub base: String,
    /// The game magazine yours is built on (its model is swapped for your Magazine parts); "" = none.
    pub magazine_base: String,
    pub template: String,
    pub hide_base: bool,
    /// Kilograms; 0 = the base gun's.
    pub mass: f32,
    pub parts: Vec<PartTag>,
    pub points: Vec<PointTag>,
    /// Moving parts' rest placement (Set rest), so a captured move can be measured and undone.
    pub rest: Vec<RestSnap>,
    /// Selecting one piece of a moving part (or the magazine) selects all of it.
    pub group_moving: bool,
}

impl Default for GunSpec {
    fn default() -> Self {
        GunSpec { id: "my_gun".into(), display_name: "My Gun".into(), base: String::new(), magazine_base: String::new(), template: "glock19".into(), hide_base: true, mass: 0.0, parts: Vec::new(), points: Vec::new(), rest: Vec::new(), group_moving: true }
    }
}

impl GunSpec {
    pub fn role_of(&self, id: u64) -> Option<Role> {
        self.parts.iter().find(|p| p.object == id).map(|p| p.role)
    }

    pub fn point_of(&self, id: u64) -> Option<Point> {
        self.points.iter().find(|p| p.object == id).map(|p| p.point)
    }

    pub fn point_object(&self, map: &Map, p: Point) -> Option<u64> {
        self.points.iter().find(|t| t.point == p && map.get(t.object).is_some()).map(|t| t.object)
    }

    pub fn set_role(&mut self, id: u64, role: Option<Role>) {
        self.parts.retain(|p| p.object != id);
        if let Some(role) = role {
            let collider = if matches!(role, Role::Decor | Role::Sight) { "none" } else { "box" };
            self.parts.push(PartTag { object: id, role, collider: collider.into() });
        }
    }

    /// Drops tags whose objects were deleted.
    pub fn prune(&mut self, map: &Map) {
        self.parts.retain(|p| map.get(p.object).is_some());
        self.points.retain(|p| map.get(p.object).is_some());
        self.rest.retain(|r| map.get(r.object).is_some());
    }

    /// Everything that moves as one with a moving part: its pieces, and for the magazine its three points.
    pub fn group(&self, map: &Map, role: Role) -> Vec<u64> {
        let mut ids: Vec<u64> = self.parts.iter().filter(|p| p.role == role).map(|p| p.object).collect();
        if role == Role::Magazine {
            ids.extend([Point::MagSeated, Point::MagStart, Point::MagEject].into_iter().filter_map(|p| self.point_object(map, p)));
        }
        ids
    }

    /// Remembers where a moving part's group is now as its rest placement.
    pub fn snapshot_rest(&mut self, map: &Map, role: Role) {
        for id in self.group(map, role) {
            let Some(o) = map.get(id) else { continue };
            self.rest.retain(|r| r.object != id);
            self.rest.push(RestSnap { object: id, pos: o.pos.to_array(), rot: o.rot.to_array() });
        }
    }

    pub fn rest_of(&self, id: u64) -> Option<&RestSnap> {
        self.rest.iter().find(|r| r.object == id)
    }
}

// ------------------------------------------------------------------ templates

/// (key, menu label). "pistol" / "rifle" from older saves open as the Glock 19 / M4.
pub const TEMPLATES: [(&str, &str); 4] = [("glock19", "Glock 19 (+ magazine)"), ("m4", "M4 (+ magazine)"), ("smg", "SMG"), ("shotgun", "Pump shotgun")];

/// The game items a template is built on: (gun, magazine). The player's own game supplies these at runtime;
/// nothing of theirs is copied into Anvil or the pack. (The game has the G17 Gen3; its frame, slide and
/// magazine mechanics are the same as a G19's, which the blockout is sized to.)
pub fn template_base(template: &str) -> (&'static str, &'static str) {
    match template {
        "glock19" | "pistol" => ("extref://footlong.base/G17Gen3", "extref://footlong.base/GPistol_9mm_17rd_Magazine"),
        "m4" | "rifle" => ("extref://footlong.base/M4A1", "extref://footlong.base/Magazine_PM_30rd"),
        _ => ("", ""),
    }
}

/// The point marker: a small arrow along +Z with a fin up (+Y), about 1.4 cm long.
pub fn point_marker() -> Kind {
    arrow_mesh()
}

pub fn point_color(p: Point) -> [u8; 3] {
    p.color()
}

/// A small arrow: points along +Z, fin up (+Y), about 1.4 cm long.
fn arrow_mesh() -> Kind {
    let (w, back, tip) = (0.32, -0.6, 0.85);
    let verts = vec![
        Vec3::new(-w, -w, back),
        Vec3::new(w, -w, back),
        Vec3::new(w, w, back),
        Vec3::new(-w, w, back),
        Vec3::new(0.0, 0.0, tip),
        // fin
        Vec3::new(0.0, w, back),
        Vec3::new(0.0, w + 0.55, back),
        Vec3::new(0.0, w, 0.15),
    ];
    let faces = vec![vec![3, 2, 1, 0], vec![0, 1, 4], vec![1, 2, 4], vec![2, 3, 4], vec![3, 0, 4], vec![5, 6, 7], vec![7, 6, 5]];
    Kind::Mesh { verts, faces }
}

struct Builder {
    map: Map,
    spec: GunSpec,
    parts_folder: u64,
    points_folder: u64,
    mag_folder: u64,
}

impl Builder {
    fn new(name: &str, template: &str) -> Self {
        let mut map = Map::default();
        map.name = name.into();
        let gun = map.add_folder("Gun parts", None);
        let points = map.add_folder("Gun points", None);
        let mag_folder = map.add_folder("Magazine", None);
        let (base, mag) = template_base(template);
        let id = crate::export_mustard::slug(name);
        let spec = GunSpec { id, display_name: name.into(), template: template.into(), base: base.into(), magazine_base: mag.into(), ..GunSpec::default() };
        Builder { map, spec, parts_folder: gun, points_folder: points, mag_folder }
    }

    /// A blockout piece: `size`/`pos` in cm, pitch in degrees (about X; + tips the bottom backwards).
    fn part(&mut self, role: Role, name: &str, shape: Shape, size: [f32; 3], pos: [f32; 3], pitch: f32, color: [u8; 3]) -> u64 {
        let mut o = Object::brush(shape, Vec3::from(size), Vec3::from(pos), color, Material::SmoothPlastic);
        o.rot = Vec3::new(pitch, 0.0, 0.0);
        o.name = name.into();
        o.folder = Some(if role == Role::Magazine { self.mag_folder } else { self.parts_folder });
        let id = self.map.add(o);
        self.spec.set_role(id, Some(role));
        id
    }

    /// A point marker: `rot` = (pitch, yaw, roll) degrees.
    fn point(&mut self, p: Point, pos: [f32; 3], rot: [f32; 3]) -> u64 {
        let mut o = Object::new(arrow_mesh(), Vec3::from(pos), p.color(), Material::Neon);
        o.rot = Vec3::from(rot);
        o.name = format!("• {}", p.label());
        o.collide = false;
        o.folder = Some(if matches!(p, Point::MagSeated | Point::MagStart | Point::MagEject) { self.mag_folder } else { self.points_folder });
        let id = self.map.add(o);
        let pose = p.is_grip().then(|| HandPose { trigger_finger: p == Point::GripMain, ..HandPose::default() });
        self.spec.points.push(PointTag { object: id, point: p, pose });
        id
    }

    /// Where a piece `len` long sits along an axis tilted `pitch` degrees, starting `len/2` below `top`.
    fn below(top: [f32; 3], pitch: f32, dist: f32) -> [f32; 3] {
        let down = Quat::from_rotation_x(pitch.to_radians()) * Vec3::NEG_Y;
        (Vec3::from(top) + down * dist).to_array()
    }

    fn done(mut self) -> Map {
        for role in Role::ALL.into_iter().filter(|r| r.motion().is_some()) {
            self.spec.snapshot_rest(&self.map, role);
        }
        self.map.gun = Some(self.spec);
        self.map
    }
}

const STEEL: [u8; 3] = [58, 60, 64];
const POLY: [u8; 3] = [34, 35, 38];
const BRASS: [u8; 3] = [150, 120, 60];
const MAG: [u8; 3] = [70, 72, 76];

/// A new gun map from a template: a blockout at real size with every point it needs.
pub fn template_map(template: &str) -> Map {
    match template {
        "m4" | "rifle" => m4(),
        "smg" => smg(),
        "shotgun" => shotgun(),
        _ => glock19(),
    }
}

/// Glock 19: 18.5 cm long, 12.8 cm tall (with magazine), 3.0 cm wide, 10.2 cm barrel, 22 degree grip.
/// Bore at y 2.5; the slide's front is at z 11.5, the frame's back at z -7.0.
fn glock19() -> Map {
    let mut b = Builder::new("My Glock 19", "glock19");
    let grip_pitch = 22.0;
    // frame: the dust cover / rail section, the grip and the trigger guard
    b.part(Role::Frame, "Frame", Shape::Box, [2.8, 1.8, 15.5], [0.0, 0.5, 2.5], 0.0, POLY);
    b.part(Role::Frame, "Frame rail", Shape::Box, [2.2, 0.6, 3.2], [0.0, -0.7, 8.4], 0.0, POLY);
    b.part(Role::Frame, "Beavertail", Shape::Box, [2.6, 1.4, 1.6], [0.0, 0.6, -6.2], 0.0, POLY);
    let grip_top = [0.0, 1.4, -2.9];
    b.part(Role::Frame, "Grip", Shape::Box, [3.0, 10.4, 5.0], Builder::below(grip_top, grip_pitch, 5.2), grip_pitch, POLY);
    b.part(Role::Frame, "Trigger guard", Shape::Box, [1.0, 0.5, 4.6], [0.0, -2.35, 1.7], 0.0, POLY);
    b.part(Role::Frame, "Trigger guard front", Shape::Box, [1.0, 2.4, 0.5], [0.0, -1.3, 3.8], 0.0, POLY);
    // slide: 17.4 cm long, 2.54 cm wide
    b.part(Role::Slide, "Slide", Shape::Box, [2.54, 2.8, 17.4], [0.0, 2.8, 2.8], 0.0, STEEL);
    b.part(Role::Sight, "Rear sight", Shape::Box, [2.0, 0.6, 0.8], [0.0, 4.5, -5.3], 0.0, STEEL);
    b.part(Role::Sight, "Front sight", Shape::Box, [0.4, 0.6, 0.6], [0.0, 4.5, 10.9], 0.0, STEEL);
    b.part(Role::Barrel, "Barrel", Shape::Cylinder, [1.25, 10.2, 1.25], [0.0, 2.5, 6.4], 90.0, STEEL);
    b.part(Role::Trigger, "Trigger", Shape::Box, [0.6, 1.8, 0.6], [0.0, -1.3, 1.2], 0.0, POLY);
    b.part(Role::Hammer, "Striker", Shape::Cylinder, [0.5, 0.8, 0.5], [0.0, 2.5, -5.6], 90.0, STEEL);
    b.part(Role::MagRelease, "Mag release", Shape::Box, [0.4, 0.8, 0.8], [-1.6, -0.5, -1.0], 0.0, POLY);
    // magazine: 15 rounds, 10.8 cm body + base plate, rides up the grip's axis
    let mag_top = [0.0, 1.2, -2.6];
    let mag = Builder::below(mag_top, grip_pitch, 5.4);
    b.part(Role::Magazine, "Magazine", Shape::Box, [2.2, 10.8, 3.3], mag, grip_pitch, MAG);
    b.part(Role::Magazine, "Magazine base plate", Shape::Box, [2.6, 0.6, 3.8], Builder::below(mag_top, grip_pitch, 11.1), grip_pitch, POLY);
    b.part(Role::Magazine, "Top round", Shape::Cylinder, [0.95, 1.9, 0.95], Builder::below(mag_top, grip_pitch, 0.6), 90.0, BRASS);

    b.point(Point::GripMain, Builder::below(grip_top, grip_pitch, 3.4), [grip_pitch, 0.0, 0.0]);
    b.point(Point::GripSupport, Builder::below([0.0, 1.4, -1.4], grip_pitch, 6.4), [grip_pitch, 0.0, 0.0]);
    b.point(Point::GripSlide, [0.0, 2.8, -4.6], [0.0, 0.0, 0.0]);
    b.point(Point::Muzzle, [0.0, 2.5, 11.6], [0.0, 0.0, 0.0]);
    b.point(Point::SightRear, [0.0, 4.9, -5.3], [0.0, 0.0, 0.0]);
    b.point(Point::SightFront, [0.0, 4.9, 10.9], [0.0, 0.0, 0.0]);
    b.point(Point::EjectPort, [0.8, 3.9, 2.6], [0.0, 90.0, 0.0]);
    b.point(Point::SlideRest, [0.0, 2.8, 2.8], [0.0, 0.0, 0.0]);
    b.point(Point::SlideBack, [0.0, 2.8, -1.6], [0.0, 0.0, 0.0]);
    b.point(Point::TriggerRest, [0.0, -0.4, 1.2], [0.0, 0.0, 0.0]);
    b.point(Point::TriggerPulled, [0.0, -0.4, 1.2], [-20.0, 0.0, 0.0]);
    // striker: partly cocked forward, pulled 0.5 cm back by the trigger
    b.point(Point::HammerRest, [0.0, 2.5, -5.6], [0.0, 0.0, 0.0]);
    b.point(Point::HammerCocked, [0.0, 2.5, -6.1], [0.0, 0.0, 0.0]);
    mag_points(&mut b, mag, grip_pitch, 11.0);
    b.done()
}

/// M4 (14.5 inch barrel): 84 cm long with the stock out (76 cm collapsed), bore at y 0, chamber at z 8,
/// muzzle (flash hider end) at z 50.4, stock end at z -33.6; STANAG magazine just ahead of the trigger guard.
fn m4() -> Map {
    let mut b = Builder::new("My M4", "m4");
    // receivers
    b.part(Role::Frame, "Upper receiver", Shape::Box, [3.0, 3.4, 23.0], [0.0, 0.5, 0.5], 0.0, STEEL);
    b.part(Role::Frame, "Lower receiver", Shape::Box, [2.8, 3.6, 19.0], [0.0, -3.0, -1.5], 0.0, STEEL);
    b.part(Role::Frame, "Magazine well", Shape::Box, [3.4, 3.6, 8.0], [0.0, -5.2, 5.4], 0.0, STEEL);
    b.part(Role::Frame, "Trigger guard", Shape::Box, [1.0, 0.5, 6.5], [0.0, -6.3, -1.0], 0.0, STEEL);
    let grip_pitch = 25.0;
    b.part(Role::Frame, "Pistol grip", Shape::Box, [2.8, 9.5, 3.4], Builder::below([0.0, -4.8, -6.0], grip_pitch, 4.75), grip_pitch, POLY);
    // stock
    b.part(Role::Stock, "Buffer tube", Shape::Cylinder, [3.0, 16.0, 3.0], [0.0, 0.0, -19.0], 90.0, STEEL);
    b.part(Role::Stock, "Stock", Shape::Box, [4.2, 10.5, 16.0], [0.0, -1.5, -25.6], 0.0, POLY);
    // barrel, handguard, sights
    b.part(Role::Foregrip, "Handguard", Shape::Cylinder, [5.8, 17.5, 5.8], [0.0, -0.1, 21.0], 90.0, POLY);
    b.part(Role::Barrel, "Barrel", Shape::Cylinder, [1.5, 36.8, 1.5], [0.0, 0.0, 26.4], 90.0, STEEL);
    b.part(Role::Barrel, "Flash hider", Shape::Cylinder, [2.2, 5.6, 2.2], [0.0, 0.0, 47.6], 90.0, STEEL);
    b.part(Role::Sight, "Top rail", Shape::Box, [2.2, 0.7, 21.0], [0.0, 2.55, 0.5], 0.0, STEEL);
    b.part(Role::Sight, "Rear sight", Shape::Box, [2.6, 2.4, 3.0], [0.0, 4.1, -8.5], 0.0, STEEL);
    b.part(Role::Sight, "Front sight block", Shape::Box, [1.4, 6.2, 2.0], [0.0, 2.9, 32.5], 0.0, STEEL);
    // action
    b.part(Role::Bolt, "Bolt carrier", Shape::Cylinder, [1.8, 17.5, 1.8], [0.0, 0.2, -0.75], 90.0, BRASS);
    b.part(Role::ChargingHandle, "Charging handle", Shape::Box, [4.0, 0.8, 1.6], [0.0, 2.0, -11.8], 0.0, STEEL);
    b.part(Role::Trigger, "Trigger", Shape::Box, [0.6, 1.4, 0.6], [0.0, -5.5, -1.0], 0.0, STEEL);
    b.part(Role::Hammer, "Hammer", Shape::Box, [0.8, 1.8, 0.8], [0.0, -2.2, -4.5], 0.0, STEEL);
    b.part(Role::MagRelease, "Mag release", Shape::Cylinder, [0.9, 0.6, 0.9], [1.7, -3.2, 2.5], 0.0, STEEL);
    b.part(Role::Selector, "Fire selector", Shape::Box, [0.4, 0.5, 1.6], [-1.7, -3.0, -5.5], 0.0, STEEL);
    // STANAG 30 round magazine: 18 cm, curving forward at the bottom
    let mag_pitch = -10.0;
    let mag_top = [0.0, -1.6, 5.4];
    let mag = Builder::below(mag_top, mag_pitch, 9.0);
    b.part(Role::Magazine, "Magazine", Shape::Box, [2.3, 18.0, 6.2], mag, mag_pitch, MAG);
    b.part(Role::Magazine, "Magazine base plate", Shape::Box, [2.7, 0.6, 6.8], Builder::below(mag_top, mag_pitch, 18.3), mag_pitch, POLY);
    b.part(Role::Magazine, "Top round", Shape::Cylinder, [0.9, 5.7, 0.9], Builder::below(mag_top, mag_pitch, 0.6), 90.0, BRASS);

    b.point(Point::GripMain, Builder::below([0.0, -4.8, -6.0], grip_pitch, 2.6), [grip_pitch, 0.0, 0.0]);
    b.point(Point::GripSupport, [0.0, -3.0, 21.0], [0.0, 0.0, 0.0]);
    b.point(Point::GripSlide, [0.0, 2.0, -12.4], [0.0, 0.0, 0.0]);
    b.point(Point::Muzzle, [0.0, 0.0, 50.4], [0.0, 0.0, 0.0]);
    b.point(Point::SightRear, [0.0, 5.0, -8.5], [0.0, 0.0, 0.0]);
    b.point(Point::SightFront, [0.0, 5.9, 32.5], [0.0, 0.0, 0.0]);
    b.point(Point::EjectPort, [1.7, 0.4, 1.0], [0.0, 90.0, 0.0]);
    b.point(Point::StockEnd, [0.0, -1.5, -33.6], [0.0, 180.0, 0.0]);
    b.point(Point::BoltRest, [0.0, 0.2, -0.75], [0.0, 0.0, 0.0]);
    b.point(Point::BoltBack, [0.0, 0.2, -10.05], [0.0, 0.0, 0.0]);
    b.point(Point::ChargingRest, [0.0, 2.0, -11.8], [0.0, 0.0, 0.0]);
    b.point(Point::ChargingBack, [0.0, 2.0, -20.3], [0.0, 0.0, 0.0]);
    b.point(Point::TriggerRest, [0.0, -4.8, -1.0], [0.0, 0.0, 0.0]);
    b.point(Point::TriggerPulled, [0.0, -4.8, -1.0], [-18.0, 0.0, 0.0]);
    b.point(Point::HammerRest, [0.0, -3.0, -4.5], [0.0, 0.0, 0.0]);
    b.point(Point::HammerCocked, [0.0, -3.0, -4.5], [-60.0, 0.0, 0.0]);
    // safe points forward, auto points back (semi is halfway, straight up)
    b.point(Point::SelectorSafe, [-1.7, -3.0, -5.5], [0.0, 0.0, 0.0]);
    b.point(Point::SelectorAuto, [-1.7, -3.0, -5.5], [180.0, 0.0, 0.0]);
    mag_points(&mut b, mag, mag_pitch, 8.0);
    b.done()
}

fn smg() -> Map {
    let mut b = Builder::new("My SMG", "smg");
    b.part(Role::Frame, "Receiver", Shape::Box, [3.4, 5.0, 24.0], [0.0, 1.4, 2.0], 0.0, STEEL);
    b.part(Role::Frame, "Pistol grip", Shape::Box, [2.8, 9.0, 3.6], [0.0, -5.4, -4.0], 18.0, POLY);
    b.part(Role::Stock, "Folding stock", Shape::Box, [3.0, 2.0, 22.0], [0.0, 1.0, -21.0], 0.0, STEEL);
    b.part(Role::Barrel, "Barrel", Shape::Cylinder, [1.4, 6.0, 1.4], [0.0, 2.0, 17.0], 90.0, STEEL);
    b.part(Role::Bolt, "Bolt", Shape::Box, [1.8, 1.8, 6.0], [0.0, 2.0, 3.0], 0.0, BRASS);
    b.part(Role::ChargingHandle, "Cocking handle", Shape::Box, [0.6, 0.8, 1.6], [-2.0, 2.8, 9.0], 0.0, STEEL);
    b.part(Role::Trigger, "Trigger", Shape::Box, [0.6, 2.0, 0.7], [0.0, -2.0, 0.8], 0.0, STEEL);
    b.part(Role::Magazine, "Magazine", Shape::Box, [2.3, 20.0, 3.2], [0.0, -10.4, 7.0], 4.0, MAG);
    b.part(Role::Selector, "Selector", Shape::Box, [0.5, 0.5, 1.4], [-1.8, -0.6, -2.0], 0.0, STEEL);

    b.point(Point::GripMain, [0.0, -4.4, -3.6], [18.0, 0.0, 0.0]);
    b.point(Point::GripSupport, [0.0, -6.0, 7.0], [4.0, 0.0, 0.0]);
    b.point(Point::GripSlide, [-2.0, 2.8, 9.0], [0.0, 0.0, 0.0]);
    b.point(Point::Muzzle, [0.0, 2.0, 20.2], [0.0, 0.0, 0.0]);
    b.point(Point::SightRear, [0.0, 5.0, -8.0], [0.0, 0.0, 0.0]);
    b.point(Point::SightFront, [0.0, 5.0, 13.0], [0.0, 0.0, 0.0]);
    b.point(Point::EjectPort, [1.8, 2.6, 5.0], [0.0, 90.0, 0.0]);
    b.point(Point::StockEnd, [0.0, 1.0, -32.0], [0.0, 180.0, 0.0]);
    b.point(Point::BoltRest, [0.0, 2.0, 3.0], [0.0, 0.0, 0.0]);
    b.point(Point::BoltBack, [0.0, 2.0, -4.0], [0.0, 0.0, 0.0]);
    b.point(Point::ChargingRest, [-2.0, 2.8, 9.0], [0.0, 0.0, 0.0]);
    b.point(Point::ChargingBack, [-2.0, 2.8, 2.0], [0.0, 0.0, 0.0]);
    b.point(Point::TriggerRest, [0.0, -1.0, 0.8], [0.0, 0.0, 0.0]);
    b.point(Point::TriggerPulled, [0.0, -1.0, 0.8], [-20.0, 0.0, 0.0]);
    b.point(Point::SelectorSafe, [-1.8, -0.6, -2.0], [0.0, 0.0, 0.0]);
    b.point(Point::SelectorAuto, [-1.8, -0.6, -2.0], [0.0, 0.0, 90.0]);
    mag_points(&mut b, [0.0, -10.4, 7.0], 4.0, 18.0);
    b.done()
}

fn shotgun() -> Map {
    let mut b = Builder::new("My Shotgun", "shotgun");
    b.part(Role::Frame, "Receiver", Shape::Box, [3.6, 6.0, 20.0], [0.0, 1.0, 0.0], 0.0, STEEL);
    b.part(Role::Stock, "Stock", Shape::Box, [4.0, 12.0, 34.0], [0.0, -2.0, -26.0], 8.0, [90, 60, 35]);
    b.part(Role::Barrel, "Barrel", Shape::Cylinder, [2.2, 48.0, 2.2], [0.0, 2.6, 34.0], 90.0, STEEL);
    b.part(Role::Barrel, "Tube magazine", Shape::Cylinder, [2.2, 40.0, 2.2], [0.0, -0.2, 30.0], 90.0, STEEL);
    // the pump rides on the "bolt" (action) of a pump-action base gun
    b.part(Role::Bolt, "Pump", Shape::Box, [4.6, 4.0, 18.0], [0.0, -0.4, 22.0], 0.0, [90, 60, 35]);
    b.part(Role::Trigger, "Trigger", Shape::Box, [0.6, 2.2, 0.7], [0.0, -3.0, -4.0], 0.0, STEEL);
    b.part(Role::Safety, "Safety button", Shape::Cylinder, [0.8, 2.0, 0.8], [0.0, -2.0, -6.0], 0.0, STEEL);

    b.point(Point::GripMain, [0.0, -5.0, -12.0], [25.0, 0.0, 0.0]);
    b.point(Point::GripSupport, [0.0, -2.4, 22.0], [0.0, 0.0, 0.0]);
    b.point(Point::Muzzle, [0.0, 2.6, 58.2], [0.0, 0.0, 0.0]);
    b.point(Point::SightFront, [0.0, 4.2, 57.0], [0.0, 0.0, 0.0]);
    b.point(Point::EjectPort, [1.9, 2.0, 2.0], [0.0, 90.0, 0.0]);
    b.point(Point::StockEnd, [0.0, -4.0, -43.0], [0.0, 180.0, 0.0]);
    b.point(Point::BoltRest, [0.0, -0.4, 22.0], [0.0, 0.0, 0.0]);
    b.point(Point::BoltBack, [0.0, -0.4, 13.0], [0.0, 0.0, 0.0]);
    b.point(Point::TriggerRest, [0.0, -1.9, -4.0], [0.0, 0.0, 0.0]);
    b.point(Point::TriggerPulled, [0.0, -1.9, -4.0], [-20.0, 0.0, 0.0]);
    b.point(Point::SafetyOff, [0.0, -2.0, -6.0], [0.0, 0.0, 0.0]);
    b.point(Point::SafetyOn, [0.4, -2.0, -6.0], [0.0, 0.0, 0.0]);
    b.done()
}

/// Magazine: seated where the blockout has it, going in along its own axis from `travel` cm below.
fn mag_points(b: &mut Builder, seated: [f32; 3], pitch: f32, travel: f32) {
    let q = Quat::from_rotation_x(pitch.to_radians());
    let down = q * Vec3::NEG_Y;
    let s = Vec3::from(seated);
    let start = s + down * travel;
    let eject = s + down * (travel + 10.0);
    b.point(Point::MagSeated, seated, [pitch, 0.0, 0.0]);
    b.point(Point::MagStart, start.to_array(), [pitch, 0.0, 0.0]);
    b.point(Point::MagEject, eject.to_array(), [pitch, 0.0, 0.0]);
}

// ------------------------------------------------------------------ capturing moves

/// A new point marker in the gun map (in the Magazine folder for magazine points).
pub fn add_point(map: &mut Map, spec: &mut GunSpec, p: Point, pos: Vec3, rot: Quat) -> u64 {
    let folder_name = if matches!(p, Point::MagSeated | Point::MagStart | Point::MagEject) { "Magazine" } else { "Gun points" };
    let folder = match map.folders.iter().find(|f| f.name == folder_name) {
        Some(f) => f.id,
        None => map.add_folder(folder_name, None),
    };
    let mut o = Object::new(arrow_mesh(), pos, p.color(), Material::Neon);
    o.set_rotation(rot);
    o.name = format!("• {}", p.label());
    o.collide = false;
    o.folder = Some(folder);
    let id = map.add(o);
    let pose = p.is_grip().then(|| HandPose { trigger_finger: p == Point::GripMain, ..HandPose::default() });
    spec.points.push(PointTag { object: id, point: p, pose });
    id
}

fn snap_xf(o: &Object, s: &RestSnap) -> (Vec3, Quat) {
    let mut t = o.clone();
    t.rot = Vec3::from(s.rot);
    (Vec3::from(s.pos), t.rotation())
}

/// How the first piece of a moving part moved since Set rest: `now = (dq, dt) * rest`.
fn moved_since_rest(map: &Map, spec: &GunSpec, role: Role) -> Result<(u64, Quat, Vec3), String> {
    let first = spec.parts.iter().find(|p| p.role == role && map.get(p.object).is_some()).map(|p| p.object).ok_or_else(|| format!("Give some objects the {} role first", role.label()))?;
    let o = map.get(first).ok_or("missing part")?;
    let s = spec.rest_of(first).ok_or_else(|| format!("Press \"Set rest\" for the {} first, while it's where it rests", role.label()))?;
    let (sp, sq) = snap_xf(o, s);
    let dq = (o.rotation() * sq.inverse()).normalize();
    let dt = o.pos - dq * sp;
    Ok((first, dq, dt))
}

fn place(map: &mut Map, id: u64, pos: Vec3, rot: Quat) {
    if let Some(o) = map.get_mut(id) {
        o.pos = pos;
        o.set_rotation(rot);
    }
}

/// "Set rest": where the moving part is now is its rest. Its pivot (and other end) follow it if it was moved.
pub fn set_rest(map: &mut Map, role: Role) -> Result<String, String> {
    let mut spec = map.gun.clone().ok_or("not a gun")?;
    let (a, b) = role.motion().ok_or("this part doesn't move")?;
    let group = spec.group(map, role);
    if let Ok((_, dq, dt)) = moved_since_rest(map, &spec, role) {
        for p in [a, b] {
            let Some(id) = spec.point_object(map, p).filter(|id| !group.contains(id)) else { continue };
            let Some(o) = map.get(id) else { continue };
            let (np, nq) = (dq * o.pos + dt, dq * o.rotation());
            place(map, id, np, nq);
        }
    }
    if spec.point_object(map, a).is_none() {
        let first = spec.parts.iter().find(|p| p.role == role).and_then(|p| map.get(p.object)).map(|o| (o.pos, o.rotation()));
        let (pos, rot) = first.ok_or_else(|| format!("Give some objects the {} role first", role.label()))?;
        add_point(map, &mut spec, a, pos, rot);
    }
    spec.snapshot_rest(map, role);
    map.gun = Some(spec);
    Ok(format!("{}: rest set. Now move or turn it to its other end and press Capture.", role.label()))
}

/// "Capture moved": the move since Set rest becomes the other end of travel (rest point x that move),
/// and the part goes back to rest.
pub fn capture_moved(map: &mut Map, role: Role) -> Result<String, String> {
    let mut spec = map.gun.clone().ok_or("not a gun")?;
    let (a, b) = role.motion().ok_or("this part doesn't move")?;
    let (_, dq, dt) = moved_since_rest(map, &spec, role)?;
    if dt.length() < 1e-3 && dq.angle_between(Quat::IDENTITY).to_degrees() < 0.05 {
        return Err(format!("Move or turn the {} to its other end first (it's still at rest)", role.label()));
    }
    let group = spec.group(map, role);
    // the pivot as it was at rest
    let rest = match spec.point_object(map, a) {
        Some(id) => {
            let o = map.get(id).ok_or("missing point")?;
            match spec.rest_of(id).filter(|_| group.contains(&id)) {
                Some(s) => snap_xf(o, s),
                None => (o.pos, o.rotation()),
            }
        }
        None => {
            let first = spec.parts.iter().find(|p| p.role == role).map(|p| p.object).ok_or("no parts")?;
            let o = map.get(first).ok_or("missing part")?;
            let (p, q) = spec.rest_of(first).map(|s| snap_xf(o, s)).unwrap_or((o.pos, o.rotation()));
            let id = add_point(map, &mut spec, a, p, q);
            spec.rest.push(RestSnap { object: id, pos: p.to_array(), rot: map.get(id).map(|o| o.rot.to_array()).unwrap_or_default() });
            (p, q)
        }
    };
    let (mp, mq) = (dq * rest.0 + dt, (dq * rest.1).normalize());
    // everything back to rest
    for id in &group {
        let Some(s) = spec.rest_of(*id).cloned() else { continue };
        let Some(o) = map.get(*id) else { continue };
        let (p, q) = snap_xf(o, &s);
        place(map, *id, p, q);
    }
    match spec.point_object(map, b) {
        Some(id) => place(map, id, mp, mq),
        None => {
            add_point(map, &mut spec, b, mp, mq);
        }
    }
    let travel = (mp - rest.0).length();
    let turn = rest.1.angle_between(mq).to_degrees();
    map.gun = Some(spec);
    Ok(format!("Captured \"{}\": moves {travel:.1} cm, turns {turn:.0}°. The part is back at rest.", b.label()))
}

// ------------------------------------------------------------------ export

fn pose_json(o: &Object, k: f32) -> Value {
    let q = o.rotation();
    json!({ "pos": [o.pos.x * k, o.pos.y * k, o.pos.z * k], "rot": [q.x, q.y, q.z, q.w] })
}

/// One part role as a model in its pivot's space (the pivot point, or the gun origin).
fn role_glb(map: &Map, spec: &GunSpec, role: Role, models: &mut ModelCache) -> Option<(Vec<u8>, Value)> {
    let ids: Vec<u64> = spec.parts.iter().filter(|p| p.role == role).map(|p| p.object).collect();
    let objs: Vec<&Object> = ids.iter().filter_map(|id| map.get(*id)).filter(|o| !o.hidden).collect();
    if objs.is_empty() {
        return None;
    }
    let pivot = role.motion().and_then(|(rest, _)| spec.point_object(map, rest)).and_then(|id| map.get(id));
    let (pp, pq) = pivot.map(|o| (o.pos, o.rotation())).unwrap_or((Vec3::ZERO, Quat::IDENTITY));
    let inv = pq.inverse();
    let mut sub = Map { name: format!("{} {}", spec.id, role.key()), textures: map.textures.clone(), ..Map::default() };
    for o in objs {
        let mut c = o.clone();
        c.folder = None;
        c.pos = inv * (o.pos - pp);
        c.set_rotation(inv * o.rotation());
        sub.add(c);
    }
    let glb = crate::blender_export::scene_glb_with(&sub, models, METERS_PER_STUD, true);
    let k = METERS_PER_STUD;
    Some((glb, json!({ "pos": [pp.x * k, pp.y * k, pp.z * k], "rot": [pq.x, pq.y, pq.z, pq.w] })))
}

/// items/<id>.json for the gun.
pub fn item_json(map: &Map, spec: &GunSpec, part_models: &[(Role, Value)]) -> Value {
    let k = METERS_PER_STUD;
    let id = crate::export_mustard::slug(&spec.id);
    let mut points = serde_json::Map::new();
    for t in &spec.points {
        if let Some(o) = map.get(t.object) {
            points.insert(t.point.key().into(), pose_json(o, k));
        }
    }
    let parts: Vec<Value> = part_models
        .iter()
        .map(|(role, pivot)| {
            let collider = spec.parts.iter().find(|p| p.role == *role).map(|p| p.collider.clone()).unwrap_or_else(box_collider);
            json!({ "role": role.key(), "model": format!("models/{id}/{}.glb", role.key()), "follow": role.follow(), "pivot": pivot, "collider": collider })
        })
        .collect();
    // moving parts: both ends of the motion (relative to the gun), plus the handy numbers
    let mut moving = serde_json::Map::new();
    for role in Role::ALL {
        let Some((a, b)) = role.motion() else { continue };
        let (Some(ra), Some(rb)) = (spec.point_object(map, a).and_then(|i| map.get(i)), spec.point_object(map, b).and_then(|i| map.get(i))) else { continue };
        let travel = (rb.pos - ra.pos).length() * k;
        let angle = ra.rotation().angle_between(rb.rotation()).to_degrees();
        moving.insert(role.key().into(), json!({ "rest": pose_json(ra, k), "moved": pose_json(rb, k), "travel": travel, "angle": angle }));
    }
    let grips: Vec<Value> = spec
        .points
        .iter()
        .filter(|t| t.point.is_grip() && map.get(t.object).is_some())
        .map(|t| {
            let p = t.pose.clone().unwrap_or_default();
            json!({ "point": t.point.key(), "hand": p.hand, "pose": { "base": p.base, "curl": p.curl, "triggerFinger": p.trigger_finger } })
        })
        .collect();
    json!({
        "formatVersion": ITEM_FORMAT,
        "space": "gltf",
        "units": "meters",
        "id": id,
        "name": spec.display_name,
        "kind": "gun",
        "template": spec.template,
        "base": spec.base,
        "magazine": { "base": spec.magazine_base, "model": part_models.iter().any(|(r, _)| *r == Role::Magazine).then(|| format!("models/{id}/magazine.glb")) },
        "hideBase": spec.hide_base,
        "mass": spec.mass,
        "parts": parts,
        "points": points,
        "moving": moving,
        "grips": grips,
    })
}

/// The whole pack as zip bytes.
pub fn pack_bytes(map: &Map, models: &mut ModelCache) -> Result<Vec<u8>, String> {
    let map = &*crate::gun_ref::without_game_assets(map); // game models stay on this PC
    let spec = map.gun.as_ref().ok_or("This map isn't a gun (File > Gun Maker)")?;
    if spec.base.trim().is_empty() {
        return Err("Set the base gun first (the game gun yours works like)".into());
    }
    let id = crate::export_mustard::slug(&spec.id);
    let mut files: Vec<(String, Vec<u8>, bool)> = Vec::new();
    let mut part_models = Vec::new();
    for role in Role::ALL {
        if let Some((glb, pivot)) = role_glb(map, spec, role, models) {
            files.push((format!("models/{id}/{}.glb", role.key()), glb, false));
            part_models.push((role, pivot));
        }
    }
    if part_models.is_empty() {
        return Err("No parts: give some objects a role in the Gun Maker panel".into());
    }
    let item = item_json(map, spec, &part_models);
    let manifest = json!({
        "format": "mustard",
        "formatVersion": 1,
        "type": "items",
        "id": format!("anvil.gun.{id}"),
        "name": spec.display_name,
        "version": "1.0.0",
        "generator": format!("Anvil {} Gun Maker", env!("CARGO_PKG_VERSION")),
        "items": [format!("items/{id}.json")],
    });
    files.insert(0, (format!("items/{id}.json"), serde_json::to_vec_pretty(&item).unwrap_or_default(), true));
    files.insert(0, ("manifest.json".into(), serde_json::to_vec_pretty(&manifest).unwrap_or_default(), true));
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let deflate = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes, compress) in files {
        zw.start_file(name, if compress { deflate } else { stored }).map_err(|e| e.to_string())?;
        zw.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    Ok(zw.finish().map_err(|e| e.to_string())?.into_inner())
}

pub fn export(map: &Map, models: &mut ModelCache, path: &Path) -> Result<String, String> {
    let bytes = pack_bytes(map, models)?;
    if bytes.len() as u64 > 150 * 1024 * 1024 {
        return Err(format!("the pack is {} MB; Footlong packs can be at most 150 MB (use smaller textures)", bytes.len() / 1_048_576));
    }
    crate::fsx::write_atomic(path, &bytes).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    Ok(format!(
        "Exported {} ({} KB). Copy it to the headset's Android/data/com.rustltd.h3vr2/files/H3Loader/mustard folder.",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("gun.mustard"),
        bytes.len() / 1024
    ))
}

// ------------------------------------------------------------------ window

/// `--gun <template>` / `--size <w> <h>` on the command line (a Gun Maker window).
pub fn launch_args() -> (Option<String>, Option<[f32; 2]>) {
    let args: Vec<String> = std::env::args().collect();
    let gun = args.iter().position(|a| a == "--gun").and_then(|i| args.get(i + 1)).cloned();
    let size = args
        .iter()
        .position(|a| a == "--size")
        .and_then(|i| Some([args.get(i + 1)?.parse::<f32>().ok()?, args.get(i + 2)?.parse::<f32>().ok()?]))
        .filter(|s| s[0] >= 600.0 && s[1] >= 400.0 && s[0] < 10000.0 && s[1] < 10000.0);
    (gun, size)
}

/// Opens a new Anvil window, the same size as this one, with a gun template.
pub fn open_window(template: &str, size: Option<[f32; 2]>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--gun").arg(template);
    if let Some([w, h]) = size {
        cmd.arg("--size").arg(format!("{}", w.round())).arg(format!("{}", h.round()));
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("Couldn't open the Gun Maker window: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    #[test]
    fn templates_have_parts_points_and_motion() {
        for (t, _) in TEMPLATES {
            let m = template_map(t);
            let spec = m.gun.as_ref().unwrap();
            assert!(spec.parts.iter().any(|p| p.role == Role::Frame), "{t}: a frame");
            assert!(spec.point_object(&m, Point::GripMain).is_some(), "{t}: a main grip");
            assert!(spec.point_object(&m, Point::Muzzle).is_some(), "{t}: a muzzle");
            assert!(spec.point_object(&m, Point::TriggerPulled).is_some(), "{t}: a trigger pull");
            for p in &spec.parts {
                assert!(m.get(p.object).is_some());
            }
        }
    }

    #[test]
    fn capture_moved_measures_the_move_and_puts_the_part_back() {
        let mut m = template_map("glock19");
        let spec = m.gun.clone().unwrap();
        let slide = spec.parts.iter().find(|p| p.role == Role::Slide).unwrap().object;
        let start = m.get(slide).unwrap().pos;
        let rest_pt = m.get(spec.point_object(&m, Point::SlideRest).unwrap()).unwrap().pos;
        m.get_mut(slide).unwrap().pos.z -= 3.0;
        capture_moved(&mut m, Role::Slide).unwrap();
        let spec = m.gun.clone().unwrap();
        assert!((m.get(slide).unwrap().pos - start).length() < 1e-4, "slide back at rest");
        let back = m.get(spec.point_object(&m, Point::SlideBack).unwrap()).unwrap().pos;
        assert!((back - (rest_pt - Vec3::Z * 3.0)).length() < 1e-4, "{back:?}");
        // a turn (trigger pull) captures as a rotation
        let trig = spec.parts.iter().find(|p| p.role == Role::Trigger).unwrap().object;
        m.get_mut(trig).unwrap().rot.x = -15.0;
        capture_moved(&mut m, Role::Trigger).unwrap();
        let spec = m.gun.clone().unwrap();
        let (r, p) = (spec.point_object(&m, Point::TriggerRest).unwrap(), spec.point_object(&m, Point::TriggerPulled).unwrap());
        let ang = m.get(r).unwrap().rotation().angle_between(m.get(p).unwrap().rotation()).to_degrees();
        assert!((ang - 15.0).abs() < 0.1, "{ang}");
        assert!(m.get(trig).unwrap().rot.x.abs() < 1e-3);
    }

    #[test]
    fn magazine_moves_as_one_group_and_captures_its_start() {
        let mut m = template_map("glock19");
        let spec = m.gun.clone().unwrap();
        let group = spec.group(&m, Role::Magazine);
        assert_eq!(group.len(), 6, "3 pieces + 3 points");
        let seated = m.get(spec.point_object(&m, Point::MagSeated).unwrap()).unwrap().pos;
        for id in &group {
            m.get_mut(*id).unwrap().pos.y -= 5.0;
        }
        capture_moved(&mut m, Role::Magazine).unwrap();
        let spec = m.gun.clone().unwrap();
        let s2 = m.get(spec.point_object(&m, Point::MagSeated).unwrap()).unwrap().pos;
        let start = m.get(spec.point_object(&m, Point::MagStart).unwrap()).unwrap().pos;
        assert!((s2 - seated).length() < 1e-4);
        assert!((start - (seated - Vec3::Y * 5.0)).length() < 1e-4, "{start:?}");
    }

    #[test]
    fn set_rest_carries_the_pivot_along() {
        let mut m = template_map("m4");
        let spec = m.gun.clone().unwrap();
        let bolt_pt = spec.point_object(&m, Point::BoltRest).unwrap();
        let before = m.get(bolt_pt).unwrap().pos;
        for p in spec.parts.iter().filter(|p| p.role == Role::Bolt) {
            m.get_mut(p.object).unwrap().pos.y += 1.0;
        }
        set_rest(&mut m, Role::Bolt).unwrap();
        assert!((m.get(bolt_pt).unwrap().pos - (before + Vec3::Y)).length() < 1e-4);
        assert!(capture_moved(&mut m, Role::Bolt).is_err(), "nothing moved since rest");
    }

    #[test]
    fn glock_exports_a_data_only_pack() {
        let m = template_map("glock19");
        assert_eq!(m.gun.as_ref().unwrap().base, "extref://footlong.base/G17Gen3");
        assert_eq!(m.gun.as_ref().unwrap().id, "my_glock_19");
        let bytes = pack_bytes(&m, &mut ModelCache::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = za.file_names().map(String::from).collect();
        assert!(names.contains(&"manifest.json".to_string()));
        assert!(names.contains(&"items/my_glock_19.json".to_string()));
        assert!(names.contains(&"models/my_glock_19/slide.glb".to_string()));
        assert!(names.contains(&"models/my_glock_19/magazine.glb".to_string()));
        for n in &names {
            assert!(n.ends_with(".json") || n.ends_with(".glb"), "{n}");
        }
        let mut item = String::new();
        za.by_name("items/my_glock_19.json").unwrap().read_to_string(&mut item).unwrap();
        let v: Value = serde_json::from_str(&item).unwrap();
        let slide = &v["moving"]["slide"];
        assert!((slide["travel"].as_f64().unwrap() - 0.044).abs() < 1e-3, "slide travel in meters: {slide}");
        assert!((v["moving"]["trigger"]["angle"].as_f64().unwrap() - 20.0).abs() < 0.5);
        assert!((v["moving"]["hammer"]["travel"].as_f64().unwrap() - 0.005).abs() < 1e-3, "striker");
        assert_eq!(v["magazine"]["base"], "extref://footlong.base/GPistol_9mm_17rd_Magazine");
        assert_eq!(v["magazine"]["model"], "models/my_glock_19/magazine.glb");
        assert!(v["moving"]["magazine"]["travel"].as_f64().unwrap() > 0.1);
        assert!(v["points"]["mag_eject"].is_object());
        assert_eq!(v["grips"].as_array().unwrap().len(), 3);
        let mut glb = Vec::new();
        za.by_name("models/my_glock_19/slide.glb").unwrap().read_to_end(&mut glb).unwrap();
        assert_eq!(&glb[0..4], b"glTF");
    }

    #[test]
    fn m4_is_real_size() {
        let m = template_map("m4");
        let spec = m.gun.as_ref().unwrap();
        let z = |p| m.get(spec.point_object(&m, p).unwrap()).unwrap().pos.z;
        let len = z(Point::Muzzle) - z(Point::StockEnd);
        assert!((len - 84.0).abs() < 0.5, "M4 length {len} cm");
        let bolt = z(Point::BoltRest) - z(Point::BoltBack);
        assert!(bolt > 8.0 && bolt < 10.5, "bolt travel {bolt}");
        // the magazine goes in ahead of the trigger
        assert!(z(Point::MagSeated) > z(Point::TriggerRest) + 4.0);
    }

    #[test]
    fn export_needs_a_base_gun() {
        let mut m = template_map("m4");
        assert_eq!(m.gun.as_ref().unwrap().base, "extref://footlong.base/M4A1");
        m.gun.as_mut().unwrap().base.clear();
        assert!(pack_bytes(&m, &mut ModelCache::default()).is_err());
    }

    #[test]
    fn gun_spec_survives_save_and_load() {
        let m = template_map("smg");
        let s = serde_json::to_string(&m).unwrap();
        let back: Map = serde_json::from_str(&s).unwrap();
        assert_eq!(back.gun, m.gun);
        // plain maps stay plain
        let plain = serde_json::to_string(&Map::default()).unwrap();
        assert!(!plain.contains("\"gun\""));
    }
}
