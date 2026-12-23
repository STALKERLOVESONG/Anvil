//! Gun Maker view helpers: the base gun from the player's own game files as a
//! see-through reference, hand pose previews on the grip points, and ghosts of
//! moving parts at their other end of travel.
//!
//! None of this is part of the map: these are extra meshes for the 3D and 2D
//! views only (ids at or above [`OVERLAY_ID`], which clicks pass through). They
//! are never saved and never exported: a .mustard pack only names the game gun
//! by its RefId.
//!
//! The game data comes from `tools/game_reference.py`, which reads the player's
//! own footlong.base.hdog and writes `%LOCALAPPDATA%\Anvil\gameref\`:
//! `<Name>.glb` (the item's meshes), `<Name>.json` (grab points, magazine well)
//! and `poses/<pose>.json` (hand poses: 26 bones, glTF space, meters).

use crate::gun_maker::{GunSpec, HandPose, Point, Role};
use crate::map::{Kind, Map, Material, Object, TextureDef};
use crate::mesh::{world_mesh, ModelCache, WorldMesh};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Scene ids at or above this are view-only overlays (never in the map; clicks pass through).
pub const OVERLAY_ID: u64 = 1 << 62;

pub fn is_overlay(id: u64) -> bool {
    id >= OVERLAY_ID
}

// ------------------------------------------------------------------ view settings

#[derive(Clone, Debug)]
pub struct ViewPrefs {
    pub show_gun: bool,
    pub show_mag: bool,
    pub show_hands: bool,
    /// 0 invisible .. 1 solid.
    pub gun_alpha: f32,
    /// Ghost preview of each moving role, 0 rest .. 1 moved.
    pub preview: HashMap<Role, f32>,
    /// The game item shown as the see-through reference (extref://...); "" = the base gun / item.
    pub reference: String,
    /// The game glove the hands wear (a hands/<file>.json); "" = the first one (tactical gloves).
    pub glove: String,
    /// Labels (code + name) on the points in the 3D view.
    pub labels: bool,
    /// Wearable Maker: the game's sosig body (how the hub mirror and other players see you) around the piece.
    pub show_body: bool,
}

impl Default for ViewPrefs {
    fn default() -> Self {
        ViewPrefs { show_gun: true, show_mag: true, show_hands: true, gun_alpha: 0.4, preview: HashMap::new(), reference: String::new(), glove: String::new(), labels: true, show_body: true }
    }
}

impl ViewPrefs {
    /// What the see-through reference shows: the picked game item, else the base.
    pub fn reference_or<'a>(&'a self, base: &'a str) -> &'a str {
        if self.reference.trim().is_empty() {
            base
        } else {
            self.reference.trim()
        }
    }
}

static PREFS: Mutex<Option<ViewPrefs>> = Mutex::new(None);

pub fn prefs() -> ViewPrefs {
    PREFS.lock().unwrap().get_or_insert_with(ViewPrefs::default).clone()
}

pub fn set_prefs(p: ViewPrefs) {
    *PREFS.lock().unwrap() = Some(p);
}

// ------------------------------------------------------------------ game data (local cache)

#[allow(dead_code)] // mirrors the extractor's JSON
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Xf {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
}

#[allow(dead_code)] // mirrors the extractor's JSON
#[derive(Clone, Debug, Deserialize)]
pub struct RefGrip {
    pub name: String,
    #[serde(default)]
    pub path: String,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    #[serde(default)]
    pub pose: Option<String>,
    /// false: a grab point the prefab has switched off (not used by the game as it spawns).
    #[serde(default = "yes")]
    pub active: bool,
}

fn yes() -> bool {
    true
}

#[allow(dead_code)] // mirrors the extractor's JSON
#[derive(Clone, Debug, Deserialize)]
pub struct Magwell {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    #[serde(default)]
    pub dir: [f32; 3],
    #[serde(default)]
    pub distance: f32,
}

#[allow(dead_code)] // mirrors the extractor's JSON
#[derive(Clone, Debug, Deserialize)]
pub struct Mount {
    pub name: String,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub length: f32,
    /// The game's AttachmentShape (0 rail, 1 plate, 2 thread...).
    #[serde(default)]
    pub shape: i32,
    /// The mount's object under the item root.
    #[serde(default)]
    pub path: String,
}

/// One drawn renderer of the game item and its material slots: what a reskin paints.
#[allow(dead_code)] // mirrors the extractor's JSON
#[derive(Clone, Debug, Default, Deserialize)]
pub struct RefRenderer {
    /// Path under the item root (what H3VR2Lib finds it by).
    pub path: String,
    pub name: String,
    #[serde(default)]
    pub slots: Vec<RefSlot>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RefSlot {
    #[serde(default)]
    pub material: String,
    /// The game's own colour texture as a PNG in this PC's cache (reference only: never exported).
    #[serde(default)]
    pub texture: Option<String>,
}

/// An attachment's attach point as the game has it.
#[allow(dead_code)] // mirrors the extractor's JSON
#[derive(Clone, Debug, Default, Deserialize)]
pub struct RefAttach {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    #[serde(default)]
    pub shape: i32,
    /// MountTypeDef ids it fits.
    #[serde(default)]
    pub mounts: Vec<String>,
}

/// The base item's own settings and sounds (shown next to each Gun Maker setting as "game: ...").
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RefSettings {
    pub class: String,
    /// Sound slot -> the game's AudioProfile id.
    pub audio: HashMap<String, String>,
    pub rounds: Vec<String>,
    pub magazines: Vec<String>,
    pub capacity: Option<i32>,
    pub barrel_length: Option<f32>,
    pub inaccuracy: Option<f32>,
    pub can_be_suppressed: Option<bool>,
    pub cycle_length: Option<f32>,
    pub bolt_mass: Option<f32>,
    pub spring: Option<f32>,
    pub double_action: Option<bool>,
    pub hammer_drop_time: Option<f32>,
    pub fire_modes: Vec<String>,
    pub burst_shots: Option<u32>,
    pub recoil: Option<f32>,
    pub attach: Vec<RefAttach>,
    pub attachment_type: Option<i32>,
}

#[allow(dead_code)] // mirrors the extractor's JSON
#[derive(Clone, Debug, Deserialize)]
pub struct Charging {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub back: [f32; 3],
}

#[allow(dead_code)] // mirrors the extractor's JSON
#[derive(Clone, Debug, Deserialize)]
pub struct RefBounds {
    pub center: [f32; 3],
    pub size: [f32; 3],
}

#[allow(dead_code)] // mirrors the extractor's JSON
#[derive(Clone, Debug, Deserialize)]
pub struct RefInfo {
    pub name: String,
    pub model: String,
    #[serde(default)]
    pub grips: Vec<RefGrip>,
    #[serde(default)]
    pub points: HashMap<String, Xf>,
    #[serde(default)]
    pub magwell: Option<Magwell>,
    /// Attachment mounts (rails, muzzle threads), in the gun's own order: what mount_N moves.
    #[serde(default)]
    pub mounts: Vec<Mount>,
    #[serde(default)]
    pub charging: Option<Charging>,
    /// How far the bolt / slide cycles back (m).
    #[serde(default)]
    pub bolt_travel: f32,
    #[serde(default)]
    pub firearm: bool,
    #[serde(default)]
    pub mass_kg: f32,
    #[serde(default)]
    pub bounds: Option<RefBounds>,
    /// 2 = root-relative, points from the components' own transforms (older caches are read again).
    #[serde(default)]
    pub format: u32,
    /// A pistol slide that is its own handle (vs a rifle's bolt carrier worked by a charging handle).
    #[serde(default)]
    pub slide_is_handle: bool,
    #[serde(default)]
    pub paths: HashMap<String, String>,
    #[serde(default)]
    pub settings: RefSettings,
    #[serde(default)]
    pub renderers: Vec<RefRenderer>,
    /// Set on things you wear (hats, glasses, backpacks...): the game's slot for it and what it rides on.
    #[serde(default)]
    pub wearable: Option<RefWear>,
    /// The extractor looked for `wearable` (older cache files didn't).
    #[serde(default)]
    pub wear_read: bool,
}

/// A game wearable (its ItemWearableDef and the prefab's SosigWearable).
#[allow(dead_code)] // mirrors the extractor's JSON
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RefWear {
    /// head, face, chest, belt, backpack, ears, gloves, outfit.
    pub slot: String,
    /// invisible (hidden on you while worn), this (the item itself rides on you), other (a separate worn model).
    pub mode: String,
    /// The sosig link it is hard-attached to (legs_lower, legs_upper, torso, head) or "skinned" (clothes).
    pub link: String,
}

/// What the extractor writes now; older cache files are fetched again.
pub const INFO_FORMAT: u32 = 2;

/// The game's lists the settings pick from (ids): sound profiles by slot, round types, magazine types, mount types.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Defs {
    pub shot: Vec<String>,
    pub bolt: Vec<String>,
    pub magazine: Vec<String>,
    pub chamber: Vec<String>,
    pub trigger: Vec<String>,
    pub hammer: Vec<String>,
    pub selector: Vec<String>,
    pub charging: Vec<String>,
    #[serde(rename = "magRelease")]
    pub mag_release: Vec<String>,
    pub attachment: Vec<String>,
    pub rounds: Vec<String>,
    pub containers: Vec<String>,
    pub mounts: Vec<String>,
}

impl Defs {
    /// The list for a sound slot ("shot", "bolt"...); "suppressed" picks from the shot profiles.
    pub fn sounds(&self, slot: &str) -> &[String] {
        match slot {
            "shot" | "suppressed" => &self.shot,
            "bolt" => &self.bolt,
            "magazine" => &self.magazine,
            "chamber" => &self.chamber,
            "trigger" => &self.trigger,
            "hammer" => &self.hammer,
            "selector" => &self.selector,
            "charging" => &self.charging,
            "magRelease" => &self.mag_release,
            _ => &[],
        }
    }
}

/// The game's lists (defs.json, written with the prefab list).
pub fn defs() -> Arc<Defs> {
    static DEFS: Mutex<Option<(Option<std::time::SystemTime>, Arc<Defs>)>> = Mutex::new(None);
    let f = cache_dir().join("defs.json");
    let stamp = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
    let mut g = DEFS.lock().unwrap();
    if let Some((s, d)) = g.as_ref() {
        if *s == stamp {
            return d.clone();
        }
    }
    let d: Arc<Defs> = Arc::new(std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default());
    *g = Some((stamp, d.clone()));
    d
}

/// True when this item's cache file is missing or from an older extractor.
pub fn needs_fetch(r: &str) -> bool {
    let s = short(r);
    if s.is_empty() || !r.contains("://") {
        return false;
    }
    match std::fs::read_to_string(cache_dir().join(format!("{s}.json"))) {
        Ok(t) => serde_json::from_str::<serde_json::Value>(&t).ok().and_then(|v| v.get("format").and_then(|f| f.as_u64())).unwrap_or(0) < INFO_FORMAT as u64,
        Err(_) => true,
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct PoseData {
    pub name: String,
    /// Right hand.
    pub pos: Vec<[f32; 3]>,
    pub rot: Vec<[f32; 4]>,
    /// The game's own left-hand version, when the pose has one.
    #[serde(default)]
    pub left_pos: Option<Vec<[f32; 3]>>,
    #[serde(default)]
    pub left_rot: Option<Vec<[f32; 4]>>,
}

pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Anvil").join("gameref")
}

/// A model from the player's own game files (this cache): shown in Anvil, never exported, packed or sent.
pub fn is_game_asset(path: &str) -> bool {
    let norm = |p: &str| p.replace('\\', "/").to_ascii_lowercase();
    let p = norm(path);
    // the same folder name on any PC (a map moved between PCs keeps its paths)
    if p.contains("/anvil/gameref/") {
        return true;
    }
    match (std::path::Path::new(path).canonicalize(), cache_dir().canonicalize()) {
        (Ok(f), Ok(c)) => f.starts_with(c),
        _ => false,
    }
}

/// The map without its game-file models (props placed from Game prefabs): what every export, pack,
/// package, plugin and Team Create sees. Packs only ever name game items by RefId.
pub fn without_game_assets(map: &Map) -> std::borrow::Cow<'_, Map> {
    let game = |o: &Object| matches!(&o.kind, Kind::Prop { model, .. } if is_game_asset(model));
    if !map.objects.iter().any(game) {
        return std::borrow::Cow::Borrowed(map);
    }
    let mut m = map.clone();
    m.objects.retain(|o| !game(o));
    std::borrow::Cow::Owned(m)
}

/// A prefab the extractor can read from the game (its --list-prefabs).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct GamePrefab {
    /// extref://... (items) or "<container guid>/<name>" (hands).
    pub key: String,
    pub name: String,
    /// Its .glb in the cache once fetched.
    pub file: String,
    /// Guns, Ammo, Attachments, Items, Sosig, Hands.
    pub group: String,
}

impl GamePrefab {
    pub fn path(&self) -> PathBuf {
        cache_dir().join(&self.file)
    }
    pub fn cached(&self) -> bool {
        self.path().is_file()
    }
    pub fn is_item(&self) -> bool {
        self.key.contains("://")
    }
}

/// Every prefab in the game (reloaded when the extractor rewrites the list).
pub fn prefabs() -> Arc<Vec<GamePrefab>> {
    static LIST: Mutex<Option<(Option<std::time::SystemTime>, Arc<Vec<GamePrefab>>)>> = Mutex::new(None);
    let f = cache_dir().join("prefabs.json");
    let stamp = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
    let mut g = LIST.lock().unwrap();
    if let Some((s, l)) = g.as_ref() {
        if *s == stamp {
            return l.clone();
        }
    }
    let list: Vec<GamePrefab> = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let list: Vec<GamePrefab> = list.into_iter().filter(|p| !p.file.is_empty() && !p.file.contains(['/', '\\']) && !p.file.starts_with('.')).collect();
    let l = Arc::new(list);
    *g = Some((stamp, l.clone()));
    l
}

/// "extref://footlong.base/G17Gen3" -> "G17Gen3" (as the cache names it).
pub fn short(r: &str) -> String {
    r.trim().rsplit('/').next().unwrap_or("").chars().map(|c| if c.is_ascii_alphanumeric() || "_.-".contains(c) { c } else { '_' }).collect()
}

static INFOS: Mutex<Option<HashMap<String, Option<Arc<RefInfo>>>>> = Mutex::new(None);
static POSES: Mutex<Option<HashMap<String, Option<Arc<PoseData>>>>> = Mutex::new(None);

pub fn info(base: &str) -> Option<Arc<RefInfo>> {
    let name = short(base);
    if name.is_empty() {
        return None;
    }
    let mut g = INFOS.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    m.entry(name.clone())
        .or_insert_with(|| {
            let text = std::fs::read_to_string(cache_dir().join(format!("{name}.json"))).ok()?;
            serde_json::from_str::<RefInfo>(&text).ok().map(Arc::new)
        })
        .clone()
}

pub fn pose(name: &str) -> Option<Arc<PoseData>> {
    let name = short(name);
    if name.is_empty() {
        return None;
    }
    let mut g = POSES.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    m.entry(name.clone())
        .or_insert_with(|| {
            let text = std::fs::read_to_string(cache_dir().join("poses").join(format!("{name}.json"))).ok()?;
            serde_json::from_str::<PoseData>(&text).ok().filter(|p| p.pos.len() >= 26 && p.rot.len() >= 26).map(Arc::new)
        })
        .clone()
}

/// Every hand pose name in the game (written by the extractor's --list-poses).
pub fn pose_names() -> Arc<Vec<String>> {
    static NAMES: Mutex<Option<(Option<std::time::SystemTime>, Arc<Vec<String>>)>> = Mutex::new(None);
    let f = cache_dir().join("pose_names.json");
    let stamp = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
    let mut g = NAMES.lock().unwrap();
    if let Some((s, l)) = g.as_ref() {
        if *s == stamp {
            return l.clone();
        }
    }
    let l: Arc<Vec<String>> = Arc::new(std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default());
    *g = Some((stamp, l.clone()));
    l
}

/// The game's sosig body (tools/game_reference.py --body): its mesh at rest (root at the feet) and its links.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct BodyInfo {
    pub model: String,
    /// legs_lower, legs_upper, torso, head: where a worn piece's origin sits (meters, glTF axes).
    pub links: HashMap<String, Xf>,
}

static BODY: Mutex<Option<Option<Arc<BodyInfo>>>> = Mutex::new(None);

/// The sosig body from the cache, if it has been read from the game files.
pub fn body() -> Option<Arc<BodyInfo>> {
    BODY.lock()
        .unwrap()
        .get_or_insert_with(|| {
            let text = std::fs::read_to_string(cache_dir().join("sosig_body.json")).ok()?;
            serde_json::from_str::<BodyInfo>(&text).ok().filter(|b| !b.model.is_empty() && !b.model.contains(['/', '\\'])).map(Arc::new)
        })
        .clone()
}

/// Reads the body from the game files once per session if it isn't cached yet.
pub fn fetch_body_if_missing() {
    static TRIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if cache_dir().join("sosig_body.json").is_file() || matches!(fetch_state(), Fetch::Running(_)) || !std::path::Path::new(config().pack.trim()).is_file() {
        return;
    }
    if !TRIED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        fetch(Vec::new(), Vec::new()); // a fetch reads the body whenever it is missing
    }
}

/// The body see-through, placed so the link a worn piece rides on is at the map origin (map units: cm).
pub fn body_overlay(link: &str, alpha: f32, map: &Map, models: &mut ModelCache) -> Option<Arc<WorldMesh>> {
    let b = body()?;
    let at = -b.links.get(link).map(|x| Vec3::from(x.pos)).unwrap_or(Vec3::Y * 1.5) * 100.0;
    let file = cache_dir().join(&b.model);
    let key = format!("body|{}|{}|{:.2}", file.display(), link, alpha);
    cached(key, || reference_mesh(&file, at, Quat::IDENTITY, alpha, &map.textures, models))
}

fn forget_cached() {
    *BODY.lock().unwrap() = None;
    *INFOS.lock().unwrap() = None;
    *POSES.lock().unwrap() = None;
    MESHES.lock().unwrap().clear();
    crate::maker_ref::forget_gloves();
}

// ------------------------------------------------------------------ getting it from the game files

/// Where the extractor and the player's game pack are (cache_dir/config.json; this PC only).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// The player's own footlong.base.hdog (pulled from their headset).
    pub pack: String,
    /// The HdogViewer folder (its Python modules read the pack).
    pub viewer: String,
    /// tools/game_reference.py; empty = next to anvil.exe.
    pub script: String,
    /// "python" or a full path.
    pub python: String,
}

/// Settings on this PC, with the usual places filled in where they're empty: the game pack at
/// Desktop\game\obb\footlong.base.hdog, Python from its default install folder.
pub fn config() -> Config {
    let mut c: Config = std::fs::read_to_string(cache_dir().join("config.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    // empty, or the file was moved away since it was picked: look in the usual places again
    if c.pack.trim().is_empty() || !std::path::Path::new(c.pack.trim()).is_file() {
        if let Some(p) = default_pack() {
            c.pack = p;
        }
    }
    if c.python.trim().is_empty() {
        c.python = default_python();
    }
    c
}

/// footlong.base.hdog where the game was pulled to (Desktop\game\obb), if it's there.
pub fn default_pack() -> Option<String> {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
    [
        home.join("Desktop").join("game").join("obb").join("footlong.base.hdog"),
        // FootlongMods keeps a git-ignored copy of the game files here
        home.join("source").join("repos").join("FootlongMods").join("refs").join("game").join("obb").join("footlong.base.hdog"),
        local.join("Anvil").join("game").join("footlong.base.hdog"),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .map(|p| p.to_string_lossy().to_string())
}

/// The newest Python in its default per-user install folder, else "python" from PATH.
fn default_python() -> String {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
    let mut found: Vec<PathBuf> =
        std::fs::read_dir(local.join("Programs").join("Python")).map(|d| d.flatten().map(|e| e.path().join("python.exe")).filter(|p| p.is_file()).collect()).unwrap_or_default();
    found.sort();
    found.pop().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| "python".into())
}

/// True when the game reference is set up: the pack is there and the lists, poses and hands were read.
pub fn is_set_up() -> bool {
    let d = cache_dir();
    d.join("prefabs.json").is_file() && d.join("pose_names.json").is_file() && d.join("hands").join("hands.json").is_file()
}

pub fn save_config(c: &Config) -> Result<(), String> {
    std::fs::create_dir_all(cache_dir()).map_err(|e| e.to_string())?;
    crate::fsx::write_atomic(&cache_dir().join("config.json"), serde_json::to_string_pretty(c).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())
}

fn script_path(c: &Config) -> Option<PathBuf> {
    if !c.script.trim().is_empty() {
        return Some(PathBuf::from(c.script.trim()));
    }
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    [exe_dir.join("tools").join("game_reference.py"), exe_dir.join("game_reference.py")].into_iter().find(|p| p.is_file())
}

#[derive(Clone, Debug, Default)]
pub enum Fetch {
    #[default]
    Idle,
    Running(String),
    Done(String),
    Failed(String),
}

static FETCH: Mutex<Fetch> = Mutex::new(Fetch::Idle);
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn fetch_state() -> Fetch {
    FETCH.lock().unwrap().clone()
}

/// Reads `refs` (extref://...) and `poses` (names) from the player's game files in the background.
pub fn fetch(refs: Vec<String>, poses: Vec<String>) {
    fetch_all(refs, poses, Vec::new(), false)
}

/// Everything the makers need once: the item and pose lists, every hand pose and the game's gloves.
pub fn fetch_setup() {
    fetch_with(Vec::new(), Vec::new(), Vec::new(), true, true)
}

/// Runs the setup in the background once per session when it hasn't been done and the game pack is there.
pub fn ensure_setup() {
    static TRIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if is_set_up() || TRIED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let c = config();
    if !c.pack.trim().is_empty() && std::path::Path::new(c.pack.trim()).is_file() {
        fetch_setup();
    }
}

/// Like [`fetch`], with prefabs by key ("<container guid>/<name>") and, if `list`, the prefab list again.
pub fn fetch_all(refs: Vec<String>, poses: Vec<String>, prefabs: Vec<String>, list: bool) {
    fetch_with(refs, poses, prefabs, list, false)
}

fn fetch_with(refs: Vec<String>, poses: Vec<String>, prefabs: Vec<String>, list: bool, setup: bool) {
    if matches!(*FETCH.lock().unwrap(), Fetch::Running(_)) {
        return;
    }
    let c = config();
    let Some(script) = script_path(&c) else {
        *FETCH.lock().unwrap() = Fetch::Failed("Can't find tools/game_reference.py: set it under Game files.".into());
        return;
    };
    if c.pack.trim().is_empty() || !std::path::Path::new(c.pack.trim()).is_file() {
        *FETCH.lock().unwrap() = Fetch::Failed("Pick your game pack (footlong.base.hdog, in the game's obb folder) under Game files.".into());
        return;
    }
    let mut what = refs.iter().map(|r| short(r)).chain(poses.iter().cloned()).chain(prefabs.iter().map(|p| p.rsplit('/').next().unwrap_or(p).to_string())).collect::<Vec<_>>().join(", ");
    if setup {
        what = "the game's items, hand poses and gloves (first time: about a minute)".into();
    } else if what.is_empty() {
        what = "the list of game prefabs".into();
    }
    *FETCH.lock().unwrap() = Fetch::Running(what.clone());
    std::thread::spawn(move || {
        let python = if c.python.trim().is_empty() { "python".to_string() } else { c.python.trim().to_string() };
        let mut cmd = std::process::Command::new(python);
        cmd.arg("-I").arg(&script).arg("--pack").arg(c.pack.trim()).arg("--out").arg(cache_dir());
        // the reader modules ship next to the script; an HdogViewer folder is only needed for another copy
        if !c.viewer.trim().is_empty() && std::path::Path::new(c.viewer.trim()).join("hdogview").is_dir() {
            cmd.arg("--viewer").arg(c.viewer.trim());
        }
        if setup {
            cmd.arg("--setup");
        }
        for r in &refs {
            cmd.arg("--ref").arg(r);
        }
        for p in &poses {
            cmd.arg("--pose").arg(p);
        }
        for p in &prefabs {
            cmd.arg("--prefab").arg(p);
        }
        if list || !cache_dir().join("prefabs.json").is_file() {
            cmd.arg("--list-prefabs");
        }
        if !cache_dir().join("pose_names.json").is_file() {
            cmd.arg("--list-poses");
        }
        if !cache_dir().join("defs.json").is_file() {
            cmd.arg("--list-defs");
        }
        if !cache_dir().join("sosig_body.json").is_file() {
            cmd.arg("--body"); // the Wearable Maker's body
        }
        let out = crate::fsx::no_window(&mut cmd).stdin(std::process::Stdio::null()).output();
        let state = match out {
            Ok(o) if o.status.success() => Fetch::Done(format!("Got {what} from your game files")),
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                Fetch::Failed(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("the extractor failed").trim().to_string())
            }
            Err(e) => Fetch::Failed(format!("Couldn't run Python: {e}")),
        };
        forget_cached();
        *FETCH.lock().unwrap() = state;
    });
}

/// Fetches what the gun needs (base gun and magazine) once per session, if it isn't cached yet.
pub fn fetch_missing(spec: &GunSpec) {
    let mut want = Vec::new();
    let reference = prefs().reference;
    for r in [&spec.base, &spec.magazine_base, &reference] {
        if needs_fetch(r) {
            want.push(r.trim().to_string());
        }
    }
    let mut poses = Vec::new();
    for t in &spec.points {
        if let Some(p) = &t.pose {
            let b = p.base.trim();
            if !b.is_empty() && pose_names().iter().any(|n| n == b) && !cache_dir().join("poses").join(format!("{}.json", short(b))).is_file() {
                poses.push(b.to_string());
            }
        }
    }
    fetch_missing_refs(want, poses);
}

/// Fetches these items (extref://...) and poses if they aren't cached, each at most once per session.
pub fn fetch_missing_refs(mut want: Vec<String>, mut poses: Vec<String>) {
    want.retain(|r| needs_fetch(r));
    if matches!(fetch_state(), Fetch::Running(_)) {
        return;
    }
    let mut asked = ASKED.lock().unwrap();
    want.retain(|w| !asked.contains(w));
    poses.retain(|w| !asked.contains(w));
    if want.is_empty() && poses.is_empty() {
        return;
    }
    if !std::path::Path::new(config().pack.trim()).is_file() {
        return; // not set up: the panel says how
    }
    asked.extend(want.iter().cloned());
    asked.extend(poses.iter().cloned());
    drop(asked);
    fetch(want, poses);
}

// ------------------------------------------------------------------ hands

/// Parent of each of the 26 hand bones (OpenXR order). The wrist is relative to the grab point; the palm
/// is a fixed offset under the wrist (every game pose stores the same palm values).
pub fn bone_parent(i: usize) -> Option<usize> {
    match i {
        1 => None,
        0 => Some(1),
        2 | 6 | 11 | 16 | 21 => Some(1),
        _ => Some(i - 1),
    }
}

/// Joints each finger bends at (and how far, at full curl), as H3VR2Lib does it.
const BENDS: [&[(usize, f32)]; 5] =
    [&[(2, 10.0), (3, 25.0), (4, 25.0)], &[(7, 35.0), (8, 35.0), (9, 20.0)], &[(12, 35.0), (13, 35.0), (14, 20.0)], &[(17, 35.0), (18, 35.0), (19, 20.0)], &[(22, 35.0), (23, 35.0), (24, 20.0)]];
const TIPS: [usize; 5] = [5, 10, 15, 20, 25];

/// The hand's bones in the grab point's space (meters): forward kinematics, then each finger curled.
/// For a left hand this uses the game's left-hand pose; `true` back means there wasn't one, so the
/// right hand's bones came back and need mirroring.
pub fn hand_bones(p: &PoseData, curl: [f32; 5], left: bool) -> (Vec<(Vec3, Quat)>, bool) {
    let own_left = match (&p.left_pos, &p.left_rot) {
        (Some(lp), Some(lr)) if left && lp.len() >= 26 && lr.len() >= 26 => Some((lp, lr)),
        _ => None,
    };
    let (pos, rot) = own_left.unwrap_or((&p.pos, &p.rot));
    let mirror = left && own_left.is_none();
    let mut w: Vec<(Vec3, Quat)> = vec![(Vec3::ZERO, Quat::IDENTITY); 26];
    // the wrist first: everything else (the palm too) hangs under it
    for i in std::iter::once(1).chain(std::iter::once(0)).chain(2..26) {
        let lp = Vec3::from(pos[i]);
        let lq = Quat::from_array(rot[i]).normalize();
        let (pp, pq) = bone_parent(i).map(|j| w[j]).unwrap_or((Vec3::ZERO, Quat::IDENTITY));
        w[i] = (pp + pq * lp, pq * lq);
    }
    // palm normal: across the knuckles from the wrist, turned to the side the fingertips curl to
    let mut normal = (w[7].0 - w[1].0).cross(w[22].0 - w[1].0).normalize_or_zero();
    let tips = (w[10].0 + w[15].0 + w[20].0 + w[25].0) * 0.25;
    let knuckles = (w[7].0 + w[12].0 + w[17].0 + w[22].0) * 0.25;
    if (tips - knuckles).dot(normal) < 0.0 {
        normal = -normal;
    }
    for f in 0..5 {
        let c = curl[f].clamp(-1.0, 1.0);
        if c.abs() < 1e-3 {
            continue;
        }
        for &(j, deg) in BENDS[f] {
            let dir = w[j + 1].0 - w[j].0;
            let axis = dir.cross(normal);
            if axis.length_squared() < 1e-12 {
                continue;
            }
            let r = Quat::from_axis_angle(axis.normalize(), (c * deg).to_radians());
            let pivot = w[j].0;
            w[j].1 = r * w[j].1;
            for k in j + 1..=TIPS[f] {
                w[k].0 = pivot + r * (w[k].0 - pivot);
                w[k].1 = r * w[k].1;
            }
        }
    }
    (w, mirror)
}

/// Which of the base gun's grab points a grip point stands for.
pub fn base_grip<'a>(info: &'a RefInfo, p: Point) -> Option<&'a RefGrip> {
    let find = |keys: &[&str]| info.grips.iter().filter(|g| g.active).find(|g| keys.iter().any(|k| g.name.to_ascii_lowercase().contains(k)));
    match p {
        Point::GripMain => find(&["maingrip", "maingrab", "main"]),
        Point::GripSupport => find(&["offhand", "handguard", "fore", "pump", "support"]).or_else(|| find(&["magwell"])),
        Point::GripSlide => find(&["slidegrab_rearpalm", "slide", "charginghandle", "chargin", "bolt"]),
        _ => None,
    }
    .or_else(|| info.grips.iter().find(|g| g.active))
    .or_else(|| info.grips.first())
}

/// The pose a grip uses: its own bones, else the game's: its own "Start from" name, else the base gun's pose for that grip.
pub fn grip_pose(spec: &GunSpec, p: Point, hp: &HandPose) -> Option<Arc<PoseData>> {
    if let Some(c) = hp.custom.as_ref().filter(|c| c.valid()) {
        return Some(Arc::new(c.data()));
    }
    let b = hp.base.trim();
    if let Some(g) = donor_grab(b) {
        return pose(g.pose.as_deref()?);
    }
    if !b.is_empty() {
        return pose(b);
    }
    let info = info(&spec.base)?;
    if let Some(g) = hp.index.and_then(|i| info.grips.get(i as usize)) {
        return pose(g.pose.as_deref()?);
    }
    pose(base_grip(&info, p)?.pose.as_deref()?)
}

/// A pose borrowed from another game gun, "extref://footlong.base/<Item>#<grab point or pose name>" (H3VR2Lib): that
/// gun's grab, from the game reference (read that gun once).
pub fn donor_grab(spec: &str) -> Option<RefGrip> {
    let (item, name) = spec.strip_prefix("extref://")?.split_once('#')?;
    let info = info(&format!("extref://{item}"))?;
    let name = name.trim();
    info.grips.iter().find(|g| g.name == name).or_else(|| info.grips.iter().find(|g| g.pose.as_deref() == Some(name))).cloned()
}

/// How the game turns a grip: to the point's angle ("Turn the hand"), to a borrowed pose's own grab, else the base
/// gun's grab stays as the game has it; then a rake turns the hand about the palm (H3VR2Lib's RakeGrip).
pub fn game_grip_xf(spec: &GunSpec, p: Point, hp: &HandPose, at: Vec3, point_rot: Quat) -> (Vec3, Quat) {
    let q = |r: [f32; 4]| Quat::from_array(r).normalize();
    let rot = if hp.rotate {
        point_rot
    } else if let Some(d) = donor_grab(hp.base.trim()) {
        q(d.rot)
    } else {
        info(&spec.base)
            .and_then(|i| match hp.index {
                Some(n) => i.grips.get(n as usize).map(|g| q(g.rot)),
                None if matches!(p, Point::GripMain | Point::GripSupport | Point::GripSlide) => base_grip(&i, p).map(|g| q(g.rot)),
                None => None,
            })
            .unwrap_or(point_rot)
    };
    let (Some(rake), false, None) = (hp.rake, hp.rotate, &hp.custom) else { return (at, rot) };
    let Some(pose) = grip_pose(spec, p, hp) else { return (at, rot) };
    let (bones, _) = hand_bones(&pose, hp.curl, false);
    let (palm, axis) = (at + rot * (bones[0].0 * 100.0), rot * (bones[7].0 - bones[22].0));
    if axis.length_squared() < 1e-12 {
        return (at, rot);
    }
    let have = axis.z.atan2(axis.y).to_degrees();
    let turn = (rake - have + 540.0).rem_euclid(360.0) - 180.0;
    let r = Quat::from_rotation_x(turn.to_radians());
    (palm + r * (at - palm), r * rot)
}

/// The angle (degrees from vertical, top toward the muzzle +) a pose's hand holds a grip at, turned as `rot`.
pub fn pose_rake(pose: &PoseData, curl: [f32; 5], rot: Quat) -> f32 {
    let (bones, _) = hand_bones(pose, curl, false);
    let a = rot * (bones[7].0 - bones[22].0);
    a.z.atan2(a.y).to_degrees()
}

/// Which hand to show on a grip both hands can hold: 0 = the usual one, 1 = right, 2 = left.
static SIDE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn show_side(left: Option<bool>) {
    SIDE.store(left.map_or(0, |l| 1 + l as u8), std::sync::atomic::Ordering::Relaxed);
}

/// The hand that shows on a grip: the only one that can hold it, the one picked, else the usual one.
pub fn side_shown(hand: &str, usual_left: bool) -> bool {
    match (hand, SIDE.load(std::sync::atomic::Ordering::Relaxed)) {
        ("left", _) => true,
        ("right", _) => false,
        (_, 0) => usual_left,
        (_, s) => s == 2,
    }
}

pub fn shows_left(p: Point, hp: &HandPose) -> bool {
    side_shown(&hp.hand, p != Point::GripMain)
}

/// The base gun's or item's own model from the player's game files, where the game has it.
pub fn base_model(map: &Map, models: &mut ModelCache) -> Option<Arc<WorldMesh>> {
    let base = map.gun.as_ref().map(|g| g.base.clone()).or_else(|| map.item.as_ref().map(|i| i.base.clone()))?;
    let file = cache_dir().join(&info(&base)?.model);
    reference_mesh(&file, Vec3::ZERO, Quat::IDENTITY, 1.0, &map.textures, models).map(Arc::new)
}

/// A hand mesh (cm, map space) for a grip at `at`/`rot`: bones as six-sided tubes, a palm plate.
/// `left` mirrors a right hand's bones into a left hand.
pub fn hand_mesh(bones: &[(Vec3, Quat)], at: Vec3, rot: Quat, left: bool) -> (Vec<Vec3>, Vec<Vec<u32>>) {
    let place = |v: Vec3| {
        let v = if left { Vec3::new(-v.x, v.y, v.z) } else { v };
        at + rot * (v * 100.0)
    };
    let p: Vec<Vec3> = bones.iter().map(|b| place(b.0)).collect();
    let mut verts: Vec<Vec3> = Vec::new();
    let mut faces: Vec<Vec<u32>> = Vec::new();
    let mut tube = |a: Vec3, b: Vec3, ra: f32, rb: f32| {
        let d = b - a;
        if d.length_squared() < 1e-6 {
            return;
        }
        let n = d.normalize();
        let u = n.any_orthonormal_vector();
        let v = n.cross(u);
        let base = verts.len() as u32;
        for k in 0..6 {
            let t = k as f32 / 6.0 * std::f32::consts::TAU;
            let o = u * t.cos() + v * t.sin();
            verts.push(a + o * ra);
            verts.push(b + o * rb);
        }
        verts.push(a - n * ra * 0.6);
        verts.push(b + n * rb * 0.8);
        let (ca, cb) = (base + 12, base + 13);
        for k in 0..6u32 {
            let k2 = (k + 1) % 6;
            let (a0, b0, a1, b1) = (base + k * 2, base + k * 2 + 1, base + k2 * 2, base + k2 * 2 + 1);
            faces.push(vec![a0, a1, b1, b0]);
            faces.push(vec![ca, a1, a0]);
            faces.push(vec![cb, b0, b1]);
        }
    };
    // fingers: thumb thicker, tips thinner
    for (f, (root, tip)) in [(2usize, 5usize), (6, 10), (11, 15), (16, 20), (21, 25)].into_iter().enumerate() {
        let r0 = if f == 0 {
            1.0
        } else if f == 4 {
            0.72
        } else {
            0.85
        };
        for i in root..=tip {
            if let Some(j) = bone_parent(i) {
                if j == 1 && f != 0 {
                    continue; // metacarpals are inside the palm plate
                }
                let t0 = (i - root) as f32 / (tip - root + 1) as f32;
                let t1 = t0 + 1.0 / (tip - root + 1) as f32;
                tube(p[j], p[i], r0 * (1.0 - 0.35 * t0), r0 * (1.0 - 0.35 * t1));
            }
        }
    }
    // palm plate: wrist to the four knuckles, 2 cm thick
    let normal = (p[7] - p[1]).cross(p[22] - p[1]).normalize_or_zero() * if left { -1.0 } else { 1.0 };
    // the wrist is as wide as half the knuckles, so the palm isn't a point at the wrist
    let across = (p[7] - p[22]) * 0.25;
    let ring = [p[1] + across, p[7], p[12], p[17], p[22], p[1] - across];
    let base = verts.len() as u32;
    for q in ring {
        verts.push(q + normal * 1.0);
        verts.push(q - normal * 1.0);
    }
    let n = ring.len() as u32;
    faces.push((0..n).map(|k| base + k * 2).collect());
    faces.push((0..n).rev().map(|k| base + k * 2 + 1).collect());
    for k in 0..n {
        let k2 = (k + 1) % n;
        faces.push(vec![base + k * 2, base + k * 2 + 1, base + k2 * 2 + 1, base + k2 * 2]);
    }
    if left {
        for f in &mut faces {
            f.reverse();
        }
    }
    (verts, faces)
}

// ------------------------------------------------------------------ overlays

static MESHES: Mutex<Vec<(String, Arc<WorldMesh>)>> = Mutex::new(Vec::new());

fn cached(key: String, make: impl FnOnce() -> Option<WorldMesh>) -> Option<Arc<WorldMesh>> {
    {
        let m = MESHES.lock().unwrap();
        if let Some((_, w)) = m.iter().find(|(k, _)| *k == key) {
            return Some(w.clone());
        }
    }
    let w = Arc::new(overlay(make()?));
    let mut m = MESHES.lock().unwrap();
    m.push((key, w.clone()));
    if m.len() > 48 {
        m.remove(0);
    }
    Some(w)
}

/// Gives a view-only mesh its own overlay id (unique for the run, so cached ones can be reused as they are).
fn overlay(mut wm: WorldMesh) -> WorldMesh {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    wm.id = OVERLAY_ID + NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    wm.solid = false;
    wm.cast_shadow = false;
    wm
}

fn xf_key(p: Vec3, q: Quat) -> String {
    format!("{:.3},{:.3},{:.3},{:.4},{:.4},{:.4},{:.4}", p.x, p.y, p.z, q.x, q.y, q.z, q.w)
}

/// The reference gun / magazine as a see-through prop in gun space.
fn reference_mesh(file: &std::path::Path, at: Vec3, rot: Quat, alpha: f32, textures: &[TextureDef], models: &mut ModelCache) -> Option<WorldMesh> {
    if !file.is_file() {
        return None;
    }
    let model = file.to_string_lossy().to_string();
    let mut o = Object::new(Kind::Prop { model, scale: Vec3::splat(100.0), roblox_mesh_id: String::new() }, at, [255, 255, 255], Material::SmoothPlastic);
    o.set_rotation(rot);
    o.transparency = 1.0 - alpha.clamp(0.05, 1.0);
    o.collide = false;
    Some(world_mesh(&o, textures, models))
}

/// A part's pose between rest and moved (t 0..1): `Rest * lerp(Rest^-1 * Moved) * Rest^-1 * part`.
pub fn between(rest: (Vec3, Quat), moved: (Vec3, Quat), t: f32, part: (Vec3, Quat)) -> (Vec3, Quat) {
    let (rp, rq) = rest;
    let rinv = rq.inverse();
    let dp = rinv * (moved.0 - rp);
    let dq = rinv * moved.1;
    let (tp, tq) = (dp * t, Quat::IDENTITY.slerp(dq, t));
    // part in rest-local space, moved by the delta, back to the gun
    let lp = rinv * (part.0 - rp);
    let lq = rinv * part.1;
    let np = tp + tq * lp;
    let nq = tq * lq;
    (rp + rq * np, (rq * nq).normalize())
}

/// A posed hand at a grip (cm, map space): the game's own glove skinned to the pose when the
/// gloves were read from the game files, else a stick hand.
#[allow(clippy::too_many_arguments)]
pub fn hand_overlay(pose: &PoseData, hp: &HandPose, left: bool, at: Vec3, rot: Quat, tag: &str, pr: &ViewPrefs, map: &Map, models: &mut ModelCache) -> Option<Arc<WorldMesh>> {
    let glove = crate::maker_ref::glove_for(&pr.glove, left && has_own_left(pose));
    let key = format!("hand|{}|{}|{:?}|{}|{}|{}", pose.name, xf_key(at, rot), hp.curl, left, tag, glove.as_ref().map(|g| g.file.as_str()).unwrap_or("-"));
    let color = if tag == "grip_main" {
        [236, 178, 140]
    } else if tag == "grip_support" {
        [140, 190, 236]
    } else {
        [150, 220, 150]
    };
    cached(key, || {
        let (mut bones, mirror) = hand_bones(pose, hp.curl, left);
        let (verts, faces, color) = match &glove {
            Some(g) => {
                g.fix_palm(&mut bones);
                let (v, f) = g.skin(&bones, at, rot, mirror);
                (v, f, g.color)
            }
            None => {
                let (v, f) = hand_mesh(&bones, at, rot, mirror);
                (v, f, color)
            }
        };
        let mut h = Object::new(Kind::Mesh { verts, faces }, Vec3::ZERO, color, Material::SmoothPlastic);
        h.transparency = 0.08;
        h.collide = false;
        Some(world_mesh(&h, &map.textures, models))
    })
}

fn has_own_left(p: &PoseData) -> bool {
    matches!((&p.left_pos, &p.left_rot), (Some(a), Some(b)) if a.len() >= 26 && b.len() >= 26)
}

/// Every overlay mesh for a gun map (empty if the map isn't a gun).
/// Hands show only on selected grip points.
pub fn overlays(map: &Map, models: &mut ModelCache, selection: &[u64]) -> Vec<Arc<WorldMesh>> {
    let Some(spec) = map.gun.as_ref() else { return Vec::new() };
    let pr = prefs();
    let mut out = Vec::new();
    // the base gun (or the picked reference), where the game has it (the gun's origin is the base gun's)
    if pr.show_gun {
        if let Some(info) = info(pr.reference_or(&spec.base)) {
            let file = cache_dir().join(&info.model);
            let key = format!("gun|{}|{:.2}", file.display(), pr.gun_alpha);
            if let Some(w) = cached(key, || reference_mesh(&file, Vec3::ZERO, Quat::IDENTITY, pr.gun_alpha, &map.textures, models)) {
                out.push(w);
            }
        }
    }
    // the base magazine at your seated point (turned as the base gun's magazine well has it)
    if pr.show_mag {
        if let (Some(mi), Some(seat)) = (info(&spec.magazine_base), spec.point_object(map, Point::MagSeated).and_then(|id| map.get(id))) {
            let rot = info(&spec.base).and_then(|g| g.magwell.as_ref().map(|m| Quat::from_array(m.rot).normalize())).unwrap_or_else(|| seat.rotation());
            let file = cache_dir().join(&mi.model);
            let key = format!("mag|{}|{}|{:.2}", file.display(), xf_key(seat.pos, rot), pr.gun_alpha);
            if let Some(w) = cached(key, || reference_mesh(&file, seat.pos, rot, pr.gun_alpha, &map.textures, models)) {
                out.push(w);
            }
        }
    }
    // hands on the grip points
    if pr.show_hands {
        // the front end of a handguard shows the support hand as it holds there
        let support = spec.points.iter().find(|t| t.point == Point::GripSupport);
        for (t, at) in spec.points.iter().filter(|t| selection.contains(&t.object)).filter_map(|t| {
            if t.point == Point::SupportEnd {
                support.map(|s| (s, t.object))
            } else {
                t.point.is_grip().then_some((t, t.object))
            }
        }) {
            let Some(o) = map.get(t.object).filter(|o| !o.hidden) else { continue };
            let Some(at_pos) = map.get(at).map(|o| o.pos) else { continue };
            let hp = t.pose.clone().unwrap_or_default();
            // a pose hovered in the pose menu shows on the selected grip as a preview
            let hovered = crate::maker_ref::hover_pose().and_then(|n| pose(&n));
            let Some(pose) = hovered.or_else(|| grip_pose(spec, t.point, &hp)) else { continue };
            if hp.off {
                continue;
            }
            let left = shows_left(t.point, &hp);
            let (at, rot) = game_grip_xf(spec, t.point, &hp, at_pos, o.rotation());
            if let Some(w) = hand_overlay(&pose, &hp, left, at, rot, t.point.key(), &pr, map, models) {
                out.push(w);
            }
        }
    }
    // ghosts of moving parts part-way to their other end
    for (role, t) in pr.preview.iter().filter(|(_, t)| **t > 0.001) {
        let Some((a, b)) = role.motion() else { continue };
        let (Some(ra), Some(rb)) = (spec.point_object(map, a).and_then(|i| map.get(i)), spec.point_object(map, b).and_then(|i| map.get(i))) else { continue };
        for p in spec.parts.iter().filter(|p| p.role == *role) {
            let Some(o) = map.get(p.object).filter(|o| !o.hidden) else { continue };
            let (np, nq) = between((ra.pos, ra.rotation()), (rb.pos, rb.rotation()), *t, (o.pos, o.rotation()));
            let mut g = o.clone();
            g.pos = np;
            g.set_rotation(nq);
            g.transparency = 0.45;
            g.collide = false;
            let w = world_mesh(&g, &map.textures, models);
            out.push(Arc::new(overlay(w)));
        }
    }
    out
}

/// Moves the gun so its main grip is where the base gun's is, and puts the grips and the seated
/// magazine where the game has them.
pub fn fit_to_game(map: &mut crate::map::Map) -> Result<String, String> {
    let mut spec: GunSpec = map.gun.clone().ok_or("not a gun")?;
    let info = info(&spec.base).ok_or("Get the game reference first")?;
    let main = base_grip(&info, Point::GripMain).ok_or("the game gun has no grab points")?;
    let mp = Vec3::from(main.pos) * 100.0;
    // 1. everything, so the main grips meet
    let shift = match spec.point_object(map, Point::GripMain).and_then(|id| map.get(id)) {
        Some(o) => mp - o.pos,
        None => Vec3::ZERO,
    };
    let ids: Vec<u64> = spec.parts.iter().map(|p| p.object).chain(spec.points.iter().map(|p| p.object)).collect();
    for id in &ids {
        if let Some(o) = map.get_mut(*id) {
            o.pos += shift;
        }
    }
    for r in &mut spec.rest {
        r.pos = (Vec3::from(r.pos) + shift).to_array();
    }
    // 2. the grips where the game's are
    for p in [Point::GripMain, Point::GripSupport, Point::GripSlide] {
        let Some(g) = base_grip(&info, p) else { continue };
        let (gp, gq) = (Vec3::from(g.pos) * 100.0, glam::Quat::from_array(g.rot).normalize());
        match spec.point_object(map, p) {
            Some(id) => {
                if let Some(o) = map.get_mut(id) {
                    o.pos = gp;
                    o.set_rotation(gq);
                }
            }
            None => {
                crate::gun_maker::add_point(map, &mut spec, p, gp, gq);
            }
        }
    }
    // 3. the magazine (pieces and points together) so it's seated in the game's magazine well
    if let (Some(mw), Some(seat)) = (&info.magwell, spec.point_object(map, Point::MagSeated).and_then(|id| map.get(id)).map(|o| o.pos)) {
        let d = Vec3::from(mw.pos) * 100.0 - seat;
        for id in spec.group(map, Role::Magazine) {
            if let Some(o) = map.get_mut(id) {
                o.pos += d;
            }
        }
        spec.snapshot_rest(map, Role::Magazine);
    }
    for r in Role::ALL.into_iter().filter(|r| r.motion().is_some()) {
        if r != Role::Magazine {
            spec.snapshot_rest(map, r);
        }
    }
    map.gun = Some(spec);
    Ok(format!("Lined up with the game's {}: grips and magazine are where the game has them.", info.name))
}

/// One point the game has: where it goes (map units: cm, glTF axes) and, for a grip, the game's hand pose.
#[derive(Clone, Debug)]
pub struct LayoutPoint {
    pub point: Point,
    pub pos: Vec3,
    pub rot: Quat,
    pub pose: Option<String>,
}

/// Every point the game's prefab has, read from its own components (grab points, barrel muzzle, chamber /
/// ejection, magazine well, slide or bolt travel, trigger, hammer, selector, catches, sling, mounts). Pure:
/// nothing is estimated, a point the prefab doesn't have is left out. `with_mounts`: copy the rails / threads
/// (only right for the base gun itself, since mount_N is numbered by its own mounts).
pub fn layout_points(info: &RefInfo, with_mounts: bool) -> Vec<LayoutPoint> {
    let m = |p: [f32; 3]| Vec3::from(p) * 100.0;
    let q = |r: [f32; 4]| Quat::from_array(r).normalize();
    let mut out: Vec<LayoutPoint> = Vec::new();
    let mut put = |point: Point, pos: Vec3, rot: Quat, pose: Option<String>| {
        if !out.iter().any(|l| l.point == point) {
            out.push(LayoutPoint { point, pos, rot, pose });
        }
    };
    let main = base_grip(info, Point::GripMain);
    for p in [Point::GripMain, Point::GripSupport, Point::GripSlide] {
        let Some(g) = base_grip(info, p) else { continue };
        if p != Point::GripMain && main.is_some_and(|mg| std::ptr::eq(g, mg)) {
            continue; // no grab point of that kind: base_grip fell back to the main one
        }
        put(p, m(g.pos), q(g.rot), g.pose.clone());
    }
    let pt = |k: &str| info.points.get(k).map(|x| (m(x.pos), q(x.rot)));
    let mut add = |point: Point, k: &str| {
        if let Some((pos, rot)) = pt(k) {
            put(point, pos, rot, None);
        }
    };
    add(Point::Muzzle, "muzzle");
    add(Point::EjectPort, "eject");
    add(Point::StockEnd, "stock");
    add(Point::Sling, "sling");
    // the slide of a pistol is its own handle; a rifle's bolt carrier is worked by the charging handle
    if info.slide_is_handle {
        add(Point::SlideRest, "slide_rest");
        add(Point::SlideBack, "slide_back");
    } else {
        add(Point::BoltRest, "bolt_carrier_rest");
        add(Point::BoltBack, "bolt_carrier_back");
        add(Point::BoltRest, "slide_rest");
        add(Point::BoltBack, "slide_back");
    }
    add(Point::TriggerRest, "trigger_rest");
    add(Point::TriggerPulled, "trigger_moved");
    add(Point::HammerRest, "hammer_rest");
    add(Point::HammerCocked, "hammer_moved");
    add(Point::SelectorSafe, "selector_first");
    add(Point::SelectorAuto, "selector_last");
    add(Point::SafetyOff, "safety");
    add(Point::MagRelease, "mag_release");
    add(Point::BoltCatch, "bolt_catch");
    add(Point::AttachPoint, "attach_point");
    if !info.points.contains_key("eject") {
        if let Some((pos, _)) = pt("chamber") {
            // no ejection transform: the chamber, casings leaving to the right (glTF -X is the gun's right)
            put(Point::EjectPort, pos, Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2), None);
        }
    }
    if let Some(mw) = &info.magwell {
        let seat = m(mw.pos);
        let dir = Vec3::from(mw.dir).normalize_or(Vec3::Y);
        let dist = if mw.distance > 0.0 { mw.distance * 100.0 } else { 6.0 };
        put(Point::MagSeated, seat, q(mw.rot), None);
        put(Point::MagStart, seat - dir * dist, q(mw.rot), None);
        put(Point::MagEject, seat - dir * (dist + 10.0), q(mw.rot), None);
    }
    if let Some(c) = info.charging.as_ref().filter(|c| !info.slide_is_handle && (Vec3::from(c.back) - Vec3::from(c.pos)).length() > 1e-4) {
        // a rifle's charging handle (a pistol's slide is its own handle: its travel is the slide's)
        put(Point::ChargingRest, m(c.pos), q(c.rot), None);
        put(Point::ChargingBack, m(c.back), q(c.rot), None);
    }
    if with_mounts {
        for (mt, p) in info.mounts.iter().zip(Point::MOUNTS) {
            put(p, m(mt.pos), q(mt.rot), None);
        }
    }
    out
}

/// "Start from this gun's layout": puts (or adds) every point the reference gun has where the game has it
/// (see [`layout_points`]). Your parts don't move. Returns what was placed.
pub fn start_from_layout(map: &mut crate::map::Map) -> Result<String, String> {
    let mut spec: GunSpec = map.gun.clone().ok_or("not a gun")?;
    let pr = prefs();
    let reference = pr.reference_or(&spec.base).to_string();
    let info = info(&reference).ok_or("Load that gun from your game files first")?;
    let same_as_base = short(&reference) == short(&spec.base);
    let pts = layout_points(&info, same_as_base);
    for l in &pts {
        match spec.point_object(map, l.point) {
            Some(id) => {
                if let Some(o) = map.get_mut(id) {
                    o.pos = l.pos;
                    o.set_rotation(l.rot);
                }
            }
            None => {
                crate::gun_maker::add_point(map, &mut spec, l.point, l.pos, l.rot);
            }
        }
        if let (Some(pose), Some(id)) = (l.pose.clone(), spec.point_object(map, l.point)) {
            if let Some(t) = spec.points.iter_mut().find(|t| t.object == id) {
                let hp = t.pose.get_or_insert_with(HandPose::default);
                // the base gun's own pose needs no name; another gun's is used by name
                hp.base = if same_as_base { String::new() } else { pose };
            }
        }
    }
    spec.layout_pending = false;
    let n = pts.len();
    map.gun = Some(spec);
    let note = if !same_as_base && !info.mounts.is_empty() { " Rails are numbered by the base gun's mounts, so they weren't copied from a different gun." } else { "" };
    Ok(format!("Started from the game's {} layout: {n} points placed where the game has them (your parts didn't move; Ctrl+Z undoes it).{note}", info.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn straight_pose() -> PoseData {
        // a flat hand: wrist at the origin, fingers along +Z, palm facing -Y
        let mut pos = vec![[0.0; 3]; 26];
        let rot = vec![[0.0, 0.0, 0.0, 1.0]; 26];
        for (root, x) in [(2usize, 0.03f32), (6, 0.02), (11, 0.0), (16, -0.02), (21, -0.035)] {
            pos[root] = [x, 0.0, 0.02];
            for k in root + 1..root + 5 {
                if k <= 25 {
                    pos[k] = [0.0, 0.0, 0.03];
                }
            }
        }
        pos[5] = [0.0, 0.0, 0.03];
        PoseData { name: "flat".into(), pos, rot, left_pos: None, left_rot: None }
    }

    #[test]
    fn hand_bones_chain_from_the_wrist() {
        let (b, mirror) = hand_bones(&straight_pose(), [0.0; 5], false);
        assert!(!mirror);
        assert!((b[10].0 - Vec3::new(0.02, 0.0, 0.02 + 0.12)).length() < 1e-4, "{:?}", b[10].0);
    }

    #[test]
    fn curling_bends_fingers_but_keeps_their_length() {
        let p = straight_pose();
        let open = hand_bones(&p, [0.0; 5], false).0;
        let fist = hand_bones(&p, [1.0; 5], false).0;
        assert!(hand_bones(&p, [0.0; 5], true).1, "no left pose: mirror the right");
        let len = |b: &[(Vec3, Quat)]| (7..10).map(|i| (b[i + 1].0 - b[i].0).length()).sum::<f32>();
        assert!((len(&open) - len(&fist)).abs() < 1e-4);
        assert!((fist[10].0 - open[10].0).length() > 0.02, "the index tip moved");
        assert_eq!(open[1].0, fist[1].0, "the wrist stays");
    }

    #[test]
    fn between_ends_at_rest_and_moved() {
        let rest = (Vec3::new(0.0, 2.0, 1.0), Quat::IDENTITY);
        let moved = (Vec3::new(0.0, 2.0, 1.0), Quat::from_rotation_x(-0.35));
        let part = (Vec3::new(0.0, 1.0, 1.0), Quat::IDENTITY);
        let a = between(rest, moved, 0.0, part);
        let b = between(rest, moved, 1.0, part);
        assert!((a.0 - part.0).length() < 1e-5);
        assert!((b.0 - (rest.0 + Quat::from_rotation_x(-0.35) * (part.0 - rest.0))).length() < 1e-5);
    }

    /// The game's own G17 and M4 (from this PC's cache, read from the player's game files) with every point
    /// the Gun Maker puts on them, checked to sit on the mesh and rendered to look at.
    /// `cargo test --release render_game_guns -- --ignored --nocapture`; pictures go to %TEMP%\anvil_gm_*.png.
    #[test]
    #[ignore]
    fn render_game_guns() {
        use crate::view3d::{Camera, RenderOpts, Renderer};
        for (base, tag) in [("extref://footlong.base/G17Gen3", "g17"), ("extref://footlong.base/M4A1", "m4")] {
            let Some(inf) = info(base).filter(|i| i.format >= INFO_FORMAT) else {
                println!("{base}: not in the cache (format 2); read it first");
                continue;
            };
            let mut map = crate::gun_maker::new_gun(base, "gun", false);
            if map.gun.as_ref().unwrap().layout_pending {
                start_from_layout(&mut map).unwrap();
            }
            let spec = map.gun.clone().unwrap();
            let b = inf.bounds.clone().expect("bounds");
            let (c, h) = (Vec3::from(b.center) * 100.0, Vec3::from(b.size) * 50.0 + Vec3::splat(0.6));
            for t in &spec.points {
                let o = map.get(t.object).unwrap();
                let d = (o.pos - c).abs();
                let inside = d.x <= h.x && d.y <= h.y && d.z <= h.z;
                println!("{tag} {:<14} {:>7.2} {:>7.2} {:>7.2} {}", t.point.key(), o.pos.x, o.pos.y, o.pos.z, if inside { "" } else { "OUTSIDE" });
                assert!(inside || matches!(t.point, Point::MagStart | Point::MagEject | Point::ChargingBack), "{tag}: {} is off the mesh", t.point.key());
            }
            let mut models = ModelCache::default();
            let mut scene = crate::mesh::build_scene(&map, &mut models);
            let grips: Vec<u64> = spec.points.iter().filter(|t| t.point.is_grip()).map(|t| t.object).collect();
            scene.extend(overlays(&map, &mut models, &grips));
            let mut tex = crate::texture::TexCache::default();
            let len = b.size[2] * 100.0;
            let at = c;
            for (name, eye) in [("side", at + Vec3::new(-len * 1.6, 0.0, 0.0)), ("3q", at + Vec3::new(-len * 0.9, len * 0.5, len * 0.9))] {
                let ctx = eframe::egui::Context::default();
                let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(1000.0, 650.0));
                let cam = Camera::looking_at(eye, at);
                let lighting = crate::lighting::preset(2, crate::lighting::sun_dir(40.0, 50.0), false, 1000.0, true);
                let opts = RenderOpts { fov: 50.0, grid: 1.0, plane_y: -60.0, show_grid: false, outlines: false, bg: [140, 170, 210], scale: 1.0, filter: true, lighting };
                let mut rr = Renderer::default();
                rr.render(&ctx, rect, &cam, &opts, &scene, &[], &std::collections::HashMap::new(), &mut tex);
                let (pw, ph, _) = rr.pixels();
                let px = rr.finished_pixels(None);
                let img = image::RgbaImage::from_raw(pw as u32, ph as u32, px).unwrap();
                img.save(std::env::temp_dir().join(format!("anvil_gm_{tag}_{name}.png"))).unwrap();
            }
        }
    }

    #[test]
    fn overlay_ids_are_not_map_ids() {
        assert!(is_overlay(OVERLAY_ID + 3));
        assert!(!is_overlay(12345));
    }
}

/// Game data as the extractor writes it, from the player's own G17 (positions copied from a real extraction,
/// metres, glTF axes) so tests run without the game files.
#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;

    pub fn g17() -> RefInfo {
        let x = |p: [f32; 3]| serde_json::json!({ "pos": p, "rot": [0.0, 0.0, 0.0, 1.0] });
        serde_json::from_value(serde_json::json!({
            "name": "G17Gen3", "model": "G17Gen3.glb", "format": 2, "firearm": true, "slide_is_handle": true, "bolt_travel": 0.04675,
            "grips": [
                { "name": "_MainGrip", "path": "_MainGrip", "pos": [0.0, -0.0586, 0.0365], "rot": [0.2079, 0.0, 0.0, 0.9781], "pose": "GFullSize_MainGrip" },
                { "name": "_OffhandGrip", "path": "_OffhandGrip", "pos": [0.0, -0.0586, 0.0365], "rot": [0.2079, 0.0, 0.0, 0.9781], "pose": "GFullSize_Offhand" },
                { "name": "_SlideGrab_RearPalm", "path": "_SlideGrab_RearPalm", "pos": [0.0, 0.0108, 0.0446], "rot": [0.0, 0.0, 0.0, 1.0], "pose": "GPistol_Slide_RearPalm" },
                { "name": "_Hidden", "path": "_Hidden", "pos": [0.0, 0.5, 0.5], "rot": [0.0, 0.0, 0.0, 1.0], "active": false }
            ],
            "points": {
                "muzzle": x([0.0, 0.0115, 0.18]), "chamber": x([0.0, 0.0115, 0.072]), "eject": x([0.0, 0.0115, 0.072]),
                "slide_rest": x([0.0, 0.0108, 0.072]), "slide_back": x([0.0, 0.0108, 0.0252]),
                "trigger_rest": x([0.0, -0.0113, 0.0825]), "trigger_moved": { "pos": [0.0, -0.0113, 0.0825], "rot": [-0.17, 0.0, 0.0, 0.985] },
                "hammer_rest": x([0.0, 0.0105, 0.0208]), "hammer_moved": x([0.0, 0.0105, 0.006]),
                "safety": x([0.0, -0.0278, 0.0805]), "mag_release": x([0.0, -0.0113, 0.0825]), "bolt_catch": x([0.0, -0.0113, 0.0825])
            },
            "magwell": { "pos": [0.0, -0.0252, 0.0436], "rot": [0.1564, 0.0, 0.0, 0.9877], "dir": [0.0, 0.951, 0.309], "distance": 0.112 },
            "mounts": [
                { "name": "_RailMount", "pos": [0.0, -0.0127, 0.162], "rot": [0.0, 0.0, 0.0, 1.0], "type": "extref://footlong.base/MountType_GPistolRail" },
                { "name": "_MuzzleMount", "pos": [0.0, 0.0115, 0.186], "rot": [0.0, 0.0, 0.0, 1.0], "type": "extref://footlong.base/MuzzleThreaded_Narrow", "shape": 2 }
            ],
            "charging": { "pos": [0.0, 0.01075, 0.072], "rot": [0.0, 0.0, 0.0, 1.0], "back": [0.0, 0.01075, 0.072] },
            "bounds": { "center": [0.0, -0.0385, 0.085], "size": [0.032, 0.129, 0.202] },
            "renderers": [
                { "path": "G17Gen3_Frame", "name": "G17Gen3_Frame", "slots": [{ "material": "G17Gen3", "texture": "G17Gen3_tex/G17Gen3_BC.png" }] },
                { "path": "G17Gen3_Slide", "name": "G17Gen3_Slide", "slots": [{ "material": "G17Gen3", "texture": "G17Gen3_tex/G17Gen3_BC.png" }] }
            ],
            "settings": {
                "class": "SelfLoadingFirearm", "rounds": ["extref://footlong.base/RoundType_9x19mmParabellum"], "barrelLength": 114.0, "spring": 556.5,
                "magazines": ["extref://footlong.base/RC_Magazine_GPistol_9mm_FullSize"], "audio": { "shot": "extref://footlong.base/Audio_GunShot_GPistol9mm" }
            }
        }))
        .unwrap()
    }

    /// The same gun as a rifle: a bolt carrier worked by a charging handle.
    pub fn rifle() -> RefInfo {
        let mut i = g17();
        i.slide_is_handle = false;
        i.charging = Some(Charging { pos: [0.0, 0.03, -0.165], rot: [0.0, 0.0, 0.0, 1.0], back: [0.0, 0.03, -0.25] });
        i
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    fn at(pts: &[LayoutPoint], p: Point) -> Option<Vec3> {
        pts.iter().find(|l| l.point == p).map(|l| l.pos)
    }

    #[test]
    fn points_come_from_the_prefab_in_cm() {
        let pts = layout_points(&fixtures::g17(), true);
        let near = |p: Point, want: [f32; 3]| {
            let got = at(&pts, p).unwrap_or_else(|| panic!("{p:?} missing"));
            assert!((got - Vec3::from(want)).length() < 0.01, "{p:?} at {got:?}, the game has {want:?}");
        };
        near(Point::Muzzle, [0.0, 1.15, 18.0]);
        near(Point::EjectPort, [0.0, 1.15, 7.2]);
        near(Point::MagSeated, [0.0, -2.52, 4.36]);
        near(Point::SlideRest, [0.0, 1.08, 7.2]);
        near(Point::SlideBack, [0.0, 1.08, 2.52]);
        near(Point::HammerRest, [0.0, 1.05, 2.08]);
        near(Point::HammerCocked, [0.0, 1.05, 0.6]);
        near(Point::TriggerRest, [0.0, -1.13, 8.25]);
        near(Point::SafetyOff, [0.0, -2.78, 8.05]);
        near(Point::GripMain, [0.0, -5.86, 3.65]);
        near(Point::GripSlide, [0.0, 1.08, 4.46]);
        near(Point::Mount0, [0.0, -1.27, 16.2]);
        near(Point::Mount1, [0.0, 1.15, 18.6]);
        // the magazine starts below the well, along the game's insert direction
        let (seat, start) = (at(&pts, Point::MagSeated).unwrap(), at(&pts, Point::MagStart).unwrap());
        assert!(((seat - start).length() - 11.2).abs() < 0.01);
        assert!(start.y < seat.y);
        // the trigger pull is the prefab's turn
        let tr = pts.iter().find(|l| l.point == Point::TriggerPulled).unwrap();
        assert!(tr.rot.angle_between(Quat::IDENTITY).to_degrees() > 15.0);
        // a pistol: the slide is its own handle, no bolt or charging handle
        assert!(at(&pts, Point::BoltRest).is_none() && at(&pts, Point::ChargingRest).is_none());
        // the game's poses come along; switched-off grab points don't
        assert_eq!(pts.iter().find(|l| l.point == Point::GripMain).unwrap().pose.as_deref(), Some("GFullSize_MainGrip"));
        assert!(pts.iter().all(|l| l.pos.y < 40.0), "an inactive grab point was used");
    }

    #[test]
    fn points_sit_inside_the_game_mesh() {
        let info = fixtures::g17();
        let b = info.bounds.clone().unwrap();
        let (c, h) = (Vec3::from(b.center) * 100.0, Vec3::from(b.size) * 50.0 + Vec3::splat(0.6));
        for l in layout_points(&info, true) {
            if matches!(l.point, Point::MagStart | Point::MagEject) {
                continue; // outside on purpose
            }
            let d = (l.pos - c).abs();
            assert!(d.x <= h.x && d.y <= h.y && d.z <= h.z, "{:?} at {:?} is outside the mesh", l.point, l.pos);
        }
    }

    #[test]
    fn a_rifle_gets_its_bolt_and_charging_handle() {
        let pts = layout_points(&fixtures::rifle(), false);
        assert!(at(&pts, Point::BoltRest).is_some() && at(&pts, Point::BoltBack).is_some());
        assert!(at(&pts, Point::SlideRest).is_none());
        let (a, b) = (at(&pts, Point::ChargingRest).unwrap(), at(&pts, Point::ChargingBack).unwrap());
        assert!((a.z - b.z - 8.5).abs() < 0.01);
        assert!(at(&pts, Point::Mount0).is_none(), "another gun's mounts aren't copied");
    }
}

#[cfg(test)]
mod rake_tests {
    use super::*;

    /// A flat hand: every bone under the wrist, the knuckle line (index 7 -> little 22) tilted `deg` from vertical.
    fn hand(deg: f32) -> PoseData {
        let mut pos = vec![[0.0f32; 3]; 26];
        let t = deg.to_radians();
        pos[0] = [0.0, 0.0, -0.02]; // palm, under the wrist (1)
        pos[7] = [0.0, 0.04 * t.cos(), 0.04 * t.sin()];
        pos[22] = [0.0, -0.04 * t.cos(), -0.04 * t.sin()];
        PoseData { name: "flat".into(), pos, rot: vec![[0.0, 0.0, 0.0, 1.0]; 26], left_pos: None, left_rot: None }
    }

    #[test]
    fn a_rake_turns_the_hand_about_the_palm_to_the_grips_angle() {
        let p = hand(20.0);
        assert!((pose_rake(&p, [0.0; 5], Quat::IDENTITY) - 20.0).abs() < 0.01);
        // what game_grip_xf does with a rake of 35 on this pose
        let (at, rot) = (Vec3::new(0.0, -10.0, -17.0), Quat::IDENTITY);
        let (bones, _) = hand_bones(&p, [0.0; 5], false);
        let palm = at + rot * (bones[0].0 * 100.0);
        let have = pose_rake(&p, [0.0; 5], rot);
        let r = Quat::from_rotation_x((35.0 - have).to_radians());
        let (at2, rot2) = (palm + r * (at - palm), r * rot);
        assert!((pose_rake(&p, [0.0; 5], rot2) - 35.0).abs() < 0.01, "turned to the grip's angle");
        let palm2 = at2 + rot2 * (bones[0].0 * 100.0);
        assert!((palm2 - palm).length() < 1e-4, "the palm stays on the grip");
    }
}

#[cfg(test)]
mod game_asset_tests {
    use super::*;

    #[test]
    fn game_models_never_leave_the_pc() {
        let game = cache_dir().join("G17Gen3.glb").to_string_lossy().to_string();
        assert!(is_game_asset(&game));
        assert!(is_game_asset("D:/Other/PC/AppData/Local/Anvil/gameref/M4A1.glb"), "a map from another PC");
        assert!(!is_game_asset("C:/models/crate.glb"));
        let mut map = Map::default();
        map.objects.push(Object::new(Kind::Prop { model: game, scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::SmoothPlastic));
        map.objects.push(Object::new(Kind::Prop { model: "C:/models/crate.glb".into(), scale: Vec3::ONE, roblox_mesh_id: String::new() }, Vec3::ZERO, [255; 3], Material::SmoothPlastic));
        let out = without_game_assets(&map);
        assert_eq!(out.objects.len(), 1);
        assert!(matches!(&out.objects[0].kind, Kind::Prop { model, .. } if model == "C:/models/crate.glb"));
        map.objects.remove(0);
        assert!(matches!(without_game_assets(&map), std::borrow::Cow::Borrowed(_)), "no copy when there's nothing to drop");
    }
}
