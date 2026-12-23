//! What the Gun Maker and the Item Maker share to make a first item easy: the game's own gloves
//! posed with the game's hand poses, picking any game gun or item as a see-through reference,
//! labelled points in the 3D view, the step-by-step checklist and the checks before export.
//!
//! The gloves and references come from the player's own game files, read on this PC by
//! `tools/game_reference.py` into `%LOCALAPPDATA%\Anvil\gameref` (see [`crate::gun_ref`]). They are
//! view-only overlays: never saved in a map, never exported, never packed.

use crate::gun_ref::{self, Fetch, GamePrefab, ViewPrefs};
use crate::map::{Kind, Map, Material, Object};
use crate::mesh::{world_mesh, ModelCache, WorldMesh};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke};
use glam::{Mat4, Quat, Vec3};
use serde::Deserialize;
use std::sync::{Arc, Mutex};

// ------------------------------------------------------------------ the game's gloves

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct GloveEntry {
    pub key: String,
    pub name: String,
    /// "right" or "left".
    pub side: String,
    /// hands/<file>.json in the cache.
    pub file: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct GloveFile {
    name: String,
    side: String,
    color: Vec<f32>,
    rest_pos: Vec<[f32; 3]>,
    rest_rot: Vec<[f32; 4]>,
    /// Per OpenXR joint: mesh space -> bone space, column-major.
    bind: Vec<Vec<f32>>,
    pos: Vec<f32>,
    idx: Vec<u32>,
    joints: Vec<u32>,
    weights: Vec<f32>,
}

/// A skinned glove: its mesh, 4 bone influences per vertex, and the bind pose of each of the 26 bones.
pub struct Glove {
    pub file: String,
    pub name: String,
    pub left: bool,
    pub color: [u8; 3],
    verts: Vec<Vec3>,
    tris: Vec<[u32; 3]>,
    joints: Vec<[u8; 4]>,
    weights: Vec<[f32; 4]>,
    bind: Vec<Mat4>,
    /// The rig's own palm under the wrist (the game's poses store the palm in another space).
    palm: (Vec3, Quat),
}

impl Glove {
    fn load(entry: &GloveEntry) -> Option<Glove> {
        if entry.file.contains(['/', '\\']) || entry.file.starts_with('.') {
            return None;
        }
        let text = std::fs::read_to_string(gun_ref::cache_dir().join("hands").join(&entry.file)).ok()?;
        let f: GloveFile = serde_json::from_str(&text).ok()?;
        let n = f.pos.len() / 3;
        if n == 0 || f.joints.len() != n * 4 || f.weights.len() != n * 4 || f.bind.len() < 26 || f.rest_pos.len() < 26 || f.rest_rot.len() < 26 {
            return None;
        }
        let verts = f.pos.chunks_exact(3).map(|c| Vec3::new(c[0], c[1], c[2])).collect();
        let tris = f.idx.chunks_exact(3).filter(|t| t.iter().all(|&i| (i as usize) < n)).map(|t| [t[0], t[1], t[2]]).collect();
        let joints = f.joints.chunks_exact(4).map(|c| [c[0].min(25) as u8, c[1].min(25) as u8, c[2].min(25) as u8, c[3].min(25) as u8]).collect();
        let weights = f
            .weights
            .chunks_exact(4)
            .map(|c| {
                let s = (c[0] + c[1] + c[2] + c[3]).max(1e-6);
                [c[0] / s, c[1] / s, c[2] / s, c[3] / s]
            })
            .collect();
        let bind = f.bind.iter().take(26).map(|m| if m.len() == 16 { Mat4::from_cols_slice(m) } else { Mat4::IDENTITY }).collect();
        let c = |i: usize| (f.color.get(i).copied().unwrap_or(0.5).clamp(0.0, 1.0) * 255.0) as u8;
        // the game tints gloves at runtime; an untextured grey glove reads better a little darker and warmer
        let color = if f.color.len() >= 3 && (f.color[0] - 0.5).abs() < 0.01 && (f.color[1] - 0.5).abs() < 0.01 { [96, 92, 84] } else { [c(0), c(1), c(2)] };
        Some(Glove {
            file: entry.file.clone(),
            name: if f.name.is_empty() { entry.name.clone() } else { f.name },
            left: f.side == "left" || entry.side == "left",
            color,
            verts,
            tris,
            joints,
            weights,
            bind,
            palm: (Vec3::from(f.rest_pos[0]), Quat::from_array(f.rest_rot[0]).normalize()),
        })
    }

    /// Puts the palm bone where this rig has it under the posed wrist.
    pub fn fix_palm(&self, bones: &mut [(Vec3, Quat)]) {
        if bones.len() >= 26 {
            let (wp, wq) = bones[1];
            bones[0] = (wp + wq * self.palm.0, wq * self.palm.1);
        }
    }

    /// The glove skinned to `bones` (grip space, meters), placed at a grip (`at`, `rot`; cm, map space).
    /// `mirror` flips it into the other hand (a right glove on a left hand).
    pub fn skin(&self, bones: &[(Vec3, Quat)], at: Vec3, rot: Quat, mirror: bool) -> (Vec<Vec3>, Vec<Vec<u32>>) {
        let mats: Vec<Mat4> = (0..26).map(|j| bones.get(j).map(|(p, q)| Mat4::from_rotation_translation(*q, *p)).unwrap_or(Mat4::IDENTITY) * self.bind[j]).collect();
        let verts = self
            .verts
            .iter()
            .zip(self.joints.iter().zip(&self.weights))
            .map(|(v, (j, w))| {
                let mut p = Vec3::ZERO;
                for k in 0..4 {
                    if w[k] > 0.0 {
                        p += mats[j[k] as usize].transform_point3(*v) * w[k];
                    }
                }
                if mirror {
                    p.x = -p.x;
                }
                at + rot * (p * 100.0)
            })
            .collect();
        let faces = self.tris.iter().map(|t| if mirror { vec![t[0], t[2], t[1]] } else { vec![t[0], t[1], t[2]] }).collect();
        (verts, faces)
    }
}

static GLOVES: Mutex<Option<Vec<Arc<Glove>>>> = Mutex::new(None);

pub fn forget_gloves() {
    *GLOVES.lock().unwrap() = None;
}

/// The gloves read from the game (hands/hands.json), tactical gloves first.
pub fn glove_list() -> Vec<GloveEntry> {
    std::fs::read_to_string(gun_ref::cache_dir().join("hands").join("hands.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn gloves() -> Vec<Arc<Glove>> {
    let mut g = GLOVES.lock().unwrap();
    g.get_or_insert_with(|| glove_list().iter().filter_map(Glove::load).map(Arc::new).collect()).clone()
}

/// The glove to draw: the picked one (`pick` = its file, or the other hand of the same pair), else the first
/// of that hand. `left` = a left glove for a pose with its own left hand; otherwise a right glove (mirrored
/// by the caller when it goes on a left hand).
pub fn glove_for(pick: &str, left: bool) -> Option<Arc<Glove>> {
    let all = gloves();
    let pair = |g: &Glove| g.name.to_ascii_lowercase().replace("left", "").replace("right", "").replace("l_", "").replace("r_", "");
    let picked = all.iter().find(|g| g.file == pick).map(|g| pair(g));
    all.iter().filter(|g| g.left == left).find(|g| picked.as_ref().is_none_or(|p| pair(g) == *p)).or_else(|| all.iter().find(|g| g.left == left)).cloned()
}

// ------------------------------------------------------------------ item map overlays

/// The pose an item's grip is held in: its own bones, a game pose by name, else the base item's
/// (main = its first grab point, support = its second).
pub fn item_pose(spec: &crate::item_maker::ItemSpec, p: crate::item_maker::Point, hp: &crate::gun_maker::HandPose) -> Option<Arc<gun_ref::PoseData>> {
    if let Some(c) = hp.custom.as_ref().filter(|c| c.valid()) {
        return Some(Arc::new(c.data()));
    }
    if !hp.base.trim().is_empty() {
        return gun_ref::pose(&hp.base);
    }
    let i = if p == crate::item_maker::Point::GripMain { 0 } else { 1 };
    let info = gun_ref::info(&spec.base)?;
    gun_ref::pose(info.grips.get(i).or(info.grips.first())?.pose.as_deref()?)
}

pub fn item_shows_left(p: crate::item_maker::Point, hp: &crate::gun_maker::HandPose) -> bool {
    gun_ref::side_shown(&hp.hand, p != crate::item_maker::Point::GripMain)
}

/// Overlays for an item map: the base item (or the picked reference) see-through, and the game's hand
/// on each selected grip point, posed as that grip will be held.
pub fn item_overlays(map: &Map, models: &mut ModelCache, selection: &[u64]) -> Vec<Arc<WorldMesh>> {
    let Some(spec) = map.item.as_ref() else { return Vec::new() };
    let pr = gun_ref::prefs();
    let mut out = Vec::new();
    if pr.show_gun {
        if let Some(info) = gun_ref::info(pr.reference_or(&spec.base)) {
            let file = gun_ref::cache_dir().join(&info.model);
            if file.is_file() {
                let mut o = Object::new(
                    Kind::Prop { model: file.to_string_lossy().to_string(), scale: Vec3::splat(100.0), roblox_mesh_id: String::new() },
                    Vec3::ZERO,
                    [255, 255, 255],
                    Material::SmoothPlastic,
                );
                o.transparency = 1.0 - pr.gun_alpha.clamp(0.05, 1.0);
                o.collide = false;
                let mut w = world_mesh(&o, &map.textures, models);
                w.id = gun_ref::OVERLAY_ID + 0x3F00_0000 + (pr.gun_alpha * 100.0) as u64;
                w.solid = false;
                w.cast_shadow = false;
                out.push(Arc::new(w));
            }
        }
    }
    // a wearable: the game's sosig body around it, its attach link at the origin
    if pr.show_body {
        if let Some(link) = spec.wear_link() {
            if let Some(w) = gun_ref::body_overlay(&link, (pr.gun_alpha * 0.6).clamp(0.08, 0.5), map, models) {
                out.push(w);
            }
        }
    }
    if pr.show_hands {
        for t in spec.points.iter().filter(|t| t.point.is_grip() && selection.contains(&t.object)) {
            let Some(o) = map.get(t.object).filter(|o| !o.hidden) else { continue };
            let hp = t.pose.clone().unwrap_or_default();
            let hovered = hover_pose().and_then(|n| gun_ref::pose(&n));
            let Some(pose) = hovered.or_else(|| item_pose(spec, t.point, &hp)) else { continue };
            let left = item_shows_left(t.point, &hp);
            if let Some(w) = gun_ref::hand_overlay(&pose, &hp, left, o.pos, o.rotation(), t.point.key(), &pr, map, models) {
                out.push(w);
            }
        }
    }
    out
}

// ------------------------------------------------------------------ point labels in the 3D view

/// One labelled point: where, its colour, a short code, its name and what it does.
pub struct Label {
    pub id: u64,
    pub pos: Vec3,
    pub color: [u8; 3],
    pub icon: &'static str,
    pub name: &'static str,
    pub help: &'static str,
}

/// Draws a coloured badge with the point's code and name next to each point; hovering a badge shows
/// what the point does. Returns the point whose badge was clicked.
pub fn paint_labels(painter: &egui::Painter, project: impl Fn(Vec3) -> Option<Pos2>, labels: &[Label], selected: &[u64], hover: Option<Pos2>, clicked: bool) -> Option<u64> {
    let mut placed: Vec<Rect> = Vec::new();
    let mut tip: Option<(Pos2, &Label)> = None;
    let mut hit = None;
    let font = egui::FontId::proportional(11.0);
    let small = egui::FontId::monospace(10.0);
    // selected points last, so they're drawn on top
    let mut order: Vec<&Label> = labels.iter().collect();
    order.sort_by_key(|l| selected.contains(&l.id));
    for l in order {
        let Some(s) = project(l.pos) else { continue };
        let c = Color32::from_rgb(l.color[0], l.color[1], l.color[2]);
        let sel = selected.contains(&l.id);
        let name = if sel { l.name.to_string() } else { l.name.split(" (").next().unwrap_or(l.name).to_string() };
        let icon_g = painter.layout_no_wrap(l.icon.to_string(), small.clone(), Color32::BLACK);
        let name_g = painter.layout_no_wrap(name, font.clone(), Color32::WHITE);
        let w = icon_g.size().x + 8.0 + name_g.size().x + 8.0;
        let h = 16.0;
        let mut r = Rect::from_min_size(s + egui::vec2(8.0, -h - 4.0), egui::vec2(w, h));
        // step labels that would overlap upwards
        for _ in 0..6 {
            if placed.iter().any(|p| p.intersects(r)) {
                r = r.translate(egui::vec2(0.0, -h - 2.0));
            }
        }
        placed.push(r);
        painter.line_segment([s, Pos2::new(r.min.x, r.max.y)], Stroke::new(1.0f32, c.gamma_multiply(0.8)));
        painter.circle_filled(s, if sel { 4.0 } else { 3.0 }, c);
        painter.rect_filled(r, 3.0, Color32::from_black_alpha(if sel { 220 } else { 170 }));
        let ir = Rect::from_min_size(r.min, egui::vec2(icon_g.size().x + 8.0, h));
        painter.rect_filled(ir, 3.0, c);
        painter.galley(ir.center() - icon_g.size() * 0.5, icon_g, Color32::BLACK);
        painter.galley(Pos2::new(ir.max.x + 4.0, r.center().y - name_g.size().y * 0.5), name_g, Color32::WHITE);
        if sel {
            painter.rect_stroke(r, 3.0, Stroke::new(1.5f32, c), egui::StrokeKind::Outside);
        }
        if hover.is_some_and(|p| r.contains(p)) {
            tip = Some((r.left_bottom(), l));
            if clicked {
                hit = Some(l.id);
            }
        }
    }
    if let Some((at, l)) = tip {
        let g = painter.layout(l.help.to_string(), egui::FontId::proportional(12.0), Color32::WHITE, 300.0);
        let r = Rect::from_min_size(at + egui::vec2(0.0, 4.0), g.size() + egui::vec2(12.0, 10.0));
        let r = r.translate(egui::vec2((painter.clip_rect().max.x - r.max.x).min(0.0), (painter.clip_rect().max.y - r.max.y).min(0.0)));
        painter.rect_filled(r, 4.0, Color32::from_rgb(28, 30, 36));
        painter.rect_stroke(r, 4.0, Stroke::new(1.0f32, Color32::from_gray(90)), egui::StrokeKind::Inside);
        painter.galley(r.min + egui::vec2(6.0, 5.0), g, Color32::WHITE);
    }
    hit
}

// ------------------------------------------------------------------ checklist and checks

/// A step of the first-item checklist.
pub struct Step {
    pub text: String,
    pub done: bool,
    pub optional: bool,
    /// What to do (hover text).
    pub hint: String,
    /// A point the step is about (clicking the row selects it).
    pub select: Option<u64>,
}

impl Step {
    pub fn new(text: impl Into<String>, done: bool, hint: impl Into<String>) -> Step {
        Step { text: text.into(), done, optional: false, hint: hint.into(), select: None }
    }
    pub fn optional(mut self) -> Step {
        self.optional = true;
        self
    }
    pub fn selects(mut self, id: Option<u64>) -> Step {
        self.select = id;
        self
    }
}

/// The checklist: numbered steps that tick off. Returns a point to select when a step's row is clicked.
pub fn checklist_ui(ui: &mut egui::Ui, steps: &[Step]) -> Option<u64> {
    let required = steps.iter().filter(|s| !s.optional).count();
    let done = steps.iter().filter(|s| !s.optional && s.done).count();
    let mut pick = None;
    ui.horizontal(|ui| {
        ui.add(egui::ProgressBar::new(if required == 0 { 1.0 } else { done as f32 / required as f32 }).desired_width(160.0).text(format!("{done} of {required} required steps")));
    });
    let mut n = 0;
    for s in steps {
        n += 1;
        let (mark, color) = match (s.done, s.optional) {
            (true, _) => ("✔", Color32::from_rgb(110, 210, 120)),
            (false, false) => ("○", Color32::from_rgb(240, 190, 90)),
            (false, true) => ("○", Color32::from_gray(140)),
        };
        let text = format!("{mark} {n}. {}{}", s.text, if s.optional { " (optional)" } else { "" });
        let rich = RichText::new(text).color(color);
        let r = if s.select.is_some() { ui.add(egui::Label::new(rich).sense(egui::Sense::click())) } else { ui.label(rich) };
        let r = r.on_hover_text(&s.hint);
        if r.clicked() {
            pick = s.select;
        }
    }
    pick
}

/// A problem found before export: errors stop a working item, warnings are worth a look.
pub struct Issue {
    pub error: bool,
    pub text: String,
}

impl Issue {
    pub fn error(t: impl Into<String>) -> Issue {
        Issue { error: true, text: t.into() }
    }
    pub fn warn(t: impl Into<String>) -> Issue {
        Issue { error: false, text: t.into() }
    }
}

pub fn issues_ui(ui: &mut egui::Ui, issues: &[Issue]) {
    if issues.is_empty() {
        ui.colored_label(Color32::from_rgb(110, 210, 120), "✔ Ready to export: nothing missing.");
        return;
    }
    for i in issues {
        if i.error {
            ui.colored_label(Color32::from_rgb(235, 110, 90), format!("✖ {}", i.text));
        } else {
            ui.colored_label(Color32::from_rgb(235, 190, 90), format!("⚠ {}", i.text));
        }
    }
}

/// Shown when Export is pressed with errors: Some(true) = export anyway, Some(false) = cancel.
pub fn confirm_export_ui(ctx: &egui::Context, id: &str, issues: &[Issue]) -> Option<bool> {
    let mut answer = None;
    egui::Window::new("Before you export").id(egui::Id::new(id)).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.label("This won't work in the game yet:");
        issues_ui(ui, issues);
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Go back and fix it").clicked() {
                answer = Some(false);
            }
            if ui.button("Export anyway").clicked() {
                answer = Some(true);
            }
        });
    });
    answer
}

// ------------------------------------------------------------------ game reference panel

pub enum RefAct {
    /// Fetch these items from the game files.
    Fetch(Vec<String>),
    /// Copy the reference's points ("start from this gun's layout").
    StartFromLayout,
    /// Move everything so the main grips meet (gun only).
    LineUp,
    /// Use the reference as the base.
    UseAsBase(String),
    Setup,
}

/// The "Game reference" section of both makers: setup state, the picker for any game gun or item, the
/// see-through and hand toggles and the glove. `guns` = the Gun Maker (guns first, layout and line-up).
pub fn reference_ui(ui: &mut egui::Ui, prefs: &mut ViewPrefs, base: &str, guns: bool) -> Option<RefAct> {
    let mut act = None;
    let fetch = gun_ref::fetch_state();
    let c = gun_ref::config();
    let pack_ok = std::path::Path::new(c.pack.trim()).is_file();
    if !pack_ok {
        ui.colored_label(
            Color32::from_rgb(235, 190, 90),
            "Step 0: show Anvil your game files. Pick footlong.base.hdog (in the game's obb folder) below. It's read on this PC only, to show the real guns and hands.",
        );
    } else if !gun_ref::is_set_up() && !matches!(fetch, Fetch::Running(_)) {
        ui.horizontal(|ui| {
            ui.label("Game files found.");
            if ui.button("Read guns, hands and poses").on_hover_text("About a minute the first time. Everything stays in a cache on this PC.").clicked() {
                act = Some(RefAct::Setup);
            }
        });
    }
    match &fetch {
        Fetch::Running(w) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Reading {w} from your game files…"));
            });
        }
        Fetch::Failed(e) => {
            ui.colored_label(Color32::from_rgb(230, 120, 90), e);
        }
        Fetch::Done(m) => {
            ui.label(RichText::new(m).weak().small());
        }
        _ => {}
    }

    // the picker: any game gun or item
    let list = gun_ref::prefabs();
    let current = prefs.reference_or(base).to_string();
    let label_of = |r: &str| list.iter().find(|p| p.key == r).map(|p| p.name.clone()).unwrap_or_else(|| if r.is_empty() { "(none)".into() } else { gun_ref::short(r) });
    ui.horizontal(|ui| {
        ui.label("Reference");
        let id = ui.make_persistent_id("ref_filter");
        let mut filter: String = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
        ui.menu_button(format!("{} ⏷", label_of(&current)), |ui| {
            ui.set_min_width(260.0);
            if list.is_empty() {
                ui.label("No game list yet: read your game files first.");
            }
            ui.add(egui::TextEdit::singleline(&mut filter).hint_text("search: glock, ak, knife…").desired_width(240.0));
            if ui.button(if guns { "(the base gun)" } else { "(the base item)" }).clicked() {
                prefs.reference.clear();
                ui.close_menu();
            }
            let q = filter.to_ascii_lowercase();
            let groups: &[&str] = if guns { &["Guns", "Ammo", "Attachments", "Items"] } else { &["Items", "Guns", "Attachments", "Ammo"] };
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for g in groups {
                    let rows: Vec<&GamePrefab> = list
                        .iter()
                        .filter(|p| p.group == *g && p.is_item() && (q.is_empty() || p.name.to_ascii_lowercase().contains(&q) || p.key.to_ascii_lowercase().contains(&q)))
                        .take(400)
                        .collect();
                    if rows.is_empty() {
                        continue;
                    }
                    egui::CollapsingHeader::new(format!("{g} ({})", rows.len())).id_salt(("refgrp", *g)).default_open(!q.is_empty() || (guns && *g == "Guns") || (!guns && *g == "Items")).show(
                        ui,
                        |ui| {
                            for p in rows {
                                let cached = gun_ref::cache_dir().join(format!("{}.json", gun_ref::short(&p.key))).is_file();
                                let txt = if cached { RichText::new(&p.name) } else { RichText::new(&p.name).weak() };
                                if ui.selectable_label(current == p.key, txt).on_hover_text(&p.key).clicked() {
                                    prefs.reference = p.key.clone();
                                    if !cached {
                                        act = Some(RefAct::Fetch(vec![p.key.clone()]));
                                    }
                                    ui.close_menu();
                                }
                            }
                        },
                    );
                }
            });
        })
        .response
        .on_hover_text("Any gun or item from the game, shown see-through to size and line up your model against. Never exported.");
        ui.data_mut(|d| d.insert_temp(id, filter));
    });
    let have = gun_ref::info(&current);
    if let Some(info) = &have {
        let mut facts = Vec::new();
        if let Some(b) = &info.bounds {
            facts.push(format!("{:.0} x {:.0} x {:.0} cm", b.size[0] * 100.0, b.size[1] * 100.0, b.size[2] * 100.0));
        }
        if info.mass_kg > 0.0 {
            facts.push(format!("{:.2} kg", info.mass_kg));
        }
        facts.push(format!("{} grab points", info.grips.len()));
        if !info.mounts.is_empty() {
            facts.push(format!("{} mounts", info.mounts.len()));
        }
        ui.label(RichText::new(facts.join(" · ")).weak().small());
    } else if !current.is_empty() && !matches!(fetch, Fetch::Running(_)) && pack_ok && ui.small_button("Load it from my game files").clicked() {
        act = Some(RefAct::Fetch(vec![current.clone()]));
    }
    ui.horizontal(|ui| {
        ui.add_enabled(have.is_some(), egui::Checkbox::new(&mut prefs.show_gun, "See-through model"));
        if guns {
            ui.checkbox(&mut prefs.show_mag, "Magazine");
        }
        ui.checkbox(&mut prefs.show_hands, "Hands").on_hover_text("Select a grip point to see the game's hand holding it, in the pose that grip will use");
        ui.checkbox(&mut prefs.labels, "Point labels");
    });
    ui.add(egui::Slider::new(&mut prefs.gun_alpha, 0.1..=1.0).text("see-through ↔ solid"));
    let gl = glove_list();
    if !gl.is_empty() {
        let cur = gl.iter().find(|g| g.file == prefs.glove).map(|g| g.name.clone()).unwrap_or_else(|| gl[0].name.clone());
        egui::ComboBox::from_label("Gloves").selected_text(cur).show_ui(ui, |ui| {
            for g in gl.iter().filter(|g| g.side == "right") {
                ui.selectable_value(&mut prefs.glove, g.file.clone(), g.name.replace("_RightHand", "").replace("R_", ""));
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        if guns {
            if ui.add_enabled(have.is_some(), egui::Button::new("Start from this gun's layout")).on_hover_text("Puts every point the game prefab has where it has it: grips (with the game's hand poses), muzzle, ejection port, magazine well, slide / bolt travel, trigger, hammer, selector, catches, stock, sling and rails. Read from the prefab, not estimated. Your parts don't move. Ctrl+Z undoes it.").clicked() {
                act = Some(RefAct::StartFromLayout);
            }
            if ui.add_enabled(have.is_some(), egui::Button::new("Line up with it")).on_hover_text("Moves everything so your main grip is where the game gun's is (Ctrl+Z undoes it)").clicked() {
                act = Some(RefAct::LineUp);
            }
        } else if ui.add_enabled(have.is_some(), egui::Button::new("Grips from the base item")).on_hover_text("Puts the grips where the base item has them in the game. Your parts don't move. Ctrl+Z undoes it.").clicked() {
            act = Some(RefAct::StartFromLayout);
        }
        if !prefs.reference.trim().is_empty() && prefs.reference.trim() != base.trim() && ui.button(if guns { "Use as base gun" } else { "Use as base item" }).on_hover_text("Your item works like this one in the game (action, ammo, sounds, hits)").clicked() {
            act = Some(RefAct::UseAsBase(prefs.reference.trim().to_string()));
        }
    });
    egui::CollapsingHeader::new("Game files").default_open(!pack_ok).show(ui, |ui| {
        crate::gun_maker_ui::game_files_ui(ui);
        if pack_ok && ui.small_button("Read everything again").on_hover_text("After a game update").clicked() {
            act = Some(RefAct::Setup);
        }
    });
    ui.label(RichText::new("The game's models, gloves and poses are only shown here: never saved in your map or exported.").weak().small());
    act
}

// ------------------------------------------------------------------ hand pose picker

static HOVER_POSE: Mutex<Option<String>> = Mutex::new(None);

/// A pose being hovered in a pose menu: the selected grip shows it until the mouse leaves.
pub fn hover_pose() -> Option<String> {
    HOVER_POSE.lock().unwrap().clone()
}

/// Called at the start of each maker window frame; the menus set it again while hovered.
pub fn clear_hover_pose() {
    *HOVER_POSE.lock().unwrap() = None;
}

const NOT_HOLD: [&str; 14] = ["trigger", "_mag", "magrelease", "slidecatch", "selector", "boltcatch", "break", "latch", "press", "touch", "reach", "insert", "thumbup", "hammer"];

/// Groups of game poses by what the hand is doing, for the pose menu.
pub fn pose_groups(names: &[String]) -> Vec<(&'static str, Vec<String>)> {
    let has = |n: &str, ks: &[&str]| ks.iter().any(|k| n.contains(k));
    let mut groups: Vec<(&'static str, Vec<String>)> = vec![
        ("Pistol / rifle main grip", Vec::new()),
        ("Foregrip / support hand", Vec::new()),
        ("Pump (shotgun forend)", Vec::new()),
        ("Racking: slide, bolt, charging handle", Vec::new()),
        ("Melee and tools", Vec::new()),
        ("Holding a magazine", Vec::new()),
    ];
    for n in names {
        let l = n.to_ascii_lowercase();
        let g = if has(&l, &["pump"]) {
            2
        } else if has(&l, &["foregrip", "offhand", "handguard", "support", "twohanded"]) && !has(&l, &["trigger", "press", "touch", "reach"]) {
            1
        } else if has(&l, &["slide", "bolthandle", "charging", "bolt_"]) && !has(&l, &["catch"]) {
            3
        } else if has(&l, &["knife", "hatchet", "hammer_", "axe", "machete", "melee", "bat_", "crowbar", "shovel", "baton", "grenade"]) {
            4
        } else if has(&l, &["magazine"]) && !has(&l, &["release"]) {
            5
        } else if (l.contains("maingrip") || l.contains("main grip") || l.contains("maingrab")) && !has(&l, &NOT_HOLD) {
            0
        } else {
            continue;
        };
        groups[g].1.push(n.clone());
    }
    groups
}

/// "Start from": the game pose a grip starts from, picked from the game's poses (hover one to preview it
/// on the selected grip). `using` = the pose shown now, `own` = what empty means ("the base gun's").
pub fn pose_picker_ui(ui: &mut egui::Ui, base: &mut String, using: Option<String>, own: &str) {
    ui.horizontal(|ui| {
        let shown = if base.trim().is_empty() { format!("{own} ({})", using.clone().unwrap_or_else(|| "not read yet".into())) } else { base.clone() };
        ui.menu_button(format!("{shown} ⏷"), |ui| {
            ui.set_min_width(300.0);
            let names = gun_ref::pose_names();
            if names.is_empty() {
                ui.label("No poses yet: read your game files under Game reference.");
            }
            let id = ui.make_persistent_id("pose_filter");
            let mut filter: String = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
            ui.add(egui::TextEdit::singleline(&mut filter).hint_text("search all poses…").desired_width(280.0));
            ui.label(RichText::new("Hover a pose to see it on the hand, click to use it.").weak().small());
            let mut row = |ui: &mut egui::Ui, n: &str, label: &str| {
                let r = ui.selectable_label(base.as_str() == n, label);
                if r.hovered() && !n.is_empty() {
                    *HOVER_POSE.lock().unwrap() = Some(n.to_string());
                }
                if r.clicked() {
                    *base = n.to_string();
                    ui.close_menu();
                }
            };
            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                row(ui, "", &format!("{own}"));
                let q = filter.to_ascii_lowercase();
                if q.is_empty() {
                    for (g, list) in pose_groups(&names) {
                        if list.is_empty() {
                            continue;
                        }
                        egui::CollapsingHeader::new(format!("{g} ({})", list.len())).id_salt(("posegrp", g)).show(ui, |ui| {
                            for n in &list {
                                row(ui, n, n);
                            }
                        });
                    }
                } else {
                    for n in names.iter().filter(|n| n.to_ascii_lowercase().contains(&q)).take(300) {
                        row(ui, n, n);
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(id, filter));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The knife template with the game's hand on its grip (needs the local cache).
    /// `cargo test --release render_item_hand -- --ignored`; pictures go to %TEMP%\anvil_item_*.png.
    #[test]
    #[ignore]
    fn render_item_hand() {
        use crate::view3d::{Camera, RenderOpts, Renderer};
        let map = crate::item_maker::template_map("knife");
        let spec = map.item.clone().unwrap();
        if gun_ref::info(&spec.base).is_none() {
            return;
        }
        for i in crate::item_maker_ui::item_issues(&map, &spec) {
            println!("{} {}", if i.error { "ERROR" } else { "warn " }, i.text);
        }
        let mut models = ModelCache::default();
        let mut scene = crate::mesh::build_scene(&map, &mut models);
        let grips: Vec<u64> = spec.points.iter().filter(|t| t.point.is_grip()).map(|t| t.object).collect();
        let n = scene.len();
        scene.extend(item_overlays(&map, &mut models, &grips));
        assert!(scene.len() >= n + 2, "the knife ghost and a hand");
        let mut tex = crate::texture::TexCache::default();
        for (name, eye) in [("side", Vec3::new(-40.0, 4.0, 5.0)), ("3q", Vec3::new(-25.0, 18.0, 30.0))] {
            let ctx = egui::Context::default();
            let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 600.0));
            let cam = Camera::looking_at(eye, Vec3::new(0.0, 0.0, 5.0));
            let lighting = crate::lighting::preset(2, crate::lighting::sun_dir(40.0, 50.0), false, 1000.0, true);
            let opts = RenderOpts { fov: 50.0, grid: 1.0, plane_y: -40.0, show_grid: false, outlines: false, bg: [140, 170, 210], scale: 1.0, filter: true, lighting };
            let mut rr = Renderer::default();
            rr.render(&ctx, rect, &cam, &opts, &scene, &[], &std::collections::HashMap::new(), &mut tex);
            let (pw, ph, _) = rr.pixels();
            let img = image::RgbaImage::from_raw(pw as u32, ph as u32, rr.finished_pixels(None)).unwrap();
            img.save(std::env::temp_dir().join(format!("anvil_item_{name}.png"))).unwrap();
        }
    }

    #[test]
    fn pose_groups_sort_by_what_the_hand_does() {
        let names: Vec<String> = ["GFullSize_MainGrip", "GFullSize_MainGrip_TriggerPress", "AK_Foregrip", "Shotgun_Pump", "GPistol_Slide_RearPalm", "KitchenKnife_Grip", "GPistol_Magazine_MainGrip"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let g = pose_groups(&names);
        assert_eq!(g[0].1, vec!["GFullSize_MainGrip".to_string()], "trigger presses aren't holding poses");
        assert_eq!(g[1].1, vec!["AK_Foregrip".to_string()]);
        assert_eq!(g[2].1, vec!["Shotgun_Pump".to_string()]);
        assert_eq!(g[3].1, vec!["GPistol_Slide_RearPalm".to_string()]);
        assert_eq!(g[4].1, vec!["KitchenKnife_Grip".to_string()]);
        assert_eq!(g[5].1, vec!["GPistol_Magazine_MainGrip".to_string()]);
    }

    #[test]
    fn skinning_follows_the_bones() {
        // a two-triangle "glove" on the wrist bone: moving the wrist moves it, the bind pose undoes the rest
        let bind_wrist = Mat4::from_translation(Vec3::new(0.0, 0.0, -0.1));
        let mut bind = vec![Mat4::IDENTITY; 26];
        bind[1] = bind_wrist;
        let g = Glove {
            file: "t".into(),
            name: "t".into(),
            left: false,
            color: [1, 2, 3],
            verts: vec![Vec3::new(0.0, 0.0, 0.1), Vec3::new(0.01, 0.0, 0.1), Vec3::new(0.0, 0.01, 0.1)],
            tris: vec![[0, 1, 2]],
            joints: vec![[1, 0, 0, 0]; 3],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; 3],
            bind,
            palm: (Vec3::ZERO, Quat::IDENTITY),
        };
        let mut bones = vec![(Vec3::ZERO, Quat::IDENTITY); 26];
        bones[1] = (Vec3::new(0.0, 0.05, 0.0), Quat::IDENTITY);
        let (v, f) = g.skin(&bones, Vec3::ZERO, Quat::IDENTITY, false);
        assert!((v[0] - Vec3::new(0.0, 5.0, 0.0)).length() < 1e-4, "{:?}", v[0]);
        let (vm, fm) = g.skin(&bones, Vec3::ZERO, Quat::IDENTITY, true);
        assert!((vm[1].x + v[1].x).abs() < 1e-4, "mirrored across X");
        assert_eq!(fm[0], vec![f[0][0], f[0][2], f[0][1]], "mirrored winding flips");
    }
}
