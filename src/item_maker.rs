//! Item Maker: build a custom Footlong (H3VR2) item that isn't a gun (a knife,
//! an axe, a tool, a grenade, any prop you can pick up) in Anvil and export it
//! as a `.mustard` item pack for H3VR2Lib. The Gun Maker's sibling.
//!
//! An item is an ordinary Anvil map with an [`ItemSpec`] attached. Like a gun
//! map, **1 stud = 1 cm**, the item's origin is the world origin, **+Y** is up
//! and the item's "forward" (a blade's tip, a hammer's head) is **+Z**. The map holds:
//!
//! - **parts**: objects given a role (handle, blade / head, body, decor). Parts
//!   with the same role export together as one model; each role has a collider kind.
//! - **points**: arrow markers for where the hands hold it (with hand poses) and
//!   how it sits in a pocket.
//! - **storage**: whether it goes in pockets, the smallest pocket size it needs
//!   (the game's `PocketSize`: Small, Medium, Large, ExtraLarge), its backpack grid
//!   size, and the harness / spawn-lock options (the game's `ItemStorableDef`).
//!
//! The game supplies the behaviour: a custom item is built on a game item the
//! player owns (a kitchen knife cuts, a grenade explodes). The pack holds only
//! data (JSON and glTF models), never code or game assets.
//!
//! ```text
//! <id>.mustard (zip)
//!   manifest.json             type "items", the item files
//!   items/<id>.json           kind "item": storage, parts, points, grips + hand poses
//!   models/<id>/<role>.glb    one model per part role, in the item's space
//! ```
//! Item files use glTF space: meters, Y up, right-handed, quaternions [x, y, z, w].
//!
//! **Wearables** (the Wearable Maker: hats, helmets, glasses, masks, backpacks) are items with a [`Wear`]: built
//! on a game wearable, kind "wearable". The game wears a hat or glasses by attaching the item itself to the head of
//! the player's sosig body (the one the hub mirror and other players see), a backpack to its torso, at the item's
//! own origin. So a wearable map's origin is that attach point: the middle of the head (or of the torso) of the
//! game's sosig, +Z the way the face looks. The same model is what you hold and drop.

use crate::gun_maker::HandPose;
use crate::map::{Map, Material, Object};
use crate::mesh::ModelCache;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write as _;
use std::path::Path;

/// Meters per stud in an item map (the same as a gun map).
pub const METERS_PER_STUD: f32 = crate::gun_maker::METERS_PER_STUD;

/// The item file format (shared with the Gun Maker's format 2; kind "item").
pub const ITEM_FORMAT: u32 = crate::gun_maker::ITEM_FORMAT;

// ------------------------------------------------------------------ spec

/// Where a wearable is worn: the game's `ItemWearableDef.Slot` (only those worn as the item itself on a link).
/// Chest (shirts, vests, chest rigs) rides on the torso like a backpack, so both can be worn at once: H3VR2Lib puts the
/// pack's slot on its copy of the base, so a chest piece is built on a backpack base (its worn frame is the torso link).
/// Shirt and Pants are the Clothing+ plugin's two slots (the game has none free for them): built on the game's Handy
/// Outfit, whose worn model is skinned to the body, and Clothing+ bends the model with the sosig (its origin is the
/// torso link, as the chest's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Slot {
    Head,
    Face,
    Backpack,
    Chest,
    Shirt,
    Pants,
}

/// The base every Clothing+ shirt and pants is built on.
pub const CLOTHING_BASE: &str = "extref://footlong.base/Item/Outfit_Handy";

impl Slot {
    pub const ALL: [Slot; 6] = [Slot::Head, Slot::Face, Slot::Chest, Slot::Backpack, Slot::Shirt, Slot::Pants];

    /// Clothing+'s slots (need the plugin, the Handy Outfit base).
    pub fn is_clothing(self) -> bool {
        matches!(self, Slot::Shirt | Slot::Pants)
    }

    /// The JSON value (the game's slot name, lower case).
    pub fn key(self) -> &'static str {
        match self {
            Slot::Head => "head",
            Slot::Face => "face",
            Slot::Backpack => "backpack",
            Slot::Chest => "chest",
            Slot::Shirt => "shirt",
            Slot::Pants => "pants",
        }
    }

    pub fn from_key(k: &str) -> Option<Slot> {
        Slot::ALL.into_iter().find(|s| s.key() == k.trim())
    }

    pub fn label(self) -> &'static str {
        match self {
            Slot::Head => "Head (hats, helmets)",
            Slot::Face => "Face (glasses, masks)",
            Slot::Backpack => "Back (backpacks)",
            Slot::Chest => "Chest (vests, rigs)",
            Slot::Shirt => "Shirt (Clothing+)",
            Slot::Pants => "Pants (Clothing+)",
        }
    }

    /// The sosig link the game attaches it to (its origin is the item's origin).
    pub fn link(self) -> &'static str {
        match self {
            Slot::Head | Slot::Face => "head",
            Slot::Backpack | Slot::Chest | Slot::Shirt | Slot::Pants => "torso",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Slot::Head => "The head slot: one hat or helmet at a time. It sits on the middle of the sosig's head (the origin here); +Z is where the face looks.",
            Slot::Face => "The face slot: glasses, goggles, masks. Worn with a hat. The same head point as hats; +Z is where the face looks.",
            Slot::Backpack => "The back slot: backpacks. It rides on the middle of the sosig's torso (the origin here); it hangs behind, toward -Z.",
            Slot::Chest => "The chest slot: vests, chest rigs. Worn with a backpack. The same torso point as backpacks (the origin here); +Z is the front. Build it on a backpack base (the Vest start uses the HEDC sling).",
            Slot::Shirt => "Clothing+'s shirt slot: tees, shirts, jackets, worn under a rig and with a backpack. Needs the Clothing+ plugin and the Handy Outfit base. The origin is the torso link (1.1 m above the feet); +Z is the front. It bends with the body at the waist.",
            Slot::Pants => "Clothing+'s pants slot. Needs the Clothing+ plugin and the Handy Outfit base. The origin is the torso link (1.1 m above the feet), so the legs hang below it to the feet (-110 cm); +Z is the front. They bend with the body at the hip and knee.",
        }
    }

    /// A guess from a game item's name (the game's own slot replaces it once its data is read).
    pub fn guess(name: &str) -> Slot {
        let n = name.to_ascii_lowercase();
        if n.contains("backpack") || n.contains("bag") {
            Slot::Backpack
        } else if ["pants", "trousers", "jeans", "shorts"].iter().any(|k| n.contains(k)) {
            Slot::Pants
        } else if ["shirt", "jacket", "hoodie", "sweater", "tee_", "_tee"].iter().any(|k| n.contains(k)) {
            Slot::Shirt
        } else if n.ends_with("rig") || ["chestrig", "vest", "platecarrier"].iter().any(|k| n.contains(k)) {
            Slot::Chest
        } else if ["glasses", "mask", "eyepro", "shield", "goggle"].iter().any(|k| n.contains(k)) {
            Slot::Face
        } else {
            Slot::Head
        }
    }
}

/// What makes an item a wearable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wear {
    pub slot: Slot,
}

impl Default for Wear {
    fn default() -> Self {
        Wear { slot: Slot::Head }
    }
}

/// What kind of item it is. Informational for the loader (the base item decides how it behaves); it picks
/// the spawner folder and sensible defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Category {
    Melee,
    Tool,
    Throwable,
    Misc,
}

impl Category {
    pub const ALL: [Category; 4] = [Category::Melee, Category::Tool, Category::Throwable, Category::Misc];

    pub fn key(self) -> &'static str {
        match self {
            Category::Melee => "melee",
            Category::Tool => "tool",
            Category::Throwable => "throwable",
            Category::Misc => "misc",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Category::Melee => "Melee weapon",
            Category::Tool => "Tool",
            Category::Throwable => "Throwable",
            Category::Misc => "Misc / prop",
        }
    }
}

/// The game's `Footlong.Content.PocketSize`: the smallest pocket an item needs. Values are the game's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PocketSize {
    Small = 0,
    Medium = 1,
    Large = 2,
    ExtraLarge = 3,
}

impl PocketSize {
    pub const ALL: [PocketSize; 4] = [PocketSize::Small, PocketSize::Medium, PocketSize::Large, PocketSize::ExtraLarge];

    /// The JSON value (the game's enum name, camel case).
    pub fn key(self) -> &'static str {
        match self {
            PocketSize::Small => "small",
            PocketSize::Medium => "medium",
            PocketSize::Large => "large",
            PocketSize::ExtraLarge => "extraLarge",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PocketSize::Small => "Small",
            PocketSize::Medium => "Medium",
            PocketSize::Large => "Large",
            PocketSize::ExtraLarge => "Extra large",
        }
    }

    /// Game items of this size, as a guide.
    pub fn examples(self) -> &'static str {
        match self {
            PocketSize::Small => "like a fork, a pocket knife, a screwdriver or a grenade",
            PocketSize::Medium => "like a kitchen knife, a hatchet, a hammer or a coffee mug",
            PocketSize::Large => "like a rapier, a fire axe or a PC keyboard",
            PocketSize::ExtraLarge => "like a PC terminal",
        }
    }
}

/// Where the item can be stored: the game's `ItemStorableDef`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Storage {
    /// Keep the base item's storage settings and ignore the rest.
    pub from_base: bool,
    /// It goes in pockets (vest, belt and body slots).
    pub allow_pocket: bool,
    /// The smallest pocket it needs.
    pub pocket_size: PocketSize,
    /// Harness to a pocket when pressing B over it.
    pub allow_harness: bool,
    /// Spawn-lock in a pocket when pressing B over it (overrides harness).
    pub allow_spawn_lock: bool,
    /// Cells it takes in a grid inventory (backpack, crate): width x height.
    pub grid: [u32; 2],
    /// Always face forward in a grid inventory.
    pub face_forward_in_grid: bool,
}

impl Default for Storage {
    fn default() -> Self {
        Storage { from_base: false, allow_pocket: true, pocket_size: PocketSize::Medium, allow_harness: false, allow_spawn_lock: false, grid: [2, 1], face_forward_in_grid: false }
    }
}

/// What a part is. Every part rides on the item itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    Handle,
    Head,
    Body,
    Decor,
}

impl Role {
    pub const ALL: [Role; 4] = [Role::Handle, Role::Head, Role::Body, Role::Decor];

    pub fn label(self) -> &'static str {
        match self {
            Role::Handle => "Handle / grip",
            Role::Head => "Blade / head",
            Role::Body => "Body",
            Role::Decor => "Other (no collision)",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Role::Handle => "handle",
            Role::Head => "head",
            Role::Body => "body",
            Role::Decor => "decor",
        }
    }
}

/// A named place on the item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Point {
    GripMain,
    GripSupport,
    Pocket,
}

impl Point {
    pub const ALL: [Point; 3] = [Point::GripMain, Point::GripSupport, Point::Pocket];

    pub fn key(self) -> &'static str {
        match self {
            Point::GripMain => "grip_main",
            Point::GripSupport => "grip_support",
            Point::Pocket => "pocket",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Point::GripMain => "Main grip (where it's held)",
            Point::GripSupport => "Second grip (other hand)",
            Point::Pocket => "Pocket origin (how it sits in a pocket)",
        }
    }

    pub fn is_grip(self) -> bool {
        matches!(self, Point::GripMain | Point::GripSupport)
    }

    /// A short code drawn on the point's label in the 3D view.
    pub fn icon(self) -> &'static str {
        match self {
            Point::GripMain => "G1",
            Point::GripSupport => "G2",
            Point::Pocket => "PK",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Point::GripMain => "Where the hand holds the item. The hand shows here in the game pose it will use: the arrow runs along the fingers' wrap (toward the business end), the fin is the back of the hand. Required.",
            Point::GripSupport => "A second place to hold it (two-handed tools). Optional.",
            Point::Pocket => "Where and how the item sits in a pocket or slot: the arrow points the way the item goes in. Optional (the item's centre is used).",
        }
    }

    pub fn color(self) -> [u8; 3] {
        match self {
            Point::GripMain | Point::GripSupport => [255, 170, 60],
            Point::Pocket => [90, 170, 255],
        }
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

/// Everything that makes a map an item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemSpec {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub category: Category,
    /// The game item it works like: a RefId (extref://footlong.base/KitchenKnife) or a spawner name.
    pub base: String,
    pub template: String,
    pub hide_base: bool,
    /// Turn off the base item's own colliders so only your parts' colliders touch things.
    pub replace_colliders: bool,
    /// Kilograms; 0 = the base item's.
    pub mass: f32,
    pub storage: Storage,
    pub parts: Vec<PartTag>,
    pub points: Vec<PointTag>,
    /// "custom" (your model) or "reskin" (the game's model with your textures).
    pub mode: String,
    pub skins: Vec<crate::gun_maker::Skin>,
    /// Set on a new item: put the grips where the game has them once its data is read.
    pub layout_pending: bool,
    /// Set on a wearable (the Wearable Maker): where it's worn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wear: Option<Wear>,
}

impl Default for ItemSpec {
    fn default() -> Self {
        ItemSpec {
            id: "my_item".into(),
            display_name: "My Item".into(),
            description: String::new(),
            category: Category::Misc,
            base: String::new(),
            template: String::new(),
            hide_base: true,
            replace_colliders: true,
            mass: 0.0,
            storage: Storage::default(),
            parts: Vec::new(),
            points: Vec::new(),
            mode: "custom".into(),
            skins: Vec::new(),
            layout_pending: false,
            wear: None,
        }
    }
}

impl ItemSpec {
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
            let collider = if role == Role::Decor { "none" } else { "box" };
            self.parts.push(PartTag { object: id, role, collider: collider.into() });
        }
    }

    /// Drops tags whose objects were deleted.
    pub fn prune(&mut self, map: &Map) {
        self.parts.retain(|p| map.get(p.object).is_some());
        self.points.retain(|p| map.get(p.object).is_some());
    }

    pub fn is_reskin(&self) -> bool {
        self.mode == "reskin"
    }

    pub fn is_wearable(&self) -> bool {
        self.wear.is_some()
    }

    /// The sosig link a wearable rides on: the base's own when its data is read, else its slot's.
    pub fn wear_link(&self) -> Option<String> {
        let w = self.wear.as_ref()?;
        let from_base = crate::gun_ref::info(&self.base).and_then(|i| i.wearable.clone()).map(|r| r.link).filter(|l| !l.is_empty());
        Some(from_base.unwrap_or_else(|| w.slot.link().to_string()))
    }
}

// ------------------------------------------------------------------ templates

/// (key, menu label).
pub const TEMPLATES: [(&str, &str); 5] = [("knife", "Knife (melee)"), ("hatchet", "Hatchet (melee)"), ("hammer", "Hammer (tool)"), ("grenade", "Grenade (throwable)"), ("misc", "Misc item (box)")];

/// A template's game base item, category, storage and mass (kg), as the game has that item. The player's own
/// game supplies the item at runtime; nothing of theirs is copied into Anvil or the pack.
pub fn template_base(template: &str) -> (&'static str, Category, Storage, f32) {
    let st = |size: PocketSize, grid: [u32; 2]| Storage { pocket_size: size, grid, ..Storage::default() };
    match template {
        "hatchet" => ("extref://footlong.base/Hatchet", Category::Melee, st(PocketSize::Medium, [2, 1]), 0.995),
        "hammer" => ("extref://footlong.base/Hammer", Category::Tool, st(PocketSize::Medium, [2, 1]), 0.454),
        "grenade" => ("extref://footlong.base/Grenade_M67", Category::Throwable, st(PocketSize::Small, [1, 1]), 0.397),
        "misc" => ("extref://footlong.base/Item/LootItem_ExternalHDD", Category::Misc, st(PocketSize::Medium, [1, 2]), 0.27),
        _ => ("extref://footlong.base/KitchenKnife", Category::Melee, st(PocketSize::Medium, [2, 1]), 0.24),
    }
}

/// Wearable Maker starts (key, menu label): each on a game wearable you can spawn.
pub const WEAR_TEMPLATES: [(&str, &str); 8] = [
    ("hat", "Hat (on the hard hat)"),
    ("helmet", "Helmet"),
    ("glasses", "Glasses"),
    ("mask", "Gas mask / face mask"),
    ("backpack", "Backpack"),
    ("vest", "Vest / chest rig (chest slot)"),
    ("shirt", "Shirt (Clothing+ shirt slot)"),
    ("pants", "Pants (Clothing+ pants slot)"),
];

/// A wearable start's game base, slot and mass (kg).
pub fn wear_template_base(template: &str) -> (&'static str, Slot, f32) {
    match template {
        "helmet" => ("extref://footlong.base/SosigHeadwear_MediumHelmet", Slot::Head, 1.2),
        "glasses" => ("extref://footlong.base/Item/SClothing_Glasses_Round", Slot::Face, 0.03),
        "mask" => ("extref://footlong.base/SosigHeadwear_OperatorGasmask", Slot::Face, 0.6),
        "backpack" => ("extref://footlong.base/Item/SosigBackpack_Bandito", Slot::Backpack, 1.0),
        // a chest piece rides the torso link like a backpack: a light bag's base, worn in the chest slot
        "vest" => ("extref://footlong.base/Item/SosigBackpack_HEDCSling", Slot::Chest, 0.3),
        // Clothing+: the Handy Outfit (folded clothing you can spawn and pocket, skinned to the body when worn)
        "shirt" => (CLOTHING_BASE, Slot::Shirt, 0.2),
        "pants" => (CLOTHING_BASE, Slot::Pants, 0.5),
        _ => ("extref://footlong.base/SosigHeadwear_HardHat", Slot::Head, 0.4),
    }
}

/// A new wearable map: `start` is a [`WEAR_TEMPLATES`] key or a game wearable's RefId, optionally "reskin:" first.
pub fn wear_template_map(start: &str) -> Map {
    let (reskin, key) = match start.trim().strip_prefix("reskin:") {
        Some(r) => (true, r.trim()),
        None => (false, start.trim()),
    };
    let (base, slot, mass, template) = if WEAR_TEMPLATES.iter().any(|(k, _)| *k == key) {
        let (b, s, m) = wear_template_base(key);
        (b.to_string(), s, m, key.to_string())
    } else {
        (key.to_string(), Slot::guess(key), 0.0, String::new())
    };
    let mut map = template_map(&format!("{}{base}", if reskin { "reskin:" } else { "" }));
    if !template.is_empty() {
        let mut name = template.clone();
        name[..1].make_ascii_uppercase();
        map.name = format!("My {name}");
    }
    if let Some(spec) = map.item.as_mut() {
        spec.display_name = map.name.clone();
        spec.id = crate::export_mustard::slug(&map.name);
        spec.template = template;
        spec.category = Category::Misc;
        spec.mass = mass;
        // where it fits in an inventory is the base wearable's (pockets, backpack grids)
        spec.storage = Storage { from_base: true, ..Storage::default() };
        // a start's slot is its own (the shirt is in the chest slot on a bag's base); a game base goes where the game wears it
        let slot = if spec.template.is_empty() { crate::gun_ref::info(&base).and_then(|i| i.wearable.clone()).and_then(|w| Slot::from_key(&w.slot)).unwrap_or(slot) } else { slot };
        spec.wear = Some(Wear { slot });
    }
    map
}

/// `start` of a maker window: "wear:<template or RefId>" is a wearable, anything else an item.
pub fn start_map(start: &str) -> Map {
    match start.trim().strip_prefix("wear:") {
        Some(w) => wear_template_map(w),
        None => template_map(start),
    }
}

/// A new item map on a game item: no stand-in model. The game's own mesh shows from the player's game files and the
/// grips start where the game has them (as soon as the game data is read). `start`: a template key ("knife"...),
/// a RefId, optionally "reskin:" first.
pub fn template_map(start: &str) -> Map {
    let (reskin, key) = match start.trim().strip_prefix("reskin:") {
        Some(r) => (true, r),
        None => (false, start.trim()),
    };
    let (base, category, storage, mass, template) = if TEMPLATES.iter().any(|(k, _)| *k == key) {
        let (b, c, s, m) = template_base(key);
        (b.to_string(), c, s, m, key.to_string())
    } else {
        (key.to_string(), Category::Misc, Storage::default(), 0.0, String::new())
    };
    let short = crate::gun_ref::short(&base);
    let name = if short.is_empty() { "My Item".to_string() } else { format!("My {short}") };
    let mut map = Map::default();
    map.name = name.clone();
    map.add_folder("Item parts", None);
    map.add_folder("Item points", None);
    let spec = ItemSpec {
        id: crate::export_mustard::slug(&name),
        display_name: name,
        category,
        base: base.clone(),
        template,
        storage,
        mass,
        mode: if reskin { "reskin".into() } else { "custom".into() },
        hide_base: !reskin,
        replace_colliders: !reskin,
        layout_pending: !base.is_empty(),
        ..ItemSpec::default()
    };
    map.item = Some(spec);
    if crate::gun_ref::info(&base).is_some_and(|i| i.format >= crate::gun_ref::INFO_FORMAT) {
        let _ = start_from_layout(&mut map);
    }
    map
}

/// The grips the game item has, where it has them (map units, glTF axes): (point, pos, rot, game pose).
pub fn layout_points(info: &crate::gun_ref::RefInfo) -> Vec<(Point, Vec3, glam::Quat, Option<String>)> {
    use crate::gun_maker::Point as G;
    let main = crate::gun_ref::base_grip(info, G::GripMain);
    let mut out = Vec::new();
    for (gp, ip) in [(G::GripMain, Point::GripMain), (G::GripSupport, Point::GripSupport)] {
        let Some(g) = crate::gun_ref::base_grip(info, gp) else { continue };
        if gp != G::GripMain && main.is_some_and(|m| std::ptr::eq(g, m)) {
            continue;
        }
        out.push((ip, Vec3::from(g.pos) * 100.0, glam::Quat::from_array(g.rot).normalize(), g.pose.clone()));
    }
    out
}

/// Puts the grips where the game item has them (adds them if missing). Your parts don't move.
pub fn start_from_layout(map: &mut Map) -> Result<String, String> {
    let mut spec = map.item.clone().ok_or("not an item")?;
    let info = crate::gun_ref::info(&spec.base).ok_or("Read that item from your game files first")?;
    let pts = layout_points(&info);
    for (p, pos, q, _) in &pts {
        // the game pose is the base item's own: grip_pose finds it by the base, no name needed
        let id = match spec.point_object(map, *p) {
            Some(id) => id,
            None => add_point(map, &mut spec, *p, *pos, Vec3::ZERO),
        };
        if let Some(o) = map.get_mut(id) {
            o.pos = *pos;
            o.set_rotation(*q);
        }
    }
    spec.layout_pending = false;
    map.item = Some(spec);
    Ok(format!("Started from the game's {}: {} grip(s) where the game has them.", info.name, pts.len()))
}

/// A new point marker (in the "Item points" folder).
pub fn add_point(map: &mut Map, spec: &mut ItemSpec, p: Point, pos: Vec3, rot: Vec3) -> u64 {
    let folder = match map.folders.iter().find(|f| f.name == "Item points") {
        Some(f) => f.id,
        None => map.add_folder("Item points", None),
    };
    add_point_in(map, spec, p, pos, rot, folder)
}

fn add_point_in(map: &mut Map, spec: &mut ItemSpec, p: Point, pos: Vec3, rot: Vec3, folder: u64) -> u64 {
    let mut o = Object::new(crate::gun_maker::point_marker(), pos, p.color(), Material::Neon);
    o.rot = rot;
    o.name = format!("• {}", p.label());
    o.collide = false;
    o.folder = Some(folder);
    let id = map.add(o);
    let pose = p.is_grip().then(|| HandPose { trigger_finger: false, ..HandPose::default() });
    spec.points.push(PointTag { object: id, point: p, pose });
    id
}

// ------------------------------------------------------------------ export

fn pose_json(o: &Object, k: f32) -> Value {
    let q = o.rotation();
    json!({ "pos": [o.pos.x * k, o.pos.y * k, o.pos.z * k], "rot": [q.x, q.y, q.z, q.w] })
}

/// The parts of one role (not hidden).
fn role_objects<'a>(map: &'a Map, spec: &ItemSpec, role: Role) -> Vec<&'a Object> {
    spec.parts.iter().filter(|p| p.role == role).filter_map(|p| map.get(p.object)).filter(|o| !o.hidden).collect()
}

/// One part role as a model in the item's space.
fn role_glb(map: &Map, spec: &ItemSpec, role: Role, models: &mut ModelCache) -> Option<Vec<u8>> {
    let objs = role_objects(map, spec, role);
    if objs.is_empty() {
        return None;
    }
    let mut sub = Map { name: format!("{} {}", spec.id, role.key()), textures: map.textures.clone(), ..Map::default() };
    for o in objs {
        let mut c = o.clone();
        c.folder = None;
        sub.add(c);
    }
    Some(crate::blender_export::scene_glb_with(&sub, models, METERS_PER_STUD, true))
}

/// The box around every visible part, in meters (glTF space): (center, size).
pub fn bounds(map: &Map, spec: &ItemSpec, models: &mut ModelCache) -> Option<(Vec3, Vec3)> {
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for role in Role::ALL {
        for o in role_objects(map, spec, role) {
            let w = crate::mesh::world_mesh(o, &map.textures, models);
            if w.pos.is_empty() {
                continue;
            }
            lo = lo.min(w.min);
            hi = hi.max(w.max);
        }
    }
    (lo.x <= hi.x).then(|| ((lo + hi) * 0.5 * METERS_PER_STUD, (hi - lo) * METERS_PER_STUD))
}

/// items/<id>.json for the item.
pub fn item_json(map: &Map, spec: &ItemSpec, roles: &[Role], bounds: Option<(Vec3, Vec3)>) -> Value {
    let k = METERS_PER_STUD;
    let id = crate::export_mustard::slug(&spec.id);
    let mut points = serde_json::Map::new();
    for t in &spec.points {
        if let Some(o) = map.get(t.object) {
            points.insert(t.point.key().into(), pose_json(o, k));
        }
    }
    let parts: Vec<Value> = roles
        .iter()
        .map(|role| {
            let collider = spec.parts.iter().find(|p| p.role == *role).map(|p| p.collider.clone()).unwrap_or_else(box_collider);
            json!({ "role": role.key(), "model": format!("models/{id}/{}.glb", role.key()), "follow": "root", "pivot": { "pos": [0.0, 0.0, 0.0], "rot": [0.0, 0.0, 0.0, 1.0] }, "collider": collider })
        })
        .collect();
    let grips: Vec<Value> = spec
        .points
        .iter()
        .filter(|t| t.point.is_grip() && map.get(t.object).is_some())
        .map(|t| {
            let p = t.pose.clone().unwrap_or_default();
            let mut g = json!({ "point": t.point.key(), "hand": p.hand, "pose": crate::hand_poses::pose_json(&p) });
            if p.custom.as_ref().is_some_and(|c| c.valid()) {
                // the bones are made for the arrow as it's drawn: the game's grab turns to it too
                g["rotate"] = json!(true);
            }
            g
        })
        .collect();
    let s = &spec.storage;
    let storage = if s.from_base {
        Value::Null
    } else {
        json!({
            "allowPocket": s.allow_pocket,
            "pocketSize": s.pocket_size.key(),
            "allowHarness": s.allow_harness,
            "allowSpawnLock": s.allow_spawn_lock,
            "gridSize": [s.grid[0].max(1), s.grid[1].max(1)],
            "faceForwardInGrid": s.face_forward_in_grid,
        })
    };
    let bounds = bounds.map(|(c, z)| json!({ "center": [c.x, c.y, c.z], "size": [z.x, z.y, z.z] }));
    let files = own_files(spec);
    let reskin = spec.is_reskin();
    let mut v = json!({
        "formatVersion": ITEM_FORMAT,
        "space": "gltf",
        "units": "meters",
        "id": id,
        "name": spec.display_name,
        "description": spec.description,
        "kind": "item",
        "mode": if reskin { "reskin" } else { "custom" },
        "category": spec.category.key(),
        "template": spec.template,
        "base": spec.base,
        "hideBase": spec.hide_base && !reskin,
        "replaceColliders": spec.replace_colliders && !reskin,
        "mass": spec.mass,
        "storage": storage,
        "bounds": bounds,
        "parts": parts,
        "points": points,
        "moving": {},
        "grips": grips,
    });
    if let Some(skins) = crate::gun_maker::skins_json(&spec.skins, &files) {
        v.as_object_mut().expect("object").insert("skins".into(), skins);
    }
    if let Some(w) = &spec.wear {
        let o = v.as_object_mut().expect("object");
        o.insert("kind".into(), json!("wearable"));
        o.insert("category".into(), json!("wearable"));
        o.insert("wearable".into(), json!({ "slot": w.slot.key(), "link": spec.wear_link().unwrap_or_else(|| w.slot.link().to_string()) }));
    }
    v
}

/// The player's own texture files the pack carries: (path on this PC, path in the pack).
pub fn own_files(spec: &ItemSpec) -> Vec<(String, String)> {
    crate::gun_maker::own_files_for(&spec.id, &spec.skins, &Default::default())
}

/// The whole pack as zip bytes.
pub fn pack_bytes(map: &Map, models: &mut ModelCache) -> Result<Vec<u8>, String> {
    let map = &*crate::gun_ref::without_game_assets(map); // game models stay on this PC
    let spec = map.item.as_ref().ok_or("This map isn't an item (File > Item Maker)")?;
    if spec.base.trim().is_empty() {
        return Err("Set the base item first (the game item yours works like)".into());
    }
    let id = crate::export_mustard::slug(&spec.id);
    let mut files: Vec<(String, Vec<u8>, bool)> = Vec::new();
    let mut roles = Vec::new();
    for role in Role::ALL {
        if let Some(glb) = role_glb(map, spec, role, models) {
            files.push((format!("models/{id}/{}.glb", role.key()), glb, false));
            roles.push(role);
        }
    }
    if roles.is_empty() && !spec.is_reskin() {
        return Err("No parts: import your model and give its pieces roles (or make it a reskin of the game's own model)".into());
    }
    for (local, packed) in own_files(spec) {
        let bytes = std::fs::read(&local).map_err(|e| format!("Couldn't read {local}: {e}"))?;
        crate::gun_maker::check_own_file(&spec.base, &local, &bytes)?;
        files.push((packed, bytes, false));
    }
    let item = item_json(map, spec, &roles, bounds(map, spec, models));
    let manifest = json!({
        "format": "mustard",
        "formatVersion": 1,
        "type": "items",
        "id": format!("anvil.{}.{id}", if spec.is_wearable() { "wearable" } else { "item" }),
        "name": spec.display_name,
        "version": "1.0.0",
        "generator": format!("Anvil {} {}", env!("CARGO_PKG_VERSION"), if spec.is_wearable() { "Wearable Maker" } else { "Item Maker" }),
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
        path.file_name().and_then(|n| n.to_str()).unwrap_or("item.mustard"),
        bytes.len() / 1024
    ))
}

// ------------------------------------------------------------------ window

/// `--item <template>` on the command line (an Item Maker window).
pub fn launch_arg() -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == "--item").and_then(|i| args.get(i + 1)).cloned()
}

/// Opens a new Anvil window, the same size as this one, with an item template.
pub fn open_window(template: &str, size: Option<[f32; 2]>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--item").arg(template);
    if let Some([w, h]) = size {
        cmd.arg("--size").arg(format!("{}", w.round())).arg(format!("{}", h.round()));
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("Couldn't open the Item Maker window: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Shape;
    use std::io::Read as _;

    /// The knife start with the player's own model pieces (boxes here) and a grip.
    fn sample_knife() -> Map {
        let mut m = template_map("knife");
        let mut spec = m.item.clone().unwrap();
        for (role, size, pos) in [(Role::Handle, [2.2, 2.8, 10.5], [0.0, -0.4, -2.25]), (Role::Head, [0.3, 3.2, 22.6], [0.0, -1.0, 14.3])] {
            let id = m.add(Object::brush(Shape::Box, Vec3::from(size), Vec3::from(pos), [90; 3], Material::SmoothPlastic));
            spec.set_role(id, Some(role));
        }
        if spec.point_object(&m, Point::GripMain).is_none() {
            add_point(&mut m, &mut spec, Point::GripMain, Vec3::new(0.0, 0.0, -1.7), Vec3::ZERO);
        }
        m.item = Some(spec);
        m
    }

    #[test]
    fn a_new_item_has_no_stand_in_model() {
        for (t, _) in TEMPLATES {
            let m = template_map(t);
            let spec = m.item.as_ref().unwrap();
            assert!(spec.parts.is_empty(), "{t}: no blockout");
            assert!(m.objects.iter().all(|o| !matches!(o.kind, crate::map::Kind::Brush { .. })), "{t}");
            assert!(spec.base.starts_with("extref://footlong.base/"), "{t}: a base");
            assert!(m.gun.is_none());
        }
        let r = template_map("reskin:extref://footlong.base/KitchenKnife");
        assert!(r.item.as_ref().unwrap().is_reskin());
        assert_eq!(r.item.as_ref().unwrap().base, "extref://footlong.base/KitchenKnife");
    }

    #[test]
    fn grips_come_from_the_game_item() {
        let pts = layout_points(&crate::gun_ref::fixtures::g17());
        assert_eq!(pts[0].0, Point::GripMain);
        assert!((pts[0].1 - Vec3::new(0.0, -5.86, 3.65)).length() < 0.01);
    }

    #[test]
    fn knife_exports_storage_and_a_data_only_pack() {
        let mut m = sample_knife();
        {
            let s = &mut m.item.as_mut().unwrap().storage;
            s.pocket_size = PocketSize::Large;
            s.grid = [3, 1];
            s.allow_harness = true;
        }
        let bytes = pack_bytes(&m, &mut ModelCache::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = za.file_names().map(String::from).collect();
        let id = crate::export_mustard::slug(&m.item.as_ref().unwrap().id);
        assert!(names.contains(&"manifest.json".to_string()));
        assert!(names.contains(&format!("models/{id}/handle.glb")));
        for n in &names {
            assert!(n.ends_with(".json") || n.ends_with(".glb"), "{n}");
        }
        let mut item = String::new();
        za.by_name(&format!("items/{id}.json")).unwrap().read_to_string(&mut item).unwrap();
        let v: Value = serde_json::from_str(&item).unwrap();
        assert_eq!(v["kind"], "item");
        assert_eq!(v["mode"], "custom");
        assert_eq!(v["category"], "melee");
        assert_eq!(v["base"], "extref://footlong.base/KitchenKnife");
        assert_eq!(v["storage"]["pocketSize"], "large");
        assert_eq!(v["storage"]["gridSize"], json!([3, 1]));
        assert!((v["mass"].as_f64().unwrap() - 0.24).abs() < 1e-4);
        let len = v["bounds"]["size"][2].as_f64().unwrap();
        assert!((len - 0.331).abs() < 0.01, "knife length {len} m");
        assert!(v["points"]["grip_main"].is_object());
        assert_eq!(v["parts"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn an_item_reskin_ships_only_your_textures() {
        let mut m = template_map("reskin:extref://footlong.base/KitchenKnife");
        let dir = std::env::temp_dir().join("anvil_im_test_skin");
        let _ = std::fs::create_dir_all(&dir);
        let png = dir.join("damascus.png");
        std::fs::write(&png, b"\x89PNG my own paint").unwrap();
        m.item.as_mut().unwrap().skins.push(crate::gun_maker::Skin { renderer: "KitchenKnife".into(), texture: png.to_string_lossy().to_string(), ..Default::default() });
        let bytes = pack_bytes(&m, &mut ModelCache::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = za.file_names().map(String::from).collect();
        assert!(names.iter().all(|n| !n.ends_with(".glb")), "{names:?}");
        let id = crate::export_mustard::slug(&m.item.as_ref().unwrap().id);
        let mut item = String::new();
        za.by_name(&format!("items/{id}.json")).unwrap().read_to_string(&mut item).unwrap();
        let v: Value = serde_json::from_str(&item).unwrap();
        assert_eq!(v["mode"], "reskin");
        assert_eq!(v["hideBase"], false);
        assert_eq!(v["replaceColliders"], false);
        assert_eq!(v["skins"][0]["texture"], format!("textures/{id}/0_damascus.png"));
    }

    #[test]
    fn storage_from_base_writes_no_storage() {
        let mut m = template_map("grenade");
        assert_eq!(m.item.as_ref().unwrap().storage.pocket_size, PocketSize::Small);
        m.item.as_mut().unwrap().storage.from_base = true;
        let spec = m.item.clone().unwrap();
        let v = item_json(&m, &spec, &[Role::Body], None);
        assert!(v["storage"].is_null());
    }

    #[test]
    fn export_needs_a_base_item() {
        let mut m = sample_knife();
        m.item.as_mut().unwrap().base.clear();
        assert!(pack_bytes(&m, &mut ModelCache::default()).is_err());
    }

    #[test]
    fn wearable_starts_are_on_game_wearables() {
        for (t, _) in WEAR_TEMPLATES {
            let m = start_map(&format!("wear:{t}"));
            let spec = m.item.as_ref().unwrap();
            let w = spec.wear.as_ref().expect("a wearable");
            assert!(spec.base.starts_with("extref://footlong.base/"), "{t}");
            assert!(spec.storage.from_base, "{t}: the base wearable's inventory");
            assert!(spec.parts.is_empty(), "{t}: no stand-in model");
            assert_eq!(w.slot, wear_template_base(t).1, "{t}");
        }
        assert_eq!(start_map("wear:hat").item.unwrap().display_name, "My Hat");
        assert_eq!(start_map("wear:backpack").item.unwrap().wear.unwrap().slot.link(), "torso");
        let vest = start_map("wear:vest").item.unwrap();
        assert_eq!(vest.wear.as_ref().unwrap().slot, Slot::Chest);
        assert_eq!(vest.wear.unwrap().slot.link(), "torso");
        for (t, slot) in [("shirt", Slot::Shirt), ("pants", Slot::Pants)] {
            let c = start_map(&format!("wear:{t}")).item.unwrap();
            assert_eq!(c.base, CLOTHING_BASE, "{t}");
            assert_eq!(c.wear.as_ref().unwrap().slot, slot, "{t}");
            assert_eq!(c.wear.unwrap().slot.link(), "torso", "{t}: Clothing+ reads the model around the torso link");
        }
        let r = start_map("wear:reskin:extref://footlong.base/Item/SClothing_Glasses_Tiny").item.unwrap();
        assert!(r.is_reskin());
        assert_eq!(r.wear.unwrap().slot, Slot::Face);
        assert!(start_map("knife").item.unwrap().wear.is_none());
    }

    #[test]
    fn a_hat_exports_as_a_wearable_pack() {
        let mut m = start_map("wear:hat");
        let mut spec = m.item.clone().unwrap();
        // the player's hat: a brim and a crown on top of the sosig's head (the origin)
        for (size, pos) in [([36.0, 1.5, 36.0], [0.0, 10.0, 2.0]), ([22.0, 14.0, 22.0], [0.0, 17.0, 0.0])] {
            let id = m.add(Object::brush(Shape::Box, Vec3::from(size), Vec3::from(pos), [200, 60, 40], Material::SmoothPlastic));
            spec.set_role(id, Some(Role::Body));
        }
        m.item = Some(spec);
        let issues = crate::item_maker_ui::item_issues(&m, m.item.as_ref().unwrap());
        assert!(!issues.iter().any(|i| i.error), "a hat needs no grip point: {:?}", issues.iter().map(|i| &i.text).collect::<Vec<_>>());
        let bytes = pack_bytes(&m, &mut ModelCache::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut man = String::new();
        za.by_name("manifest.json").unwrap().read_to_string(&mut man).unwrap();
        let man: Value = serde_json::from_str(&man).unwrap();
        assert_eq!(man["type"], "items");
        assert_eq!(man["id"], "anvil.wearable.my_hat");
        let mut item = String::new();
        za.by_name("items/my_hat.json").unwrap().read_to_string(&mut item).unwrap();
        let v: Value = serde_json::from_str(&item).unwrap();
        assert_eq!(v["kind"], "wearable");
        assert_eq!(v["wearable"]["slot"], "head");
        assert_eq!(v["wearable"]["link"], "head");
        assert_eq!(v["base"], "extref://footlong.base/SosigHeadwear_HardHat");
        assert!(v["storage"].is_null(), "the base hat's inventory");
        assert!(names_in(&mut za).contains(&"models/my_hat/body.glb".to_string()));
        // above the head link, as the game's hats are
        let y = v["bounds"]["center"][1].as_f64().unwrap();
        assert!(y > 0.1 && y < 0.25, "{y}");
    }

    fn names_in(za: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>) -> Vec<String> {
        za.file_names().map(String::from).collect()
    }

    #[test]
    fn slot_follows_the_game_name() {
        assert_eq!(Slot::guess("extref://footlong.base/SosigHeadwear_OldGasMask2"), Slot::Face);
        assert_eq!(Slot::guess("extref://footlong.base/Item/SosigBackpack_Russo"), Slot::Backpack);
        assert_eq!(Slot::guess("extref://footlong.base/SosigHeadwear_LightHelmet"), Slot::Head);
        assert_eq!(Slot::from_key("face"), Some(Slot::Face));
        assert_eq!(Slot::from_key("chest"), Some(Slot::Chest));
        assert_eq!(Slot::guess("extref://footlong.base/Item/ScoutRig"), Slot::Chest);
        assert_eq!(Slot::guess("m81_woodland_jacket"), Slot::Shirt);
        assert_eq!(Slot::guess("black_cargo_pants"), Slot::Pants);
        assert_eq!(Slot::guess("woodland_chest_rig"), Slot::Chest);
        for s in Slot::ALL {
            assert_eq!(Slot::from_key(s.key()), Some(s));
        }
        assert!(Slot::Shirt.is_clothing() && Slot::Pants.is_clothing() && !Slot::Chest.is_clothing());
    }

    #[test]
    fn pants_export_for_clothing_plus() {
        let mut m = start_map("wear:pants");
        let mut spec = m.item.clone().unwrap();
        // two legs hanging from the torso link down to the feet
        for x in [-8.0, 8.0] {
            let id = m.add(Object::brush(Shape::Box, Vec3::new(14.0, 80.0, 16.0), Vec3::new(x, -60.0, 0.0), [30, 30, 32], Material::SmoothPlastic));
            spec.set_role(id, Some(Role::Body));
        }
        m.item = Some(spec);
        let bytes = pack_bytes(&m, &mut ModelCache::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut item = String::new();
        za.by_name("items/my_pants.json").unwrap().read_to_string(&mut item).unwrap();
        let v: Value = serde_json::from_str(&item).unwrap();
        assert_eq!(v["kind"], "wearable");
        assert_eq!(v["wearable"]["slot"], "pants");
        assert_eq!(v["base"], CLOTHING_BASE);
        // below the torso link: legs
        let y = v["bounds"]["center"][1].as_f64().unwrap();
        assert!(y < -0.4 && y > -0.8, "{y}");
    }

    #[test]
    fn item_spec_survives_save_and_load() {
        let m = sample_knife();
        let s = serde_json::to_string(&m).unwrap();
        let back: Map = serde_json::from_str(&s).unwrap();
        assert_eq!(back.item, m.item);
        let plain = serde_json::to_string(&Map::default()).unwrap();
        assert!(!plain.contains("\"item\""));
        let hat = start_map("wear:glasses");
        let back: Map = serde_json::from_str(&serde_json::to_string(&hat).unwrap()).unwrap();
        assert_eq!(back.item, hat.item);
        assert!(!serde_json::to_string(&m).unwrap().contains("\"wear\""), "items keep their old save format");
    }
}
