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

use crate::map::{Kind, Map, Material, Object};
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
    Mount4,
    Mount5,
    Mount6,
    Mount7,
    /// The magazine release / catch as the base gun has it (reference).
    MagRelease,
    /// The bolt / slide catch (reference).
    BoltCatch,
    /// Attachments: where it sits on the rail or thread it clicks onto.
    AttachPoint,
    /// Tube-fed guns: the loading port, where shells are pushed into the tube (H3VR2Lib keeps colliders open there).
    LoadPort,
    /// Any other of the base gun's grabs (a stock, magazine-well or dust-cover grab), picked by its number in the
    /// base gun's list and moved here, so it sits on your model instead of where the base gun has it.
    GripExtra1,
    GripExtra2,
    GripExtra3,
    GripExtra4,
    /// The front end of a handguard the other hand can hold anywhere on: from the support grip to here.
    SupportEnd,
}

impl Point {
    /// The base gun's attachment mounts, in its own order (mount_0..mount_7).
    pub const MOUNTS: [Point; 8] = [Point::Mount0, Point::Mount1, Point::Mount2, Point::Mount3, Point::Mount4, Point::Mount5, Point::Mount6, Point::Mount7];

    pub const ALL: [Point; 43] = [
        Point::GripMain,
        Point::GripSupport,
        Point::SupportEnd,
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
        Point::Mount4,
        Point::Mount5,
        Point::Mount6,
        Point::Mount7,
        Point::Sling,
        Point::MagRelease,
        Point::BoltCatch,
        Point::AttachPoint,
        Point::LoadPort,
        Point::GripExtra1,
        Point::GripExtra2,
        Point::GripExtra3,
        Point::GripExtra4,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Point::GripMain => "grip_main",
            Point::GripSupport => "grip_support",
            Point::SupportEnd => "grip_support_end",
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
            Point::Mount4 => "mount_4",
            Point::Mount5 => "mount_5",
            Point::Mount6 => "mount_6",
            Point::Mount7 => "mount_7",
            Point::Sling => "sling",
            Point::MagRelease => "mag_release",
            Point::BoltCatch => "bolt_catch",
            Point::AttachPoint => "attach_point",
            Point::LoadPort => "load_port",
            Point::GripExtra1 => "grip_extra_1",
            Point::GripExtra2 => "grip_extra_2",
            Point::GripExtra3 => "grip_extra_3",
            Point::GripExtra4 => "grip_extra_4",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Point::GripMain => "Main grip (shooting hand)",
            Point::GripSupport => "Support grip (other hand)",
            Point::SupportEnd => "Support grip: front end of the handguard",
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
            Point::Mount4 => "Rail / mount 5 (base gun's 5th)",
            Point::Mount5 => "Rail / mount 6 (base gun's 6th)",
            Point::Mount6 => "Rail / mount 7 (base gun's 7th)",
            Point::Mount7 => "Rail / mount 8 (base gun's 8th)",
            Point::Sling => "Sling swivel",
            Point::MagRelease => "Magazine release",
            Point::BoltCatch => "Bolt / slide catch",
            Point::AttachPoint => "Attach point (where it sits on the mount)",
            Point::LoadPort => "Loading port (tube-fed)",
            Point::GripExtra1 => "Other grab 1",
            Point::GripExtra2 => "Other grab 2",
            Point::GripExtra3 => "Other grab 3",
            Point::GripExtra4 => "Other grab 4",
        }
    }

    /// A short code drawn on the point's label in the 3D view.
    pub fn icon(self) -> &'static str {
        match self {
            Point::GripMain => "G1",
            Point::GripSupport => "G2",
            Point::SupportEnd => "G2+",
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
            Point::Mount0 | Point::Mount1 | Point::Mount2 | Point::Mount3 | Point::Mount4 | Point::Mount5 | Point::Mount6 | Point::Mount7 => "RL",
            Point::Sling => "SG",
            Point::MagRelease => "MR",
            Point::BoltCatch => "BC",
            Point::AttachPoint => "AP",
            Point::LoadPort => "LP",
            Point::GripExtra1 | Point::GripExtra2 | Point::GripExtra3 | Point::GripExtra4 => "OG",
        }
    }

    /// What the point does in the game, in a sentence or two (tooltips and the help panel).
    pub fn help(self) -> &'static str {
        match self {
            Point::GripMain => "Where your shooting hand holds the gun. The hand shows here in the game pose it will use: the arrow runs along the fingers' wrap (toward the muzzle), the fin is the back of the hand. Required.",
            Point::GripSupport => "Where the other hand holds (handguard, foregrip, pump, or the pistol's support hand). Optional but needed for two-handed guns.",
            Point::SupportEnd => "The other hand can hold the gun anywhere from the Support grip (G2) to here, not only in one place. Put it where the hand should stop at the front.",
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
            Point::Mount0 | Point::Mount1 | Point::Mount2 | Point::Mount3 | Point::Mount4 | Point::Mount5 | Point::Mount6 | Point::Mount7 => "Moves one of the base item's attachment mounts (rail, muzzle thread...) here, so scopes, lights and suppressors sit on your model. Numbered in the base's own order (the Game reference lists them).",
            Point::Sling => "Where a sling attaches. Saved in the pack for reference (slings find their spots on the gun's shape).",
            Point::MagRelease => "Where the base gun's magazine release is (the game's part, for reference). A Mag release part rides on it.",
            Point::BoltCatch => "Where the base gun's bolt / slide catch is (the game's part, for reference).",
            Point::AttachPoint => "Attachments: where your attachment touches the rail or thread, the arrow along the rail toward the muzzle. Starts where the base attachment's is.",
            Point::LoadPort => "Tube-fed guns: the loading port, where shells are pushed into the magazine tube. Put it in the opening (under the receiver on most shotguns); colliders stay open there and below it.",
            Point::GripExtra1 | Point::GripExtra2 | Point::GripExtra3 | Point::GripExtra4 => "Another of the base gun's grabs (its stock, magazine-well or dust-cover grab...), picked under Hand pose > Base grab and moved here, so it sits on your model. A grab you don't place stays where the base gun has it.",
        }
    }

    /// One of the Other grabs (a base grab picked by number).
    pub fn is_extra_grip(self) -> bool {
        matches!(self, Point::GripExtra1 | Point::GripExtra2 | Point::GripExtra3 | Point::GripExtra4)
    }

    pub fn is_grip(self) -> bool {
        matches!(self, Point::GripMain | Point::GripSupport | Point::GripSlide | Point::GripExtra1 | Point::GripExtra2 | Point::GripExtra3 | Point::GripExtra4)
    }

    pub fn color(self) -> [u8; 3] {
        if self.is_grip() || self == Point::SupportEnd {
            [255, 170, 60]
        } else {
            match self {
                Point::Muzzle | Point::EjectPort => [255, 70, 70],
                Point::SightRear | Point::SightFront => [80, 230, 120],
                Point::MagSeated | Point::MagStart | Point::MagEject | Point::LoadPort => [90, 170, 255],
                Point::Mount0 | Point::Mount1 | Point::Mount2 | Point::Mount3 | Point::Mount4 | Point::Mount5 | Point::Mount6 | Point::Mount7 | Point::AttachPoint => [60, 220, 220],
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
    /// Turn the base gun's grab point to this grip point's rotation too, not only move it (H3VR2Lib "rotate"):
    /// for a grip at another angle than the base gun's (a rifle wrist on a pistol-grip base, a bolt knob on the
    /// other side). Off = the hand keeps the base gun's angle wherever the point is.
    pub rotate: bool,
    /// Which of the base gun's grabs this grip moves: its number in the base gun's list (Game reference, the order
    /// the game lists them). None = picked by the point (main, support, slide); the Other grabs need one.
    pub index: Option<u32>,
    /// The real grip's angle from vertical (degrees, top toward the muzzle +): H3VR2Lib measures the pose's own angle
    /// from its knuckles and turns the hand about the palm to this one ("rake"). Not with Turn the hand.
    pub rake: Option<f32>,
    /// This grip's own bones, made in Anvil (H3VR2Lib "pose.right" / "pose.left"): used instead of the game pose,
    /// the curls and the rake.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<crate::hand_poses::CustomPose>,
    /// A support grip with a front end: the hand stays where it took hold instead of sliding along.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub line_fixed: bool,
    /// Switch this base grab off (an Other grab the new gun has no use for: a dust cover it doesn't have).
    pub off: bool,
}

impl Default for HandPose {
    fn default() -> Self {
        HandPose { base: String::new(), curl: [0.0; 5], trigger_finger: true, hand: "both".into(), rotate: false, index: None, rake: None, off: false, custom: None, line_fixed: false }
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
    /// "gun" or "attachment" (a grip, stock, optic, muzzle device or rail piece built on a game attachment).
    pub kind: String,
    /// "custom" (your own model on the base's mechanics) or "reskin" (the base's own mesh with your textures).
    pub mode: String,
    /// Reskin: the base's renderers repainted with your textures.
    pub skins: Vec<Skin>,
    pub settings: GunSettings,
    /// Sound slot ("shot", "bolt"...) -> a game sound id (extref://...) or your own audio file (a path on this PC).
    pub sounds: std::collections::BTreeMap<String, String>,
    /// The fire selector's positions in order (Safe, SemiAuto, FullAuto, Burst...); empty = the base gun's.
    pub fire_modes: Vec<String>,
    /// Shots per burst (0 = the base gun's).
    pub burst_shots: u32,
    /// The action H3VR2Lib gives the base gun: "" = the base's own, "semi" = self-loading (e.g. a pump base's tube,
    /// shell carrier and chamber cycled by its bolt: a semi-auto tube-fed shotgun).
    pub action: String,
    /// Attachments: the mount types it clicks onto (MountTypeDef ids); empty = the base attachment's.
    pub attach_mounts: Vec<String>,
    /// Set on a new gun: put every point where the game has it once the game data is read.
    pub layout_pending: bool,
}

impl Default for GunSpec {
    fn default() -> Self {
        GunSpec {
            id: "my_gun".into(),
            display_name: "My Gun".into(),
            base: String::new(),
            magazine_base: String::new(),
            template: String::new(),
            hide_base: true,
            mass: 0.0,
            parts: Vec::new(),
            points: Vec::new(),
            rest: Vec::new(),
            group_moving: true,
            kind: "gun".into(),
            mode: "custom".into(),
            skins: Vec::new(),
            settings: GunSettings::default(),
            sounds: Default::default(),
            fire_modes: Vec::new(),
            burst_shots: 0,
            action: String::new(),
            attach_mounts: Vec::new(),
            layout_pending: false,
        }
    }
}

/// One of the base item's renderers repainted (a reskin). Textures are your own files: the game's never ship.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Skin {
    /// The renderer's path under the item root (from the game reference).
    pub renderer: String,
    /// Material slot; -1 = all of them.
    pub slot: i32,
    /// Your colour texture (PNG / JPG, on the game mesh's UVs). "" = keep the game's.
    pub texture: String,
    /// Your normal map; "" = keep.
    pub normal: String,
    /// Tint multiplied in; white = none.
    pub color: [f32; 4],
    pub metallic: Option<f32>,
    pub smoothness: Option<f32>,
}

impl Default for Skin {
    fn default() -> Self {
        Skin { renderer: String::new(), slot: -1, texture: String::new(), normal: String::new(), color: [1.0; 4], metallic: None, smoothness: None }
    }
}

/// Gun settings H3VR2Lib applies to the base gun's own mechanism. None = the base gun's value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GunSettings {
    /// Rounds in the magazine (your magazine: the base magazine with this size).
    pub capacity: Option<u32>,
    /// Magazine types the gun takes (RoundContainerTypeDef ids); empty = the base gun's.
    pub magazines: Vec<String>,
    /// Round types (caliber) the chamber takes; empty = the base gun's.
    pub rounds: Vec<String>,
    /// Recoil multiplier.
    pub recoil: Option<f32>,
    /// Barrel length in mm (muzzle velocity).
    pub barrel_length: Option<f32>,
    /// Spread in MOA.
    pub inaccuracy: Option<f32>,
    pub can_be_suppressed: Option<bool>,
    /// Main spring stiffness (cycle speed, rate of fire).
    pub spring: Option<f32>,
    /// Slide / bolt mass in grams.
    pub bolt_mass: Option<f32>,
    pub double_action: Option<bool>,
    /// Seconds the hammer takes to fall.
    pub hammer_drop_time: Option<f32>,
}

impl GunSettings {
    pub fn is_empty(&self) -> bool {
        *self == GunSettings::default()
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

    pub fn is_reskin(&self) -> bool {
        self.mode == "reskin"
    }

    pub fn is_attachment(&self) -> bool {
        self.kind == "attachment"
    }
}

// ------------------------------------------------------------------ starting from a game gun

/// Quick picks for a new gun (any game gun works: File > Gun Maker > Any game gun…). (key, menu label).
pub const STARTERS: [(&str, &str); 2] = [("extref://footlong.base/G17Gen3", "Glock 17 (from your game)"), ("extref://footlong.base/M4A1", "M4A1 (from your game)")];

/// "reskin:<ref>" / "attachment:<ref>" / "<ref>" (or an old template name) -> (kind, reskin, base).
pub fn parse_start(arg: &str) -> (&'static str, bool, &str) {
    let a = arg.trim();
    if let Some(r) = a.strip_prefix("reskin:") {
        ("gun", true, r)
    } else if let Some(r) = a.strip_prefix("attachment:") {
        ("attachment", false, r)
    } else {
        ("gun", false, a)
    }
}

/// The game magazine a starter gun comes with: (gun, magazine). The player's own game supplies these at runtime;
/// nothing of theirs is copied into Anvil or the pack. Older saves named templates: "glock19" / "m4".
pub fn template_base(template: &str) -> (&'static str, &'static str) {
    match template {
        "glock19" | "pistol" | "extref://footlong.base/G17Gen3" => ("extref://footlong.base/G17Gen3", "extref://footlong.base/GPistol_9mm_17rd_Magazine"),
        "m4" | "rifle" | "extref://footlong.base/M4A1" => ("extref://footlong.base/M4A1", "extref://footlong.base/Magazine_PM_30rd"),
        _ => ("", ""),
    }
}

/// A new gun map built on a game gun (or attachment): no stand-in model; the game's own mesh shows from the
/// player's game files and every point starts where the game has it (as soon as the game data is read).
/// `base` is a RefId (extref://...) or "" (pick one in the panel). `reskin`: keep the game's mesh and repaint it.
pub fn new_gun(base: &str, kind: &str, reskin: bool) -> Map {
    let (b, mag) = template_base(base);
    let base = if b.is_empty() { base.trim() } else { b };
    let mut map = Map::default();
    let short = crate::gun_ref::short(base);
    let attachment = kind == "attachment";
    let name = if short.is_empty() {
        if attachment {
            "My Attachment".to_string()
        } else {
            "My Gun".to_string()
        }
    } else {
        format!("My {short}")
    };
    map.name = name.clone();
    map.add_folder("Gun parts", None);
    map.add_folder("Gun points", None);
    if !attachment {
        map.add_folder("Magazine", None);
    }
    let spec = GunSpec {
        id: crate::export_mustard::slug(&name),
        display_name: name,
        base: base.to_string(),
        magazine_base: mag.to_string(),
        template: String::new(),
        kind: if attachment { "attachment".into() } else { "gun".into() },
        mode: if reskin { "reskin".into() } else { "custom".into() },
        hide_base: !reskin,
        layout_pending: !base.is_empty(),
        ..GunSpec::default()
    };
    map.gun = Some(spec);
    // the game data may be cached already: points now; else when it's read (the panel finishes it)
    if crate::gun_ref::info(base).is_some_and(|i| i.format >= crate::gun_ref::INFO_FORMAT) {
        let _ = crate::gun_ref::start_from_layout(&mut map);
    }
    map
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
    let pose = p.is_grip().then(|| HandPose { trigger_finger: p == Point::GripMain, rotate: p.is_extra_grip(), ..HandPose::default() });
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
    let mut grips: Vec<Value> = spec
        .points
        .iter()
        .filter(|t| t.point.is_grip() && map.get(t.object).is_some())
        .map(|t| {
            let p = t.pose.clone().unwrap_or_default();
            let mut g = json!({ "point": t.point.key(), "hand": p.hand, "pose": crate::hand_poses::pose_json(&p) });
            if p.rotate {
                g["rotate"] = json!(true);
            }
            if let Some(i) = p.index {
                g["index"] = json!(i);
            }
            if let Some(r) = p.rake.filter(|_| !p.rotate && p.custom.is_none()) {
                g["rake"] = json!(r);
            }
            if p.off {
                g["off"] = json!(true);
            }
            g
        })
        .collect();
    let lines = crate::grab_line::export(map, spec, &mut grips);
    let reskin = spec.is_reskin();
    let files = own_files(spec);
    let packed = |local: &str| packed_name(&files, local);
    let mut v = json!({
        "formatVersion": ITEM_FORMAT,
        "space": "gltf",
        "units": "meters",
        "id": id,
        "name": spec.display_name,
        "kind": if spec.is_attachment() { "attachment" } else { "gun" },
        "mode": if reskin { "reskin" } else { "custom" },
        "template": spec.template,
        "base": spec.base,
        "magazine": { "base": spec.magazine_base, "model": part_models.iter().any(|(r, _)| *r == Role::Magazine).then(|| format!("models/{id}/magazine.glb")) },
        "hideBase": spec.hide_base && !reskin,
        "mass": spec.mass,
        "parts": parts,
        "points": points,
        "moving": moving,
        "grips": grips,
    });
    let o = v.as_object_mut().expect("object");
    if let Some(l) = lines {
        o.insert("grabLines".into(), l);
    }
    if let Some(skins) = skins_json(&spec.skins, &files) {
        o.insert("skins".into(), skins);
    }
    if !spec.settings.is_empty() {
        let st = &spec.settings;
        let mut m = serde_json::Map::new();
        let mut put = |k: &str, v: Value| {
            m.insert(k.into(), v);
        };
        if let Some(x) = st.capacity {
            put("capacity", json!(x));
        }
        if !st.magazines.is_empty() {
            put("magazines", json!(st.magazines));
        }
        if !st.rounds.is_empty() {
            put("rounds", json!(st.rounds));
        }
        for (k, x) in
            [("recoil", st.recoil), ("barrelLength", st.barrel_length), ("inaccuracy", st.inaccuracy), ("spring", st.spring), ("boltMass", st.bolt_mass), ("hammerDropTime", st.hammer_drop_time)]
        {
            if let Some(x) = x {
                put(k, json!(x));
            }
        }
        if let Some(x) = st.can_be_suppressed {
            put("canBeSuppressed", json!(x));
        }
        if let Some(x) = st.double_action {
            put("doubleAction", json!(x));
        }
        o.insert("settings".into(), Value::Object(m));
    }
    let sounds: serde_json::Map<String, Value> =
        spec.sounds.iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k.clone(), json!(if v.trim().starts_with("extref://") { v.trim().to_string() } else { packed(v.trim()) }))).collect();
    if !sounds.is_empty() {
        o.insert("sounds".into(), Value::Object(sounds));
    }
    if !spec.fire_modes.is_empty() {
        o.insert("fireModes".into(), json!(spec.fire_modes));
    }
    if spec.burst_shots > 0 {
        o.insert("burstShots".into(), json!(spec.burst_shots));
    }
    if !spec.action.trim().is_empty() {
        o.insert("action".into(), json!(spec.action.trim()));
    }
    if spec.is_attachment() && !spec.attach_mounts.is_empty() {
        o.insert("attachment".into(), json!({ "mounts": spec.attach_mounts }));
    }
    v
}

/// Where one of the player's files goes in the pack.
pub fn packed_name(files: &[(String, String)], local: &str) -> String {
    files.iter().find(|(l, _)| l == local).map(|(_, p)| p.clone()).unwrap_or_default()
}

/// The "skins" list of an item's JSON (None when nothing is repainted).
pub fn skins_json(skins: &[Skin], files: &[(String, String)]) -> Option<Value> {
    let out: Vec<Value> = skins
        .iter()
        .filter(|k| !k.texture.trim().is_empty() || !k.normal.trim().is_empty() || k.color != [1.0; 4] || k.metallic.is_some() || k.smoothness.is_some())
        .map(|k| {
            let mut j = json!({ "renderer": k.renderer, "slot": k.slot });
            let m = j.as_object_mut().expect("object");
            if !k.texture.trim().is_empty() {
                m.insert("texture".into(), json!(packed_name(files, k.texture.trim())));
            }
            if !k.normal.trim().is_empty() {
                m.insert("normal".into(), json!(packed_name(files, k.normal.trim())));
            }
            if k.color != [1.0; 4] {
                m.insert("color".into(), json!(k.color));
            }
            if let Some(x) = k.metallic {
                m.insert("metallic".into(), json!(x));
            }
            if let Some(x) = k.smoothness {
                m.insert("smoothness".into(), json!(x));
            }
            j
        })
        .collect();
    (!out.is_empty()).then_some(Value::Array(out))
}

/// The player's own files the pack carries (skin textures, sound files): (path on this PC, path in the pack).
pub fn own_files(spec: &GunSpec) -> Vec<(String, String)> {
    own_files_for(&spec.id, &spec.skins, &spec.sounds)
}

pub fn own_files_for(id: &str, skins: &[Skin], sounds: &std::collections::BTreeMap<String, String>) -> Vec<(String, String)> {
    let id = crate::export_mustard::slug(id);
    let mut out: Vec<(String, String)> = Vec::new();
    let ext = |p: &str| Path::new(p).extension().and_then(|e| e.to_str()).unwrap_or("bin").to_ascii_lowercase();
    let stem = |p: &str| crate::export_mustard::slug(Path::new(p).file_stem().and_then(|e| e.to_str()).unwrap_or("file"));
    for k in skins {
        for p in [k.texture.trim(), k.normal.trim()] {
            if !p.is_empty() && !out.iter().any(|(l, _)| l == p) {
                out.push((p.to_string(), format!("textures/{id}/{}_{}.{}", out.len(), stem(p), ext(p))));
            }
        }
    }
    for (slot, v) in sounds {
        let p = v.trim();
        if !p.is_empty() && !p.starts_with("extref://") && !out.iter().any(|(l, _)| l == p) {
            out.push((p.to_string(), format!("sounds/{id}/{}.{}", crate::export_mustard::slug(slot), ext(p))));
        }
    }
    out
}

/// Refuses the game's own files: anything from this PC's game cache, or a byte-for-byte copy of one of the base
/// item's game textures. Packs carry only the player's own work.
pub fn check_own_file(base: &str, local: &str, bytes: &[u8]) -> Result<(), String> {
    if crate::gun_ref::is_game_asset(local) {
        return Err(format!("{local} is from your game files: packs can only carry your own textures and sounds. Paint your own (on the game mesh's UVs) and save it somewhere else."));
    }
    if let Some(info) = crate::gun_ref::info(base) {
        for r in &info.renderers {
            for sl in &r.slots {
                let Some(t) = &sl.texture else { continue };
                let game = crate::gun_ref::cache_dir().join(t);
                if std::fs::metadata(&game).map(|m| m.len() == bytes.len() as u64).unwrap_or(false) && std::fs::read(&game).map(|g| g == bytes).unwrap_or(false) {
                    return Err(format!("{local} is a copy of the game's own texture {t}: packs can only carry your own work."));
                }
            }
        }
    }
    Ok(())
}

/// The whole pack as zip bytes.
pub fn pack_bytes(map: &Map, models: &mut ModelCache) -> Result<Vec<u8>, String> {
    let map = &*crate::gun_ref::without_game_assets(map); // game models stay on this PC
    let spec = map.gun.as_ref().ok_or("This map isn't a gun (File > Gun Maker)")?;
    if spec.base.trim().is_empty() {
        return Err(if spec.is_attachment() { "Set the base attachment first (the game attachment yours works like)" } else { "Set the base gun first (the game gun yours works like)" }.into());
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
    if part_models.is_empty() && !spec.is_reskin() {
        return Err("No parts: import your model and give its pieces roles (or make it a reskin of the game's own model)".into());
    }
    for (local, packed) in own_files(spec) {
        let bytes = std::fs::read(&local).map_err(|e| format!("Couldn't read {local}: {e}"))?;
        check_own_file(&spec.base, &local, &bytes)?;
        files.push((packed, bytes, false));
    }
    let mut item = item_json(map, spec, &part_models);
    // the magazine's rounds are drawn where this shell is, not the base's
    crate::mag_rounds::fit_item(&mut item, None, |p| files.iter().find(|f| f.0 == p).map(|f| f.1.clone()));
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
    if bytes.len() as u64 > crate::export_mustard::MAX_PACK_BYTES {
        return Err(format!("the pack is {} MB; Footlong packs can be at most 2 GB (use smaller textures)", bytes.len() / 1_048_576));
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
pub(crate) mod tests {
    use super::*;
    use crate::map::Shape;
    use std::io::Read as _;

    /// A gun built on the G17 the way the panel builds one: the game's points (from its prefab data), then the
    /// player's own model pieces (boxes here) given roles.
    pub(crate) fn sample_gun() -> Map {
        let mut m = new_gun("glock19", "gun", false);
        let mut spec = m.gun.clone().unwrap();
        for l in crate::gun_ref::layout_points(&crate::gun_ref::fixtures::g17(), true) {
            add_point(&mut m, &mut spec, l.point, l.pos, l.rot);
        }
        for (role, size, pos) in [
            (Role::Frame, [2.8, 3.0, 18.0], [0.0, -2.0, 9.0]),
            (Role::Slide, [2.6, 2.6, 18.6], [0.0, 1.1, 9.3]),
            (Role::Trigger, [0.4, 1.6, 0.6], [0.0, -1.9, 8.25]),
            (Role::Hammer, [0.4, 0.4, 1.0], [0.0, 1.05, 2.0]),
            (Role::Magazine, [2.2, 12.0, 3.2], [0.0, -7.0, 3.0]),
        ] {
            let id = m.add(Object::brush(Shape::Box, Vec3::from(size), Vec3::from(pos), [90; 3], Material::SmoothPlastic));
            spec.set_role(id, Some(role));
        }
        spec.layout_pending = false;
        m.gun = Some(spec);
        m
    }

    fn item_of(m: &Map) -> (Vec<String>, Value) {
        let bytes = pack_bytes(m, &mut ModelCache::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = za.file_names().map(String::from).collect();
        let id = slug_of(m);
        let mut item = String::new();
        za.by_name(&format!("items/{id}.json")).unwrap().read_to_string(&mut item).unwrap();
        (names, serde_json::from_str(&item).unwrap())
    }

    pub(crate) fn slug_of(m: &Map) -> String {
        crate::export_mustard::slug(&m.gun.as_ref().unwrap().id)
    }

    #[test]
    fn a_new_gun_has_no_stand_in_model() {
        for (k, _) in STARTERS {
            let m = new_gun(k, "gun", false);
            let spec = m.gun.as_ref().unwrap();
            assert!(spec.base.starts_with("extref://footlong.base/"));
            assert!(!spec.magazine_base.is_empty());
            assert!(spec.parts.is_empty(), "no blockout parts");
            assert!(m.objects.iter().all(|o| !matches!(o.kind, Kind::Brush { .. })), "no blockout boxes");
        }
        // old saves' names still start the same guns
        assert_eq!(new_gun("glock19", "gun", false).gun.unwrap().base, "extref://footlong.base/G17Gen3");
        assert_eq!(new_gun("m4", "gun", false).gun.unwrap().base, "extref://footlong.base/M4A1");
        let r = new_gun("extref://footlong.base/Foregrip_KVertForegrip", "attachment", false);
        assert!(r.gun.as_ref().unwrap().is_attachment());
        let sk = new_gun("extref://footlong.base/G17Gen3", "gun", true).gun.unwrap();
        assert!(sk.is_reskin() && !sk.hide_base);
        assert_eq!(parse_start("reskin:extref://x/Y"), ("gun", true, "extref://x/Y"));
        assert_eq!(parse_start("attachment:extref://x/Y"), ("attachment", false, "extref://x/Y"));
    }

    #[test]
    fn capture_moved_measures_the_move_and_puts_the_part_back() {
        let mut m = sample_gun();
        let spec = m.gun.clone().unwrap();
        let slide = spec.parts.iter().find(|p| p.role == Role::Slide).unwrap().object;
        set_rest(&mut m, Role::Slide).unwrap();
        let start = m.get(slide).unwrap().pos;
        let rest_pt = m.get(spec.point_object(&m, Point::SlideRest).unwrap()).unwrap().pos;
        m.get_mut(slide).unwrap().pos.z -= 3.0;
        capture_moved(&mut m, Role::Slide).unwrap();
        let spec = m.gun.clone().unwrap();
        assert!((m.get(slide).unwrap().pos - start).length() < 1e-4, "slide back at rest");
        let back = m.get(spec.point_object(&m, Point::SlideBack).unwrap()).unwrap().pos;
        assert!((back - (rest_pt - Vec3::Z * 3.0)).length() < 1e-4, "{back:?}");
        let trig = spec.parts.iter().find(|p| p.role == Role::Trigger).unwrap().object;
        set_rest(&mut m, Role::Trigger).unwrap();
        m.get_mut(trig).unwrap().rot.x = -15.0;
        capture_moved(&mut m, Role::Trigger).unwrap();
        let spec = m.gun.clone().unwrap();
        let (r, p) = (spec.point_object(&m, Point::TriggerRest).unwrap(), spec.point_object(&m, Point::TriggerPulled).unwrap());
        let ang = m.get(r).unwrap().rotation().angle_between(m.get(p).unwrap().rotation()).to_degrees();
        assert!((ang - 15.0).abs() < 0.1, "{ang}");
        assert!(m.get(trig).unwrap().rot.x.abs() < 1e-3);
    }

    #[test]
    fn magazine_moves_as_one_group() {
        let m = sample_gun();
        let spec = m.gun.clone().unwrap();
        assert_eq!(spec.group(&m, Role::Magazine).len(), 4, "1 piece + 3 points");
    }

    #[test]
    fn exports_the_game_points_in_meters() {
        let m = sample_gun();
        let (names, v) = item_of(&m);
        let id = slug_of(&m);
        assert!(names.contains(&format!("models/{id}/slide.glb")));
        assert!(names.contains(&format!("models/{id}/magazine.glb")));
        for n in &names {
            assert!(n.ends_with(".json") || n.ends_with(".glb"), "{n}");
        }
        let mz = &v["points"]["muzzle"]["pos"];
        assert!((mz[2].as_f64().unwrap() - 0.18).abs() < 1e-4 && (mz[1].as_f64().unwrap() - 0.0115).abs() < 1e-4, "{mz}");
        let mw = &v["points"]["mag_seated"]["pos"];
        assert!((mw[1].as_f64().unwrap() + 0.0252).abs() < 1e-4, "{mw}");
        assert!((v["moving"]["slide"]["travel"].as_f64().unwrap() - 0.0468).abs() < 1e-3, "{}", v["moving"]["slide"]);
        assert!(v["points"]["mount_0"].is_object() && v["points"]["mount_1"].is_object());
        assert_eq!(v["mode"], "custom");
        assert_eq!(v["magazine"]["base"], "extref://footlong.base/GPistol_9mm_17rd_Magazine");
        assert!(v.get("sounds").is_none() && v.get("skins").is_none(), "nothing set = the base gun's");
        // the only setting: where this magazine model shows its rounds
        assert_eq!(v["settings"].as_object().unwrap().keys().collect::<Vec<_>>(), ["roundLayout"], "nothing set = the base gun's");
    }

    #[test]
    fn settings_sounds_and_fire_modes_export() {
        let mut m = sample_gun();
        let dir = std::env::temp_dir().join("anvil_gm_test_sounds");
        let _ = std::fs::create_dir_all(&dir);
        let wav = dir.join("bang.wav");
        std::fs::write(&wav, b"RIFF....WAVEfmt my own sound").unwrap();
        {
            let g = m.gun.as_mut().unwrap();
            g.settings.capacity = Some(33);
            g.settings.recoil = Some(0.5);
            g.settings.rounds = vec!["extref://footlong.base/RoundType_9x19mmParabellum".into()];
            g.settings.double_action = Some(true);
            g.sounds.insert("shot".into(), wav.to_string_lossy().to_string());
            g.sounds.insert("bolt".into(), "extref://footlong.base/Audio_Receiver_GPistol".into());
            g.fire_modes = vec!["Safe".into(), "SemiAuto".into(), "FullAuto".into()];
        }
        let (names, v) = item_of(&m);
        let id = slug_of(&m);
        assert_eq!(v["settings"]["capacity"], 33);
        assert!((v["settings"]["recoil"].as_f64().unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(v["settings"]["doubleAction"], true);
        assert!(v["settings"].get("spring").is_none());
        assert_eq!(v["sounds"]["bolt"], "extref://footlong.base/Audio_Receiver_GPistol");
        assert_eq!(v["sounds"]["shot"], format!("sounds/{id}/shot.wav"));
        assert!(names.contains(&format!("sounds/{id}/shot.wav")));
        assert_eq!(v["fireModes"], json!(["Safe", "SemiAuto", "FullAuto"]));
    }

    #[test]
    fn a_reskin_ships_only_your_textures() {
        let mut m = new_gun("extref://footlong.base/G17Gen3", "gun", true);
        let dir = std::env::temp_dir().join("anvil_gm_test_skin");
        let _ = std::fs::create_dir_all(&dir);
        let png = dir.join("gold.png");
        std::fs::write(&png, b"\x89PNG my own paint").unwrap();
        m.gun.as_mut().unwrap().skins.push(Skin { renderer: "G17Gen3_Slide".into(), texture: png.to_string_lossy().to_string(), metallic: Some(0.9), ..Skin::default() });
        let (names, v) = item_of(&m);
        let id = slug_of(&m);
        assert_eq!(v["mode"], "reskin");
        assert_eq!(v["hideBase"], false);
        assert_eq!(v["parts"].as_array().unwrap().len(), 0, "no model: the game's own");
        assert_eq!(v["skins"][0]["renderer"], "G17Gen3_Slide");
        assert_eq!(v["skins"][0]["texture"], format!("textures/{id}/0_gold.png"));
        assert!(names.iter().all(|n| !n.ends_with(".glb")), "no meshes at all: {names:?}");
        assert!(names.contains(&format!("textures/{id}/0_gold.png")));
        // a file from the game cache is refused
        let game = crate::gun_ref::cache_dir().join("G17Gen3_tex").join("G17Gen3_BC.png");
        m.gun.as_mut().unwrap().skins[0].texture = game.to_string_lossy().to_string();
        let err = pack_bytes(&m, &mut ModelCache::default()).unwrap_err();
        assert!(err.contains("game"), "{err}");
    }

    #[test]
    fn an_attachment_exports_its_mounts() {
        let mut m = new_gun("extref://footlong.base/Foregrip_KVertForegrip", "attachment", false);
        let mut spec = m.gun.clone().unwrap();
        let id = m.add(Object::brush(Shape::Box, Vec3::new(2.0, 9.0, 3.0), Vec3::new(0.0, -4.5, 0.0), [40; 3], Material::SmoothPlastic));
        spec.set_role(id, Some(Role::Frame));
        add_point(&mut m, &mut spec, Point::AttachPoint, Vec3::ZERO, Quat::IDENTITY);
        spec.attach_mounts = vec!["extref://footlong.base/MountType_1913Rail".into()];
        m.gun = Some(spec);
        let (_, v) = item_of(&m);
        assert_eq!(v["kind"], "attachment");
        assert_eq!(v["attachment"]["mounts"], json!(["extref://footlong.base/MountType_1913Rail"]));
        assert!(v["points"]["attach_point"].is_object());
    }

    #[test]
    fn a_turned_grip_asks_the_game_to_turn_it() {
        let mut m = sample_gun();
        let mut spec = m.gun.clone().unwrap();
        let rake = Quat::from_rotation_x(32f32.to_radians());
        spec.points.retain(|t| t.point != Point::GripSupport);
        let id = add_point(&mut m, &mut spec, Point::GripSupport, Vec3::new(0.0, -3.0, 20.0), rake);
        m.gun = Some(spec.clone());
        let (_, v) = item_of(&m);
        let g = |v: &Value| v["grips"].as_array().unwrap().iter().find(|g| g["point"] == "grip_support").cloned().unwrap();
        assert!(g(&v).get("rotate").is_none(), "only moved unless asked: older packs stay as they were");
        spec.points.iter_mut().find(|t| t.object == id).unwrap().pose.as_mut().unwrap().rotate = true;
        m.gun = Some(spec);
        let (_, v) = item_of(&m);
        assert_eq!(g(&v)["rotate"], true);
        let r = &v["points"]["grip_support"]["rot"];
        let q = Quat::from_xyzw(r[0].as_f64().unwrap() as f32, r[1].as_f64().unwrap() as f32, r[2].as_f64().unwrap() as f32, r[3].as_f64().unwrap() as f32);
        assert!(q.angle_between(rake) < 1e-3, "the point carries the grip's angle: {r}");
        let back: GunSpec = serde_json::from_str(&serde_json::to_string(m.gun.as_ref().unwrap()).unwrap()).unwrap();
        assert!(back.points.iter().any(|t| t.pose.as_ref().is_some_and(|p| p.rotate)));
        let old: HandPose = serde_json::from_str(r#"{"base":"","curl":[0,0,0,0,0],"trigger_finger":true,"hand":"both"}"#).unwrap();
        assert!(!old.rotate, "maps saved before keep their grips unturned");
    }

    #[test]
    fn another_base_grab_is_moved_by_its_number() {
        let mut m = sample_gun();
        let mut spec = m.gun.clone().unwrap();
        let id = add_point(&mut m, &mut spec, Point::GripExtra1, Vec3::new(0.0, -2.0, -30.0), Quat::from_rotation_x(0.2));
        let tag = spec.points.iter_mut().find(|t| t.object == id).unwrap();
        assert!(tag.pose.as_ref().unwrap().rotate, "an other grab turns with its arrow from the start");
        tag.pose.as_mut().unwrap().index = Some(3);
        m.gun = Some(spec);
        let (_, v) = item_of(&m);
        let g = v["grips"].as_array().unwrap().iter().find(|g| g["point"] == "grip_extra_1").cloned().unwrap();
        assert_eq!(g["index"], 3);
        assert_eq!(g["rotate"], true);
        assert!(v["points"]["grip_extra_1"]["pos"].is_array());
        assert!(v["grips"].as_array().unwrap().iter().filter(|g| g["point"] != "grip_extra_1").all(|g| g.get("index").is_none()), "the named grips are still picked by the loader");
    }

    #[test]
    fn a_grip_angle_and_a_switched_off_grab_reach_the_pack() {
        let mut m = sample_gun();
        let mut spec = m.gun.clone().unwrap();
        let main = spec.point_object(&m, Point::GripMain).unwrap();
        spec.points.iter_mut().find(|t| t.object == main).unwrap().pose.get_or_insert_with(HandPose::default).rake = Some(32.0);
        let off = add_point(&mut m, &mut spec, Point::GripExtra2, Vec3::ZERO, Quat::IDENTITY);
        let hp = spec.points.iter_mut().find(|t| t.object == off).unwrap().pose.as_mut().unwrap();
        hp.index = Some(5);
        hp.off = true;
        m.gun = Some(spec.clone());
        let (_, v) = item_of(&m);
        let g = |v: &Value, k: &str| v["grips"].as_array().unwrap().iter().find(|g| g["point"] == k).cloned().unwrap();
        assert_eq!(g(&v, "grip_main")["rake"], 32.0);
        assert_eq!(g(&v, "grip_extra_2")["off"], true);
        assert_eq!(g(&v, "grip_extra_2")["index"], 5);
        assert!(g(&v, "grip_support").get("rake").is_none() && g(&v, "grip_support").get("off").is_none());
        // a grip turned to its arrow has its absolute angle: no rake on top (the loader ignores it there too)
        let hp = spec.points.iter_mut().find(|t| t.object == main).unwrap().pose.as_mut().unwrap();
        hp.rotate = true;
        m.gun = Some(spec);
        let (_, v) = item_of(&m);
        assert!(g(&v, "grip_main").get("rake").is_none());
    }

    #[test]
    fn a_self_loading_tube_gun_exports_its_action_and_loading_port() {
        let mut m = sample_gun();
        let (_, before) = item_of(&m);
        assert!(before.get("action").is_none(), "no action unless one is chosen: older packs stay as they were");
        let mut spec = m.gun.clone().unwrap();
        spec.action = "semi".into();
        add_point(&mut m, &mut spec, Point::LoadPort, Vec3::new(0.0, -3.7, 4.5), Quat::IDENTITY);
        m.gun = Some(spec);
        let (_, v) = item_of(&m);
        assert_eq!(v["action"], "semi");
        let lp = &v["points"]["load_port"]["pos"];
        assert!((lp[1].as_f64().unwrap() + 0.037).abs() < 1e-4 && lp[2].as_f64().unwrap().abs() > 0.04, "in meters, glTF space: {lp}");
        let back: GunSpec = serde_json::from_str(&serde_json::to_string(m.gun.as_ref().unwrap()).unwrap()).unwrap();
        assert_eq!(back.action, "semi");
    }

    /// An imported model (meters, scaled 100x to cm like "Import model…" does) keeps its small triangles: the
    /// exporter divides a prop's positions by its scale, and its degenerate-triangle test used to run on those
    /// shrunken positions, so every triangle under ~5 cm² (a trigger, a whole small gun) was dropped.
    #[test]
    fn an_imported_model_keeps_its_small_triangles() {
        let dir = std::env::temp_dir().join("anvil_gm_test_small_model");
        let _ = std::fs::create_dir_all(&dir);
        let obj = dir.join("trigger.obj");
        // a 1 cm x 2 cm plate, in meters
        std::fs::write(&obj, "v 0 0 0\nv 0.01 0 0\nv 0.01 0.02 0\nv 0 0.02 0\nf 1 2 3\nf 1 3 4\n").unwrap();
        let mut m = sample_gun();
        let mut spec = m.gun.clone().unwrap();
        let mut o = Object::new(Kind::Prop { model: obj.to_string_lossy().to_string(), scale: Vec3::splat(100.0), roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::SmoothPlastic);
        o.name = "imported trigger".into();
        let id = m.add(o);
        spec.parts.retain(|p| p.role != Role::Trigger);
        spec.set_role(id, Some(Role::Trigger));
        m.gun = Some(spec);
        let bytes = pack_bytes(&m, &mut ModelCache::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut glb = Vec::new();
        za.by_name(&format!("models/{}/trigger.glb", slug_of(&m))).unwrap().read_to_end(&mut glb).unwrap();
        let jl = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&glb[20..20 + jl]).unwrap();
        let tris: u64 = doc["meshes"]
            .as_array()
            .map(|ms| {
                ms.iter()
                    .flat_map(|m| m["primitives"].as_array().cloned().unwrap_or_default())
                    .map(|p| doc["accessors"][p["attributes"]["POSITION"].as_u64().unwrap() as usize]["count"].as_u64().unwrap() / 3)
                    .sum()
            })
            .unwrap_or(0);
        assert_eq!(tris, 2, "both triangles of the 2 cm² plate are exported: {doc}");
    }

    #[test]
    fn an_orm_models_occlusion_is_exported() {
        // a glTF whose occlusion lives in its metal/rough picture's R channel (Sketchfab's ORM maps)
        let dir = std::env::temp_dir().join("anvil_gm_test_orm_model");
        let _ = std::fs::create_dir_all(&dir);
        image::RgbImage::from_pixel(4, 4, image::Rgb([200, 128, 255])).save(dir.join("orm.png")).unwrap();
        image::RgbImage::from_pixel(4, 4, image::Rgb([90, 90, 90])).save(dir.join("color.png")).unwrap();
        let mut bin = Vec::new();
        for v in [[0.0f32, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0, 0.02, 0.0]] {
            v.iter().for_each(|f| bin.extend_from_slice(&f.to_le_bytes()));
        }
        for v in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]] {
            v.iter().for_each(|f| bin.extend_from_slice(&f.to_le_bytes()));
        }
        std::fs::write(dir.join("part.bin"), &bin).unwrap();
        let gltf = json!({
            "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
            "buffers": [{ "uri": "part.bin", "byteLength": bin.len() }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 36 }, { "buffer": 0, "byteOffset": 36, "byteLength": 24 }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [0.01, 0.02, 0] },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" }
            ],
            "images": [{ "uri": "color.png" }, { "uri": "orm.png" }],
            "textures": [{ "source": 0 }, { "source": 1 }],
            "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 }, "metallicRoughnessTexture": { "index": 1 } }, "occlusionTexture": { "index": 1 } }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "material": 0 }] }]
        });
        let path = dir.join("trigger.gltf");
        std::fs::write(&path, gltf.to_string()).unwrap();
        let mut m = sample_gun();
        let mut spec = m.gun.clone().unwrap();
        let o = Object::new(Kind::Prop { model: path.to_string_lossy().to_string(), scale: Vec3::splat(100.0), roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::SmoothPlastic);
        let id = m.add(o);
        spec.parts.retain(|p| p.role != Role::Trigger);
        spec.set_role(id, Some(Role::Trigger));
        m.gun = Some(spec);
        let bytes = pack_bytes(&m, &mut ModelCache::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut glb = Vec::new();
        za.by_name(&format!("models/{}/trigger.glb", slug_of(&m))).unwrap().read_to_end(&mut glb).unwrap();
        let jl = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&glb[20..20 + jl]).unwrap();
        let mat = doc["materials"].as_array().and_then(|ms| ms.iter().find(|m| m["occlusionTexture"].is_object())).cloned();
        let mat = mat.unwrap_or_else(|| panic!("a material with occlusion: {doc}"));
        // one picture for both slots, not a second copy
        assert_eq!(mat["occlusionTexture"]["index"], mat["pbrMetallicRoughness"]["metallicRoughnessTexture"]["index"], "{mat}");
        assert_eq!(doc["images"].as_array().map(|a| a.len()), Some(2), "{doc}");
    }

    #[test]
    fn export_needs_a_base_and_a_model_or_a_reskin() {
        let mut m = sample_gun();
        m.gun.as_mut().unwrap().base.clear();
        assert!(pack_bytes(&m, &mut ModelCache::default()).is_err());
        let plain = new_gun("glock19", "gun", false);
        assert!(pack_bytes(&plain, &mut ModelCache::default()).unwrap_err().contains("No parts"));
    }

    #[test]
    fn gun_spec_survives_save_and_load() {
        let mut m = sample_gun();
        m.gun.as_mut().unwrap().settings.capacity = Some(20);
        m.gun.as_mut().unwrap().skins.push(Skin::default());
        let s = serde_json::to_string(&m).unwrap();
        let back: Map = serde_json::from_str(&s).unwrap();
        assert_eq!(back.gun, m.gun);
        let plain = serde_json::to_string(&Map::default()).unwrap();
        assert!(!plain.contains("\"gun\""));
        // an older save (no kind / mode / settings) still loads as a custom gun
        let old: GunSpec = serde_json::from_str(r#"{"id":"x","base":"extref://footlong.base/G17Gen3","template":"glock19"}"#).unwrap();
        assert!(!old.is_reskin() && !old.is_attachment() && old.settings.is_empty());
    }
}
