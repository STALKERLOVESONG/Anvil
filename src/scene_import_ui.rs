//! File > Import map model (FBX / glTF / OBJ): pick a file, set the options,
//! import as one undo step (see `scene_import`).

use crate::app::AnvilApp;
use crate::scene_import::{self, ImportOpts};
use eframe::egui::{self, RichText};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

#[derive(Default)]
pub(crate) struct SceneImportUi {
    pick: Option<Receiver<Option<PathBuf>>>,
    /// The picked file, waiting for the options window's Import.
    pending: Option<PathBuf>,
    opts: Option<ImportOpts>,
    /// The picked file being read in the background (while the options show).
    reading: Option<(PathBuf, Receiver<Result<(), String>>)>,
    /// Import pressed before the file was read: import when it is.
    go_when_read: Option<(PathBuf, ImportOpts)>,
    /// The last import's result (missing textures and the like).
    report: Option<(String, scene_import::Report)>,
}

impl AnvilApp {
    pub(crate) fn import_scene_dialog(&mut self) {
        if self.scene_import.pick.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let p = rfd::FileDialog::new()
                .set_title("Import a map model")
                .add_filter("Map model (FBX, glTF, OBJ)", &["fbx", "glb", "gltf", "obj"])
                .add_filter("FBX", &["fbx"])
                .add_filter("glTF", &["glb", "gltf"])
                .add_filter("OBJ", &["obj"])
                .pick_file();
            let _ = tx.send(p);
        });
        self.scene_import.pick = Some(rx);
    }

    /// Starts reading `path` on a background thread (the slow part of a big
    /// FBX), so pressing Import afterwards doesn't freeze the editor.
    fn start_reading(&mut self, path: PathBuf) {
        if self.scene_import.reading.as_ref().is_some_and(|(p, _)| *p == path) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let p = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(scene_import::preload(&p));
        });
        self.scene_import.reading = Some((path, rx));
    }

    /// Is `path` read (or did reading it fail, which the import then reports)?
    fn read_done(&mut self, path: &PathBuf) -> bool {
        match &self.scene_import.reading {
            Some((p, rx)) if p == path => match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => false,
                _ => {
                    self.scene_import.reading = None;
                    true
                }
            },
            _ => true,
        }
    }

    pub(crate) fn import_scene_now(&mut self, path: PathBuf, opts: ImportOpts) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("model").to_string();
        let mut map = self.map.clone();
        match scene_import::import(&mut map, &path, &opts, self.settings.spawn_size) {
            Ok(r) => {
                // the file may have changed since it was last shown: read it again
                for o in &map.objects {
                    if let crate::map::Kind::Prop { model, .. } = &o.kind {
                        if scene_import::part_file(model).is_some() {
                            self.models.forget(model);
                        }
                    }
                }
                self.push_undo();
                self.map = map;
                self.scene_cache.clear();
                // its meshes are built in the background (a big map would freeze here)
                self.warm_map_parts();
                self.selection = r.ids.iter().copied().filter(|id| self.map.get(*id).is_some_and(|o| !o.hidden)).collect();
                self.focus();
                self.status = format!("Imported {name}: {}", r.summary());
                self.scene_import.report = (!r.missing_textures.is_empty()).then(|| (name, r));
            }
            Err(e) => self.status = format!("Couldn't import {name}: {e}"),
        }
    }

    pub(crate) fn scene_import_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.scene_import.pick {
            match rx.try_recv() {
                Ok(p) => {
                    self.scene_import.pick = None;
                    if let Some(p) = p {
                        if crate::texture::is_network_path(&p.to_string_lossy()) {
                            self.status = "Copy the file to this PC first (network files aren't opened)".into();
                        } else {
                            self.start_reading(p.clone());
                            self.scene_import.pending = Some(p);
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(150)),
                Err(_) => self.scene_import.pick = None,
            }
        }
        if let Some((path, opts)) = self.scene_import.go_when_read.clone() {
            if self.read_done(&path) {
                self.scene_import.go_when_read = None;
                self.import_scene_now(path, opts);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                egui::Window::new("Import map model").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("Reading {}…", path.file_name().and_then(|n| n.to_str()).unwrap_or("")));
                    });
                });
            }
        }
        if let Some(path) = self.scene_import.pending.clone() {
            let mut opts = self.scene_import.opts.unwrap_or_default();
            let (mut go, mut cancel) = (false, false);
            egui::Window::new("Import map model").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(RichText::new(path.file_name().and_then(|n| n.to_str()).unwrap_or("")).strong());
                ui.label(RichText::new("Axes and units come from the file (Blender: meters, any Up/Forward). 1 stud = 0.28 m.").weak());
                ui.horizontal(|ui| {
                    ui.label("Scale");
                    ui.add(egui::DragValue::new(&mut opts.scale).speed(0.01).range(0.001..=1000.0)).on_hover_text("1 = the size it was modelled at");
                });
                ui.checkbox(&mut opts.apply, "Apply transform")
                    .on_hover_text("Bake each object's rotation and scale into its mesh (props keep only their position). Off: props keep the object's rotation.");
                ui.checkbox(&mut opts.replace, "Replace the last import of this file").on_hover_text("Re-exported from Blender? This swaps the old meshes, spawns and lights for the new ones.");
                ui.separator();
                ui.label(RichText::new("Names: *_col / UCX_* = collision only · *_nocol = no collision · *_spawn_player / *_spawn_enemy = spawns").weak().small());
                ui.horizontal(|ui| {
                    go = ui.button("Import").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
            self.scene_import.opts = Some(opts);
            if go {
                self.scene_import.pending = None;
                self.scene_import.go_when_read = Some((path, opts));
            } else if cancel {
                self.scene_import.pending = None;
            }
        }
        let mut close = false;
        if let Some((name, r)) = &self.scene_import.report {
            let mut open = true;
            egui::Window::new(format!("Imported {name}")).open(&mut open).default_width(420.0).show(ctx, |ui| {
                ui.label(r.summary());
                ui.label(RichText::new("These textures weren't found next to the file or in a textures folder (or embed them: Blender FBX export, Path Mode Copy + the box next to it):").weak());
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for m in &r.missing_textures {
                        ui.label(m);
                    }
                });
            });
            close = !open;
        }
        if close {
            self.scene_import.report = None;
        }
    }
}
