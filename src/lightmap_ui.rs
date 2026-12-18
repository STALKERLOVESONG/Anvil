//! The "Bake lighting" button and settings for Footlong levels (Export window),
//! and the background bake behind them.

use crate::app::AnvilApp;
use crate::lightmap::{LmBake, LmProgress, LmSettings};
use eframe::egui::{self, RichText};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

/// A bake running in the background.
pub struct LmJob {
    pub progress: Arc<LmProgress>,
    pub cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Option<LmBake>>,
    /// Export the level here when the bake is done.
    export_to: Option<PathBuf>,
}

/// Bake state kept by the app.
#[derive(Default)]
pub struct LmState {
    pub job: Option<LmJob>,
    pub last: Option<Arc<LmBake>>,
    pub show_settings: bool,
    /// Whether the last bake still matched, checked at most once a second (it hashes the whole map).
    fresh: Option<(std::time::Instant, bool)>,
}

impl AnvilApp {
    fn lm_sun(&self) -> glam::Vec3 {
        crate::lighting::sun_dir(self.settings.sun_azimuth, self.settings.sun_elevation)
    }

    /// The last bake, if it still matches the map, the sun and the settings.
    pub(crate) fn lm_current(&self) -> Option<Arc<LmBake>> {
        let b = self.lm.last.as_ref()?;
        (b.key == crate::lightmap::bake_key(&self.map, self.lm_sun(), &self.settings.footlong_bake)).then(|| b.clone())
    }

    /// Starts a bake (stopping one that's running). `export_to`: export the level there when it's done.
    pub(crate) fn start_lm_bake(&mut self, export_to: Option<PathBuf>) {
        if let Some(j) = self.lm.job.take() {
            j.cancel.store(true, Ordering::Relaxed);
        }
        let map = self.map.clone();
        let mut models = self.models.clone();
        let sun = self.lm_sun();
        let lm = self.settings.footlong_bake.clone();
        let progress = Arc::new(LmProgress::default());
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (p, c) = (progress.clone(), cancel.clone());
        let spawned = std::thread::Builder::new().name("anvil-lightmap".into()).spawn(move || {
            // leave a core for the editor itself
            let threads = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(1)).max(1);
            let r = match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
                Ok(pool) => pool.install(|| crate::lightmap::bake(&map, &mut models, sun, &lm, &p, &c)),
                Err(_) => crate::lightmap::bake(&map, &mut models, sun, &lm, &p, &c),
            };
            let _ = tx.send(r);
        });
        match spawned {
            Ok(_) => {
                self.lm.job = Some(LmJob { progress, cancel, rx, export_to });
                self.status = "Baking lighting…".into();
            }
            Err(e) => self.status = format!("Could not start the bake: {e}"),
        }
    }

    /// Call every frame: picks up a finished bake.
    pub(crate) fn poll_lm_bake(&mut self, ctx: &egui::Context) {
        let Some(j) = &self.lm.job else { return };
        match j.rx.try_recv() {
            Ok(res) => {
                let job = self.lm.job.take().unwrap();
                match res {
                    Some(b) => {
                        self.status = format!(
                            "Lighting baked: {} lightmap(s) ({}), {:.1} texels/m, {:.1} s",
                            b.atlases.len(),
                            b.atlases.iter().map(|a| format!("{}x{}", a.width, a.height)).collect::<Vec<_>>().join(", "),
                            b.texels_per_meter,
                            b.millis as f32 / 1000.0
                        );
                        let b = Arc::new(b);
                        self.lm.last = Some(b.clone());
                        if let Some(p) = job.export_to {
                            self.status = match crate::export_mustard::export_baked(&self.map, &mut self.models, &self.settings, Some(&b), &p) {
                                Ok(m) => m,
                                Err(e) => format!("Export failed: {e}"),
                            };
                        }
                    }
                    None => self.status = "Bake stopped.".into(),
                }
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.lm.job = None;
                self.status = "The bake failed.".into();
            }
        }
    }

    /// Footlong level export with baked lighting: uses the current bake, or bakes first.
    pub(crate) fn export_mustard_baked(&mut self, path: PathBuf) {
        if !self.settings.footlong_bake.enabled {
            self.status = match crate::export_mustard::export(&self.map, &mut self.models, &self.settings, &path) {
                Ok(m) => m,
                Err(e) => format!("Export failed: {e}"),
            };
            return;
        }
        match self.lm_current() {
            Some(b) => {
                self.status = match crate::export_mustard::export_baked(&self.map, &mut self.models, &self.settings, Some(&b), &path) {
                    Ok(m) => m,
                    Err(e) => format!("Export failed: {e}"),
                }
            }
            None => self.start_lm_bake(Some(path)),
        }
    }

    /// The bake controls in the Export window's Footlong section.
    pub(crate) fn lm_bake_ui(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        ui.horizontal(|ui| {
            changed |= ui
                .checkbox(&mut self.settings.footlong_bake.enabled, "Baked lighting")
                .on_hover_text("Bake lightmaps and light probes into the level, the way H3VR2 bakes its own levels in Unity")
                .changed();
            if let Some(j) = &self.lm.job {
                let (stage, f) = j.progress.read();
                ui.add(egui::ProgressBar::new(f).desired_width(180.0).text(format!("{stage} {:.0}%", f * 100.0)));
                if ui.button("Stop").clicked() {
                    j.cancel.store(true, Ordering::Relaxed);
                }
            } else if ui.button(RichText::new("Bake lighting").strong()).clicked() {
                self.start_lm_bake(None);
            }
            if ui.selectable_label(self.lm.show_settings, "Settings…").clicked() {
                self.lm.show_settings = !self.lm.show_settings;
            }
        });
        changed |= ui
            .checkbox(&mut self.settings.footlong_navmesh, "Sosig navmesh")
            .on_hover_text("H3VR2Lib builds a navmesh over the level's solid objects when it loads (Unity's builder, the game's Humanoid agent: radius 0.4, height 1.7, slope 45, step 0.75), so sosigs can walk it")
            .changed();
        if self.lm.job.is_none() {
            let fresh = match self.lm.fresh {
                Some((t, f)) if t.elapsed().as_secs_f32() < 1.0 => f,
                _ => {
                    let f = self.lm_current().is_some();
                    self.lm.fresh = Some((std::time::Instant::now(), f));
                    f
                }
            };
            match (fresh.then(|| self.lm.last.clone()).flatten(), &self.lm.last) {
                (Some(b), _) => {
                    ui.label(RichText::new(format!("Baked: {} lightmap(s), {:.1} texels/m{}.", b.atlases.len(), b.texels_per_meter, if b.probes.is_some() { ", light probes" } else { "" })).small());
                }
                (None, Some(_)) => {
                    ui.label(RichText::new("The map or the light changed since the last bake: exporting bakes again.").small());
                }
                (None, None) if self.settings.footlong_bake.enabled => {
                    ui.label(RichText::new("Not baked yet: exporting bakes first.").small());
                }
                _ => {}
            }
        }
        if self.lm.show_settings {
            let s = &mut self.settings.footlong_bake;
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("H3VR2 presets:");
                    if ui.button("Outdoor").on_hover_text("Like the outdoor sandbox: baked sun and lights, sky ambient x1").clicked() {
                        *s = LmSettings { enabled: s.enabled, ..LmSettings::h3vr2_outdoor() };
                        changed = true;
                    }
                    if ui.button("Indoor").on_hover_text("Like the facility levels: no sun, flat black ambient, all light from the level's lights and their bounces").clicked() {
                        *s = LmSettings { enabled: s.enabled, ..LmSettings::h3vr2_indoor() };
                        changed = true;
                    }
                });
                ui.label(RichText::new("Fixed like the game: non-directional lightmaps, HDR (High Quality) encoding, baked lights, no mip maps.").small());
                egui::Grid::new("lm_settings").num_columns(2).show(ui, |ui| {
                    let f = |ui: &mut egui::Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, speed: f64, tip: &str| {
                        ui.label(label).on_hover_text(tip);
                        let r = ui.add(egui::DragValue::new(v).range(range).speed(speed));
                        ui.end_row();
                        r.changed()
                    };
                    changed |= f(ui, "Lightmap resolution (texels/m)", &mut s.texels_per_meter, 0.5..=100.0, 0.1, "Unity's Lightmap Resolution, per meter");
                    changed |= f(ui, "Indirect intensity", &mut s.indirect_intensity, 0.0..=5.0, 0.01, "H3VR2: 1");
                    changed |= f(ui, "Albedo boost", &mut s.albedo_boost, 1.0..=10.0, 0.01, "H3VR2: 1 (one range uses 1.4)");
                    changed |= f(ui, "Light bounce intensity", &mut s.bounce_intensity, 0.0..=5.0, 0.01, "Unity's per-light Indirect Multiplier. H3VR2: 1");
                    changed |= f(ui, "Light brightness scale", &mut s.light_scale, 0.0..=10.0, 0.01, "Unity intensity per unit of Anvil brightness (H3VR2Lib's realtime lights use 1.5)");
                    changed |= f(ui, "Sun intensity", &mut s.sun_intensity, 0.0..=10.0, 0.01, "Direction from Settings > sun azimuth / elevation");
                    changed |= f(ui, "Sun size (degrees)", &mut s.sun_angle, 0.0..=10.0, 0.05, "Soft shadow edges");
                    changed |= f(ui, "Sky intensity", &mut s.sky_intensity, 0.0..=5.0, 0.01, "Environment lighting multiplier");
                    changed |= f(ui, "Probe spacing (m)", &mut s.probe_spacing, 0.5..=20.0, 0.1, "Light probes light the player, guns and enemies");
                    ui.label("Bounces");
                    changed |= ui.add(egui::DragValue::new(&mut s.bounces).range(0..=8)).changed();
                    ui.end_row();
                    ui.label("Indirect samples").on_hover_text("Rays per texel per bounce");
                    changed |= ui.add(egui::DragValue::new(&mut s.samples).range(4..=1024)).changed();
                    ui.end_row();
                    ui.label("Max atlas size");
                    egui::ComboBox::from_id_salt("lm_atlas").selected_text(format!("{}", s.max_atlas)).show_ui(ui, |ui| {
                        for v in [512u32, 1024, 2048, 4096] {
                            changed |= ui.selectable_value(&mut s.max_atlas, v, format!("{v}")).changed();
                        }
                    });
                    ui.end_row();
                    ui.label("Environment");
                    ui.horizontal(|ui| {
                        changed |= ui.radio_value(&mut s.environment, 0, "None (black)").changed();
                        changed |= ui.radio_value(&mut s.environment, 1, "Sky").changed();
                        changed |= ui.color_edit_button_rgb(&mut s.sky_color).changed();
                    });
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut s.sun, "Bake the sun").changed();
                    changed |= ui.color_edit_button_rgb(&mut s.sun_color).changed();
                    changed |= ui.checkbox(&mut s.denoise, "Denoise").changed();
                    changed |= ui.checkbox(&mut s.probes, "Light probes").changed();
                });
            });
        }
        if changed {
            let _ = self.settings.save();
        }
    }
}
