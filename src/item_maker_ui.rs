//! The Item Maker panel (shown while the open map is an item) and starting an Item Maker window.

use crate::app::AnvilApp;
use crate::gun_maker::HandPose;
use crate::gun_ref;
use crate::item_maker::{self, Category, Point, PocketSize, Role, TEMPLATES};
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
}

impl AnvilApp {
    /// This window was opened as an Item Maker window (`--item <template>`): start on that template.
    pub(crate) fn start_item(&mut self, template: &str) {
        self.map = item_maker::template_map(template);
        self.path = None;
        self.reset_after_load();
        self.dirty = false;
        self.selection = self.map.objects.iter().map(|o| o.id).collect();
        self.focus();
        self.selection.clear();
        self.status = "Item Maker: 1 stud = 1 cm, Y up. Move the parts and the grip arrow, pick its pocket size, then Export item.".into();
    }

    /// File > Item Maker: a new window, the same size as this one.
    pub(crate) fn open_item_window(&mut self, ctx: &egui::Context, template: &str) {
        let size = ctx.input(|i| i.viewport().inner_rect).map(|r| [r.width(), r.height()]);
        self.status = match item_maker::open_window(template, size) {
            Ok(()) => "Opened an Item Maker window".into(),
            Err(e) => e,
        };
    }

    pub(crate) fn item_maker_window(&mut self, ctx: &egui::Context) {
        let Some(mut spec) = self.map.item.clone() else { return };
        spec.prune(&self.map);
        let before = spec.clone();
        let mut act: Option<Act> = None;
        let sel: Vec<u64> = self.selection.clone();

        egui::Window::new("Item Maker").id(egui::Id::new("item_maker")).default_width(360.0).default_pos([330.0, 90.0]).resizable(true).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(ctx.screen_rect().height() - 160.0).show(ui, |ui| {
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
                    ui.label("Type");
                    egui::ComboBox::from_id_salt("item_category").selected_text(spec.category.label()).show_ui(ui, |ui| {
                        for c in Category::ALL {
                            ui.selectable_value(&mut spec.category, c, c.label());
                        }
                    });
                    ui.end_row();
                    ui.label("Base item");
                    ui.text_edit_singleline(&mut spec.base).on_hover_text(
                        "The game item yours works like (how it cuts, hits, explodes, sounds): its RefId (extref://footlong.base/KitchenKnife) or spawner name. Pick one close in size and use.",
                    );
                    ui.end_row();
                    ui.label("Mass (kg)");
                    ui.add(egui::DragValue::new(&mut spec.mass).range(0.0..=50.0).speed(0.01)).on_hover_text("0 = the base item's");
                    ui.end_row();
                });
                ui.checkbox(&mut spec.hide_base, "Hide the base item's model (show only yours)");
                ui.checkbox(&mut spec.replace_colliders, "Use only my parts' collision (turn off the base item's)")
                    .on_hover_text("Untick if the base item's hits (a blade's cut, a hammer's smack) stop working with your shape");
                ui.label(RichText::new("1 stud = 1 cm, Y up, the business end (blade tip, head) along +Z. Arrows: point = forward, fin = up.").weak().small());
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
                    ui.strong(format!("Point: {}", p.label()));
                    if p.is_grip() {
                        if let Some(tag) = spec.points.iter_mut().find(|t| t.object == id) {
                            let mut pose = tag.pose.clone().unwrap_or_default();
                            pose_ui(ui, &mut pose);
                            tag.pose = Some(pose);
                        }
                    } else {
                        ui.label(RichText::new("Where and how the item sits when it's put in a pocket: the arrow points the way the item's +Z goes into the pocket.").weak());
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
                    for r in Role::ALL {
                        let ids: Vec<u64> = spec.parts.iter().filter(|p| p.role == r).map(|p| p.object).collect();
                        let collider = spec.parts.iter().find(|p| p.role == r).map(|p| p.collider.as_str()).unwrap_or("");
                        ui.horizontal(|ui| {
                            let txt = if ids.is_empty() { RichText::new(r.label()).weak() } else { RichText::new(format!("{} ({}, {} collision)", r.label(), ids.len(), collider)) };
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
                ui.separator();

                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Export item (.mustard)…").strong()).clicked() {
                        act = Some(Act::Export);
                    }
                    ui.menu_button("New item window", |ui| {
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
            Some(Act::Export) => self.export_item(),
            Some(Act::NewWindow(t)) => self.open_item_window(ctx, t),
            None => {}
        }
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

    fn import_item_model(&mut self, role: Role) {
        let Some(f) = rfd::FileDialog::new().add_filter("3D model (meters)", &["glb", "gltf", "obj", "stl"]).pick_file() else { return };
        let path = f.to_string_lossy().to_string();
        self.models.forget(&path);
        self.scene_cache.clear();
        if let Err(e) = self.models.get(&path) {
            self.status = format!("{}: {e}", f.display());
            return;
        }
        self.push_undo();
        let folder = match self.map.folders.iter().find(|f| f.name == "Item parts") {
            Some(f) => f.id,
            None => self.map.add_folder("Item parts", None),
        };
        // models are in meters; an item map is in cm
        let mut o = Object::new(Kind::Prop { model: path.clone(), scale: Vec3::splat(100.0), roblox_mesh_id: String::new() }, Vec3::ZERO, [255, 255, 255], Material::SmoothPlastic);
        o.name = f.file_stem().and_then(|s| s.to_str()).unwrap_or("model").to_string();
        o.folder = Some(folder);
        let id = self.map.add(o);
        if let Some(spec) = self.map.item.as_mut() {
            spec.set_role(id, Some(role));
        }
        self.selection = vec![id];
        self.focus();
        self.dirty = true;
        self.status = format!("Imported {} as the {}. Hide or delete the blockout pieces it replaces.", f.display(), role.label());
    }

    pub(crate) fn export_item(&mut self) {
        let Some(spec) = &self.map.item else { return };
        let name = format!("{}.mustard", crate::export_mustard::slug(&spec.id));
        let Some(p) = rfd::FileDialog::new().add_filter("Footlong item pack", &["mustard"]).set_file_name(name).save_file() else { return };
        self.status = match item_maker::export(&self.map, &mut self.models, &p) {
            Ok(m) => m,
            Err(e) => format!("Export failed: {e}"),
        };
    }
}

/// A grip's hand pose: a game pose (or the base item's own) with each finger curled more or less.
fn pose_ui(ui: &mut egui::Ui, pose: &mut HandPose) {
    egui::Grid::new("item_hand_pose").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label("Start from");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut pose.base).desired_width(150.0).hint_text("the base item's")).on_hover_text("Empty = the base item's own pose for this grip. Or a game hand pose's name.");
            ui.menu_button("Pick…", |ui| {
                let names = gun_ref::pose_names();
                if names.is_empty() {
                    ui.label("No pose list yet: open the Gun Maker's Game reference once to read it from your game files.");
                }
                let q = pose.base.to_ascii_lowercase();
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    if ui.button("(the base item's own)").clicked() {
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
        ui.label("Hands");
        egui::ComboBox::from_id_salt("item_pose_hand").selected_text(pose.hand.clone()).show_ui(ui, |ui| {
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
    ui.label(RichText::new("The arrow is where the hand holds. The game moves the base item's grab point here and curls the fingers as set.").weak().small());
}
