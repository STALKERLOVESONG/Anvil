//! The "Import model" window: a model with several objects comes in as separate
//! parts (or as one piece), a single mesh can be cut into loose pieces or by
//! material; in the Gun and Item Maker every part gets a role, suggested from
//! its name. Also files dropped onto Anvil, and splitting a placed model.

use crate::app::{AnvilApp, Tool};
use crate::map::{Kind, Material, Object};
use crate::model_parts::{self, Info, Item, Split};
use crate::scene_import::Cut;
use crate::settings::ModelEntry;
use crate::{gun_maker, item_maker};
use eframe::egui::{self, RichText};
use glam::{Quat, Vec3};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

/// Where a picked model goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Target {
    /// The model library, to be placed with the Prop tool.
    Library,
    /// Straight into the map at this point (and the library).
    Map(Vec3),
    /// The open gun / item, as this part (None = roles from the parts' names).
    Gun(Option<gun_maker::Role>),
    Item(Option<item_maker::Role>),
}

impl Target {
    /// How many units a meter is there (maps take a model's numbers as they are).
    fn units(self) -> f32 {
        match self {
            Target::Library | Target::Map(_) => 1.0,
            Target::Gun(_) | Target::Item(_) => 100.0,
        }
    }
}

#[derive(Clone, Copy)]
struct Row {
    on: bool,
    gun: gun_maker::Role,
    item: item_maker::Role,
}

struct Pending {
    path: PathBuf,
    target: Target,
    info: Arc<Info>,
    split: Split,
    rows: Vec<Row>,
    /// The role of the model in one piece.
    whole: Row,
}

type Reading = (PathBuf, Target, Receiver<Result<Arc<Info>, String>>);

#[derive(Default)]
pub(crate) struct ModelImportUi {
    queue: Vec<(PathBuf, Target)>,
    reading: Option<Reading>,
    pending: Option<Pending>,
}

fn stem(p: &Path) -> String {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or("model").to_string()
}

/// What each part starts as: a role that was asked for goes to every part, else the names say.
fn rows(items: &[Item], target: Target) -> Vec<Row> {
    let maker = matches!(target, Target::Gun(_) | Target::Item(_));
    let gun = match target {
        Target::Gun(Some(r)) if r != gun_maker::Role::Frame => vec![r; items.len()],
        Target::Gun(_) => model_parts::gun_roles(items),
        _ => vec![gun_maker::Role::Frame; items.len()],
    };
    items
        .iter()
        .zip(gun)
        .map(|(it, gun)| Row {
            // a gun has no use for collision boxes and far-away versions
            on: !(maker && (it.collision_only || it.lod)),
            gun,
            item: match target {
                Target::Item(Some(r)) if r != item_maker::Role::Body => r,
                _ => model_parts::item_role(&it.name),
            },
        })
        .collect()
}

impl AnvilApp {
    /// Reads the files in the background, then adds them (asking first when one can come in as parts).
    pub(crate) fn import_model_files(&mut self, files: Vec<PathBuf>, target: Target) {
        for f in files {
            if crate::texture::is_network_path(&f.to_string_lossy()) {
                self.status = "Copy the file to this PC first (network files aren't opened)".into();
                continue;
            }
            self.model_import.queue.push((f, target));
        }
    }

    /// Model files dropped onto the window.
    pub(crate) fn dropped_models(&mut self, ctx: &egui::Context) {
        let (files, hovering) = ctx.input(|i| (i.raw.dropped_files.clone(), !i.raw.hovered_files.is_empty()));
        let target = if self.map.gun.is_some() {
            Target::Gun(None)
        } else if self.map.item.is_some() {
            Target::Item(None)
        } else {
            let (o, f) = (self.cam.pos, self.cam.forward());
            let floor = crate::view3d::ray_plane(o, f, self.work_y).filter(|p| (*p - o).length() < 200.0);
            Target::Map(floor.unwrap_or(o + f * 20.0))
        };
        if hovering {
            let to = match target {
                Target::Gun(_) => "Drop a model to add it to this gun",
                Target::Item(_) => "Drop a model to add it to this item",
                _ => "Drop a model to put it in the map",
            };
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("model_drop")));
            let r = ctx.screen_rect();
            p.rect_filled(r, 0.0, egui::Color32::from_black_alpha(120));
            p.text(r.center(), egui::Align2::CENTER_CENTER, to, egui::FontId::proportional(26.0), egui::Color32::WHITE);
        }
        if files.is_empty() {
            return;
        }
        let is_model = |p: &PathBuf| matches!(p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str(), "fbx" | "glb" | "gltf" | "obj" | "stl");
        let models: Vec<PathBuf> = files.into_iter().filter_map(|f| f.path).filter(is_model).collect();
        if models.is_empty() {
            self.status = "Drop .fbx, .glb, .gltf, .obj or .stl models here".into();
        }
        self.import_model_files(models, target);
    }

    fn poll_model_import(&mut self, ctx: &egui::Context) {
        if self.model_import.pending.is_some() {
            return;
        }
        if let Some((path, target, rx)) = self.model_import.reading.take() {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.model_import.reading = Some((path, target, rx));
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                Err(_) => self.status = format!("Couldn't read {}", path.display()),
                Ok(Err(e)) => self.status = format!("{}: {e}", path.display()),
                Ok(Ok(info)) => {
                    let split = info.default_split();
                    let whole = rows(&info.objects[..1], target)[0];
                    let whole = Row {
                        on: true,
                        gun: if let Target::Gun(r) = target { r.unwrap_or(whole.gun) } else { whole.gun },
                        item: if let Target::Item(r) = target { r.unwrap_or(whole.item) } else { whole.item },
                    };
                    let p = Pending { rows: rows(info.items(split), target), path, target, split, whole, info };
                    if p.info.can_split() {
                        self.model_import.pending = Some(p);
                    } else {
                        self.finish_model_import(p);
                    }
                }
            }
            return;
        }
        if !self.model_import.queue.is_empty() {
            let (path, target) = self.model_import.queue.remove(0);
            let (tx, rx) = std::sync::mpsc::channel();
            let p = path.to_string_lossy().to_string();
            std::thread::spawn(move || {
                let _ = tx.send(model_parts::read(&p, target.units()));
            });
            self.model_import.reading = Some((path, target, rx));
            ctx.request_repaint();
        }
    }

    pub(crate) fn model_import_window(&mut self, ctx: &egui::Context) {
        self.dropped_models(ctx);
        self.poll_model_import(ctx);
        if let Some((path, ..)) = &self.model_import.reading {
            egui::Window::new("Import model").id(egui::Id::new("model_import_read")).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Reading {}…", path.file_name().and_then(|n| n.to_str()).unwrap_or("")));
                });
            });
        }
        let Some(mut p) = self.model_import.pending.take() else { return };
        let (mut go, mut cancel) = (false, false);
        egui::Window::new("Import model").id(egui::Id::new("model_import")).collapsible(false).resizable(true).default_width(430.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            pending_ui(ui, &mut p);
            ui.separator();
            ui.horizontal(|ui| {
                let n = p.rows.iter().filter(|r| r.on).count();
                let txt = if p.split == Split::Whole { "Import as one piece".to_string() } else { format!("Import {n} parts") };
                go = ui.add_enabled(p.split == Split::Whole || n > 0, egui::Button::new(RichText::new(txt).strong())).clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if go {
            self.finish_model_import(p);
        } else if !cancel {
            self.model_import.pending = Some(p);
        }
    }

    fn finish_model_import(&mut self, p: Pending) {
        let file = p.path.to_string_lossy().to_string();
        let path = crate::scene_import::whole_path(&file);
        let name = stem(&p.path);
        let items: Vec<Item> = p.info.items(p.split).iter().zip(&p.rows).filter(|(_, r)| r.on).map(|(i, _)| i.clone()).collect();
        self.models.forget(&path);
        self.scene_cache.clear();
        if p.split == Split::Whole {
            if let Err(e) = self.models.get(&path) {
                self.status = format!("{}: {e}", p.path.display());
                return;
            }
        }
        if matches!(p.target, Target::Library | Target::Map(_)) {
            let split = p.split.key().to_string();
            let shown = p.path.file_name().and_then(|n| n.to_str()).unwrap_or("model").to_string();
            match self.settings.model_library.iter_mut().find(|m| crate::scene_import::base_file(&m.path) == file) {
                Some(e) => {
                    e.split = split;
                    if e.path != path {
                        e.path = path.clone();
                        e.name = if e.name.is_empty() { shown } else { e.name.clone() };
                    }
                }
                None => self.settings.model_library.push(ModelEntry { name: if path == file { String::new() } else { shown }, path: path.clone(), split, ..Default::default() }),
            }
            let _ = self.settings.save();
            self.active_model = Some(path.clone());
        }
        let units = p.target.units();
        let folder = match p.target {
            Target::Library => {
                self.tool = Tool::Prop;
                self.status = if p.split == Split::Whole {
                    format!("Added {name}. Click in a view to place it.")
                } else {
                    format!("Added {name}. Click in a view to place its {} parts.", p.info.items(p.split).len())
                };
                return;
            }
            Target::Map(_) => None,
            Target::Gun(_) => Some("Gun parts"),
            Target::Item(_) => Some("Item parts"),
        };
        self.push_undo();
        let parent = folder.map(|n| match self.map.folders.iter().find(|f| f.name == n) {
            Some(f) => f.id,
            None => self.map.add_folder(n, None),
        });
        let at = if let Target::Map(at) = p.target { at } else { Vec3::ZERO };
        let (ids, roles): (Vec<u64>, Vec<Row>) = if p.split == Split::Whole {
            let color = if parent.is_some() { [255; 3] } else { [200; 3] };
            let mut o = Object::new(Kind::Prop { model: path, scale: Vec3::splat(units), roblox_mesh_id: String::new() }, at, color, Material::SmoothPlastic);
            o.name = name.clone();
            o.folder = parent;
            (vec![self.map.add(o)], vec![p.whole])
        } else {
            (model_parts::add(&mut self.map, &mut self.models, &items, &name, parent, at, Quat::IDENTITY), p.rows.iter().filter(|r| r.on).copied().collect())
        };
        match p.target {
            Target::Gun(_) => {
                if let Some(g) = self.map.gun.as_mut() {
                    ids.iter().zip(&roles).for_each(|(id, r)| g.set_role(*id, Some(r.gun)));
                }
            }
            Target::Item(_) => {
                if let Some(i) = self.map.item.as_mut() {
                    ids.iter().zip(&roles).for_each(|(id, r)| i.set_role(*id, Some(r.item)));
                }
            }
            _ => {}
        }
        self.tool = Tool::Select;
        self.selection = ids.clone();
        self.focus();
        self.dirty = true;
        self.status = match (p.split, parent.is_some()) {
            (Split::Whole, _) => format!("Imported {name}. Its materials (normal, metal, roughness, see-through) come along."),
            (_, true) => format!("Imported {name} as {} parts, each with its own role. Change a role by selecting the part.", ids.len()),
            (_, false) => format!("Imported {name} as {} parts in the folder \"{name}\"", ids.len()),
        };
    }

    /// The selected models cut into pieces that stay where they are.
    pub(crate) fn split_selection(&mut self, cut: Cut) {
        let props: Vec<u64> = self.selection.iter().copied().filter(|id| self.map.get(*id).is_some_and(|o| matches!(o.kind, Kind::Prop { .. }))).collect();
        let mut map = self.map.clone();
        let (mut ids, mut left) = (Vec::new(), Vec::new());
        for id in props {
            match model_parts::split_prop(&mut map, &mut self.models, id, cut) {
                Ok(Some(new)) => ids.extend(new),
                Ok(None) => left.push(id),
                Err(e) => {
                    self.status = e;
                    return;
                }
            }
        }
        let what = if cut == Cut::Loose { "one connected piece" } else { "one material" };
        if ids.is_empty() {
            self.status = format!("Nothing to split: it's {what}");
            return;
        }
        self.push_undo();
        self.map = map;
        self.scene_cache.clear();
        self.status = format!("Split into {} parts", ids.len());
        self.selection = ids;
        self.selection.extend(left);
    }
}

fn pending_ui(ui: &mut egui::Ui, p: &mut Pending) {
    ui.label(RichText::new(p.path.file_name().and_then(|n| n.to_str()).unwrap_or("")).strong().size(15.0));
    let info = p.info.clone();
    let mut split = p.split;
    if info.objects.len() > 1 {
        ui.radio_value(&mut split, Split::Objects, format!("Separate parts ({} objects in the file)", info.objects.len()))
            .on_hover_text("Each object becomes a part you can move, name and give a role, in one folder");
    }
    ui.radio_value(&mut split, Split::Whole, "One piece");
    if !info.loose.is_empty() {
        ui.radio_value(&mut split, Split::Loose, format!("Split into its loose pieces ({})", info.loose.len()))
            .on_hover_text("The file is one mesh. This cuts it where pieces don't touch: usually the bolt, magazine and trigger come apart this way.");
    }
    if !info.materials.is_empty() {
        ui.radio_value(&mut split, Split::Material, format!("Split by material ({})", info.materials.len())).on_hover_text("The file is one mesh. This cuts it into one part per material.");
    }
    if split != p.split {
        p.split = split;
        p.rows = rows(info.items(split), p.target);
    }
    if !info.missing.is_empty() {
        ui.label(RichText::new(format!("{} textures weren't found next to the file, e.g. {}", info.missing.len(), info.missing[0])).color(egui::Color32::from_rgb(230, 170, 60)).small());
    }
    let maker = matches!(p.target, Target::Gun(_) | Target::Item(_));
    let role_box = |ui: &mut egui::Ui, id: usize, r: &mut Row, target: Target| match target {
        Target::Gun(_) => {
            egui::ComboBox::from_id_salt(("imp_role", id)).selected_text(r.gun.label()).width(160.0).show_ui(ui, |ui| {
                for x in gun_maker::Role::ALL {
                    ui.selectable_value(&mut r.gun, x, x.label());
                }
            });
        }
        Target::Item(_) => {
            egui::ComboBox::from_id_salt(("imp_role", id)).selected_text(r.item.label()).width(160.0).show_ui(ui, |ui| {
                for x in item_maker::Role::ALL {
                    ui.selectable_value(&mut r.item, x, x.label());
                }
            });
        }
        _ => {}
    };
    if p.split == Split::Whole {
        if maker {
            ui.horizontal(|ui| {
                ui.label("It is the");
                role_box(ui, usize::MAX, &mut p.whole, p.target);
            });
        }
        return;
    }
    let items = info.items(p.split);
    if maker {
        ui.separator();
        ui.label(RichText::new("What each part is, guessed from its name. Change any that are wrong; untick what you don't need.").weak());
        ui.horizontal(|ui| {
            if ui.small_button("Guess again").clicked() {
                p.rows = rows(items, if matches!(p.target, Target::Gun(_)) { Target::Gun(None) } else { Target::Item(None) });
            }
            if ui.small_button("Tick all").clicked() {
                p.rows.iter_mut().for_each(|r| r.on = true);
            }
            if ui.small_button("Untick all").clicked() {
                p.rows.iter_mut().for_each(|r| r.on = false);
            }
        });
    } else if p.target == Target::Library {
        return; // placed whole, every part
    }
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        egui::Grid::new("imp_parts").num_columns(3).striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
            for (i, (it, r)) in items.iter().zip(p.rows.iter_mut()).enumerate() {
                ui.checkbox(&mut r.on, &it.name);
                let s = it.size * 100.0;
                ui.label(RichText::new(format!("{:.1} × {:.1} × {:.1} cm", s.x, s.y, s.z)).weak().small()).on_hover_text(format!("{} triangles", it.mesh.tris.len()));
                ui.add_enabled_ui(r.on, |ui| role_box(ui, i, r, p.target));
                ui.end_row();
            }
        });
    });
}
