//! "Get game from headset": copies the player's own H3VR2 content packs
//! (`/sdcard/Android/obb/com.rustltd.h3vr2/*.hdog`) from their Quest over adb
//! to `%LOCALAPPDATA%\Anvil\game\`, indexes them with HdogViewer, and points the
//! game reference at them. Then the "Game prefabs" browser places the game's
//! own items and hands (meshes and textures, read by `tools/game_reference.py`)
//! as models in the map, to build and check against.
//!
//! All of it stays on this PC: game models are dropped from every export,
//! pack, package, plugin export and Team Create send
//! ([`crate::gun_ref::without_game_assets`]).

use crate::app::AnvilApp;
use crate::gun_ref::{self, Fetch, GamePrefab};
use eframe::egui::{self, RichText};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// The game's Android package.
pub const PACKAGE: &str = "com.rustltd.h3vr2";

#[derive(Clone, Debug, Default)]
pub enum Pull {
    #[default]
    Idle,
    Running {
        stage: String,
        frac: f32,
    },
    Done(String),
    Failed(String),
}

static STATE: Mutex<Pull> = Mutex::new(Pull::Idle);
static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn state() -> Pull {
    STATE.lock().unwrap().clone()
}

fn set(stage: impl Into<String>, frac: f32) {
    *STATE.lock().unwrap() = Pull::Running { stage: stage.into(), frac };
}

/// Where the pulled packs go.
pub fn game_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Anvil").join("game")
}

/// SideQuest's or the Android SDK's adb, else whatever `adb` is on PATH.
pub fn adb() -> PathBuf {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let found = [
        env("APPDATA").map(|d| d.join("SideQuest").join("platform-tools").join("adb.exe")),
        env("LOCALAPPDATA").map(|d| d.join("Android").join("Sdk").join("platform-tools").join("adb.exe")),
        env("ANDROID_HOME").map(|d| d.join("platform-tools").join("adb.exe")),
    ];
    found.into_iter().flatten().find(|p| p.is_file()).unwrap_or_else(|| PathBuf::from("adb"))
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let out = crate::fsx::no_window(cmd).stdin(Stdio::null()).output().map_err(|e| format!("Couldn't run adb ({e}). Install SideQuest or the Android platform tools."))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let out_s = String::from_utf8_lossy(&out.stdout);
        Err(err.lines().chain(out_s.lines()).rev().find(|l| !l.trim().is_empty()).unwrap_or("adb failed").trim().to_string())
    }
}

/// Starts the copy in the background (`force`: copy again even if this PC has the same size file).
pub fn start(force: bool) {
    if matches!(state(), Pull::Running { .. }) {
        return;
    }
    CANCEL.store(false, Ordering::Relaxed);
    set("Looking for your headset", 0.0);
    std::thread::spawn(move || {
        let r = pull(force);
        *STATE.lock().unwrap() = match r {
            Ok(m) => Pull::Done(m),
            Err(e) => Pull::Failed(e),
        };
    });
}

pub fn cancel() {
    CANCEL.store(true, Ordering::Relaxed);
}

/// `adb devices` -> the first ready serial, or why there is none.
fn device(adb: &Path) -> Result<String, String> {
    let list = run(Command::new(adb).arg("devices"))?;
    let mut unauthorized = false;
    for l in list.lines().skip(1) {
        let mut it = l.split_whitespace();
        match (it.next(), it.next()) {
            (Some(s), Some("device")) => return Ok(s.to_string()),
            (Some(_), Some("unauthorized")) => unauthorized = true,
            _ => {}
        }
    }
    Err(if unauthorized {
        "Put the headset on and allow USB debugging for this PC, then try again.".into()
    } else {
        "No headset found: plug your Quest in by USB with developer mode on.".into()
    })
}

fn pull(force: bool) -> Result<String, String> {
    let adb = adb();
    let serial = device(&adb)?;
    let remote_dir = format!("/sdcard/Android/obb/{PACKAGE}");
    let listing = run(Command::new(&adb).args(["-s", &serial, "shell", &format!("stat -c '%s %n' {remote_dir}/*.hdog")]))
        .map_err(|_| format!("H3VR2 isn't on the headset (nothing in {remote_dir})."))?;
    let mut files: Vec<(u64, String)> = Vec::new();
    for l in listing.lines() {
        let Some((size, path)) = l.trim().split_once(' ') else { continue };
        let name = path.rsplit('/').next().unwrap_or("");
        // plain pack names only: they become file names here
        let plain = !name.is_empty() && name.ends_with(".hdog") && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
        if let (Ok(size), true) = (size.parse::<u64>(), plain) {
            files.push((size, name.to_string()));
        }
    }
    if files.is_empty() {
        return Err(format!("H3VR2 isn't on the headset (no .hdog content in {remote_dir})."));
    }
    let dir = game_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
    let total: u64 = files.iter().map(|f| f.0).sum::<u64>().max(1);
    let mut done = 0u64;
    let mut copied = 0;
    for (size, name) in &files {
        let local = dir.join(name);
        if !force && std::fs::metadata(&local).is_ok_and(|m| m.len() == *size) {
            done += size;
            continue;
        }
        let part = dir.join(format!("{name}.part"));
        let _ = std::fs::remove_file(&part);
        let mut child = crate::fsx::no_window(Command::new(&adb).args(["-s", &serial, "pull", "-a", &format!("{remote_dir}/{name}")]).arg(&part))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Couldn't run adb: {e}"))?;
        let status = loop {
            if CANCEL.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&part);
                return Err("Stopped.".into());
            }
            if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
                break s;
            }
            let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0).min(*size);
            set(format!("Copying {name} ({:.2} / {:.2} GB)", have as f64 / 1e9, *size as f64 / 1e9), (done + have) as f32 / total as f32 * 0.85);
            std::thread::sleep(Duration::from_millis(300));
        };
        let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if !status.success() || got != *size {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = std::io::Read::read_to_string(&mut e, &mut err);
            }
            let _ = std::fs::remove_file(&part);
            let why = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("the copy stopped early").trim().to_string();
            return Err(format!("Copying {name} failed: {why}"));
        }
        let _ = std::fs::remove_file(&local);
        std::fs::rename(&part, &local).map_err(|e| format!("Couldn't save {}: {e}", local.display()))?;
        done += size;
        copied += 1;
    }

    // point the game reference at the base pack
    let base = files.iter().find(|f| f.1 == "footlong.base.hdog").or(files.first()).map(|f| dir.join(&f.1)).unwrap();
    let mut c = gun_ref::config();
    c.pack = base.to_string_lossy().to_string();
    if c.python.trim().is_empty() {
        c.python = "python".into();
    }
    gun_ref::save_config(&c)?;

    // index it (HdogViewer keeps the index per file: the first time takes a few minutes)
    if c.viewer.trim().is_empty() {
        return Ok(format!("Copied {copied} pack(s) to {}. Set the HdogViewer folder under Game files to read prefabs.", dir.display()));
    }
    set("Indexing the game files (first time: a few minutes)", 0.86);
    index(&c)?;
    set("Listing game prefabs", 0.98);
    gun_ref::fetch_all(Vec::new(), Vec::new(), Vec::new(), true);
    let gb = total as f64 / 1e9;
    Ok(if copied == 0 {
        format!("Your game files are up to date ({gb:.1} GB). Game prefabs are ready.")
    } else {
        format!("Got the game from your headset ({gb:.1} GB). Game prefabs are ready.")
    })
}

/// Builds HdogViewer's catalog of the pack (a no-op when it's already complete).
fn index(c: &gun_ref::Config) -> Result<(), String> {
    const CODE: &str = "import sys; sys.path.insert(0, sys.argv[1]); from hdogview.catalog import main; sys.exit(main([sys.argv[2]]))";
    let python = if c.python.trim().is_empty() { "python" } else { c.python.trim() };
    let mut child = crate::fsx::no_window(Command::new(python).arg("-I").arg("-c").arg(CODE).arg(c.viewer.trim()).arg(c.pack.trim()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't run Python: {e}"))?;
    let err_pipe = child.stderr.take();
    let errs = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = err_pipe {
            let _ = std::io::Read::read_to_string(&mut e, &mut s);
        }
        s
    });
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if CANCEL.load(Ordering::Relaxed) {
                let _ = child.kill();
                break;
            }
            // "  25/1931  12.0s  ..."
            if let Some((d, t)) = line.split_whitespace().next().and_then(|w| w.split_once('/')) {
                if let (Ok(d), Ok(t)) = (d.parse::<f32>(), t.parse::<f32>()) {
                    set(format!("Indexing the game files: {d}/{t} bundles"), 0.86 + 0.12 * d / t.max(1.0));
                }
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let err = errs.join().unwrap_or_default();
    if CANCEL.load(Ordering::Relaxed) {
        return Err("Stopped.".into());
    }
    if !status.success() {
        let why = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it stopped").trim().to_string();
        return Err(format!("Copied, but HdogViewer couldn't index it: {why}"));
    }
    Ok(())
}

// ------------------------------------------------------------------ window

#[derive(Default)]
pub struct GameUi {
    pub open: bool,
    search: String,
    group: String,
    force: bool,
    /// Fetching this prefab: use it as the Prop model when it arrives.
    pending: Option<GamePrefab>,
}

const GROUPS: [&str; 7] = ["", "Guns", "Ammo", "Attachments", "Items", "Sosig", "Hands"];

impl AnvilApp {
    /// Game files: pull the game from the headset, where its files are, and the prefab browser.
    pub(crate) fn game_files_window(&mut self, ctx: &egui::Context) {
        if !self.game.open {
            return;
        }
        let pull = state();
        let fetch = gun_ref::fetch_state();
        if matches!(pull, Pull::Running { .. }) || matches!(fetch, Fetch::Running(_)) {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        // a prefab that was being read has arrived: pick it for the Prop tool
        if let Some(p) = self.game.pending.clone() {
            match &fetch {
                Fetch::Running(_) => {}
                Fetch::Failed(e) => {
                    self.status = format!("{}: {e}", p.name);
                    self.game.pending = None;
                }
                _ => {
                    self.game.pending = None;
                    self.use_game_prefab(&p);
                }
            }
        }
        let mut open = true;
        let mut use_it: Option<GamePrefab> = None;
        egui::Window::new("Game files").open(&mut open).default_width(460.0).default_height(560.0).show(ctx, |ui| {
            ui.label(RichText::new("Your own copy of H3VR2, from your headset. It stays on this PC: game models are left out of every export and pack.").weak().small());
            ui.horizontal(|ui| {
                let busy = matches!(pull, Pull::Running { .. });
                if ui.add_enabled(!busy, egui::Button::new("Get game from headset (adb)")).on_hover_text(format!("Copies /sdcard/Android/obb/{PACKAGE}/*.hdog to {}", game_dir().display())).clicked() {
                    start(self.game.force);
                }
                ui.checkbox(&mut self.game.force, "Copy again").on_hover_text("Copy even if this PC already has the same size files (after a game update)");
                if busy && ui.button("Stop").clicked() {
                    cancel();
                }
            });
            match &pull {
                Pull::Running { stage, frac } => {
                    ui.add(egui::ProgressBar::new(*frac).text(stage.as_str()));
                }
                Pull::Done(m) => {
                    ui.label(RichText::new(m).color(egui::Color32::from_rgb(120, 200, 120)));
                }
                Pull::Failed(m) => {
                    ui.label(RichText::new(m).color(egui::Color32::from_rgb(230, 120, 100)));
                }
                Pull::Idle => {
                    ui.label(RichText::new(format!("adb: {}", adb().display())).weak().small());
                }
            }
            egui::CollapsingHeader::new("Where the game files are").default_open(gun_ref::config().pack.is_empty()).show(ui, |ui| crate::gun_maker_ui::game_files_ui(ui));
            ui.separator();

            ui.heading("Game prefabs");
            let list = gun_ref::prefabs();
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.game.search).hint_text("search").desired_width(180.0));
                egui::ComboBox::from_id_salt("game_prefab_group").selected_text(if self.game.group.is_empty() { "All" } else { self.game.group.as_str() }).show_ui(ui, |ui| {
                    for g in GROUPS {
                        ui.selectable_value(&mut self.game.group, g.to_string(), if g.is_empty() { "All" } else { g });
                    }
                });
                if ui.small_button("⟳").on_hover_text("Read the list from the game files again").clicked() {
                    gun_ref::fetch_all(Vec::new(), Vec::new(), Vec::new(), true);
                }
            });
            match &fetch {
                Fetch::Running(w) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("Reading {w}…"));
                    });
                }
                Fetch::Failed(e) => {
                    ui.label(RichText::new(e).color(egui::Color32::from_rgb(230, 120, 100)).small());
                }
                _ => {}
            }
            if list.is_empty() {
                ui.label("No list yet: get the game from your headset (or set the game files above), then press ⟳.");
                return;
            }
            let q = self.game.search.trim().to_ascii_lowercase();
            let hits: Vec<&GamePrefab> = list.iter().filter(|p| (self.game.group.is_empty() || p.group == self.game.group) && (q.is_empty() || p.name.to_ascii_lowercase().contains(&q))).collect();
            ui.label(RichText::new(format!("{} of {} · click one, then click in the map to place it (real size)", hits.len(), list.len())).weak().small());
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 20.0, hits.len(), |ui, rows| {
                for p in &hits[rows] {
                    ui.horizontal(|ui| {
                        let mark = if p.cached() { "●" } else { "○" };
                        let busy = self.game.pending.as_ref().is_some_and(|x| x.key == p.key);
                        if ui.selectable_label(busy, format!("{mark} {}", p.name)).on_hover_text(format!("{}\n{}", p.group, p.key)).clicked() {
                            use_it = Some((*p).clone());
                        }
                    });
                }
            });
        });
        if !open {
            self.game.open = false;
        }
        if let Some(p) = use_it {
            if p.cached() {
                self.use_game_prefab(&p);
            } else if matches!(fetch, Fetch::Running(_)) {
                self.status = "Still reading from the game files: try again in a moment".into();
            } else if gun_ref::config().pack.trim().is_empty() {
                self.status = "Get the game from your headset first (Game files)".into();
            } else {
                if p.is_item() {
                    gun_ref::fetch_all(vec![p.key.clone()], Vec::new(), Vec::new(), false);
                } else {
                    gun_ref::fetch_all(Vec::new(), Vec::new(), vec![p.key.clone()], false);
                }
                self.status = format!("Reading {} from your game files…", p.name);
                self.game.pending = Some(p);
            }
        }
    }

    /// Picks a fetched game prefab as the Prop tool's model.
    fn use_game_prefab(&mut self, p: &GamePrefab) {
        let path = p.path();
        if !path.is_file() {
            self.status = format!("{}: the game files didn't have a model for it", p.name);
            return;
        }
        let s = path.to_string_lossy().to_string();
        self.models.forget(&s); // re-read: it may have been fetched again
        match self.models.get(&s) {
            Ok(_) => {
                self.active_model = Some(s);
                self.tool = crate::app::Tool::Prop;
                self.status = format!("{}: click in the map to place it (game model: shown here, never exported)", p.name);
            }
            Err(e) => self.status = format!("{}: {e}", p.name),
        }
    }
}

/// Map units for a game model (meters): levels use 0.28 m per stud, the Gun and Item Makers 1 cm.
pub fn game_model_scale(map: &crate::map::Map) -> f32 {
    let meters_per_unit = if map.gun.is_some() || map.item.is_some() { crate::gun_maker::METERS_PER_STUD } else { crate::export_mustard::METERS_PER_STUD };
    1.0 / meters_per_unit
}

#[cfg(test)]
mod tests {
    /// Opens every game model in this PC's cache the way the Prop tool does (needs the game files).
    #[test]
    #[ignore]
    fn cached_game_models_open() {
        let dir = crate::gun_ref::cache_dir();
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "glb") {
                let s = p.to_string_lossy().to_string();
                let m = crate::mesh::load_model(&s).unwrap_or_else(|err| panic!("{s}: {err}"));
                let textured = m.materials.iter().filter(|t| !t.is_empty()).count();
                eprintln!("{}: {} tris, {} materials ({} textured)", p.file_name().unwrap().to_string_lossy(), m.tris.len(), m.materials.len(), textured);
                assert!(crate::gun_ref::is_game_asset(&s));
                n += 1;
            }
        }
        assert!(n > 0);
    }
}
