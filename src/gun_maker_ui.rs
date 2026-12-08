//! The Gun Maker panel (shown while the open map is a gun) and starting a Gun Maker window.

use crate::app::AnvilApp;
use crate::gun_maker::{self, HandPose, Point, Role, TEMPLATES};
use crate::gun_ref::{self, Fetch};
use crate::map::{Kind, Material, Object};
use eframe::egui::{self, RichText};
use glam::Vec3;

const FINGERS: [&str; 5] = ["Thumb", "Index", "Middle", "Ring", "Little"];

enum Act {
    Select(Vec<u64>),
    AddPoint(Point),
    Import(Role),
    Export,
    NewWindow(&'static str),
    SetRest(Role),
    Capture(Role),
    Fit,
    Fetch,
}

impl AnvilApp {
    /// This window was opened as a Gun Maker window (`--gun <template>`): start on that template.
    pub(crate) fn start_gun(&mut self, template: &str) {
        self.map = gun_maker::template_map(template);
        self.path = None;
        self.reset_after_load();
        self.dirty = false;
        self.selection = self.map.objects.iter().map(|o| o.id).collect();
        self.focus();
        self.selection.clear();
        self.status = "Gun Maker: 1 stud = 1 cm, the muzzle points along +Z. Move the parts and the arrow points, then Export gun.".into();
    }

    /// File > Gun Maker: a new window, the same size as this one.
    pub(crate) fn open_gun_window(&mut self, ctx: &egui::Context, template: &str) {
        let size = ctx.input(|i| i.viewport().inner_rect).map(|r| [r.width(), r.height()]);
        if let Err(e) = gun_maker::open_window(template, size) {
            self.status = e;
        } else {
            self.status = "Opened a Gun Maker window".into();
        }
    }

    pub(crate) fn gun_maker_window(&mut self, ctx: &egui::Context) {
        let Some(mut spec) = self.map.gun.clone() else { return };
        spec.prune(&self.map);
        let before = spec.clone();
        let mut act: Option<Act> = None;
        // one piece of a moving part (or the magazine) selected = all of it
        if spec.group_moving {
            let mut add = Vec::new();
            for id in &self.selection {
                if let Some(r) = spec.role_of(*id).filter(|r| r.motion().is_some()) {
                    add.extend(spec.group(&self.map, r));
                }
            }
            for id in add {
                if !self.selection.contains(&id) {
                    self.selection.push(id);
                }
            }
        }
        let sel: Vec<u64> = self.selection.clone();
        gun_ref::fetch_missing(&spec);
        let mut prefs = gun_ref::prefs();
        let prefs_before = prefs.clone();
        let fetch = gun_ref::fetch_state();
        if matches!(fetch, Fetch::Running(_)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        egui::Window::new("Gun Maker").id(egui::Id::new("gun_maker")).default_width(360.0).default_pos([330.0, 90.0]).resizable(true).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(ctx.screen_rect().height() - 160.0).show(ui, |ui| {
                // ---- the gun
                egui::Grid::new("gun_info").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut spec.display_name);
                    ui.end_row();
                    ui.label("Id");
                    ui.text_edit_singleline(&mut spec.id).on_hover_text("Lowercase name for files and saves, e.g. golden_deagle");
                    ui.end_row();
                    ui.label("Base gun");
                    ui.text_edit_singleline(&mut spec.base).on_hover_text(
                        "The game gun yours works like: its action, magazines, ammo and sounds come from it. Its spawner name or its RefId (extref://footlong.base/G17Gen3) (extref://...). Pick one close in size.",
                    );
                    ui.end_row();
                    ui.label("Base magazine");
                    ui.text_edit_singleline(&mut spec.magazine_base).on_hover_text(
                        "The game magazine yours is built on (extref://... or its spawner name). It gets your Magazine parts as its model; empty = keep the base gun's magazines as they are.",
                    );
                    ui.end_row();
                    ui.label("Mass (kg)");
                    ui.add(egui::DragValue::new(&mut spec.mass).range(0.0..=30.0).speed(0.01)).on_hover_text("0 = the base gun's");
                    ui.end_row();
                });
                ui.checkbox(&mut spec.hide_base, "Hide the base gun's model (show only yours)");
                ui.label(RichText::new("1 stud = 1 cm. Muzzle along +Z, Y up. Arrows: point = forward, fin = up. Tip: grid 0.5 for 5 mm steps.").weak().small());
                ui.separator();

                // ---- the real game gun, from the player's own game files
                egui::CollapsingHeader::new("Game reference (your game files)").default_open(true).show(ui, |ui| {
                    let have_gun = gun_ref::info(&spec.base).is_some();
                    let have_mag = gun_ref::info(&spec.magazine_base).is_some();
                    ui.horizontal(|ui| {
                        ui.add_enabled(have_gun, egui::Checkbox::new(&mut prefs.show_gun, "Game gun"));
                        ui.add_enabled(have_mag, egui::Checkbox::new(&mut prefs.show_mag, "Game magazine"));
                        ui.checkbox(&mut prefs.show_hands, "Hands").on_hover_text("A grip's hand shows while that grip point is selected");
                    });
                    ui.add(egui::Slider::new(&mut prefs.gun_alpha, 0.1..=1.0).text("see-through ↔ solid"));
                    match &fetch {
                        Fetch::Running(w) => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(format!("Reading {w} from your game files…"));
                            });
                        }
                        Fetch::Failed(e) => {
                            ui.colored_label(egui::Color32::from_rgb(230, 120, 90), e);
                        }
                        Fetch::Done(m) => {
                            ui.label(RichText::new(m).weak().small());
                        }
                        _ => {}
                    }
                    ui.horizontal(|ui| {
                        if ui.button(if have_gun { "Reload from game files" } else { "Get from my game files" }).on_hover_text("Reads the base gun and magazine (meshes, grab points, hand poses) from your own footlong.base.hdog into a cache on this PC. Never put in packs.").clicked() {
                            act = Some(Act::Fetch);
                        }
                        if ui.add_enabled(have_gun, egui::Button::new("Line up with the game gun")).on_hover_text("Moves everything so your main grip is where the game's is, and puts the grips and the seated magazine where the game gun has them (Ctrl+Z undoes it).").clicked() {
                            act = Some(Act::Fit);
                        }
                    });
                    ui.label(RichText::new("The game gun, its magazine and the hands are only shown here: they're never saved in your map or exported.").weak().small());
                    egui::CollapsingHeader::new("Game files").default_open(gun_ref::config().pack.is_empty()).show(ui, |ui| game_files_ui(ui));
                });
                ui.separator();

                // ---- what's selected
                let first = sel.first().copied();
                let point = first.and_then(|id| spec.point_of(id));
                if let (Some(id), Some(p)) = (first, point) {
                    ui.strong(format!("Point: {}", p.label()));
                    if p.is_grip() {
                        if spec.points.iter().any(|t| t.object == id) {
                            let mut pose = spec.points.iter().find(|t| t.object == id).and_then(|t| t.pose.clone()).unwrap_or_default();
                            let using = gun_ref::grip_pose(&before, p, &pose).map(|d| d.name.clone());
                            hand_pose_ui(ui, &mut pose, using);
                            if let Some(tag) = spec.points.iter_mut().find(|t| t.object == id) {
                                tag.pose = Some(pose);
                            }
                        }
                    } else {
                        ui.label(RichText::new(point_help(p)).weak());
                    }
                } else if !sel.is_empty() {
                    let cur = first.and_then(|id| spec.role_of(id));
                    ui.horizontal(|ui| {
                        ui.label(format!("{} selected: part", sel.len()));
                        egui::ComboBox::from_id_salt("gun_role").selected_text(cur.map(|r| r.label()).unwrap_or("not part of the gun")).width(170.0).show_ui(ui, |ui| {
                            if ui.selectable_label(cur.is_none(), "not part of the gun").clicked() {
                                for id in &sel {
                                    spec.set_role(*id, None);
                                }
                            }
                            for r in Role::ALL {
                                if ui.selectable_label(cur == Some(r), r.label()).clicked() {
                                    for id in &sel {
                                        if spec.point_of(*id).is_none() {
                                            spec.set_role(*id, Some(r));
                                        }
                                    }
                                }
                            }
                        });
                    });
                    if let Some(id) = first {
                        if let Some(tag) = spec.parts.iter().find(|p| p.object == id).cloned() {
                            let mut c = tag.collider.clone();
                            ui.horizontal(|ui| {
                                ui.label("Collision");
                                for (k, l) in [("box", "Box"), ("mesh", "Shape (convex)"), ("none", "None")] {
                                    ui.radio_value(&mut c, k.to_string(), l);
                                }
                            });
                            if c != tag.collider {
                                for t in spec.parts.iter_mut().filter(|t| sel.contains(&t.object)) {
                                    t.collider = c.clone();
                                }
                            }
                            if let Some((a, b)) = tag.role.motion() {
                                ui.label(RichText::new(format!("Moves between \"{}\" and \"{}\". Set it up under Moving parts.", a.label(), b.label())).weak().small());
                            }
                        }
                    }
                } else {
                    ui.label(RichText::new("Select a part to give it a role, or a point to set it up.").weak());
                }
                ui.separator();

                // ---- parts
                egui::CollapsingHeader::new("Parts").default_open(true).show(ui, |ui| {
                    for r in Role::ALL {
                        let ids: Vec<u64> = spec.parts.iter().filter(|p| p.role == r).map(|p| p.object).collect();
                        ui.horizontal(|ui| {
                            let txt = if ids.is_empty() { RichText::new(r.label()).weak() } else { RichText::new(format!("{} ({})", r.label(), ids.len())) };
                            ui.label(txt);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Import model…").on_hover_text("A .glb / .gltf / .obj model in meters (it's scaled to cm), as this part").clicked() {
                                    act = Some(Act::Import(r));
                                }
                                if !ids.is_empty() && ui.small_button("Select").clicked() {
                                    act = Some(Act::Select(ids.clone()));
                                }
                            });
                        });
                    }
                });

                // ---- points
                egui::CollapsingHeader::new("Points").default_open(true).show(ui, |ui| {
                    for p in Point::ALL {
                        let have = spec.point_object(&self.map, p);
                        ui.horizontal(|ui| {
                            ui.label(if have.is_some() { RichText::new(p.label()) } else { RichText::new(p.label()).weak() });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match have {
                                Some(id) => {
                                    if ui.small_button("Select").clicked() {
                                        act = Some(Act::Select(vec![id]));
                                    }
                                }
                                None => {
                                    if ui.small_button("Add").clicked() {
                                        act = Some(Act::AddPoint(p));
                                    }
                                }
                            });
                        });
                    }
                });

                // ---- motion read-outs
                egui::CollapsingHeader::new("Moving parts").default_open(true).show(ui, |ui| {
                    ui.label(RichText::new("1. Set rest while the part is where it rests. 2. Move or turn it with the gizmo to its other end (slide back, trigger pulled…). 3. Capture: that's saved and the part goes back to rest.").weak().small());
                    ui.checkbox(&mut spec.group_moving, "Select a moving part's pieces (and the magazine's points) together");
                    let mut any = false;
                    for r in Role::ALL {
                        let Some((a, b)) = r.motion() else { continue };
                        if !spec.parts.iter().any(|p| p.role == r) {
                            continue;
                        }
                        any = true;
                        let ends = (spec.point_object(&self.map, a).and_then(|i| self.map.get(i)), spec.point_object(&self.map, b).and_then(|i| self.map.get(i)));
                        ui.horizontal(|ui| {
                            ui.strong(r.label());
                            if let (Some(oa), Some(ob)) = ends {
                                let cm = (ob.pos - oa.pos).length();
                                let deg = oa.rotation().angle_between(ob.rotation()).to_degrees();
                                ui.label(RichText::new(format!("{cm:.1} cm, {deg:.0}°")).weak());
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.small_button("Set rest").on_hover_text("Where its pieces are now is where it rests").clicked() {
                                act = Some(Act::SetRest(r));
                            }
                            if ui.small_button(format!("Capture: {}", short_end(b))).on_hover_text(format!("Saves how far you moved or turned it since Set rest as \"{}\", then puts it back", b.label())).clicked() {
                                act = Some(Act::Capture(r));
                            }
                            if ends.0.is_some() && ends.1.is_some() {
                                let t = prefs.preview.entry(r).or_insert(0.0);
                                ui.add(egui::Slider::new(t, 0.0..=1.0).show_value(false)).on_hover_text("Preview: a ghost of the part between rest and its other end");
                            }
                        });
                    }
                    if !any {
                        ui.label(RichText::new("Give parts a moving role (slide, trigger, magazine…) to set up how they move.").weak());
                    }
                });
                ui.separator();

                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Export gun (.mustard)…").strong()).clicked() {
                        act = Some(Act::Export);
                    }
                    ui.menu_button("New gun window", |ui| {
                        for (k, l) in TEMPLATES {
                            if ui.button(l).clicked() {
                                ui.close_menu();
                                act = Some(Act::NewWindow(k));
                            }
                        }
                    });
                });
            });
        });

        if prefs.show_gun != prefs_before.show_gun || prefs.show_mag != prefs_before.show_mag || prefs.show_hands != prefs_before.show_hands || prefs.gun_alpha != prefs_before.gun_alpha || prefs.preview != prefs_before.preview {
            gun_ref::set_prefs(prefs);
        }
        if spec != before {
            if !self.inspector_editing {
                self.push_undo();
                self.inspector_editing = true;
            }
            self.map.gun = Some(spec);
            self.dirty = true;
        }
        match act {
            Some(Act::Select(ids)) => {
                self.selection = ids;
                self.focus();
            }
            Some(Act::AddPoint(p)) => self.add_gun_point(p),
            Some(Act::Import(r)) => self.import_gun_model(r),
            Some(Act::Export) => self.export_gun(),
            Some(Act::NewWindow(t)) => self.open_gun_window(ctx, t),
            Some(Act::SetRest(r)) => self.gun_edit(|m| gun_maker::set_rest(m, r)),
            Some(Act::Capture(r)) => self.gun_edit(|m| gun_maker::capture_moved(m, r)),
            Some(Act::Fit) => self.gun_edit(gun_ref::fit_to_game),
            Some(Act::Fetch) => {
                if let Some(s) = &self.map.gun {
                    let refs: Vec<String> = [&s.base, &s.magazine_base].into_iter().filter(|r| r.contains("://")).cloned().collect();
                    gun_ref::fetch(refs, Vec::new());
                }
            }
            None => {}
        }
    }

    /// An undoable change to the gun map; the status line says how it went.
    fn gun_edit(&mut self, f: impl FnOnce(&mut crate::map::Map) -> Result<String, String>) {
        let mut m = self.map.clone();
        match f(&mut m) {
            Ok(msg) => {
                self.push_undo();
                self.map = m;
                self.dirty = true;
                self.scene_cache.clear();
                self.status = msg;
            }
            Err(e) => self.status = e,
        }
    }

    fn gun_folder(&mut self, name: &str) -> u64 {
        match self.map.folders.iter().find(|f| f.name == name) {
            Some(f) => f.id,
            None => self.map.add_folder(name, None),
        }
    }

    fn add_gun_point(&mut self, p: Point) {
        self.push_undo();
        // next to its partner if it has one (the other end of the same motion), else the origin
        let near = Role::ALL
            .iter()
            .filter_map(|r| r.motion())
            .find_map(|(a, b)| if a == p { Some(b) } else if b == p { Some(a) } else { None })
            .and_then(|o| self.map.gun.as_ref().and_then(|s| s.point_object(&self.map, o)))
            .and_then(|id| self.map.get(id))
            .map(|o| (o.pos, o.rot));
        let folder = self.gun_folder("Gun points");
        let (pos, rot) = near.unwrap_or((Vec3::ZERO, Vec3::ZERO));
        let mut o = Object::new(gun_maker::point_marker(), pos + Vec3::Y * 0.01, gun_maker::point_color(p), Material::Neon);
        o.rot = rot;
        o.name = format!("• {}", p.label());
        o.collide = false;
        o.folder = Some(folder);
        let id = self.map.add(o);
        if let Some(spec) = self.map.gun.as_mut() {
            let pose = p.is_grip().then(|| HandPose { trigger_finger: p == Point::GripMain, ..HandPose::default() });
            spec.points.push(gun_maker::PointTag { object: id, point: p, pose });
        }
        self.selection = vec![id];
        self.dirty = true;
        self.status = format!("Added point: {}. Move it with the gizmo.", p.label());
    }

    fn import_gun_model(&mut self, role: Role) {
        let Some(f) = rfd::FileDialog::new().add_filter("3D model (meters)", &["glb", "gltf", "obj", "stl"]).pick_file() else { return };
        let path = f.to_string_lossy().to_string();
        self.models.forget(&path);
        self.scene_cache.clear();
        if let Err(e) = self.models.get(&path) {
            self.status = format!("{}: {e}", f.display());
            return;
        }
        self.push_undo();
        let folder = self.gun_folder("Gun parts");
        // models are in meters; a gun map is in cm
        let mut o = Object::new(Kind::Prop { model: path.clone(), scale: Vec3::splat(100.0), roblox_mesh_id: String::new() }, Vec3::ZERO, [255, 255, 255], Material::SmoothPlastic);
        o.name = f.file_stem().and_then(|s| s.to_str()).unwrap_or("model").to_string();
        o.folder = Some(folder);
        let id = self.map.add(o);
        if let Some(spec) = self.map.gun.as_mut() {
            spec.set_role(id, Some(role));
        }
        self.selection = vec![id];
        self.focus();
        self.dirty = true;
        self.status = format!("Imported {} as the {}. Its materials (normal, metal, roughness, see-through) come along.", f.display(), role.label());
    }

    pub(crate) fn export_gun(&mut self) {
        let Some(spec) = &self.map.gun else { return };
        let name = format!("{}.mustard", crate::export_mustard::slug(&spec.id));
        let Some(p) = rfd::FileDialog::new().add_filter("Footlong item pack", &["mustard"]).set_file_name(name).save_file() else { return };
        self.status = match gun_maker::export(&self.map, &mut self.models, &p) {
            Ok(m) => m,
            Err(e) => format!("Export failed: {e}"),
        };
    }
}

fn hand_pose_ui(ui: &mut egui::Ui, pose: &mut HandPose, using: Option<String>) {
    egui::Grid::new("hand_pose").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label("Start from");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut pose.base).desired_width(150.0).hint_text("the base gun's")).on_hover_text("Empty = the base gun's own pose for this grip. Or a game hand pose's name.");
            ui.menu_button("Pick…", |ui| {
                let names = gun_ref::pose_names();
                if names.is_empty() {
                    ui.label("Get the game reference first (Game reference above).");
                }
                let q = pose.base.to_ascii_lowercase();
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    if ui.button("(the base gun's own)").clicked() {
                        pose.base.clear();
                        ui.close_menu();
                    }
                    for n in names.iter().filter(|n| q.is_empty() || n.to_ascii_lowercase().contains(&q)).take(200) {
                        if ui.button(n).clicked() {
                            pose.base = n.clone();
                            ui.close_menu();
                        }
                    }
                });
            });
        });
        ui.end_row();
        ui.label("");
        ui.label(RichText::new(match &using {
            Some(n) => format!("Showing the game's \"{n}\" pose"),
            None if pose.base.trim().is_empty() => "No game pose yet: get the game reference above".to_string(),
            None => "Getting that pose from your game files…".to_string(),
        }).weak().small());
        ui.end_row();
        ui.label("Hands");
        egui::ComboBox::from_id_salt("pose_hand").selected_text(pose.hand.clone()).show_ui(ui, |ui| {
            for h in ["both", "right", "left"] {
                ui.selectable_value(&mut pose.hand, h.to_string(), h);
            }
        });
        ui.end_row();
        for (i, f) in FINGERS.iter().enumerate() {
            ui.label(*f);
            ui.add(egui::Slider::new(&mut pose.curl[i], -1.0..=1.0).text("open ↔ fist"));
            ui.end_row();
        }
    });
    ui.checkbox(&mut pose.trigger_finger, "Index finger on the trigger");
    ui.label(RichText::new("The arrow is where the hand holds: point = along the fingers' wrap (toward the muzzle), fin = back of the hand.").weak().small());
}

/// "Slide: fully back" -> "fully back".
fn short_end(p: Point) -> &'static str {
    let l = p.label();
    l.split_once(": ").map(|(_, b)| b).unwrap_or(l)
}

/// Paths to the player's game pack and the extractor (saved on this PC only).
pub(crate) fn game_files_ui(ui: &mut egui::Ui) {
    let mut c = gun_ref::config();
    let before = c.clone();
    egui::Grid::new("game_files").num_columns(3).spacing([6.0, 4.0]).show(ui, |ui| {
        let row = |ui: &mut egui::Ui, label: &str, v: &mut String, hint: &str, pick: Option<(&str, &[&str])>, folder: bool| {
            ui.label(label);
            ui.add(egui::TextEdit::singleline(v).desired_width(170.0).hint_text(hint));
            if ui.small_button("…").clicked() {
                let d = rfd::FileDialog::new();
                let got = if folder {
                    d.pick_folder()
                } else if let Some((n, ext)) = pick {
                    d.add_filter(n, ext).pick_file()
                } else {
                    d.pick_file()
                };
                if let Some(p) = got {
                    *v = p.to_string_lossy().to_string();
                }
            }
            ui.end_row();
        };
        row(ui, "Game pack", &mut c.pack, "footlong.base.hdog", Some(("Footlong pack", &["hdog"])), false);
        row(ui, "HdogViewer", &mut c.viewer, "folder with hdogview/", None, true);
        row(ui, "Extractor", &mut c.script, "tools/game_reference.py", Some(("Python", &["py"])), false);
        row(ui, "Python", &mut c.python, "python", Some(("Program", &["exe"])), false);
    });
    ui.label(RichText::new("Your own copy of the game (pulled from your headset). Read on this PC only.").weak().small());
    if c != before {
        let _ = gun_ref::save_config(&c);
    }
}

fn point_help(p: Point) -> &'static str {
    match p {
        Point::Muzzle => "Bullets and the flash leave here, along the arrow.",
        Point::EjectPort => "Spent casings fly out along the arrow.",
        Point::SightRear | Point::SightFront => "The aiming line runs from the rear sight through the front sight.",
        Point::StockEnd => "Where the stock meets the shoulder.",
        Point::MagSeated => "Where the magazine sits when it's in (its pivot). Line the magazine part up with it.",
        Point::MagStart => "Where the magazine starts sliding in: it moves from here to the seated point as it's inserted.",
        Point::MagEject => "Where a dropped magazine slides out to before it falls free.",
        Point::SlideBack | Point::BoltBack | Point::ChargingBack => "The other end of the travel: how far it goes back.",
        Point::TriggerPulled | Point::HammerCocked | Point::SafetyOn | Point::SelectorAuto => "The part's pose at the other end: turn (or move) this arrow.",
        _ => "The part's pivot at rest: the part turns or slides around this point.",
    }
}
