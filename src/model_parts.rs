//! Models that come in as separate parts: what a file holds (its objects, or
//! the loose pieces / materials of a single mesh), cutting a mesh into pieces,
//! and putting the parts in a map as named props in one folder.
//!
//! A part is a prop whose model is a `scene_import::PartRef` path
//! (`<file>#<object>?...`), so the views, the baker and every export load that
//! one part from the file, with its own pivot and materials.

use crate::map::{Kind, Map, Material, Object};
use crate::mesh::{ModelCache, TriMesh};
use crate::scene_import::{self, Cut, ImportOpts, PartRef};
use glam::{Mat4, Quat, Vec2, Vec3};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

/// A mesh with more loose pieces than this keeps the biggest ones apart and the rest as one.
pub const MAX_PIECES: usize = 80;

/// How a model file comes in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Split {
    /// One prop.
    #[default]
    Whole,
    /// A prop per object in the file.
    Objects,
    /// A single mesh: a prop per loose piece.
    Loose,
    /// A single mesh: a prop per material.
    Material,
}

impl Split {
    /// Name in the settings file and the MCP tools.
    pub fn key(self) -> &'static str {
        match self {
            Split::Whole => "",
            Split::Objects => "objects",
            Split::Loose => "loose",
            Split::Material => "material",
        }
    }

    pub fn from_key(k: &str) -> Split {
        [Split::Objects, Split::Loose, Split::Material].into_iter().find(|s| s.key() == k).unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------
// Cutting a mesh
// ---------------------------------------------------------------------------

/// One piece of a mesh, around its own middle.
pub struct Piece {
    pub mesh: TriMesh,
    /// Where its middle is in the mesh it was cut from.
    pub center: Vec3,
    /// The material slot it had there (`Cut::Material`).
    pub slot: usize,
    /// The leftovers: every small piece past `MAX_PIECES`.
    pub rest: bool,
}

type Stamp = (Option<std::time::SystemTime>, u64);

fn stamp(file: &str) -> Stamp {
    std::fs::metadata(file).map(|m| (m.modified().ok(), m.len())).unwrap_or((None, 0))
}

type Cuts = HashMap<(String, Cut), (Stamp, Arc<Vec<Piece>>)>;

fn cuts() -> &'static Mutex<Cuts> {
    static C: OnceLock<Mutex<Cuts>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// The pieces of the model at `path` (a file or a part path); cut once until its file changes.
pub fn cut_model(path: &str, cut: Cut) -> Result<Arc<Vec<Piece>>, String> {
    let st = stamp(&scene_import::base_file(path));
    let key = (path.to_string(), cut);
    if let Some((s, p)) = cuts().lock().unwrap().get(&key) {
        if *s == st {
            return Ok(p.clone());
        }
    }
    let m = crate::mesh::load_model(path)?;
    let p = Arc::new(cut_mesh(&m, cut));
    let mut c = cuts().lock().unwrap();
    if c.len() > 16 {
        c.clear();
    }
    c.insert(key, (st, p.clone()));
    Ok(p)
}

fn area(m: &TriMesh, t: &[u32; 3]) -> f32 {
    let [a, b, c] = t.map(|i| m.pos[i as usize]);
    (b - a).cross(c - a).length() * 0.5
}

pub fn cut_mesh(m: &TriMesh, cut: Cut) -> Vec<Piece> {
    // a label per triangle
    let label: Vec<usize> = match cut {
        Cut::Material if m.materials.len() > 1 => (0..m.tris.len()).map(|i| m.tri_mat.get(i).copied().unwrap_or(0) as usize).collect(),
        Cut::Material => vec![0; m.tris.len()],
        Cut::Loose => {
            // corners at the same place are one point (hard edges and UV seams double them)
            let mut at: HashMap<[u32; 3], u32> = HashMap::new();
            let point: Vec<u32> = m
                .pos
                .iter()
                .map(|p| {
                    let n = at.len() as u32;
                    *at.entry(p.to_array().map(|x| (x + 0.0).to_bits())).or_insert(n)
                })
                .collect();
            let mut up: Vec<u32> = (0..at.len() as u32).collect();
            fn root(up: &mut [u32], mut i: u32) -> u32 {
                while up[i as usize] != i {
                    up[i as usize] = up[up[i as usize] as usize];
                    i = up[i as usize];
                }
                i
            }
            for t in &m.tris {
                let a = root(&mut up, point[t[0] as usize]);
                for v in &t[1..] {
                    let b = root(&mut up, point[*v as usize]);
                    up[b as usize] = a;
                }
            }
            m.tris.iter().map(|t| root(&mut up, point[t[0] as usize]) as usize).collect()
        }
    };
    let mut by: HashMap<usize, (Vec<usize>, f32)> = HashMap::new();
    for (i, l) in label.iter().enumerate() {
        let e = by.entry(*l).or_default();
        e.0.push(i);
        e.1 += area(m, &m.tris[i]);
    }
    let mut groups: Vec<(usize, Vec<usize>, f32)> = by.into_iter().map(|(l, (t, a))| (l, t, a)).collect();
    if cut == Cut::Material {
        groups.sort_by_key(|g| g.0);
    } else {
        // biggest first, so the numbers mean something
        groups.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.1[0].cmp(&b.1[0])));
    }
    let mut rest = None;
    if cut == Cut::Loose && groups.len() > MAX_PIECES {
        let small = groups.split_off(MAX_PIECES - 1);
        groups.push((0, small.into_iter().flat_map(|g| g.1).collect(), 0.0));
        rest = Some(MAX_PIECES - 1);
    }
    groups.iter().enumerate().map(|(i, (slot, tris, _))| piece(m, tris, *slot, rest == Some(i))).collect()
}

/// The triangles `tris` of `m` as a mesh of their own.
fn piece(m: &TriMesh, tris: &[usize], slot: usize, rest: bool) -> Piece {
    let n = m.pos.len();
    let mut out = TriMesh::default();
    let mut vert: HashMap<u32, u32> = HashMap::new();
    let mut mat: Vec<u16> = Vec::new();
    for &i in tris {
        let t = m.tris[i].map(|v| {
            *vert.entry(v).or_insert_with(|| {
                let k = v as usize;
                out.pos.push(m.pos[k]);
                if m.uv.len() == n {
                    out.uv.push(m.uv[k]);
                }
                if m.uv2.len() == n {
                    out.uv2.push(m.uv2[k]);
                }
                if m.normal.len() == n {
                    out.normal.push(m.normal[k]);
                }
                (out.pos.len() - 1) as u32
            })
        });
        out.tris.push(t);
        if !m.materials.is_empty() {
            let s = m.tri_mat.get(i).copied().unwrap_or(0).min(m.materials.len() as u16 - 1);
            let k = mat.iter().position(|x| *x == s).unwrap_or_else(|| {
                mat.push(s);
                mat.len() - 1
            });
            out.tri_mat.push(k as u16);
        }
    }
    fn take<T: Clone>(all: &[T], used: &[u16], len: usize) -> Vec<T> {
        if all.len() == len {
            used.iter().map(|s| all[*s as usize].clone()).collect()
        } else {
            Vec::new()
        }
    }
    let k = m.materials.len();
    out.materials = take(&m.materials, &mat, k);
    out.material_normals = take(&m.material_normals, &mat, k);
    out.material_alpha = take(&m.material_alpha, &mat, k);
    out.material_mr = take(&m.material_mr, &mat, k);
    out.material_occ = take(&m.material_occ, &mat, k);
    out.material_metal = take(&m.material_metal, &mat, k);
    out.material_rough = take(&m.material_rough, &mat, k);
    if out.uv.is_empty() && !out.materials.is_empty() {
        out.uv = vec![Vec2::ZERO; out.pos.len()];
    }
    let (mn, mx) = out.bounds();
    let center = (mn + mx) * 0.5;
    out.pos.iter_mut().for_each(|p| *p -= center);
    Piece { mesh: out, center, slot, rest }
}

// ---------------------------------------------------------------------------
// What a file holds
// ---------------------------------------------------------------------------

/// One part, ready to be a prop: placed as the file has it, at 1 meter = `units`.
#[derive(Clone)]
pub struct Item {
    pub model: String,
    pub name: String,
    pub pos: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
    /// The object's color: white over pictures, else the material's own.
    pub color: [u8; 3],
    pub material: Material,
    pub mesh: Arc<TriMesh>,
    /// In meters.
    pub size: Vec3,
    pub collision_only: bool,
    pub no_collide: bool,
    /// A lower-detail copy of another part (`_LOD1`, `_LOD2`...).
    pub lod: bool,
}

/// What a model file holds.
#[derive(Clone, Default)]
pub struct Info {
    /// Its objects (one = a single mesh).
    pub objects: Vec<Item>,
    /// A single mesh's loose pieces and materials (empty when there's only one).
    pub loose: Vec<Item>,
    pub materials: Vec<Item>,
    pub missing: Vec<String>,
}

impl Info {
    pub fn items(&self, s: Split) -> &[Item] {
        match s {
            Split::Whole => &[],
            Split::Objects => &self.objects,
            Split::Loose => &self.loose,
            Split::Material => &self.materials,
        }
    }

    /// Can it come in as more than one part?
    pub fn can_split(&self) -> bool {
        self.objects.len() > 1 || !self.loose.is_empty() || !self.materials.is_empty()
    }

    /// How it comes in unless told otherwise: several objects apart, a single mesh whole.
    pub fn default_split(&self) -> Split {
        if self.objects.len() > 1 {
            Split::Objects
        } else {
            Split::Whole
        }
    }
}

fn is_lod(name: &str) -> bool {
    let b = scene_import::base_name(name);
    b.rsplit_once("lod").is_some_and(|(_, n)| n.trim_start_matches('_').parse::<u32>().is_ok_and(|n| n > 0))
}

fn item(r: &PartRef, name: String, place: (Vec3, Quat, Vec3), units: f32, flat: [u8; 3], material: Material) -> Result<Item, String> {
    let model = r.path();
    let mesh = Arc::new(crate::mesh::load_model(&model)?);
    Ok(finish(model, name, place, units, flat, material, mesh))
}

fn finish(model: String, name: String, (pos, rot, scale): (Vec3, Quat, Vec3), units: f32, flat: [u8; 3], material: Material, mesh: Arc<TriMesh>) -> Item {
    let (mn, mx) = mesh.bounds();
    Item {
        model,
        color: if mesh.materials.is_empty() { flat } else { [255; 3] },
        size: (mx - mn) * scale / units,
        collision_only: scene_import::is_collision_only(&name),
        no_collide: scene_import::is_no_collide(&name),
        lod: is_lod(&name),
        name,
        pos,
        rot,
        scale,
        material,
        mesh,
    }
}

type Infos = HashMap<(String, u32), (Stamp, Arc<Info>)>;

/// Reads what `path` holds, 1 meter = `units` (read once until the file changes; a big file takes seconds).
pub fn read(path: &str, units: f32) -> Result<Arc<Info>, String> {
    static C: OnceLock<Mutex<Infos>> = OnceLock::new();
    let c = C.get_or_init(Default::default);
    let path = scene_import::canonical(Path::new(path));
    let (key, st) = ((path.clone(), units.to_bits()), stamp(&path));
    if let Some((s, i)) = c.lock().unwrap().get(&key) {
        if *s == st {
            return Ok(i.clone());
        }
    }
    let i = Arc::new(read_file(&path, units)?);
    let mut c = c.lock().unwrap();
    if c.len() > 6 {
        c.clear();
    }
    c.insert(key, (st, i.clone()));
    Ok(i)
}

fn read_file(path: &str, units: f32) -> Result<Info, String> {
    use rayon::prelude::*;
    let stem = Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or("model").to_string();
    let mut info = Info::default();
    // the names of the single mesh's material slots
    let mut slots: Vec<String> = Vec::new();
    let opts = ImportOpts { scale: units * crate::export_mustard::METERS_PER_STUD, apply: false, replace: false };
    if scene_import::is_scene_file(path) {
        let (s, keys) = scene_import::scene(path)?;
        info.missing = s.missing.clone();
        let obj = path.to_ascii_lowercase().ends_with(".obj");
        let mut list = Vec::new();
        let mut i = 0;
        while i < s.parts.len() {
            let n = if obj && s.parts[i].mesh.is_some() { scene_import::same_run(&s, i) } else { 1 };
            if s.parts[i].mesh.is_some() {
                list.push((i, n > 1));
            }
            i += n;
        }
        info.objects = list
            .par_iter()
            .map(|&(i, same)| {
                let joined = same.then(|| scene_import::joined_part(&s, i)).flatten();
                let p = joined.as_ref().unwrap_or(&s.parts[i]);
                let r = PartRef { file: path.to_string(), key: keys[i].clone(), opts, same: joined.is_some(), up: false, steps: Vec::new() };
                let (pos, rot, _) = scene_import::placement(p.world, &opts, s.local_fix);
                let unnamed = p.name.trim().is_empty() || p.name == "unnamed_object";
                let name = if unnamed && list.len() == 1 { stem.clone() } else { keys[i].clone() };
                let mut names: Vec<&str> = p.material_names.iter().map(|s| s.as_str()).collect();
                names.push(&p.name);
                item(&r, name, (pos, rot, Vec3::ONE), units, scene_import::part_color(p), scene_import::guess_material(&names))
            })
            .collect::<Result<Vec<Item>, String>>()?;
        if let [(i, _)] = list[..] {
            slots = s.parts[i].material_names.clone();
        }
    } else {
        // an .stl: one mesh, no names
        let r = PartRef { file: path.to_string(), key: String::new(), opts: ImportOpts { scale: 1.0, apply: false, replace: false }, same: false, up: false, steps: Vec::new() };
        info.objects = vec![item(&r, stem, (Vec3::ZERO, Quat::IDENTITY, Vec3::splat(units)), units, [200; 3], Material::SmoothPlastic)?];
    }
    if info.objects.is_empty() {
        return Err("No meshes in this file".into());
    }
    if let [one] = &info.objects[..] {
        let (one, slots) = (one.clone(), slots);
        info.loose = cut_item(&one, Cut::Loose, units, &slots)?;
        info.materials = cut_item(&one, Cut::Material, units, &slots)?;
    }
    Ok(info)
}

/// `one` cut into pieces that stay where they are; empty when it's a single piece.
fn cut_item(one: &Item, cut: Cut, units: f32, slots: &[String]) -> Result<Vec<Item>, String> {
    let r = PartRef::parse(&one.model)
        .or_else(|| {
            // a plain file: the whole of it
            let opts = ImportOpts { scale: 1.0, apply: false, replace: false };
            let r = PartRef { file: one.model.clone(), key: String::new(), opts, same: false, up: false, steps: Vec::new() };
            PartRef::parse(&r.path())
        })
        .ok_or("This model can't be split")?;
    let all = cut_model(&r.base(), cut)?;
    if all.len() < 2 {
        return Ok(Vec::new());
    }
    all.iter()
        .enumerate()
        .map(|(i, p)| {
            let mut q = r.clone();
            q.steps.push((cut, i));
            if q.steps.len() > 6 {
                return Err("This piece has been split too many times".into());
            }
            let name = match cut {
                Cut::Loose if p.rest => format!("{} small pieces", one.name),
                Cut::Loose => format!("{} {}", one.name, i + 1),
                Cut::Material => slots.get(p.slot).filter(|n| !n.trim().is_empty()).cloned().unwrap_or_else(|| format!("{} material {}", one.name, i + 1)),
            };
            let place = (one.pos + one.rot * (one.scale * p.center), one.rot, one.scale);
            let model = q.path();
            let mesh = Arc::new(crate::mesh::load_model(&model)?);
            let mut it = finish(model, name, place, units, one.color, one.material, mesh);
            (it.collision_only, it.no_collide, it.lod) = (one.collision_only, one.no_collide, false);
            Ok(it)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Into the map
// ---------------------------------------------------------------------------

/// Adds `items` as props in a new folder `name` (inside `parent`), turned and moved by `rot`, `at`. Returns their ids.
pub fn add(map: &mut Map, models: &mut ModelCache, items: &[Item], name: &str, parent: Option<u64>, at: Vec3, rot: Quat) -> Vec<u64> {
    let taken = |map: &Map, n: &str| map.folders.iter().any(|f| f.parent == parent && f.name == n);
    let mut folder_name = name.to_string();
    let mut k = 2;
    while taken(map, &folder_name) {
        folder_name = format!("{name} {k}");
        k += 1;
    }
    let folder = map.add_folder(&folder_name, parent);
    items
        .iter()
        .map(|it| {
            models.insert(&it.model, (*it.mesh).clone());
            let mut o = Object::new(Kind::Prop { model: it.model.clone(), scale: it.scale, roblox_mesh_id: String::new() }, at + rot * it.pos, it.color, it.material);
            o.set_rotation(rot * it.rot);
            o.name = it.name.clone();
            o.folder = Some(folder);
            if it.collision_only {
                o.transparency = 0.7;
            }
            o.collide = !it.no_collide;
            map.add(o)
        })
        .collect()
}

/// Cuts the prop `id` into pieces that stay where they are, in a folder of its name. Its gun or item
/// role goes to every piece. Returns the new props; None when it's a single piece.
pub fn split_prop(map: &mut Map, models: &mut ModelCache, id: u64, cut: Cut) -> Result<Option<Vec<u64>>, String> {
    let o = map.get(id).cloned().ok_or("Pick a model first")?;
    let Kind::Prop { model, scale, .. } = &o.kind else { return Err("Only imported models can be split".into()) };
    if crate::gun_ref::is_game_asset(model) {
        return Err("The game's own models can't be split".into());
    }
    let whole = Item {
        model: model.clone(),
        name: if o.name.trim().is_empty() { "part".into() } else { o.name.clone() },
        pos: o.pos,
        rot: o.rotation(),
        scale: *scale,
        color: o.color,
        material: o.material,
        mesh: models.get(model)?,
        size: Vec3::ZERO,
        collision_only: false,
        no_collide: !o.collide,
        lod: false,
    };
    let slots = PartRef::parse(model).filter(|r| r.steps.is_empty() && !r.key.is_empty()).and_then(|r| {
        let (s, keys) = scene_import::scene(&r.file).ok()?;
        keys.iter().position(|k| *k == r.key).map(|i| s.parts[i].material_names.clone())
    });
    let items = cut_item(&whole, cut, 1.0, &slots.unwrap_or_default())?;
    if items.is_empty() {
        return Ok(None);
    }
    let ids = add(map, models, &items, &whole.name, map.folder_of(&o), Vec3::ZERO, Quat::IDENTITY);
    for i in &ids {
        if let Some(n) = map.get_mut(*i) {
            // everything set on the prop stays (texture, see-through, hidden...)
            let (kind, name, pos, folder, nid) = (n.kind.clone(), n.name.clone(), n.pos, n.folder, n.id);
            *n = Object { kind, name, pos, folder, id: nid, ..o.clone() };
        }
    }
    if let Some(mut g) = map.gun.take() {
        if let Some(tag) = g.parts.iter().find(|p| p.object == id).cloned() {
            let rest = g.rest_of(id).is_some_and(|r| r.pos == o.pos.to_array() && r.rot == o.rot.to_array());
            for i in &ids {
                g.parts.push(crate::gun_maker::PartTag { object: *i, ..tag.clone() });
                if let (true, Some(n)) = (rest, map.get(*i)) {
                    g.rest.push(crate::gun_maker::RestSnap { object: *i, pos: n.pos.to_array(), rot: n.rot.to_array() });
                }
            }
        }
        map.gun = Some(g);
    }
    if let Some(it) = &mut map.item {
        if let Some(tag) = it.parts.iter().find(|p| p.object == id).cloned() {
            it.parts.extend(ids.iter().map(|i| crate::item_maker::PartTag { object: *i, ..tag.clone() }));
        }
    }
    map.remove(&[id]);
    if let Some(g) = map.gun.take() {
        let mut g = g;
        g.prune(map);
        map.gun = Some(g);
    }
    if let Some(mut i) = map.item.take() {
        i.prune(map);
        map.item = Some(i);
    }
    Ok(Some(ids))
}

/// `items` placed by a prop's own position, turn and scale (an uneven scale is baked into the parts).
pub fn placed_items(path: &str, split: Split, scale: Vec3) -> Result<Vec<Item>, String> {
    let even = scale.x > 0.0 && (scale.x - scale.y).abs() < 1e-6 && (scale.x - scale.z).abs() < 1e-6;
    if even {
        return Ok(read(path, scale.x)?.items(split).to_vec());
    }
    let mut items = read(path, 1.0)?.items(split).to_vec();
    for it in &mut items {
        let turn = Mat4::from_scale(scale) * Mat4::from_rotation_translation(it.rot, it.pos);
        if it.rot.angle_between(Quat::IDENTITY) > 1e-4 {
            return Err("Parts turned in the file can't be stretched: use the same scale on all axes".into());
        }
        it.pos = turn.w_axis.truncate();
        it.scale *= scale;
    }
    Ok(items)
}

// ---------------------------------------------------------------------------
// What a part is, from its name
// ---------------------------------------------------------------------------

/// Lowercase words of a part's name ("BoltCarrier_01" -> bolt, carrier, 01).
fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut prev = ' ';
    for c in name.chars() {
        let new = !c.is_alphanumeric() || (c.is_uppercase() && prev.is_lowercase()) || (c.is_ascii_digit() != prev.is_ascii_digit() && prev.is_alphanumeric());
        if new {
            out.push(String::new());
        }
        if c.is_alphanumeric() {
            if out.is_empty() {
                out.push(String::new());
            }
            out.last_mut().unwrap().extend(c.to_lowercase());
        }
        prev = c;
    }
    out.retain(|w| !w.is_empty());
    out
}

/// The gun part a model part's name says it is (None = it doesn't say).
pub fn gun_role(name: &str) -> Option<crate::gun_maker::Role> {
    use crate::gun_maker::Role as R;
    let w = words(name);
    let all = w.concat();
    let word = |l: &[&str]| w.iter().any(|x| l.contains(&x.as_str()));
    let has = |l: &[&str]| l.iter().any(|x| all.contains(x));
    let mag = word(&["mag", "mags", "clip", "drum"]) || has(&["magazine"]);
    let release = has(&["release", "catch", "button", "latch", "stop"]) || word(&["lock"]);
    Some(if has(&["triggerguard", "magwell", "maghousing", "magazinewell"]) {
        R::Frame
    } else if release && (mag || has(&["magrelease", "magcatch", "magbutton"])) {
        R::MagRelease
    } else if release && has(&["bolt", "slide"]) {
        R::Decor
    } else if has(&["charging", "charginghandle", "chargehandle", "cocking", "chandle"]) {
        R::ChargingHandle
    } else if has(&["handguard", "forend", "foreend", "foregrip", "forestock", "forearm", "verticalgrip", "angledgrip", "handstop"]) {
        R::Foregrip
    } else if has(&["selector", "firemode", "fireselect", "switch"]) {
        R::Selector
    } else if has(&["safety"]) {
        R::Safety
    } else if has(&["trigger"]) {
        R::Trigger
    } else if has(&["hammer", "striker", "firingpin"]) {
        R::Hammer
    } else if has(&["sight", "scope", "optic", "reddot", "reticle", "holographic", "magnifier"]) || word(&["rds", "acog"]) {
        R::Sight
    } else if mag {
        R::Magazine
    } else if has(&["bolt", "carrier"]) || word(&["bcg"]) {
        R::Bolt
    } else if word(&["slide", "slider"]) {
        R::Slide
    } else if has(&["stock", "buttpad", "buffertube", "cheek"]) || word(&["butt"]) {
        R::Stock
    } else if has(&["barrel", "muzzle", "suppressor", "silencer", "flashhider", "compensator"]) {
        R::Barrel
    } else if has(&["receiver", "frame", "chassis"]) || word(&["body", "lower", "upper", "grip"]) {
        R::Frame
    } else {
        return None;
    })
}

/// Roles for a whole gun's parts: by name; the biggest unnamed one is the frame when none is named, the rest are fixed parts.
pub fn gun_roles(items: &[Item]) -> Vec<crate::gun_maker::Role> {
    use crate::gun_maker::Role as R;
    let named: Vec<Option<R>> = items.iter().map(|i| gun_role(&i.name)).collect();
    let big = |i: &Item| i.size.x * i.size.y + i.size.y * i.size.z + i.size.x * i.size.z;
    let frame = if named.contains(&Some(R::Frame)) { None } else { (0..items.len()).filter(|i| named[*i].is_none()).max_by(|a, b| big(&items[*a]).total_cmp(&big(&items[*b]))) };
    named.iter().enumerate().map(|(i, r)| r.unwrap_or(if frame == Some(i) { R::Frame } else { R::Decor })).collect()
}

/// The item part a model part's name says it is; the body when it doesn't say.
pub fn item_role(name: &str) -> crate::item_maker::Role {
    use crate::item_maker::Role as R;
    let w = words(name);
    let word = |l: &[&str]| w.iter().any(|x| l.contains(&x.as_str()));
    if word(&["handle", "grip", "hilt", "shaft", "haft"]) {
        R::Handle
    } else if word(&["blade", "head", "edge", "tip", "spike"]) {
        R::Head
    } else {
        R::Body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gun_maker::Role;
    use crate::mesh::{load_model, world_mesh};
    use std::io::Read;
    use std::path::PathBuf;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("anvil_model_parts_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The corners of a box as OBJ lines, its faces counted from vertex `from`.
    fn obj_box(mn: Vec3, mx: Vec3, from: usize) -> (String, String) {
        let (mut v, mut f) = (String::new(), String::new());
        for i in 0..8 {
            let p = Vec3::new(if i & 1 > 0 { mx.x } else { mn.x }, if i & 2 > 0 { mx.y } else { mn.y }, if i & 4 > 0 { mx.z } else { mn.z });
            v += &format!("v {} {} {}\n", p.x, p.y, p.z);
        }
        for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
            f += &format!("f {} {} {} {}\n", q[0] + from, q[1] + from, q[2] + from, q[3] + from);
        }
        (v, f)
    }

    /// A gun in meters: a receiver with two materials, a bolt, a trigger and a magazine.
    fn gun_obj(d: &Path) -> PathBuf {
        std::fs::write(d.join("gun.mtl"), "newmtl steel\nKd 0.2 0.2 0.2\nnewmtl wood\nKd 0.5 0.3 0.1\n").unwrap();
        let boxes = [
            ("o Receiver\nusemtl steel\n", Vec3::new(-0.02, 0.0, -0.1), Vec3::new(0.02, 0.05, 0.1)),
            ("usemtl wood\n", Vec3::new(-0.015, -0.08, -0.1), Vec3::new(0.015, -0.01, -0.06)),
            ("o Bolt_Carrier\nusemtl steel\n", Vec3::new(-0.01, 0.06, -0.05), Vec3::new(0.01, 0.07, 0.05)),
            ("o Trigger\nusemtl steel\n", Vec3::new(-0.002, -0.03, -0.03), Vec3::new(0.002, -0.01, -0.02)),
            ("o Magazine\nusemtl steel\n", Vec3::new(-0.01, -0.15, 0.0), Vec3::new(0.01, -0.02, 0.04)),
        ];
        let mut t = String::from("mtllib gun.mtl\n");
        for (i, (head, mn, mx)) in boxes.into_iter().enumerate() {
            let (v, f) = obj_box(mn, mx, i * 8 + 1);
            let (o, m) = head.split_once("usemtl").unwrap();
            t += &format!("{o}{v}usemtl{m}{f}");
        }
        let p = d.join("gun.obj");
        std::fs::write(&p, t).unwrap();
        p
    }

    fn bounds(map: &Map, ids: &[u64], models: &mut ModelCache) -> (Vec3, Vec3) {
        ids.iter().map(|i| world_mesh(map.get(*i).unwrap(), &map.textures, models)).fold((Vec3::MAX, Vec3::MIN), |(a, b), w| (a.min(w.min), b.max(w.max)))
    }

    fn close(a: (Vec3, Vec3), b: (Vec3, Vec3), tol: f32) {
        assert!((a.0 - b.0).abs().max_element() < tol && (a.1 - b.1).abs().max_element() < tol, "{a:?} != {b:?}");
    }

    #[test]
    fn a_file_with_several_objects_comes_in_as_named_parts_in_place() {
        let d = dir("objects");
        let fbx = d.join("level.fbx");
        std::fs::write(&fbx, crate::scene_import::tests::blender_like_fbx(7400)).unwrap();
        let obj = gun_obj(&d);
        // the same gun as a .glb, from Anvil's own exporter
        let glb = d.join("gun.glb");
        let mut src = Map::default();
        let mut models = ModelCache::default();
        for (n, y) in [("Receiver", 0.0), ("Slide", 2.0), ("Grip", -3.0)] {
            let mut o = Object::brush(crate::map::Shape::Box, Vec3::new(1.0, 1.0, 4.0), Vec3::new(0.3, y, 1.0), [90, 90, 90], Material::Metal);
            o.name = n.into();
            o.rot = Vec3::new(20.0, 35.0, 5.0);
            src.add(o);
        }
        std::fs::write(&glb, crate::blender_export::scene_glb(&src, &mut models, crate::export_mustard::METERS_PER_STUD)).unwrap();
        for (file, n, blender) in [(&fbx, 5, &true), (&obj, 4, &false), (&glb, 3, &false)] {
            for units in [1.0, 100.0] {
                let path = file.to_string_lossy().to_string();
                let info = read(&path, units).unwrap();
                assert_eq!(info.objects.len(), n, "{path}: {:?}", info.objects.iter().map(|i| &i.name).collect::<Vec<_>>());
                assert_eq!(info.default_split(), Split::Objects);
                let mut map = Map::default();
                let ids = add(&mut map, &mut models, &info.objects, "it", None, Vec3::new(3.0, 0.0, 1.0), Quat::from_rotation_y(0.5));
                // one folder holds them all, each with its own name
                let folder = map.get(ids[0]).unwrap().folder;
                assert!(folder.is_some() && ids.iter().all(|i| map.get(*i).unwrap().folder == folder));
                // together they are exactly the file in one piece
                let mut whole = Map::default();
                let one = scene_import::whole_path(&path);
                let mut o = Object::new(Kind::Prop { model: one.clone(), scale: Vec3::splat(units), roblox_mesh_id: String::new() }, Vec3::new(3.0, 0.0, 1.0), [255; 3], Material::Plastic);
                o.rot.y = 0.5f32.to_degrees();
                let id = whole.add(o);
                close(bounds(&map, &ids, &mut models), bounds(&whole, &[id], &mut models), 2e-3 * units.max(4.0) / 4.0);
                // loaded fresh from the path the map keeps, they are the same
                let mut fresh = ModelCache::default();
                close(bounds(&map, &ids, &mut fresh), bounds(&map, &ids, &mut models), 1e-4 * units);
                let tris: usize = info.objects.iter().map(|i| i.mesh.tris.len()).sum();
                assert_eq!(tris, load_model(&one).unwrap().tris.len());
                assert_eq!(one != path, *blender, "{path}");
            }
        }
        // in one piece from a map of an older Anvil: as it was, on its side
        let old = load_model(&fbx.to_string_lossy()).unwrap().bounds();
        assert!(old.1.y > 4.9, "{old:?}");
        // an OBJ object with two materials is one part with both
        let info = read(&obj.to_string_lossy(), 100.0).unwrap();
        assert_eq!(info.objects.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Receiver", "Bolt_Carrier", "Trigger", "Magazine"]);
        assert_eq!(info.objects[0].mesh.materials.len(), 2);
        // pivots stay: the glb's turned box keeps its turn
        let info = read(&glb.to_string_lossy(), 1.0).unwrap();
        assert!(info.objects.iter().all(|i| i.rot.angle_between(Quat::IDENTITY) > 0.3));
    }

    #[test]
    fn a_single_mesh_splits_into_loose_pieces_and_by_material() {
        let d = dir("single");
        // one object: two boxes of steel apart from each other, one of wood
        std::fs::write(d.join("one.mtl"), "newmtl steel\nKd 0.2 0.2 0.2\nnewmtl wood\nKd 0.5 0.3 0.1\n").unwrap();
        let (a, fa) = obj_box(Vec3::ZERO, Vec3::splat(1.0), 1);
        let (b, fb) = obj_box(Vec3::splat(2.0), Vec3::splat(5.0), 9);
        let (c, fc) = obj_box(Vec3::new(-4.0, 0.0, 0.0), Vec3::new(-2.0, 1.0, 1.0), 17);
        let p = d.join("one.obj");
        std::fs::write(&p, format!("mtllib one.mtl\no Lump\n{a}{b}{c}usemtl steel\n{fa}{fb}usemtl wood\n{fc}")).unwrap();
        let path = p.to_string_lossy().to_string();
        let info = read(&path, 1.0).unwrap();
        assert_eq!((info.objects.len(), info.loose.len(), info.materials.len()), (1, 3, 2));
        assert_eq!(info.default_split(), Split::Whole, "one object stays whole unless it's asked for");
        assert_eq!(info.materials.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["steel", "wood"]);
        assert!((info.loose[0].size - Vec3::splat(3.0)).length() < 1e-4, "the biggest first: {:?}", info.loose[0].size);
        let mut models = ModelCache::default();
        let whole = load_model(&path).unwrap().bounds();
        for items in [&info.loose, &info.materials] {
            let mut map = Map::default();
            let ids = add(&mut map, &mut models, items, "x", None, Vec3::ZERO, Quat::IDENTITY);
            close(bounds(&map, &ids, &mut ModelCache::default()), whole, 1e-4);
            // a pivot in the middle of each piece
            for i in items {
                let (mn, mx) = i.mesh.bounds();
                assert!((mn + mx).length() < 1e-4);
            }
        }
        // a cut piece can be cut again: steel into its two boxes
        let mut map = Map::default();
        let ids = add(&mut map, &mut models, &info.materials, "x", None, Vec3::ZERO, Quat::IDENTITY);
        let two = split_prop(&mut map, &mut models, ids[0], Cut::Loose).unwrap().unwrap();
        assert_eq!(two.len(), 2);
        assert!(map.get(ids[0]).is_none());
        close(bounds(&map, &[two[0], two[1], ids[1]], &mut ModelCache::default()), whole, 1e-4);
        assert!(split_prop(&mut map, &mut models, two[0], Cut::Loose).unwrap().is_none(), "one box is one piece");

        // an .stl has no objects or materials: only loose pieces
        let mut stl = String::from("solid x\n");
        for o in [0.0, 5.0] {
            stl += &format!("facet normal 0 0 1\nouter loop\nvertex {o} 0 0\nvertex {} 0 0\nvertex {o} 1 0\nendloop\nendfacet\n", o + 1.0);
        }
        let p = d.join("two.stl");
        std::fs::write(&p, stl + "endsolid x\n").unwrap();
        let info = read(&p.to_string_lossy(), 100.0).unwrap();
        assert_eq!((info.objects.len(), info.loose.len(), info.materials.len()), (1, 2, 0));
        let mut map = Map::default();
        let ids = add(&mut map, &mut models, &info.loose, "x", None, Vec3::ZERO, Quat::IDENTITY);
        close(bounds(&map, &ids, &mut ModelCache::default()), (Vec3::ZERO, Vec3::new(600.0, 100.0, 0.0)), 1e-2);
    }

    #[test]
    fn hundreds_of_loose_pieces_keep_the_biggest_apart() {
        let mut m = TriMesh::default();
        for i in 0..200 {
            let at = Vec3::X * i as f32 * 10.0;
            m.add_box(at, at + Vec3::splat(1.0 + i as f32 * 0.01));
        }
        let p = cut_mesh(&m, Cut::Loose);
        assert_eq!(p.len(), MAX_PIECES);
        assert!(p.last().unwrap().rest && !p[0].rest);
        assert_eq!(p.iter().map(|p| p.mesh.tris.len()).sum::<usize>(), m.tris.len());
    }

    #[test]
    fn part_paths_read_back() {
        for (key, same, steps) in [("Bolt", false, vec![]), ("Bolt", true, vec![(Cut::Material, 2)]), ("", false, vec![(Cut::Loose, 11), (Cut::Material, 0)])] {
            for scale in [1.0, 28.0, 0.28] {
                let r = PartRef { file: r"C:\a b\gun.fbx".into(), key: key.into(), opts: ImportOpts { scale, apply: false, replace: false }, same, up: key.is_empty(), steps: steps.clone() };
                assert_eq!(PartRef::parse(&r.path()).as_ref(), Some(&r), "{}", r.path());
                assert_eq!(scene_import::base_file(&r.path()), r.file);
                assert_eq!(scene_import::with_file(&r.path(), "D:/x.fbx"), r.path().replace(&r.file, "D:/x.fbx"));
            }
        }
        // maps saved by older versions
        assert!(PartRef::parse("C:/m.glb#Crate?apply=1&scale=2").is_some_and(|r| r.opts.apply && r.opts.scale == 2.0 && !r.same && r.steps.is_empty()));
        for plain in ["C:/m.glb", "C:/gun #2.fbx", "C:/x.stl"] {
            assert_eq!(PartRef::parse(plain), None);
            assert_eq!(scene_import::base_file(plain), plain);
        }
        assert_eq!(PartRef::parse("C:/m.glb#a?pick=z1"), None);
    }

    #[test]
    fn roles_come_from_part_names() {
        for (n, r) in [
            ("BoltCarrier_01", Role::Bolt),
            ("bolt", Role::Bolt),
            ("Mag", Role::Magazine),
            ("AK_Magazine.001", Role::Magazine),
            ("mag_release", Role::MagRelease),
            ("MagCatch", Role::MagRelease),
            ("Magwell", Role::Frame),
            ("Trigger", Role::Trigger),
            ("trigger guard", Role::Frame),
            ("Charging_Handle", Role::ChargingHandle),
            ("ChargingHandleLatch", Role::ChargingHandle),
            ("FireSelector", Role::Selector),
            ("safety_lever", Role::Safety),
            ("Stock", Role::Stock),
            ("Handguard_LP", Role::Foregrip),
            ("Slide", Role::Slide),
            ("SlideStop", Role::Decor),
            ("BoltRelease", Role::Decor),
            ("Barrel", Role::Barrel),
            ("Upper_Receiver", Role::Frame),
            ("RearSight", Role::Sight),
            ("Magnifier", Role::Sight),
            ("Hammer", Role::Hammer),
        ] {
            assert_eq!(gun_role(n), Some(r), "{n}");
        }
        for n in ["Cube.003", "Screw_12", "polySurface4", "image", "part 7"] {
            assert_eq!(gun_role(n), None, "{n}");
        }
        assert_eq!(item_role("Katana_Blade"), crate::item_maker::Role::Head);
        assert_eq!(item_role("grip tape"), crate::item_maker::Role::Handle);
        assert_eq!(item_role("Cube"), crate::item_maker::Role::Body);
        assert!(is_lod("Body_LOD1") && !is_lod("Body_LOD0") && !is_lod("Body"));
    }

    /// Triangles and bounds of every model in a gun pack.
    fn pack_models(m: &Map) -> HashMap<String, (u64, Vec<serde_json::Value>)> {
        let bytes = crate::gun_maker::pack_bytes(m, &mut ModelCache::default()).unwrap();
        let mut za = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = za.file_names().filter(|n| n.ends_with(".glb")).map(|n| n.to_string()).collect();
        names
            .into_iter()
            .map(|n| {
                let mut glb = Vec::new();
                za.by_name(&n).unwrap().read_to_end(&mut glb).unwrap();
                let jl = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
                let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + jl]).unwrap();
                let prims: Vec<serde_json::Value> = doc["meshes"].as_array().unwrap().iter().flat_map(|m| m["primitives"].as_array().unwrap().clone()).collect();
                let tris = prims
                    .iter()
                    .map(|p| {
                        let a = if p["indices"].is_u64() { &p["indices"] } else { &p["attributes"]["POSITION"] };
                        doc["accessors"][a.as_u64().unwrap() as usize]["count"].as_u64().unwrap() / 3
                    })
                    .sum();
                (n.rsplit('/').next().unwrap().to_string(), (tris, prims))
            })
            .collect()
    }

    #[test]
    fn a_gun_built_from_parts_exports_each_role() {
        let d = dir("gun");
        let info = read(&gun_obj(&d).to_string_lossy(), 100.0).unwrap();
        let mut m = crate::gun_maker::tests::sample_gun();
        let mut models = ModelCache::default();
        let mut spec = m.gun.take().unwrap();
        spec.parts.clear();
        let ids = add(&mut m, &mut models, &info.objects, "gun", None, Vec3::ZERO, Quat::IDENTITY);
        let roles = gun_roles(&info.objects);
        assert_eq!(roles, [Role::Frame, Role::Bolt, Role::Trigger, Role::Magazine]);
        ids.iter().zip(&roles).for_each(|(i, r)| spec.set_role(*i, Some(*r)));
        m.gun = Some(spec);
        // saved and opened again, the parts still come from the file
        let f = d.join("gun.anvil");
        m.save(&f).unwrap();
        let m = Map::load(&f).unwrap();
        let out = pack_models(&m);
        for (file, tris, prims) in [("frame.glb", 24, 2), ("bolt.glb", 12, 1), ("trigger.glb", 12, 1), ("magazine.glb", 12, 1)] {
            let (t, p) = out.get(file).unwrap_or_else(|| panic!("{file} missing: {:?}", out.keys()));
            assert_eq!((*t, p.len()), (tris, prims), "{file}");
        }
        // cutting the frame by material keeps the role on both halves
        let mut m = m;
        let two = split_prop(&mut m, &mut models, ids[0], Cut::Material).unwrap().unwrap();
        let g = m.gun.as_ref().unwrap();
        assert!(two.len() == 2 && two.iter().all(|i| g.role_of(*i) == Some(Role::Frame)) && g.role_of(ids[0]).is_none());
        assert_eq!(pack_models(&m)["frame.glb"].0, 24);
    }

    #[test]
    fn parts_travel_in_a_package_and_survive_a_moved_folder() {
        let d = dir("package");
        let info = read(&gun_obj(&d).to_string_lossy(), 1.0).unwrap();
        let mut m = Map::default();
        let mut models = ModelCache::default();
        let ids = add(&mut m, &mut models, &info.objects, "gun", None, Vec3::ZERO, Quat::IDENTITY);
        let want = bounds(&m, &ids, &mut models);
        let pak = d.join(format!("parts_{}.anvilpak", std::process::id()));
        let msg = crate::package::save_package(&m, &crate::settings::Settings::default(), &pak).unwrap();
        assert!(!msg.contains("missing"), "{msg}");
        let opened = crate::package::open_package(&pak).unwrap();
        let file = scene_import::part_file(match &opened.map.objects[0].kind {
            Kind::Prop { model, .. } => model,
            _ => unreachable!(),
        })
        .unwrap();
        assert!(Path::new(&file).starts_with(&opened.dir), "{file}");
        close(bounds(&opened.map, &ids, &mut ModelCache::default()), want, 1e-4);
        assert_eq!(crate::team::map_paths(&opened.map).len(), 1, "the parts share one file");
        // a Team Create guest loads the parts from its copy of the host's file
        let mut guest = ModelCache::default();
        let host = scene_import::base_file(&info.objects[0].model);
        guest.alias(&host, None);
        assert!(guest.get(&info.objects[1].model).is_err());
        guest.alias(&host, Some(file.clone()));
        assert_eq!(guest.get(&info.objects[1].model).unwrap().tris.len(), 12);
        // the map and its model moved to another folder
        let there = d.join("moved");
        std::fs::create_dir_all(&there).unwrap();
        m.save(&there.join("g.anvil")).unwrap();
        for f in ["gun.obj", "gun.mtl"] {
            std::fs::rename(d.join(f), there.join(f)).unwrap();
        }
        let m = Map::load(&there.join("g.anvil")).unwrap();
        close(bounds(&m, &ids, &mut ModelCache::default()), want, 1e-4);
        let _ = std::fs::remove_dir_all(&opened.dir);
    }

    #[test]
    fn library_models_place_at_their_scale() {
        let d = dir("scale");
        let p = gun_obj(&d).to_string_lossy().to_string();
        let mut models = ModelCache::default();
        for scale in [Vec3::ONE, Vec3::splat(2.5), Vec3::new(1.0, 2.0, 3.0)] {
            let items = placed_items(&p, Split::Objects, scale).unwrap();
            let mut m = Map::default();
            let ids = add(&mut m, &mut models, &items, "gun", None, Vec3::ZERO, Quat::IDENTITY);
            let (mn, mx) = load_model(&p).unwrap().bounds();
            close(bounds(&m, &ids, &mut models), (mn * scale, mx * scale), 1e-4);
        }
        assert!(placed_items(&p, Split::Whole, Vec3::ONE).unwrap().is_empty());
    }
}
