//! The Item Maker panel (shown while the open map is an item) and starting an Item Maker window.

use crate::app::AnvilApp;
use crate::gun_maker::HandPose;
use crate::gun_ref;
use crate::item_maker::{self, Category, PocketSize, Point, Role, Slot, TEMPLATES, WEAR_TEMPLATES};
use crate::maker_ref::{self, Issue, RefAct, Step};
use crate::map::Kind;
use crate::map::Map;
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
    Ref(RefAct),
}

impl AnvilApp {
    /// This window was opened as an Item Maker window (`--item <template>`, "wear:<template>" for the Wearable
    /// Maker): start on that template.
    pub(crate) fn start_item(&mut self, template: &str) {
        self.map = item_maker::start_map(template);
        self.path = None;
        self.reset_after_load();
        self.dirty = false;
        self.selection = self.map.objects.iter().map(|o| o.id).collect();
        self.focus();
        self.selection.clear();
        // a wearable: the whole head (or torso) it's worn on, not just its grab points
        if let Some(w) = self.map.item.as_ref().and_then(|s| s.wear.as_ref()) {
            let (mn, mx) = if w.slot == Slot::Pants {
                (Vec3::new(-30.0, -112.0, -30.0), Vec3::new(30.0, -10.0, 30.0))
            } else if w.slot.link() == "torso" {
                (Vec3::new(-30.0, -45.0, -50.0), Vec3::new(30.0, 45.0, 25.0))
            } else {
                (Vec3::new(-22.0, -20.0, -22.0), Vec3::new(22.0, 38.0, 24.0))
            };
            self.focus_box(mn, mx);
        }
        self.status = if self.map.item.as_ref().is_some_and(|s| s.is_wearable()) {
            "Wearable Maker: 1 stud = 1 cm, Y up. The origin is where the game wears it (the middle of the sosig's head, or its torso for backpacks), +Z the way the face looks. Line your model up on the body, then Export wearable.".into()
        } else {
            "Item Maker: 1 stud = 1 cm, Y up. Move the parts and the grip arrow, pick its pocket size, then Export item.".into()
        };
    }

    /// File > Item Maker (or Wearable Maker, "wear:<template>"): a new window, the same size as this one.
    pub(crate) fn open_item_window(&mut self, ctx: &egui::Context, template: &str) {
        let size = ctx.input(|i| i.viewport().inner_rect).map(|r| [r.width(), r.height()]);
        let what = if template.starts_with("wear:") { "a Wearable Maker" } else { "an Item Maker" };
        self.status = match item_maker::open_window(template, size) {
            Ok(()) => format!("Opened {what} window"),
            Err(e) => e,
        };
    }

    pub(crate) fn item_maker_window(&mut self, ctx: &egui::Context) {
        let Some(mut spec) = self.map.item.clone() else { return };
        spec.prune(&self.map);
        let before = spec.clone();
        let mut act: Option<Act> = None;
        let sel: Vec<u64> = self.selection.clone();
        gun_ref::ensure_setup();
        maker_ref::clear_hover_pose();
        {
            // the base item (and the picked reference) and their grips' poses, once each
            let pr = gun_ref::prefs();
            let poses: Vec<String> =
                spec.points.iter().filter_map(|t| t.pose.as_ref()).map(|p| p.base.trim().to_string()).filter(|b| !b.is_empty() && gun_ref::pose_names().iter().any(|n| n == b)).collect();
            gun_ref::fetch_missing_refs(vec![spec.base.trim().to_string(), pr.reference.trim().to_string()], poses);
        }
        let mut prefs = gun_ref::prefs();
        let prefs_before = prefs.clone();
        if matches!(gun_ref::fetch_state(), gun_ref::Fetch::Running(_)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        // a new item: its grips go where the game has them as soon as the game data is read
        if spec.layout_pending && gun_ref::info(&spec.base).is_some_and(|i| i.format >= gun_ref::INFO_FORMAT) {
            let mut m = self.map.clone();
            if let Ok(msg) = item_maker::start_from_layout(&mut m) {
                self.map = m;
                self.scene_cache.clear();
                self.status = msg;
                return;
            }
        }
        let info = gun_ref::info(&spec.base);
        let wearable = spec.is_wearable();
        if wearable {
            gun_ref::fetch_body_if_missing();
        }
        let (title, thing) = if wearable { ("Wearable Maker", "wearable") } else { ("Item Maker", "item") };

        egui::Window::new(title).id(egui::Id::new("item_maker")).default_width(360.0).default_height(ctx.screen_rect().height() - 220.0).default_pos([256.0, 84.0]).resizable(true).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(ctx.screen_rect().height() - 160.0).show(ui, |ui| {
                // ---- what to do, in order
                let issues = item_issues(&self.map, &before);
                let steps = item_steps(&self.map, &before, &issues);
                egui::CollapsingHeader::new(RichText::new(format!("Steps: your first {thing}")).strong()).id_salt("item_steps").default_open(steps.iter().any(|s| !s.done)).show(ui, |ui| {
                    if let Some(id) = maker_ref::checklist_ui(ui, &steps) {
                        act = Some(Act::Select(vec![id]));
                    }
                });
                ui.separator();
                // ---- the item
                egui::Grid::new("item_info").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut spec.display_name);
                    ui.end_row();
                    ui.label("Id");
                    ui.text_edit_singleline(&mut spec.id).on_hover_text("Lowercase name for files and saves, e.g. golden_hatchet");
                    ui.end_row();
                    ui.label("Description");
                    ui.text_edit_singleline(&mut spec.description).on_hover_text("Shown in the item spawner (empty = \"Custom item from <pack>\")");
                    ui.end_row();
                    if !wearable {
                        ui.label("Type");
                        egui::ComboBox::from_id_salt("item_category").selected_text(spec.category.label()).show_ui(ui, |ui| {
                            for c in Category::ALL {
                                ui.selectable_value(&mut spec.category, c, c.label());
                            }
                        });
                        ui.end_row();
                    }
                    ui.label(if wearable { "Base wearable" } else { "Base item" });
                    ui.text_edit_singleline(&mut spec.base).on_hover_text(if wearable {
                        "The game wearable yours is built on (how it's worn, its armor or protection, its pockets): its RefId (extref://footlong.base/SosigHeadwear_HardHat) or spawner name."
                    } else {
                        "The game item yours works like (how it cuts, hits, explodes, sounds): its RefId (extref://footlong.base/KitchenKnife) or spawner name. Pick one close in size and use."
                    });
                    ui.end_row();
                    ui.label("Mass (kg)");
                    ui.add(egui::DragValue::new(&mut spec.mass).range(0.0..=50.0).speed(0.01)).on_hover_text("0 = the base item's");
                    ui.end_row();
                });
                crate::gun_settings_ui::reskin_ui(ui, &mut spec.mode, &mut spec.hide_base, &mut spec.skins, info.as_deref());
                if !spec.is_reskin() {
                    ui.checkbox(&mut spec.hide_base, "Hide the base item's model in the game (show only yours)");
                    ui.checkbox(&mut spec.replace_colliders, "Use only my parts' collision (turn off the base item's)")
                        .on_hover_text("Untick if the base item's hits (a blade's cut, a hammer's smack) stop working with your shape");
                }
                if wearable {
                    ui.label(RichText::new("1 stud = 1 cm, Y up. The origin is where the game wears it; +Z is the way the face looks. Arrows: point = forward, fin = up.").weak().small());
                } else {
                    ui.label(RichText::new("1 stud = 1 cm, Y up, the business end (blade tip, head) along +Z. Arrows: point = forward, fin = up.").weak().small());
                }
                ui.separator();

                // ---- where it's worn (Wearable Maker)
                if let Some(w) = spec.wear.as_mut() {
                    egui::CollapsingHeader::new("Worn on (the player's body)").default_open(true).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for s in Slot::ALL {
                                ui.radio_value(&mut w.slot, s, s.label()).on_hover_text(s.help());
                            }
                        });
                        ui.label(RichText::new(w.slot.help()).weak().small());
                        if let Some(bw) = info.as_ref().and_then(|i| i.wearable.clone()) {
                            ui.label(RichText::new(format!("The base is worn on the {} (rides on the sosig's {}).", bw.slot, bw.link)).weak().small());
                        }
                        ui.checkbox(&mut prefs.show_body, "Show the game's body (how the hub mirror and other players see you)");
                        if gun_ref::body().is_none() {
                            ui.label(RichText::new("The body is read from your game files with the rest of the game reference.").weak().small());
                        }
                        ui.label(
                            RichText::new("You don't see your own hat in the headset: it shows on your body in the hub mirror and to other players. You hold and drop the same model.").weak().small(),
                        );
                    });
                    ui.separator();
                }

                // ---- the real game items and hands, from the player's own game files
                egui::CollapsingHeader::new("Game reference (your game files)").default_open(true).show(ui, |ui| {
                    if let Some(a) = maker_ref::reference_ui(ui, &mut prefs, &before.base, false) {
                        act = Some(Act::Ref(a));
                    }
                });
                ui.separator();

                // ---- where it can be stored
                egui::CollapsingHeader::new("Inventory: pockets and slots").default_open(true).show(ui, |ui| {
                    let st = &mut spec.storage;
                    ui.checkbox(&mut st.from_base, "Keep the base item's settings");
                    ui.add_enabled_ui(!st.from_base, |ui| {
                        ui.checkbox(&mut st.allow_pocket, "Goes in pockets (vest, belt and body slots)");
                        ui.add_enabled_ui(st.allow_pocket, |ui| {
                            ui.label("Pocket size it needs");
                            ui.horizontal_wrapped(|ui| {
                                for s in PocketSize::ALL {
                                    ui.radio_value(&mut st.pocket_size, s, s.label()).on_hover_text(format!("{} pocket: {}", s.label(), s.examples()));
                                }
                            });
                            ui.label(RichText::new(format!("{}: {}.", st.pocket_size.label(), st.pocket_size.examples())).weak().small());
                            ui.checkbox(&mut st.allow_harness, "Harness it to a pocket (B over the pocket)");
                            ui.checkbox(&mut st.allow_spawn_lock, "Spawn-lock in a pocket (B over the pocket; beats harness)");
                        });
                        ui.horizontal(|ui| {
                            ui.label("Backpack / grid cells");
                            ui.add(egui::DragValue::new(&mut st.grid[0]).range(1..=10).prefix("w "));
                            ui.add(egui::DragValue::new(&mut st.grid[1]).range(1..=10).prefix("h "));
                        })
                        .response
                        .on_hover_text("How many cells it takes in a grid inventory (backpacks, crates). A knife is 2 x 1, a grenade 1 x 1.");
                        ui.checkbox(&mut st.face_forward_in_grid, "Always face forward in a grid");
                    });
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
                            let using = maker_ref::item_pose(&before, p, &pose).map(|d| d.name.clone());
                            if let Some(g) = crate::hand_pose_ui::grip(&self.map, id, &pose) {
                                crate::hand_pose_ui::panel(ui, &mut pose, &mut self.pose_edit, &g);
                            }
                            pose_ui(ui, &mut pose, using);
                            if let Some(tag) = spec.points.iter_mut().find(|t| t.object == id) {
                                tag.pose = Some(pose);
                            }
                        }
                    }
                } else if !sel.is_empty() {
                    let cur = first.and_then(|id| spec.role_of(id));
                    ui.horizontal(|ui| {
                        ui.label(format!("{} selected: part", sel.len()));
                        egui::ComboBox::from_id_salt("item_role").selected_text(cur.map(|r| r.label()).unwrap_or("not part of the item")).width(170.0).show_ui(ui, |ui| {
                            if ui.selectable_label(cur.is_none(), "not part of the item").clicked() {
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
                    if let Some(tag) = first.and_then(|id| spec.parts.iter().find(|p| p.object == id).cloned()) {
                        let mut c = tag.collider.clone();
                        ui.horizontal(|ui| {
                            ui.label("Collision");
                            for (k, l) in [("box", "Box"), ("mesh", "Shape (convex)"), ("none", "None")] {
                                ui.radio_value(&mut c, k.to_string(), l);
                            }
                        });
                        if c != tag.collider {
                            // every part of the same role exports as one model with one collider kind
                            for t in spec.parts.iter_mut().filter(|t| t.role == tag.role) {
                                t.collider = c.clone();
                            }
                        }
                        ui.label(RichText::new("All parts with the same role share their collision setting.").weak().small());
                    }
                } else {
                    ui.label(RichText::new("Select a part to give it a role and collision, or a point to set it up.").weak());
                }
                ui.separator();

                // ---- parts
                egui::CollapsingHeader::new("Parts").default_open(true).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .button("Import model in parts…")
                            .on_hover_text(
                                "A file with several objects comes in as separate parts, each with a role guessed from its name (you can change them). You can also drop the file on the window.",
                            )
                            .clicked()
                        {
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
                        let collider = spec.parts.iter().find(|p| p.role == r).map(|p| p.collider.as_str()).unwrap_or("");
                        ui.horizontal(|ui| {
                            let txt = if ids.is_empty() { RichText::new(r.label()).weak() } else { RichText::new(format!("{} ({}, {} collision)", r.label(), ids.len(), collider)) };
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
                ui.separator();

                egui::CollapsingHeader::new("Checks before export").default_open(true).show(ui, |ui| {
                    maker_ref::issues_ui(ui, &issues);
                });
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(format!("Export {thing} (.mustard)…")).strong()).clicked() {
                        if issues.iter().any(|i| i.error) {
                            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("item_confirm_export"), true));
                        } else {
                            act = Some(Act::Export);
                        }
                    }
                    ui.menu_button(format!("New {thing} window"), |ui| {
                        let start = if wearable { "wear:" } else { "" };
                        let templates: &[(&str, &str)] = if wearable { &WEAR_TEMPLATES } else { &TEMPLATES };
                        for (k, l) in templates {
                            if ui.button(*l).clicked() {
                                ui.close_menu();
                                act = Some(Act::NewWindow(format!("{start}{k}")));
                            }
                        }
                        ui.separator();
                        let picks = if wearable {
                            [("Any game wearable…", "wear:"), ("Reskin a game wearable…", "wear:reskin:")]
                        } else {
                            [("Any game item…", ""), ("Reskin a game item…", "reskin:")]
                        };
                        for (title, prefix) in picks {
                            ui.menu_button(title, |ui| {
                                if let Some(r) = crate::gun_settings_ui::prefab_menu(ui, "Items") {
                                    ui.close_menu();
                                    act = Some(Act::NewWindow(format!("{prefix}{r}")));
                                }
                            });
                        }
                    });
                });
            });
        });

        if ctx.data(|d| d.get_temp::<bool>(egui::Id::new("item_confirm_export")).unwrap_or(false)) {
            if let Some(go) = maker_ref::confirm_export_ui(ctx, "item_confirm_window", &item_issues(&self.map, &before)) {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("item_confirm_export"), false));
                if go {
                    act = Some(Act::Export);
                }
            }
        }
        if prefs.show_gun != prefs_before.show_gun
            || prefs.show_hands != prefs_before.show_hands
            || prefs.gun_alpha != prefs_before.gun_alpha
            || prefs.reference != prefs_before.reference
            || prefs.glove != prefs_before.glove
            || prefs.labels != prefs_before.labels
            || prefs.show_body != prefs_before.show_body
        {
            gun_ref::set_prefs(prefs);
        }
        if spec != before {
            if !self.inspector_editing {
                self.push_undo();
                self.inspector_editing = true;
            }
            self.map.item = Some(spec);
            self.dirty = true;
        }
        match act {
            Some(Act::Select(ids)) => {
                self.selection = ids;
                self.focus();
            }
            Some(Act::AddPoint(p)) => self.add_item_point(p),
            Some(Act::Import(r)) => self.import_item_model(r),
            Some(Act::Split(c)) => self.split_selection(c),
            Some(Act::Export) => self.export_item(),
            Some(Act::NewWindow(t)) => self.open_item_window(ctx, &t),
            Some(Act::Ref(RefAct::StartFromLayout)) => {
                let mut m: Map = self.map.clone();
                match item_maker::start_from_layout(&mut m) {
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
            Some(Act::Ref(RefAct::Fetch(refs))) => gun_ref::fetch(refs, Vec::new()),
            Some(Act::Ref(RefAct::Setup)) => gun_ref::fetch_setup(),
            Some(Act::Ref(RefAct::UseAsBase(r))) => {
                self.push_undo();
                if let Some(it) = self.map.item.as_mut() {
                    it.base = r.clone();
                    // a wearable goes where its new base is worn
                    if let (Some(w), Some(bw)) = (it.wear.as_mut(), gun_ref::info(&r).and_then(|i| i.wearable.clone())) {
                        // a chest piece stays in the chest slot on a torso base (a bag's base is how it's built)
                        // Clothing+ shirts and pants stay theirs on the outfit base they are built on
                        let keep = (w.slot == Slot::Chest && bw.link == "torso") || (w.slot.is_clothing() && bw.slot == "outfit");
                        if let (false, Some(s)) = (keep, Slot::from_key(&bw.slot)) {
                            w.slot = s;
                        }
                    }
                }
                let mut p = gun_ref::prefs();
                p.reference.clear();
                gun_ref::set_prefs(p);
                self.dirty = true;
                self.status = format!("Base item is now {}: yours works like it in the game.", gun_ref::short(&r));
            }
            Some(Act::Ref(_)) => {}
            None => {}
        }
        self.pose_wrap_pressed();
    }

    fn add_item_point(&mut self, p: Point) {
        self.push_undo();
        let Some(mut spec) = self.map.item.clone() else { return };
        let id = item_maker::add_point(&mut self.map, &mut spec, p, Vec3::Y * 0.01, Vec3::ZERO);
        self.map.item = Some(spec);
        self.selection = vec![id];
        self.dirty = true;
        self.status = format!("Added point: {}. Move it with the gizmo.", p.label());
    }

    fn import_item_model(&mut self, role: Option<Role>) {
        let Some(files) = rfd::FileDialog::new().add_filter("3D model (meters)", &["fbx", "glb", "gltf", "obj", "stl"]).pick_files() else { return };
        self.import_model_files(files, crate::model_parts_ui::Target::Item(role));
    }

    pub(crate) fn export_item(&mut self) {
        let Some(spec) = &self.map.item else { return };
        let name = format!("{}.mustard", crate::export_mustard::slug(&spec.id));
        let kind = if spec.is_wearable() { "Footlong wearable pack" } else { "Footlong item pack" };
        let Some(p) = rfd::FileDialog::new().add_filter(kind, &["mustard"]).set_file_name(name).save_file() else { return };
        self.status = match item_maker::export(&self.map, &mut self.models, &p) {
            Ok(m) => m,
            Err(e) => format!("Export failed: {e}"),
        };
    }
}

/// A grip's hand pose: a game pose (or the base item's own) with each finger curled more or less.
fn pose_ui(ui: &mut egui::Ui, pose: &mut HandPose, using: Option<String>) {
    // your own fingers replace the game's pose and the curls on top of it
    let own = pose.custom.is_some();
    if !own {
        ui.label("Hand pose (the game's own; hover one to preview it on the hand):");
        maker_ref::pose_picker_ui(ui, &mut pose.base, using, "The base item's");
    }
    egui::Grid::new("item_hand_pose").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label("Hands");
        egui::ComboBox::from_id_salt("item_pose_hand").selected_text(pose.hand.clone()).show_ui(ui, |ui| {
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
    ui.label(RichText::new("The arrow is where the hand holds. The game moves the base item's grab point here and curls the fingers as set.").weak().small());
}

/// The first-item checklist, ticked from the map as it is.
fn item_steps(map: &crate::map::Map, spec: &item_maker::ItemSpec, issues: &[Issue]) -> Vec<Step> {
    let pt = |p: Point| spec.point_object(map, p);
    let imported = spec.parts.iter().any(|t| map.get(t.object).is_some_and(|o| matches!(&o.kind, Kind::Prop { model, .. } if !gun_ref::is_game_asset(model))));
    if let Some(w) = &spec.wear {
        return vec![
            Step::new(
                "Show Anvil your game files",
                gun_ref::is_set_up() && gun_ref::body().is_some(),
                "Game reference > Game files: pick footlong.base.hdog. Anvil reads the real wearables and the sosig body from it (on this PC only).",
            ),
            Step::new(
                "Pick the base wearable",
                !spec.base.trim().is_empty() && gun_ref::info(&spec.base).is_some(),
                "The game hat, helmet, glasses, mask or backpack yours is built on: it decides the slot, armor and pockets. Pick it as the Reference, then \"Use as base item\".",
            ),
            Step::new(format!("Where it's worn: {}", w.slot.label()), true, "Worn on: the slot. The origin is the sosig's head (or torso), +Z the way the face looks."),
            if spec.is_reskin() {
                Step::new("Paint your textures", !spec.skins.is_empty(), "Reskin: pick each piece's colour texture (your own PNG, painted on the game model's UVs).")
            } else {
                Step::new("Bring in your model", imported, "Parts > Body > Import model… (a .glb/.obj in meters). Line it up on the see-through body and the game's wearable.")
            },
            Step::new("Grab points", pt(Point::GripMain).is_some(), "G1 / G2: where hands pick it up (they start where the game wearable has them).").selects(pt(Point::GripMain)).optional(),
            Step::new("Export the wearable", !issues.iter().any(|i| i.error), "Fix the red checks below, then Export wearable (.mustard) and copy it to the game's mustard folder."),
        ];
    }
    vec![
        Step::new(
            "Show Anvil your game files",
            gun_ref::is_set_up(),
            "Game reference > Game files: pick footlong.base.hdog. Anvil reads the real items, gloves and hand poses from it (on this PC only).",
        ),
        Step::new(
            "Pick the base item",
            !spec.base.trim().is_empty() && gun_ref::info(&spec.base).is_some(),
            "The game item yours works like (how it cuts, hits, sounds). Pick it as the Reference, then \"Use as base item\". It shows see-through to size your model against.",
        ),
        if spec.is_reskin() {
            Step::new("Paint your textures", !spec.skins.is_empty(), "Reskin: pick each piece's colour texture (your own PNG, painted on the game model's UVs).")
        } else {
            Step::new("Bring in your model", imported, "Parts > Handle / Head / Body > Import model… (a .glb/.obj in meters), lined up on the game's model.")
        },
        Step::new("Main grip: where the hand holds", pt(Point::GripMain).is_some(), "Select the G1 point: the game's hand appears holding it. Move it until the hand sits right on your handle.")
            .selects(pt(Point::GripMain)),
        Step::new("Pocket size", !spec.storage.from_base || !spec.base.trim().is_empty(), "Inventory: which pockets and slots it fits."),
        Step::new("Second grip (two hands)", pt(Point::GripSupport).is_some(), "The G2 point for the other hand.").selects(pt(Point::GripSupport)).optional(),
        Step::new("Pocket origin", pt(Point::Pocket).is_some(), "The PK arrow: how it sits in a pocket.").selects(pt(Point::Pocket)).optional(),
        Step::new("Export the item", !issues.iter().any(|i| i.error), "Fix the red checks below, then Export item (.mustard) and copy it to the game's mustard folder."),
    ]
}

/// What's missing or wrong before export.
pub(crate) fn item_issues(map: &crate::map::Map, spec: &item_maker::ItemSpec) -> Vec<Issue> {
    let mut out = Vec::new();
    if crate::export_mustard::slug(&spec.id).is_empty() {
        out.push(Issue::error("Give the item an Id (lowercase, e.g. golden_hatchet)."));
    }
    if spec.display_name.trim().is_empty() {
        out.push(Issue::error("Give the item a Name."));
    }
    if spec.base.trim().is_empty() {
        out.push(Issue::error("Pick a base item: yours works like it in the game."));
    } else if spec.base.contains("://") && !gun_ref::prefabs().is_empty() && !gun_ref::prefabs().iter().any(|p| p.key == spec.base.trim()) {
        out.push(Issue::warn(format!("The base item {} isn't in your game's item list.", gun_ref::short(&spec.base))));
    }
    if spec.parts.is_empty() && !spec.is_reskin() {
        out.push(Issue::error("No parts: import your model and give its pieces roles (Handle, Head...), or make it a reskin."));
    }
    for k in &spec.skins {
        for f in [&k.texture, &k.normal] {
            if gun_ref::is_game_asset(f) {
                out.push(Issue::error(format!("{f} is the game's own file: packs carry only your own work.")));
            }
        }
    }
    if let Some(w) = spec.wear.as_ref().filter(|w| w.slot.is_clothing()) {
        if spec.base != item_maker::CLOTHING_BASE {
            out.push(Issue::error(format!(
                "{} is built on the Handy Outfit ({}): Clothing+ skins its worn model to the body. Pick that base.",
                w.slot.label(),
                gun_ref::short(item_maker::CLOTHING_BASE)
            )));
        }
        out.push(Issue::warn(format!("{} needs the Clothing+ plugin on the headset (without it the game sees an outfit).", w.slot.label())));
    } else if let Some(w) = &spec.wear {
        match gun_ref::info(&spec.base).map(|i| if i.wear_read { Some(i.wearable.clone()) } else { None }) {
            Some(None) => out.push(Issue::warn(format!("Read {} from your game files again (Game reference) so Anvil knows where the game wears it.", gun_ref::short(&spec.base)))),
            Some(Some(None)) => out.push(Issue::error(format!("{} isn't something you wear: pick a game hat, helmet, glasses, mask or backpack as the base.", gun_ref::short(&spec.base)))),
            Some(Some(Some(bw))) if !bw.link.is_empty() && bw.link != w.slot.link() => {
                out.push(Issue::error(format!("The base is worn on the sosig's {} but {} rides on its {}: pick a base for that slot.", bw.link, w.slot.label(), w.slot.link())))
            }
            Some(Some(Some(bw))) if bw.mode == "other" => out.push(Issue::warn(format!(
                "{} puts a separate fitted model on the body when worn, and your parts follow that model's origin (not checked in game). For a piece modelled on the torso, use a backpack base (the Vest start's HEDC sling) in the Chest slot, or the Shirt / Pants slots (Clothing+).",
                gun_ref::short(&spec.base)
            ))),
            _ => {}
        }
    } else if spec.point_object(map, Point::GripMain).is_none() {
        out.push(Issue::error("Add the main grip point (G1): without it the item can't be held right."));
    }
    if !spec.storage.from_base && !spec.storage.allow_pocket && spec.storage.grid[0] * spec.storage.grid[1] == 0 {
        out.push(Issue::warn("It fits no pocket and no grid: it can only be held or dropped."));
    }
    out
}
