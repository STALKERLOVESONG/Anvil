//! Settings > Controls: pick the Roblox Studio or Classic preset and change
//! any key (click it, then press the new key with its modifiers).

use crate::app::AnvilApp;
use crate::keymap::{Action, Chord, Keymap, Scheme};
use eframe::egui::{self, Color32, RichText};

impl AnvilApp {
    pub(crate) fn controls_ui(&mut self, ui: &mut egui::Ui) {
        // a key pressed while waiting becomes the new binding
        if let Some(a) = self.key_capture {
            let got = ui.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some(Chord { key: *key, ctrl: modifiers.command, shift: modifiers.shift, alt: modifiers.alt }),
                    _ => None,
                })
            });
            if let Some(c) = got {
                self.set_key(a, Some(c));
                self.key_capture = None;
            }
        }
        egui::CollapsingHeader::new("Controls & shortcuts").default_open(true).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Preset");
                egui::ComboBox::from_id_salt("controls_scheme").selected_text(self.settings.controls.label()).show_ui(ui, |ui| {
                    for s in Scheme::ALL {
                        ui.selectable_value(&mut self.settings.controls, s, s.label()).on_hover_text(s.hint());
                    }
                });
                if ui.add_enabled(!self.settings.keys.is_empty(), egui::Button::new("Reset all keys")).on_hover_text("Forget every key you changed and use the preset's").clicked() {
                    self.settings.keys.clear();
                    self.key_capture = None;
                }
            });
            ui.label(RichText::new(self.settings.controls.hint()).small().weak());
            let km = self.settings.keymap();
            for (a, b) in km.conflicts() {
                ui.label(RichText::new(format!("⚠ {} is used by both \"{}\" and \"{}\"", km.text(a), a.label(), b.label())).color(Color32::from_rgb(235, 170, 60)));
            }
            ui.label(RichText::new("Click a key to change it, then press the new key (with Ctrl / Shift / Alt if you like). Ctrl+C / X / V always copy / cut / paste.").small().weak());
            let mut groups: Vec<&str> = Vec::new();
            for a in Action::ALL {
                if !groups.contains(&a.group()) {
                    groups.push(a.group());
                }
            }
            for g in groups {
                egui::CollapsingHeader::new(g).id_salt(("keys", g)).default_open(false).show(ui, |ui| {
                    egui::Grid::new(("keys_grid", g)).num_columns(3).striped(true).show(ui, |ui| {
                        for a in Action::ALL.iter().copied().filter(|a| a.group() == g) {
                            self.key_row(ui, &km, a);
                        }
                    });
                });
            }
        });
    }

    fn key_row(&mut self, ui: &mut egui::Ui, km: &Keymap, a: Action) {
        ui.label(a.label());
        let waiting = self.key_capture == Some(a);
        let text = if waiting {
            "press a key…".to_string()
        } else {
            let t = km.text(a);
            if t.is_empty() {
                "—".into()
            } else {
                t
            }
        };
        let changed = self.settings.keys.contains_key(a.id());
        let mut label = RichText::new(text).monospace();
        if changed {
            label = label.strong();
        }
        if ui.add(egui::Button::new(label).min_size(egui::vec2(120.0, 0.0)).selected(waiting)).on_hover_text("Click, then press the new key").clicked() {
            self.key_capture = if waiting { None } else { Some(a) };
        }
        ui.horizontal(|ui| {
            if waiting && ui.small_button("Cancel").clicked() {
                self.key_capture = None;
            }
            if ui.small_button("No key").on_hover_text("Leave this action without a key").clicked() {
                self.set_key(a, None);
                self.key_capture = None;
            }
            if changed && ui.small_button("Preset").on_hover_text(format!("Back to the preset's key ({})", a.default_key(self.settings.controls))).clicked() {
                self.settings.keys.remove(a.id());
            }
        });
        ui.end_row();
    }

    /// Binds `a` to `chord` (None = no key); the preset's own key is not stored.
    fn set_key(&mut self, a: Action, chord: Option<Chord>) {
        let preset = Chord::parse(a.default_key(self.settings.controls));
        if chord == preset {
            self.settings.keys.remove(a.id());
        } else {
            self.settings.keys.insert(a.id().to_string(), chord.map(Chord::text).unwrap_or_default());
        }
    }
}
