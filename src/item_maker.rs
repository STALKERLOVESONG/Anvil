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

use crate::gun_maker::HandPose;
use crate::map::{Map, Material, Object, Shape};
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
}

impl Default for ItemSpec {
    fn default() -> Self {
        ItemSpec {
            id: "my_item".into(),
            display_name: "My Item".into(),
            description: String::new(),
            category: Category::Misc,
            base: String::new(),
            template: "knife".into(),
            hide_base: true,
            replace_colliders: true,
            mass: 0.0,
            storage: Storage::default(),
            parts: Vec::new(),
            points: Vec::new(),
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
}

// ------------------------------------------------------------------ templates

/// (key, menu label).
pub const TEMPLATES: [(&str, &str); 5] = [
    ("knife", "Knife (melee)"),
    ("hatchet", "Hatchet (melee)"),
    ("hammer", "Hammer (tool)"),
    ("grenade", "Grenade (throwable)"),
    ("misc", "Misc item (box)"),
];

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

struct Builder {
    map: Map,
    spec: ItemSpec,
    parts_folder: u64,
    points_folder: u64,
}

impl Builder {
    fn new(name: &str, template: &str) -> Self {
        let mut map = Map::default();
        map.name = name.into();
        let parts_folder = map.add_folder("Item parts", None);
        let points_folder = map.add_folder("Item points", None);
        let (base, category, storage, mass) = template_base(template);
        let spec = ItemSpec { id: crate::export_mustard::slug(name), display_name: name.into(), category, base: base.into(), template: template.into(), storage, mass, ..ItemSpec::default() };
        Builder { map, spec, parts_folder, points_folder }
    }

    /// A blockout piece: `size`/`pos` in cm, `rot` = (pitch, yaw, roll) degrees.
    fn part(&mut self, role: Role, name: &str, shape: Shape, size: [f32; 3], pos: [f32; 3], rot: [f32; 3], color: [u8; 3]) -> u64 {
        let mut o = Object::brush(shape, Vec3::from(size), Vec3::from(pos), color, Material::SmoothPlastic);
        o.rot = Vec3::from(rot);
        o.name = name.into();
        o.folder = Some(self.parts_folder);
        let id = self.map.add(o);
        self.spec.set_role(id, Some(role));
        id
    }

    fn point(&mut self, p: Point, pos: [f32; 3], rot: [f32; 3]) -> u64 {
        let folder = self.points_folder;
        add_point_in(&mut self.map, &mut self.spec, p, Vec3::from(pos), Vec3::from(rot), folder)
    }

    fn done(mut self) -> Map {
        self.map.item = Some(self.spec);
        self.map
    }
}

const STEEL: [u8; 3] = [150, 154, 160];
const DARK: [u8; 3] = [34, 35, 38];
const WOOD: [u8; 3] = [120, 80, 45];
const OLIVE: [u8; 3] = [75, 85, 55];

/// A new item map from a template: a real-size blockout lined up with its game base item.
pub fn template_map(template: &str) -> Map {
    match template {
        "hatchet" => hatchet(),
        "hammer" => hammer(),
        "grenade" => grenade(),
        "misc" => misc(),
        _ => knife(),
    }
}

/// Kitchen knife: 33 cm, the blade along +Z, the edge down. The game's grip is at z -1.7.
fn knife() -> Map {
    let mut b = Builder::new("My Knife", "knife");
    b.part(Role::Handle, "Handle", Shape::Box, [2.2, 2.8, 10.5], [0.0, -0.4, -2.25], [0.0; 3], DARK);
    b.part(Role::Head, "Blade", Shape::Box, [0.3, 3.2, 22.6], [0.0, -1.0, 14.3], [0.0; 3], STEEL);
    b.point(Point::GripMain, [0.0, 0.0, -1.7], [0.0; 3]);
    b.done()
}

/// Hatchet: a 32 cm handle along +Y, the head at the top, its edge along +Z. The game's grip is at the bottom.
fn hatchet() -> Map {
    let mut b = Builder::new("My Hatchet", "hatchet");
    b.part(Role::Handle, "Handle", Shape::Box, [2.4, 31.6, 3.0], [0.0, 7.5, 0.0], [0.0; 3], WOOD);
    b.part(Role::Head, "Head", Shape::Box, [1.4, 7.0, 12.8], [0.0, 19.8, 3.0], [0.0; 3], STEEL);
    b.point(Point::GripMain, [0.0, 0.0, 0.3], [-90.0, 0.0, 0.0]);
    b.done()
}

/// Claw hammer: a handle along +Z, the head across it at the front. The game's grip is at z -1.1.
fn hammer() -> Map {
    let mut b = Builder::new("My Hammer", "hammer");
    b.part(Role::Handle, "Handle", Shape::Box, [2.4, 3.0, 22.0], [0.0, 0.0, 3.05], [0.0; 3], DARK);
    b.part(Role::Head, "Head", Shape::Box, [2.8, 11.5, 3.2], [0.0, -0.25, 17.6], [0.0; 3], STEEL);
    b.point(Point::GripMain, [0.0, 0.0, -1.1], [0.0; 3]);
    b.done()
}

/// Frag grenade: a 6.2 cm body, the fuse on top, the spoon down the side. The game's grip is the body.
fn grenade() -> Map {
    let mut b = Builder::new("My Grenade", "grenade");
    b.part(Role::Body, "Body", Shape::Sphere, [6.2, 6.6, 6.2], [0.0, 0.0, 0.0], [0.0; 3], OLIVE);
    b.part(Role::Body, "Fuse", Shape::Cylinder, [1.6, 2.4, 1.6], [0.0, 4.2, 0.0], [0.0; 3], STEEL);
    b.part(Role::Decor, "Spoon", Shape::Box, [0.4, 6.0, 1.2], [3.4, 2.0, 0.0], [0.0, 0.0, -12.0], STEEL);
    b.point(Point::GripMain, [0.0, 0.0, 0.0], [0.0, -90.0, 0.0]);
    b.done()
}

/// A box you can pick up (an external drive-sized gadget): 5.4 x 12 x 18 cm, held from the top.
fn misc() -> Map {
    let mut b = Builder::new("My Item", "misc");
    b.part(Role::Body, "Body", Shape::Box, [5.4, 12.0, 18.0], [0.0, 6.0, 0.0], [0.0; 3], DARK);
    b.point(Point::GripMain, [0.0, 12.0, 0.0], [0.0; 3]);
    b.done()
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
            json!({ "point": t.point.key(), "hand": p.hand, "pose": { "base": p.base, "curl": p.curl, "triggerFinger": p.trigger_finger } })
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
    json!({
        "formatVersion": ITEM_FORMAT,
        "space": "gltf",
        "units": "meters",
        "id": id,
        "name": spec.display_name,
        "description": spec.description,
        "kind": "item",
        "category": spec.category.key(),
        "template": spec.template,
        "base": spec.base,
        "hideBase": spec.hide_base,
        "replaceColliders": spec.replace_colliders,
        "mass": spec.mass,
        "storage": storage,
        "bounds": bounds,
        "parts": parts,
        "points": points,
        "moving": {},
        "grips": grips,
    })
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
    if roles.is_empty() {
        return Err("No parts: give some objects a role in the Item Maker panel".into());
    }
    let item = item_json(map, spec, &roles, bounds(map, spec, models));
    let manifest = json!({
        "format": "mustard",
        "formatVersion": 1,
        "type": "items",
        "id": format!("anvil.item.{id}"),
        "name": spec.display_name,
        "version": "1.0.0",
        "generator": format!("Anvil {} Item Maker", env!("CARGO_PKG_VERSION")),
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
    use std::io::Read as _;

    #[test]
    fn templates_have_parts_a_grip_and_a_base() {
        for (t, _) in TEMPLATES {
            let m = template_map(t);
            let spec = m.item.as_ref().unwrap();
            assert!(!spec.parts.is_empty(), "{t}: parts");
            assert!(spec.point_object(&m, Point::GripMain).is_some(), "{t}: a main grip");
            assert!(spec.base.starts_with("extref://footlong.base/"), "{t}: a base");
            assert!(m.gun.is_none());
        }
    }

    #[test]
    fn knife_exports_storage_and_a_data_only_pack() {
        let mut m = template_map("knife");
        {
            let s = &mut m.item.as_mut().unwrap().storage;
            s.pocket_size = PocketSize::Large;
            s.grid = [3, 1];
            s.allow_harness = true;
        }
        let bytes = pack_bytes(&m, &mut ModelCache::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = za.file_names().map(String::from).collect();
        assert!(names.contains(&"manifest.json".to_string()));
        assert!(names.contains(&"items/my_knife.json".to_string()));
        assert!(names.contains(&"models/my_knife/handle.glb".to_string()));
        assert!(names.contains(&"models/my_knife/head.glb".to_string()));
        for n in &names {
            assert!(n.ends_with(".json") || n.ends_with(".glb"), "{n}");
        }
        let mut item = String::new();
        za.by_name("items/my_knife.json").unwrap().read_to_string(&mut item).unwrap();
        let v: Value = serde_json::from_str(&item).unwrap();
        assert_eq!(v["kind"], "item");
        assert_eq!(v["category"], "melee");
        assert_eq!(v["base"], "extref://footlong.base/KitchenKnife");
        assert_eq!(v["storage"]["pocketSize"], "large");
        assert_eq!(v["storage"]["allowPocket"], true);
        assert_eq!(v["storage"]["allowHarness"], true);
        assert_eq!(v["storage"]["gridSize"], json!([3, 1]));
        assert!((v["mass"].as_f64().unwrap() - 0.24).abs() < 1e-4);
        // 33 cm long along +Z
        let len = v["bounds"]["size"][2].as_f64().unwrap();
        assert!((len - 0.331).abs() < 0.01, "knife length {len} m");
        assert!(v["points"]["grip_main"].is_object());
        assert_eq!(v["grips"].as_array().unwrap().len(), 1);
        assert_eq!(v["parts"].as_array().unwrap().len(), 2);
        let mut man = String::new();
        za.by_name("manifest.json").unwrap().read_to_string(&mut man).unwrap();
        let mv: Value = serde_json::from_str(&man).unwrap();
        assert_eq!(mv["type"], "items");
        assert_eq!(mv["id"], "anvil.item.my_knife");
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
        let mut m = template_map("misc");
        m.item.as_mut().unwrap().base.clear();
        assert!(pack_bytes(&m, &mut ModelCache::default()).is_err());
    }

    #[test]
    fn item_spec_survives_save_and_load() {
        let m = template_map("hatchet");
        let s = serde_json::to_string(&m).unwrap();
        let back: Map = serde_json::from_str(&s).unwrap();
        assert_eq!(back.item, m.item);
        let plain = serde_json::to_string(&Map::default()).unwrap();
        assert!(!plain.contains("\"item\""));
    }
}
