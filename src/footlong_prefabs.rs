//! Footlong (H3VR2) game prefabs for `.mustard` levels: the game's own VendOS
//! machines, ATMs, Tippy terminals, doors, lights, crates, targets and item /
//! loot / sosig spawn points, placed by reference.
//!
//! The list is `assets/footlong_prefabs.json`, a copy of FootlongMods'
//! `sdk/MustardSDK/Assets/MustardSDK/Runtime/LevelPrefabs.json` (the same list
//! H3VR2Lib spawns from and the Unity SDK shows). It holds ids, extref ids,
//! content GUIDs and sizes only: no game asset. In the editor a prefab is a
//! see-through box the size of the real object with an arrow for its front
//! (+Z); the export writes level.json "prefabs" and H3VR2Lib spawns the real
//! object from the player's game when the level loads.

use crate::app::AnvilApp;
use crate::map::{Kind, Map, Material, Object};
use crate::mesh::TriMesh;
use eframe::egui::{self, RichText};
use glam::Vec3;
use serde_json::{json, Map as JsonMap, Value};
use std::sync::OnceLock;

const CATALOG: &str = include_str!("../assets/footlong_prefabs.json");

#[derive(Clone, Debug)]
pub struct PrefabOption {
    pub key: String,
    pub kind: String,
    pub label: String,
    pub default: Value,
    pub values: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct PrefabDef {
    pub id: String,
    pub label: String,
    pub category: String,
    pub kind: String,
    pub mount: String,
    pub note: String,
    /// Bounds of the real prefab around its pivot, in level (glTF) space, meters.
    pub min: Vec3,
    pub max: Vec3,
    pub color: [u8; 3],
    pub options: Vec<PrefabOption>,
}

/// Every placeable prefab, in catalog order.
pub fn catalog() -> &'static [PrefabDef] {
    static LIST: OnceLock<Vec<PrefabDef>> = OnceLock::new();
    LIST.get_or_init(|| {
        let v: Value = serde_json::from_str(CATALOG).unwrap_or(Value::Null);
        let f3 = |x: &Value| -> Vec3 {
            let a = x.as_array().cloned().unwrap_or_default();
            let g = |i: usize| a.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            Vec3::new(g(0), g(1), g(2))
        };
        let s = |x: &Value, k: &str| x.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        v.get("prefabs")
            .and_then(|p| p.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|p| {
                        let c = p.get("color").and_then(|c| c.as_array()).cloned().unwrap_or_default();
                        let cc = |i: usize| c.get(i).and_then(|v| v.as_u64()).unwrap_or(200).min(255) as u8;
                        PrefabDef {
                            id: s(p, "id"),
                            label: s(p, "label"),
                            category: s(p, "category"),
                            kind: s(p, "kind"),
                            mount: s(p, "mount"),
                            note: s(p, "note"),
                            min: f3(&p["min"]),
                            max: f3(&p["max"]),
                            color: [cc(0), cc(1), cc(2)],
                            options: p
                                .get("options")
                                .and_then(|o| o.as_array())
                                .map(|o| {
                                    o.iter()
                                        .map(|o| PrefabOption {
                                            key: s(o, "key"),
                                            kind: s(o, "type"),
                                            label: s(o, "label"),
                                            default: o.get("default").cloned().unwrap_or(Value::Null),
                                            values: o.get("values").and_then(|v| v.as_array()).map(|v| v.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
                                        })
                                        .collect()
                                })
                                .unwrap_or_default(),
                        }
                    })
                    .filter(|d| !d.id.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    })
}

pub fn get(id: &str) -> Option<&'static PrefabDef> {
    catalog().iter().find(|d| d.id.eq_ignore_ascii_case(id))
}

/// The editor marker in object space (studs): the real size as a box, plus an
/// arrow sticking out of the front (+Z) face and a small post at the pivot.
pub fn marker_mesh(id: &str) -> TriMesh {
    let k = 1.0 / crate::export_mustard::METERS_PER_STUD;
    let (mn, mx) = match get(id) {
        Some(d) => (d.min * k, d.max * k),
        None => (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 2.0, 1.0)),
    };
    let mn = mn.min(mx - Vec3::splat(0.1));
    let mut m = TriMesh::default();
    m.add_box(mn, mx);
    // the front arrow: a flat triangle in the box's middle height, pointing +Z
    let size = mx - mn;
    let len = (size.x.min(size.y) * 0.6).max(0.9);
    let cy = (mn.y + mx.y) * 0.5;
    let cx = (mn.x + mx.x) * 0.5;
    let z0 = mx.z;
    let w = len * 0.35;
    let t = 0.06;
    m.add_box(Vec3::new(cx - w * 0.25, cy - t, z0), Vec3::new(cx + w * 0.25, cy + t, z0 + len * 0.6));
    let (a, b, c) = (Vec3::new(cx - w, cy, z0 + len * 0.6), Vec3::new(cx + w, cy, z0 + len * 0.6), Vec3::new(cx, cy, z0 + len));
    m.tri(a, b, c);
    m.tri(a, c, b);
    let up = Vec3::Y * t;
    m.tri(a + up, b + up, c + up);
    m.tri(a - up, c - up, b - up);
    m
}

/// A new prefab object at `at` (studs), sitting on it.
pub fn new_object(id: &str, at: Vec3) -> Object {
    let d = get(id);
    let color = d.map(|d| d.color).unwrap_or([255, 160, 60]);
    let mut options = JsonMap::new();
    for o in d.map(|d| d.options.as_slice()).unwrap_or(&[]) {
        options.insert(o.key.clone(), o.default.clone());
    }
    let mut o = Object::new(Kind::GamePrefab { prefab: id.to_string(), options }, at, color, Material::Neon);
    o.transparency = 0.55;
    o.collide = false;
    o.name = d.map(|d| d.label.clone()).unwrap_or_else(|| id.to_string());
    o
}

/// level.json "prefabs": every visible prefab object, glTF space (meters).
pub fn level_json(map: &Map, k: f32) -> Vec<Value> {
    map.objects
        .iter()
        .filter(|o| !o.hidden)
        .filter_map(|o| match &o.kind {
            Kind::GamePrefab { prefab, options } => {
                let q = o.rotation();
                let mut j = json!({
                    "id": prefab,
                    "name": o.name,
                    "pos": [o.pos.x * k, o.pos.y * k, o.pos.z * k],
                    "rot": [q.x, q.y, q.z, q.w],
                });
                // only the options the prefab has, with their catalog types
                let mut opts = JsonMap::new();
                for (key, v) in options {
                    // no raid outfit: leave the option out
                    if key == "outfit" && matches!(v.as_str(), Some("" | "none")) {
                        continue;
                    }
                    let typed = match get(prefab).and_then(|d| d.options.iter().find(|x| &x.key == key)).map(|x| x.kind.as_str()) {
                        Some("bool") => json!(v.as_bool().unwrap_or(false)),
                        Some("int") => json!(v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).unwrap_or(0)),
                        Some("number" | "float") => json!(v.as_f64().or_else(|| v.as_str().and_then(|t| t.trim().parse().ok())).unwrap_or(0.0)),
                        _ => v.clone(),
                    };
                    opts.insert(key.clone(), typed);
                }
                if get(prefab).is_some_and(|d| d.kind == "sosig") {
                    sosig_options(&mut opts, o.pos, k);
                }
                if !opts.is_empty() {
                    j["options"] = Value::Object(opts);
                }
                Some(j)
            }
            _ => None,
        })
        .collect()
}

/// A sosig's area and route in level space for H3VR2Lib: "wanderRadius" (studs)
/// also as "wanderRadiusM", and "patrol" ("x,z; x,z" in studs, at the sosig's
/// height) as "patrolPoints" [[x, y, z]...] in meters.
fn sosig_options(opts: &mut JsonMap<String, Value>, pos: Vec3, k: f32) {
    if let Some(r) = opts.get("wanderRadius").and_then(|v| v.as_f64()) {
        opts.insert("wanderRadiusM".into(), json!(r as f32 * k));
    }
    let pts = opts.get("patrol").and_then(|v| v.as_str()).map(parse_patrol).unwrap_or_default();
    if !pts.is_empty() {
        let arr: Vec<Value> = pts.iter().map(|(x, z)| json!([x * k, pos.y * k, z * k])).collect();
        opts.insert("patrolPoints".into(), Value::Array(arr));
    }
}

/// "x,z; x,z ..." (studs) to points; anything that isn't two numbers is skipped.
pub fn parse_patrol(s: &str) -> Vec<(f32, f32)> {
    s.split(';')
        .filter_map(|p| {
            let mut it = p.split(',').map(|n| n.trim().parse::<f32>());
            match (it.next(), it.next(), it.next()) {
                (Some(Ok(x)), Some(Ok(z)), None) if x.is_finite() && z.is_finite() => Some((x, z)),
                _ => None,
            }
        })
        .take(32)
        .collect()
}

/// Inspector rows for a prefab object. Returns true if anything changed.
pub(crate) fn inspector_ui(ui: &mut egui::Ui, prefab: &mut String, options: &mut JsonMap<String, Value>) -> bool {
    let mut ch = false;
    ui.label("Game prefab");
    let label = get(prefab).map(|d| d.label.clone()).unwrap_or_else(|| format!("unknown: {prefab}"));
    egui::ComboBox::from_id_salt("insp_fl_prefab").selected_text(label).width(200.0).show_ui(ui, |ui| {
        let mut cat = "";
        for d in catalog() {
            if d.category != cat {
                cat = &d.category;
                ui.label(RichText::new(cat).strong());
            }
            if ui.selectable_label(d.id == *prefab, &d.label).clicked() && d.id != *prefab {
                *prefab = d.id.clone();
                options.clear();
                for o in &d.options {
                    options.insert(o.key.clone(), o.default.clone());
                }
                ch = true;
            }
        }
    });
    ui.end_row();
    let Some(d) = get(prefab) else {
        ui.label("");
        ui.label(RichText::new("Not a known Footlong prefab: H3VR2Lib will skip it.").small().color(egui::Color32::from_rgb(255, 150, 80)));
        ui.end_row();
        return ch;
    };
    let s = d.max - d.min;
    ui.label("");
    ui.label(RichText::new(format!("{} · {} · {} · {:.2} x {:.2} x {:.2} m. The arrow is its front.", d.category, d.kind, d.mount, s.x, s.y, s.z)).small().weak());
    ui.end_row();
    if !d.note.is_empty() {
        ui.label("");
        ui.label(RichText::new(&d.note).small().weak());
        ui.end_row();
    }
    // sosig spawns: pick the sosig by name, plain side and behaviour menus (sosig_picker)
    let sosig = d.id == "sosig_spawn";
    if sosig {
        ch |= crate::sosig_picker::sosig_rows(ui, options);
    }
    let behaviour = options.get("behaviour").and_then(|v| v.as_str()).unwrap_or("default").to_string();
    for o in &d.options {
        if sosig && crate::sosig_picker::hide_generic(&o.key, &behaviour) {
            continue;
        }
        ui.label(if o.label.is_empty() { &o.key } else { &o.label });
        let v = options.entry(o.key.clone()).or_insert_with(|| o.default.clone());
        match o.kind.as_str() {
            "bool" => {
                let mut b = v.as_bool().unwrap_or(false);
                if ui.checkbox(&mut b, "").changed() {
                    *v = json!(b);
                    ch = true;
                }
            }
            "int" => {
                let mut i = v.as_i64().unwrap_or(0);
                if ui.add(egui::DragValue::new(&mut i).range(0..=100000)).changed() {
                    *v = json!(i);
                    ch = true;
                }
            }
            "number" | "float" => {
                let mut f = v.as_f64().unwrap_or(0.0);
                if ui.add(egui::DragValue::new(&mut f).speed(0.01).range(0.0..=100000.0).max_decimals(3)).changed() {
                    *v = json!(f);
                    ch = true;
                }
            }
            "enum" => {
                let mut cur = v.as_str().unwrap_or("").to_string();
                egui::ComboBox::from_id_salt(("insp_fl_opt", o.key.as_str())).selected_text(cur.clone()).show_ui(ui, |ui| {
                    for x in &o.values {
                        if ui.selectable_value(&mut cur, x.clone(), x).changed() {
                            ch = true;
                        }
                    }
                });
                *v = json!(cur);
            }
            _ => {
                let mut t = v.as_str().unwrap_or("").to_string();
                if ui.add(egui::TextEdit::singleline(&mut t).desired_width(220.0)).changed() {
                    *v = json!(t.trim());
                    ch = true;
                }
            }
        }
        ui.end_row();
    }
    ch
}

/// Palette window state.
#[derive(Default)]
pub struct PaletteUi {
    pub open: bool,
    pub filter: String,
}

impl AnvilApp {
    /// Footlong prefabs: one button per game prefab; it lands where the view
    /// looks (on the ground), selected, ready for the move/rotate gizmo.
    pub(crate) fn footlong_prefabs_window(&mut self, ctx: &egui::Context) {
        if !self.fl_prefabs.open {
            return;
        }
        let mut open = true;
        let mut place: Option<String> = None;
        egui::Window::new("Footlong prefabs").open(&mut open).default_width(300.0).default_height(520.0).show(ctx, |ui| {
            ui.label(
                RichText::new("The game's own objects, placed by reference: only the id goes in the .mustard pack, H3VR2Lib spawns the real thing. The box is its real size, the arrow its front.")
                    .small()
                    .weak(),
            );
            ui.horizontal(|ui| {
                ui.label("Filter");
                ui.text_edit_singleline(&mut self.fl_prefabs.filter);
            });
            egui::ScrollArea::vertical().show(ui, |ui| {
                let q = self.fl_prefabs.filter.to_lowercase();
                let mut cat = "";
                for d in catalog() {
                    if !q.is_empty() && !d.label.to_lowercase().contains(&q) && !d.id.contains(&q) {
                        continue;
                    }
                    if d.category != cat {
                        cat = &d.category;
                        ui.add_space(4.0);
                        ui.label(RichText::new(cat).strong());
                    }
                    let b = ui.button(&d.label);
                    let b = if d.note.is_empty() { b } else { b.on_hover_text(&d.note) };
                    if b.clicked() {
                        place = Some(d.id.clone());
                    }
                }
            });
        });
        if !open {
            self.fl_prefabs.open = false;
        }
        if let Some(id) = place {
            let f = self.cam.forward();
            let at = if f.y < -0.05 {
                let t = (-self.cam.pos.y / f.y).clamp(4.0, 80.0);
                self.cam.pos + f * t
            } else {
                self.cam.pos + f * 25.0
            };
            let at = Vec3::new(at.x.round(), at.y.max(0.0).round(), at.z.round());
            self.push_undo();
            let id = self.map.add(new_object(&id, at));
            self.selection = vec![id];
            self.status = "Footlong prefab placed: move and turn it (the arrow is its front). It exports with the .mustard level.".into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Shape;
    use crate::mesh::ModelCache;

    #[test]
    fn sosig_route_and_area_export_in_meters() {
        assert_eq!(parse_patrol("10, 20; -5,7.5 ; bad; 1,2,3"), vec![(10.0, 20.0), (-5.0, 7.5)]);
        let mut m = Map::default();
        let mut s = new_object("sosig_spawn", Vec3::new(10.0, 2.0, 0.0));
        if let Kind::GamePrefab { options, .. } = &mut s.kind {
            options.insert("sosig".into(), json!("office_worker"));
            options.insert("neutral".into(), json!(true));
            options.insert("behaviour".into(), json!("patrol"));
            options.insert("patrol".into(), json!("10,0; 20,10"));
        }
        m.add(s);
        let p = level_json(&m, 0.28);
        let o = &p[0]["options"];
        assert_eq!(o["sosig"], "office_worker");
        assert_eq!(o["neutral"], true);
        assert!((o["wanderRadiusM"].as_f64().unwrap() - 20.0 * 0.28).abs() < 1e-4, "{o}");
        let pts = o["patrolPoints"].as_array().unwrap();
        assert_eq!(pts.len(), 2);
        assert!((pts[1][0].as_f64().unwrap() - 5.6).abs() < 1e-4 && (pts[1][1].as_f64().unwrap() - 0.56).abs() < 1e-4 && (pts[1][2].as_f64().unwrap() - 2.8).abs() < 1e-4);
    }

    #[test]
    fn catalog_has_the_machines_and_doors() {
        for id in ["vendo", "atm", "tippy", "door_metal", "door_armored", "door_tech", "loadout_pod", "item_spawn", "sosig_spawn"] {
            let d = get(id).unwrap_or_else(|| panic!("{id} missing"));
            assert!(d.max.x > d.min.x && d.max.y > d.min.y, "{id} has a size");
        }
        assert!(catalog().len() >= 40);
        let door = get("door_metal").unwrap();
        assert!(door.options.iter().any(|o| o.key == "locked" && o.kind == "bool"));
    }

    #[test]
    fn prefabs_export_as_references_not_geometry() {
        let mut m = Map::default();
        m.name = "Prefab Yard".into();
        m.add(Object::brush(Shape::Box, Vec3::new(40.0, 1.0, 40.0), Vec3::new(0.0, -0.5, 0.0), [120, 120, 120], Material::Concrete));
        let mut atm = new_object("atm", Vec3::new(10.0, 5.0, 0.0));
        atm.rot = Vec3::new(0.0, 90.0, 0.0);
        m.add(atm);
        let mut door = new_object("door_metal", Vec3::new(-5.0, 0.0, 3.0));
        if let Kind::GamePrefab { options, .. } = &mut door.kind {
            options.insert("locked".into(), json!(true));
        }
        m.add(door);
        // survives save / load
        let text = serde_json::to_string(&m).unwrap();
        let back: Map = serde_json::from_str(&text).unwrap();
        assert_eq!(back.objects.len(), 3);

        let lv = crate::export_mustard::level_json(&back, &mut ModelCache::default(), &crate::settings::Settings::default(), 0.28);
        let p = lv["prefabs"].as_array().expect("prefabs");
        assert_eq!(p.len(), 2);
        assert_eq!(p[0]["id"], "atm");
        assert!((p[0]["pos"][0].as_f64().unwrap() - 2.8).abs() < 1e-4);
        let q = &p[0]["rot"];
        assert!((q[1].as_f64().unwrap() - (45f64.to_radians()).sin()).abs() < 1e-3, "yaw 90: {q}");
        assert_eq!(p[1]["options"]["locked"], true);
        assert_eq!(p[1]["options"]["coinCost"], 0);
        // the marker box is not level geometry
        assert_eq!(lv["nonSolid"].as_array().unwrap().len(), 0);
        let glb = crate::blender_export::scene_glb_lightmapped(&back, &mut ModelCache::default(), 0.28, true, None, &Default::default());
        let len = u32::from_le_bytes([glb[12], glb[13], glb[14], glb[15]]) as usize;
        let js: Value = serde_json::from_slice(&glb[20..20 + len]).unwrap();
        assert_eq!(js["meshes"].as_array().map(|a| a.len()).unwrap_or(0), 1, "only the floor has a mesh");
    }

    #[test]
    fn breakables_and_raid_outfit_export_typed() {
        let mut m = Map::default();
        let mut door = new_object("breakable_door", Vec3::new(10.0, 0.0, 0.0));
        if let Kind::GamePrefab { options, .. } = &mut door.kind {
            assert_eq!(options["width"], json!(0.9));
            options.insert("width".into(), json!(1.2));
            options.insert("locked".into(), json!(true));
        }
        m.add(door);
        m.add(new_object("breakable_window", Vec3::new(0.0, 3.0, 0.0)));
        let mut cultist = new_object("sosig_spawn", Vec3::ZERO);
        if let Kind::GamePrefab { options, .. } = &mut cultist.kind {
            options.insert("outfit".into(), json!("cult"));
        }
        m.add(cultist);
        m.add(new_object("sosig_spawn", Vec3::ZERO));
        let p = level_json(&m, 0.28);
        assert_eq!(p[0]["id"], "breakable_door");
        assert_eq!(p[0]["options"]["width"], json!(1.2));
        assert_eq!(p[0]["options"]["height"], json!(2.05));
        assert_eq!(p[0]["options"]["material"], "wood");
        assert_eq!(p[0]["options"]["locked"], true);
        assert_eq!(p[0]["options"]["hinge"], "left");
        assert_eq!(p[0]["options"]["health"], json!(0.0), "0 = the loader's automatic health");
        assert_eq!(p[1]["id"], "breakable_window");
        assert_eq!(p[1]["options"]["width"], json!(1.0));
        assert_eq!(p[2]["options"]["outfit"], "cult");
        assert!(p[3]["options"].get("outfit").is_none(), "no outfit: left out");
    }

    #[test]
    fn marker_mesh_is_real_size() {
        let m = marker_mesh("vendo");
        let (mn, mx) = m.pos.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        let d = get("vendo").unwrap();
        assert!(((mx.x - mn.x) * 0.28 - (d.max.x - d.min.x)).abs() < 0.05);
        assert!(mx.z * 0.28 > d.max.z + 0.1, "the arrow sticks out of the front");
    }
}
