//! The Gun Maker panel (shown while the open map is a gun) and starting a Gun Maker window.

use crate::app::AnvilApp;
use crate::gun_maker::{self, HandPose, Point, Role, STARTERS};
use crate::gun_ref::{self, Fetch};
use crate::maker_ref::{self, Issue, RefAct, Step};
use crate::map::{Kind, Material, Object};
use eframe::egui::{self, RichText};
use glam::Vec3;

const FINGERS: [&str; 5] = ["Thumb", "Index", "Middle", "Ring", "Little"];

enum Act {
    Select(Vec<u64>),
    AddPoint(Point),
    /// None: roles from the parts' names.
    Import(Option<Role>),
    Split(crate::scene_import::Cut),
    Export,
    NewWindow(String),
    SetRest(Role),
    Capture(Role),
    Fit,
    /// Hold the handguard anywhere along it (true), or in one place again.
    HoldAlong(bool),
    /// This map's own hand poses into a finished pack of the same gun.
    HandsIntoPack,
    Ref(RefAct),
}

impl AnvilApp {
    /// This window was opened as a Gun Maker window (`--gun <base>`): start on that game gun. `base` is a RefId,
    /// optionally "reskin:" or "attachment:" first; old names ("glock19", "m4") still work.
    pub(crate) fn start_gun(&mut self, template: &str) {
        let (kind, reskin, base) = gun_maker::parse_start(template);
        self.map = gun_maker::new_gun(base, kind, reskin);
        self.path = None;
        self.reset_after_load();
        self.dirty = false;
        self.selection = self.map.objects.iter().map(|o| o.id).collect();
        self.focus();
        self.selection.clear();
        self.status = "Gun Maker: the game's own model shows from your game files, with every point where the game has it. 1 stud = 1 cm, muzzle along +Z.".into();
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
        gun_ref::ensure_setup();
        gun_ref::fetch_missing(&spec);
        maker_ref::clear_hover_pose();
        let mut prefs = gun_ref::prefs();
        let prefs_before = prefs.clone();
        let fetch = gun_ref::fetch_state();
        if matches!(fetch, Fetch::Running(_)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        // a new gun: its points go where the game has them as soon as the game data is read
        if spec.layout_pending && gun_ref::info(&spec.base).is_some_and(|i| i.format >= gun_ref::INFO_FORMAT) {
            let mut m = self.map.clone();
            if let Ok(msg) = gun_ref::start_from_layout(&mut m) {
                self.map = m;
                self.scene_cache.clear();
                self.status = msg;
                return;
            }
        }
        let info = gun_ref::info(&spec.base);
        let defs = gun_ref::defs();

        egui::Window::new("Gun Maker").id(egui::Id::new("gun_maker")).default_width(360.0).default_height(ctx.screen_rect().height() - 220.0).default_pos([256.0, 84.0]).resizable(true).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(ctx.screen_rect().height() - 160.0).show(ui, |ui| {
                // ---- what to do, in order (folded for a gun that has it all)
                let issues = gun_issues(&self.map, &before);
                let steps = gun_steps(&self.map, &before, &issues);
                egui::CollapsingHeader::new(RichText::new("Steps: your first gun").strong()).id_salt("gun_steps").default_open(steps.iter().any(|s| !s.done)).show(ui, |ui| {
                    if let Some(id) = maker_ref::checklist_ui(ui, &steps) {
                        act = Some(Act::Select(vec![id]));
                    }
                });
                ui.separator();
                // ---- the gun
                egui::Grid::new("gun_info").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut spec.display_name);
                    ui.end_row();
                    ui.label("Id");
                    ui.text_edit_singleline(&mut spec.id).on_hover_text("Lowercase name for files and saves, e.g. golden_deagle");
                    ui.end_row();
                    ui.label(if spec.is_attachment() { "Base attachment" } else { "Base gun" });
                    ui.text_edit_singleline(&mut spec.base).on_hover_text(
                        "The game gun yours works like: its action, magazines, ammo and sounds come from it. Its spawner name or its RefId (extref://footlong.base/G17Gen3) (extref://...). Pick one close in size.",
                    );
                    ui.end_row();
                    if !spec.is_attachment() {
                        ui.label("Base magazine");
                        ui.text_edit_singleline(&mut spec.magazine_base).on_hover_text(
                            "The game magazine yours is built on (extref://... or its spawner name). It gets your Magazine parts as its model; empty = keep the base gun's magazines as they are.",
                        );
                        ui.end_row();
                    }
                    ui.label("Mass (kg)");
                    ui.add(egui::DragValue::new(&mut spec.mass).range(0.0..=30.0).speed(0.01)).on_hover_text("0 = the base gun's");
                    ui.end_row();
                });
                crate::gun_settings_ui::reskin_ui(ui, &mut spec.mode, &mut spec.hide_base, &mut spec.skins, info.as_deref());
                if !spec.is_reskin() {
                    ui.checkbox(&mut spec.hide_base, "Hide the base's model in the game (show only yours)");
                }
                if !spec.is_attachment() {
                    egui::CollapsingHeader::new("Gun settings").id_salt("gun_settings_h").show(ui, |ui| {
                        crate::gun_settings_ui::settings_ui(ui, &mut spec, info.as_deref(), &defs);
                    });
                    egui::CollapsingHeader::new("Sounds").id_salt("gun_sounds_h").show(ui, |ui| {
                        crate::gun_settings_ui::sounds_ui(ui, &mut spec, info.as_deref(), &defs);
                    });
                } else {
                    egui::CollapsingHeader::new("Attachment").id_salt("gun_attach_h").default_open(true).show(ui, |ui| {
                        crate::gun_settings_ui::attachment_ui(ui, &mut spec, info.as_deref(), &defs);
                    });
                }
                ui.label(RichText::new("1 stud = 1 cm. Muzzle along +Z, Y up. Arrows: point = forward, fin = up. Tip: grid 0.5 for 5 mm steps.").weak().small());
                ui.separator();

                // ---- the real game guns and hands, from the player's own game files
                egui::CollapsingHeader::new("Game reference (your game files)").default_open(true).show(ui, |ui| {
                    if let Some(a) = maker_ref::reference_ui(ui, &mut prefs, &before.base, true) {
                        act = Some(match a {
                            RefAct::LineUp => Act::Fit,
                            a => Act::Ref(a),
                        });
                    }
                    if let Some(info) = gun_ref::info(prefs.reference_or(&before.base)) {
                        if !info.mounts.is_empty() {
                            egui::CollapsingHeader::new(format!("Its mounts ({}): rail points 1-8 move these", info.mounts.len())).id_salt("ref_mounts").show(ui, |ui| {
                                for (i, m) in info.mounts.iter().enumerate() {
                                    let kind = m.kind.rsplit('/').next().unwrap_or("");
                                    ui.label(RichText::new(format!("{}. {} ({kind}{})", i + 1, m.name.trim_start_matches('_'), if m.length > 0.0 { format!(", {:.0} cm", m.length * 100.0) } else { String::new() })).small());
                                }
                            });
                        }
                    }
                });
                ui.separator();

                // ---- what's selected
                let first = sel.first().copied();
                let point = first.and_then(|id| spec.point_of(id));
                if let (Some(id), Some(p)) = (first, point) {
                    ui.horizontal(|ui| {
                        let c = p.color();
                        ui.label(RichText::new(format!(" {} ", p.icon())).monospace().strong().color(egui::Color32::BLACK).background_color(egui::Color32::from_rgb(c[0], c[1], c[2])));
                        ui.strong(p.label());
                    });
                    ui.label(RichText::new(p.help()).weak());
                    if p.is_grip() {
                        if spec.points.iter().any(|t| t.object == id) {
                            let mut pose = spec.points.iter().find(|t| t.object == id).and_then(|t| t.pose.clone()).unwrap_or_default();
                            let using = gun_ref::grip_pose(&before, p, &pose).map(|d| d.name.clone());
                            base_grab_ui(ui, &mut pose, gun_ref::info(&before.base).as_deref(), p);
                            if let Some(g) = crate::hand_pose_ui::grip(&self.map, id, &pose) {
                                crate::hand_pose_ui::panel(ui, &mut pose, &mut self.pose_edit, &g);
                            }
                            hand_pose_ui(ui, &mut pose, using);
                            if p == Point::GripSupport {
                                if let Some(on) = hold_along_ui(ui, &mut pose, &self.map, &before) {
                                    act = Some(Act::HoldAlong(on));
                                }
                            }
                            if let Some(tag) = spec.points.iter_mut().find(|t| t.object == id) {
                                tag.pose = Some(pose);
                            }
                        }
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
                    ui.label(RichText::new("Select a part to give it a role, or a point to set it up. Hover a point's label in the 3D view to see what it does.").weak());
                }
                ui.separator();

                // ---- parts
                egui::CollapsingHeader::new("Parts").default_open(true).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Import model in parts…").on_hover_text("A file with several objects comes in as separate parts, each with a role guessed from its name (you can change them). You can also drop the file on the window.").clicked() {
                            act = Some(Act::Import(None));
                        }
                        if sel.iter().any(|id| self.map.get(*id).is_some_and(|o| matches!(o.kind, Kind::Prop { .. }))) {
                            ui.menu_button("Split selected", |ui| {
                                if ui.button("Into loose pieces").clicked() {
                                    act = Some(Act::Split(crate::scene_import::Cut::Loose));
                                    ui.close_menu();
                                }
                                if ui.button("By material").clicked() {
                                    act = Some(Act::Split(crate::scene_import::Cut::Material));
                                    ui.close_menu();
                                }
                            });
                        }
                    });
                    for r in Role::ALL {
                        let ids: Vec<u64> = spec.parts.iter().filter(|p| p.role == r).map(|p| p.object).collect();
                        ui.horizontal(|ui| {
                            let txt = if ids.is_empty() { RichText::new(r.label()).weak() } else { RichText::new(format!("{} ({})", r.label(), ids.len())) };
                            ui.label(txt);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Import model…").on_hover_text("An .fbx, .glb, .gltf, .obj or .stl model in meters (it's scaled to cm), as this part").clicked() {
                                    act = Some(Act::Import(Some(r)));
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
                    ui.label(RichText::new("Each point is a coloured arrow in the views: the point = forward, the fin = up. Hover a name for what it does.").weak().small());
                    for p in Point::ALL {
                        let have = spec.point_object(&self.map, p);
                        ui.horizontal(|ui| {
                            let c = p.color();
                            let c = if have.is_some() { egui::Color32::from_rgb(c[0], c[1], c[2]) } else { egui::Color32::from_gray(70) };
                            ui.label(RichText::new(format!(" {} ", p.icon())).monospace().small().color(egui::Color32::BLACK).background_color(c));
                            ui.label(if have.is_some() { RichText::new(p.label()) } else { RichText::new(p.label()).weak() }).on_hover_text(p.help());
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

                egui::CollapsingHeader::new("Checks before export").default_open(true).show(ui, |ui| {
                    maker_ref::issues_ui(ui, &issues);
                });
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Export gun (.mustard)…").strong()).clicked() {
                        if issues.iter().any(|i| i.error) {
                            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("gun_confirm_export"), true));
                        } else {
                            act = Some(Act::Export);
                        }
                    }
                    if ui.button("Hands into a finished pack…").on_hover_text("For a pack that has more in it than this map (stocks, mounts...): puts your own hand poses and the handguard line into it and changes nothing else").clicked() {
                        act = Some(Act::HandsIntoPack);
                    }
                    ui.menu_button("New window", |ui| {
                        for (k, l) in STARTERS {
                            if ui.button(l).clicked() {
                                ui.close_menu();
                                act = Some(Act::NewWindow(k.to_string()));
                            }
                        }
                        let r = prefs.reference_or(&before.base).to_string();
                        if !r.is_empty() {
                            let n = gun_ref::short(&r);
                            if ui.button(format!("Reskin of {n}")).clicked() {
                                ui.close_menu();
                                act = Some(Act::NewWindow(format!("reskin:{r}")));
                            }
                            if ui.button(format!("Attachment based on {n}")).clicked() {
                                ui.close_menu();
                                act = Some(Act::NewWindow(format!("attachment:{r}")));
                            }
                        }
                    });
                });
            });
        });

        if ctx.data(|d| d.get_temp::<bool>(egui::Id::new("gun_confirm_export")).unwrap_or(false)) {
            if let Some(go) = maker_ref::confirm_export_ui(ctx, "gun_confirm_window", &gun_issues(&self.map, &before)) {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("gun_confirm_export"), false));
                if go {
                    act = Some(Act::Export);
                }
            }
        }
        if prefs.show_gun != prefs_before.show_gun
            || prefs.show_mag != prefs_before.show_mag
            || prefs.show_hands != prefs_before.show_hands
            || prefs.gun_alpha != prefs_before.gun_alpha
            || prefs.preview != prefs_before.preview
            || prefs.reference != prefs_before.reference
            || prefs.glove != prefs_before.glove
            || prefs.labels != prefs_before.labels
        {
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
            Some(Act::Split(c)) => self.split_selection(c),
            Some(Act::Export) => self.export_gun(),
            Some(Act::HandsIntoPack) => self.hands_into_pack(),
            Some(Act::NewWindow(t)) => self.open_gun_window(ctx, &t),
            Some(Act::SetRest(r)) => self.gun_edit(|m| gun_maker::set_rest(m, r)),
            Some(Act::Capture(r)) => self.gun_edit(|m| gun_maker::capture_moved(m, r)),
            Some(Act::Fit) => self.gun_edit(gun_ref::fit_to_game),
            Some(Act::HoldAlong(on)) => {
                let mut models = std::mem::take(&mut self.models);
                self.gun_edit(|m| if on { crate::grab_line::hold_along(m, &mut models) } else { crate::grab_line::hold_one_place(m) });
                self.models = models;
            }
            Some(Act::Ref(RefAct::Fetch(refs))) => gun_ref::fetch(refs, Vec::new()),
            Some(Act::Ref(RefAct::Setup)) => gun_ref::fetch_setup(),
            Some(Act::Ref(RefAct::StartFromLayout)) => self.gun_edit(gun_ref::start_from_layout),
            Some(Act::Ref(RefAct::UseAsBase(r))) => {
                self.push_undo();
                if let Some(g) = self.map.gun.as_mut() {
                    g.base = r.clone();
                }
                let mut p = gun_ref::prefs();
                p.reference.clear();
                gun_ref::set_prefs(p);
                self.dirty = true;
                self.status = format!("Base gun is now {}: yours works like it in the game.", gun_ref::short(&r));
            }
            Some(Act::Ref(RefAct::LineUp)) => self.gun_edit(gun_ref::fit_to_game),
            None => {}
        }
        self.pose_wrap_pressed();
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
            .find_map(|(a, b)| {
                if a == p {
                    Some(b)
                } else if b == p {
                    Some(a)
                } else {
                    None
                }
            })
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
            let pose = p.is_grip().then(|| HandPose { trigger_finger: p == Point::GripMain, rotate: p.is_extra_grip(), ..HandPose::default() });
            spec.points.push(gun_maker::PointTag { object: id, point: p, pose });
        }
        self.selection = vec![id];
        self.dirty = true;
        self.status = format!("Added point: {}. Move it with the gizmo.", p.label());
    }

    fn import_gun_model(&mut self, role: Option<Role>) {
        let Some(files) = rfd::FileDialog::new().add_filter("3D model (meters)", &["fbx", "glb", "gltf", "obj", "stl"]).pick_files() else { return };
        self.import_model_files(files, crate::model_parts_ui::Target::Gun(role));
    }

    fn hands_into_pack(&mut self) {
        let dialog = || rfd::FileDialog::new().add_filter("Footlong item pack", &["mustard"]);
        let Some(src) = dialog().set_title("The finished pack").pick_file() else { return };
        let done = std::fs::read(&src).map_err(|e| format!("Couldn't read {}: {e}", src.display())).and_then(|b| crate::grab_line::hands_into_pack(&self.map, &b));
        let (bytes, what) = match done {
            Ok(d) => d,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let Some(dst) = dialog().set_title("Save the pack with your hands in it").set_file_name(name).save_file() else { return };
        self.status = match crate::fsx::write_atomic(&dst, &bytes) {
            Ok(()) => format!("Saved {}: {what}", dst.display()),
            Err(e) => format!("Could not write {}: {e}", dst.display()),
        };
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

/// Which of the base gun's grabs a grip point moves (needed for the Other grabs).
fn base_grab_ui(ui: &mut egui::Ui, pose: &mut HandPose, info: Option<&gun_ref::RefInfo>, p: Point) {
    let Some(info) = info else { return };
    let name = |i: u32| {
        info.grips.get(i as usize).map(|g| format!("{i}. {}{}", g.name.trim_start_matches('_'), if g.active { "" } else { " (off)" })).unwrap_or_else(|| format!("{i}. (not in the base gun)"))
    };
    let auto = if matches!(p, Point::GripMain | Point::GripSupport | Point::GripSlide) { "picked by the point" } else { "pick one" };
    ui.horizontal(|ui| {
        ui.label("Base grab");
        egui::ComboBox::from_id_salt("base_grab")
            .selected_text(pose.index.map(name).unwrap_or_else(|| auto.to_string()))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut pose.index, None, auto);
                for i in 0..info.grips.len() as u32 {
                    ui.selectable_value(&mut pose.index, Some(i), name(i));
                }
            })
            .response
            .on_hover_text("The base gun's grab this grip moves and turns, by its number in the game's list. Grabs you don't move stay where the base gun has them.");
    });
}

/// The support grip on a handguard: one place, or anywhere along it. Some(true) = measure it, Some(false) = one place.
fn hold_along_ui(ui: &mut egui::Ui, pose: &mut HandPose, map: &crate::map::Map, spec: &gun_maker::GunSpec) -> Option<bool> {
    let mut out = None;
    let ends = spec.point_object(map, Point::GripSupport).zip(spec.point_object(map, Point::SupportEnd)).and_then(|(a, b)| Some((map.get(a)?.pos, map.get(b)?.pos)));
    let Some((a, b)) = ends else {
        if ui
            .button("Hold anywhere along the handguard")
            .on_hover_text("Measures the handguard and lets the hand take it anywhere between its ends, not only here. Not for a pump: its hand has to stay put to work the action.")
            .clicked()
        {
            out = Some(true);
        }
        return out;
    };
    ui.label(format!("The hand can hold {:.0} cm of the handguard, from here (G2) to its front end (G2+).", (b - a).length()));
    ui.horizontal(|ui| {
        if ui.button("Measure again").on_hover_text("Puts both ends where the handguard starts and stops").clicked() {
            out = Some(true);
        }
        if ui.button("One place only").clicked() {
            out = Some(false);
        }
        let mut slide = !pose.line_fixed;
        if ui.checkbox(&mut slide, "Hand can slide while holding").on_hover_text("Off: it stays where it took hold").changed() {
            pose.line_fixed = !slide;
        }
    });
    out
}

fn hand_pose_ui(ui: &mut egui::Ui, pose: &mut HandPose, using: Option<String>) {
    // your own fingers replace the game's pose and everything set on top of it
    let own = pose.custom.is_some();
    if !own {
        ui.label("Hand pose (the game's own; hover one to preview it on the hand):");
        maker_ref::pose_picker_ui(ui, &mut pose.base, using.clone(), "The base gun's");
    }
    egui::Grid::new("hand_pose").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label("Showing");
        ui.label(
            RichText::new(match &using {
                _ if own => "your own pose".to_string(),
                Some(n) => format!("the game's \"{n}\" pose"),
                None if pose.base.trim().is_empty() => "no game pose yet: read your game files (Game reference)".to_string(),
                None => "reading that pose from your game files…".to_string(),
            })
            .weak()
            .small(),
        );
        ui.end_row();
        ui.label("Hands");
        egui::ComboBox::from_id_salt("pose_hand").selected_text(pose.hand.clone()).show_ui(ui, |ui| {
            for h in ["both", "right", "left"] {
                ui.selectable_value(&mut pose.hand, h.to_string(), h);
            }
        });
        ui.end_row();
        for (i, f) in FINGERS.iter().enumerate().filter(|_| !own) {
            ui.label(*f);
            ui.add(egui::Slider::new(&mut pose.curl[i], -1.0..=1.0).text("open ↔ fist")).on_hover_text("On top of the game pose: 0 = as the pose has it");
            ui.end_row();
        }
    });
    ui.checkbox(&mut pose.trigger_finger, "Index finger on the trigger");
    if !own {
        ui.horizontal(|ui| {
            let mut on = pose.rake.is_some();
            if ui.checkbox(&mut on, "Grip angle").on_hover_text("The real grip's angle from vertical, top toward the muzzle (a pistol grip about 20-30, a rifle wrist 30-55). The game turns the hand about the palm to it, whatever angle its pose was made for. The hand shown here is turned the same way.").changed() {
                pose.rake = on.then_some(25.0);
            }
            if let Some(r) = &mut pose.rake {
                ui.add(egui::DragValue::new(r).range(-80.0..=80.0).speed(0.5).suffix("°"));
            }
        });
    }
    ui.checkbox(&mut pose.off, "Switch this grab off").on_hover_text("For a base grab your gun has no use for (an Other grab picked by number): no hand can take it.");
    ui.checkbox(&mut pose.rotate, "Turn the hand with the arrow").on_hover_text(
        "On: the game turns this grip to the arrow's angle (a rifle wrist on a pistol-grip base, a bolt knob on the other side). Off: the hand keeps the base gun's angle and only moves. \"Line up with the game\" sets the arrows to the game's own angles.",
    );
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

/// The first-gun checklist, ticked from the map as it is.
fn gun_steps(map: &crate::map::Map, spec: &gun_maker::GunSpec, issues: &[Issue]) -> Vec<Step> {
    let pt = |p: Point| spec.point_object(map, p);
    let has_mag = spec.parts.iter().any(|t| t.role == Role::Magazine) || !spec.magazine_base.trim().is_empty();
    let imported = spec.parts.iter().any(|t| map.get(t.object).is_some_and(|o| matches!(&o.kind, Kind::Prop { model, .. } if !gun_ref::is_game_asset(model))));
    let moving: Vec<Role> = Role::ALL.into_iter().filter(|r| r.motion().is_some() && *r != Role::Magazine && spec.parts.iter().any(|t| t.role == *r)).collect();
    let moves_set = moving.iter().all(|r| {
        let (a, b) = r.motion().unwrap();
        match (pt(a).and_then(|i| map.get(i)), pt(b).and_then(|i| map.get(i))) {
            (Some(x), Some(y)) => (x.pos - y.pos).length() > 0.05 || x.rotation().angle_between(y.rotation()) > 0.02,
            _ => false,
        }
    });
    vec![
        Step::new(
            "Show Anvil your game files",
            gun_ref::is_set_up(),
            "Game reference > Game files: pick footlong.base.hdog. Anvil reads the real guns, gloves and hand poses from it (on this PC only).",
        ),
        Step::new(
            "Pick the base gun",
            !spec.base.trim().is_empty() && gun_ref::info(&spec.base).is_some(),
            "The game gun yours works like (action, ammo, sounds). Pick it as the Reference, then \"Use as base gun\". It shows see-through to size your model against.",
        ),
        if spec.is_reskin() {
            Step::new(
                "Paint your textures",
                !spec.skins.is_empty(),
                "Reskin: pick each piece's colour texture (your own PNG, painted on the game model's UVs: \"Game texture\" shows the original to paint over).",
            )
        } else {
            Step::new(
                "Bring in your model",
                imported,
                "Parts > Frame > Import model… (a .glb/.obj in meters), lined up on the game's model. Moving pieces (slide, trigger, magazine) go in as their own parts.",
            )
        },
        Step::new(
            "Main grip: where your hand holds",
            pt(Point::GripMain).is_some(),
            "Select the G1 point: the game's hand appears holding it. Move it until the hand sits right on your grip. \"Start from this gun's layout\" puts it where the game gun has it.",
        )
        .selects(pt(Point::GripMain)),
        Step::new(
            "Magazine well: seated and start",
            !has_mag || (pt(Point::MagSeated).is_some() && pt(Point::MagStart).is_some()),
            "MW points: where the magazine sits when it's in, and where it starts sliding in.",
        )
        .selects(pt(Point::MagSeated)),
        Step::new("Muzzle: where bullets come out", pt(Point::Muzzle).is_some(), "The MZ arrow at the end of the barrel, pointing forward (+Z).").selects(pt(Point::Muzzle)),
        Step::new("Ejection port", pt(Point::EjectPort).is_some(), "The EJ arrow where casings fly out, pointing the way they go.").selects(pt(Point::EjectPort)).optional(),
        Step::new("Support grip (other hand)", pt(Point::GripSupport).is_some(), "The G2 point on the handguard / foregrip / pump. Select it to see the hand.")
            .selects(pt(Point::GripSupport))
            .optional(),
        Step::new("Moving parts: slide, bolt, trigger travel", !moving.is_empty() && moves_set, "Moving parts section: Set rest, move the part to its other end, Capture.").optional(),
        Step::new(
            "Rails, sights, stock, sling",
            [Point::Mount0, Point::SightFront, Point::StockEnd, Point::Sling].iter().any(|p| pt(*p).is_some()),
            "RL points move the base gun's rails (scopes, lights); RS/FS sights, ST stock and SG sling are saved for reference.",
        )
        .optional(),
        Step::new(
            "Settings and sounds",
            !spec.settings.is_empty() || !spec.sounds.is_empty() || !spec.fire_modes.is_empty(),
            "Gun settings (magazine size, ammo, fire modes, recoil...) and Sounds (the game's or your own files). Unset = the base gun's.",
        )
        .optional(),
        Step::new("Export the gun", !issues.iter().any(|i| i.error), "Fix the red checks below, then Export gun (.mustard) and copy it to the game's mustard folder."),
    ]
}

/// What's missing or wrong before export.
pub(crate) fn gun_issues(map: &crate::map::Map, spec: &gun_maker::GunSpec) -> Vec<Issue> {
    let mut out = Vec::new();
    let pt = |p: Point| spec.point_object(map, p).and_then(|i| map.get(i));
    if crate::export_mustard::slug(&spec.id).is_empty() {
        out.push(Issue::error("Give the gun an Id (lowercase, e.g. golden_glock)."));
    }
    if spec.display_name.trim().is_empty() {
        out.push(Issue::error("Give the gun a Name."));
    }
    if spec.base.trim().is_empty() {
        out.push(Issue::error("Pick a base gun: yours works like it in the game."));
    } else if spec.base.contains("://") && !gun_ref::prefabs().is_empty() && !gun_ref::prefabs().iter().any(|p| p.key == spec.base.trim()) {
        out.push(Issue::warn(format!("The base gun {} isn't in your game's item list.", gun_ref::short(&spec.base))));
    }
    if spec.is_attachment() {
        if spec.parts.is_empty() && !spec.is_reskin() {
            out.push(Issue::error("No parts: import your model (Parts > Frame), or make it a reskin."));
        }
        if pt(Point::AttachPoint).is_none() {
            out.push(Issue::warn("No attach point (AP): it sits on the rail where the base attachment does."));
        }
        for k in &spec.skins {
            for f in [&k.texture, &k.normal] {
                if gun_ref::is_game_asset(f) {
                    out.push(Issue::error(format!("{f} is the game's own file: packs carry only your own work.")));
                }
            }
        }
        return out;
    }
    if spec.is_reskin() {
        if spec.skins.iter().all(|k| k.texture.trim().is_empty() && k.normal.trim().is_empty() && k.color == [1.0; 4]) {
            out.push(Issue::warn("A reskin with no textures yet: Reskin > pick your colour texture for its pieces."));
        }
    } else if spec.parts.is_empty() {
        out.push(Issue::error("No parts: import your model and give its pieces roles (Frame, Slide...), or make it a reskin."));
    } else if !spec.parts.iter().any(|t| t.role == Role::Frame) {
        out.push(Issue::warn("No Frame part: the frame is what the rest hangs on."));
    }
    if pt(Point::GripMain).is_none() {
        out.push(Issue::error("Add the main grip point (G1): without it the gun can't be held right."));
    }
    match pt(Point::Muzzle) {
        None => out.push(Issue::error("Add the muzzle point (MZ): bullets come out there.")),
        Some(o) if (o.rotation() * glam::Vec3::Z).z < 0.5 => out.push(Issue::warn("The muzzle arrow doesn't point forward (+Z): bullets go where it points.")),
        _ => {}
    }
    let mag_parts = spec.parts.iter().any(|t| t.role == Role::Magazine);
    if (mag_parts || !spec.magazine_base.trim().is_empty()) && (pt(Point::MagSeated).is_none() || pt(Point::MagStart).is_none()) {
        out.push(Issue::error("Add the magazine well points (MW seated and start) so magazines go in."));
    }
    if mag_parts && spec.magazine_base.trim().is_empty() {
        out.push(Issue::warn("You have Magazine parts but no Base magazine: they won't be used."));
    }
    if pt(Point::EjectPort).is_none() {
        out.push(Issue::warn("No ejection port (EJ): casings come out where the base gun's do."));
    }
    for r in Role::ALL.into_iter().filter(|r| *r != Role::Magazine) {
        let Some((a, b)) = r.motion() else { continue };
        if !spec.parts.iter().any(|t| t.role == r) {
            continue;
        }
        match (pt(a), pt(b)) {
            (Some(x), Some(y)) => {
                if (x.pos - y.pos).length() < 0.05 && x.rotation().angle_between(y.rotation()) < 0.02 {
                    out.push(Issue::warn(format!("The {} doesn't move yet: Set rest, move it, Capture.", r.label())));
                }
            }
            _ => out.push(Issue::error(format!("The {} needs its two points ({} and {}).", r.label(), a.label(), b.label()))),
        }
    }
    if let Some(info) = gun_ref::info(&spec.base) {
        for (i, p) in Point::MOUNTS.into_iter().enumerate() {
            if pt(p).is_some() && i >= info.mounts.len() {
                out.push(Issue::warn(format!("{}: the base gun has only {} mounts.", p.label(), info.mounts.len())));
            }
        }
    }
    for k in &spec.skins {
        for f in [&k.texture, &k.normal] {
            if gun_ref::is_game_asset(f) {
                out.push(Issue::error(format!("{f} is the game's own file: packs carry only your own work.")));
            }
        }
    }
    for (slot, v) in &spec.sounds {
        if !v.starts_with("extref://") && !std::path::Path::new(v).is_file() {
            out.push(Issue::error(format!("Sound \"{slot}\": {v} isn't there.")));
        }
    }
    out
}
