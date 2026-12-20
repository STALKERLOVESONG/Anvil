//! Gun Maker panel sections for what the game's own mechanism does: reskin, gun settings, sounds and
//! attachments. Every list comes from the player's own game files (defs.json, read on this PC); every value
//! left unset keeps the base gun's.

use crate::gun_maker::{GunSpec, Skin};
use crate::gun_ref::{self, Defs, RefInfo};
use eframe::egui::{self, RichText};

/// Sound slots H3VR2Lib can set: (key, label, takes your own file, takes a game id).
pub const SOUND_SLOTS: [(&str, &str, bool, bool); 10] = [
    ("shot", "Shot", true, true),
    ("suppressed", "Shot, suppressed", true, false),
    ("bolt", "Slide / bolt", false, true),
    ("chamber", "Chamber", false, true),
    ("trigger", "Trigger", false, true),
    ("hammer", "Hammer", false, true),
    ("selector", "Fire selector", false, true),
    ("charging", "Charging handle", false, true),
    ("magRelease", "Magazine release", false, true),
    ("magazine", "Magazine in / out", false, true),
];

/// Fire selector positions the game knows.
pub const FIRE_MODES: [&str; 4] = ["Safe", "SemiAuto", "FullAuto", "Burst"];

/// The last part of a game id: "extref://footlong.base/Audio_GunShot_GPistol9mm" -> "Audio_GunShot_GPistol9mm".
fn short(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

/// A searchable pick from one of the game's lists. Returns true when it changed.
pub fn id_picker(ui: &mut egui::Ui, salt: &str, value: &mut String, list: &[String], empty: &str) -> bool {
    let mut changed = false;
    let text = if value.trim().is_empty() { empty.to_string() } else { short(value).to_string() };
    egui::ComboBox::from_id_salt(salt).selected_text(text).width(200.0).height(320.0).show_ui(ui, |ui| {
        let fid = egui::Id::new(("id_picker_filter", salt));
        let mut filter: String = ui.data(|d| d.get_temp(fid)).unwrap_or_default();
        ui.add(egui::TextEdit::singleline(&mut filter).hint_text("search…").desired_width(190.0));
        ui.data_mut(|d| d.insert_temp(fid, filter.clone()));
        let f = filter.to_ascii_lowercase();
        if ui.selectable_label(value.trim().is_empty(), empty).clicked() {
            value.clear();
            changed = true;
        }
        if list.is_empty() {
            ui.label(RichText::new("No list yet: Game reference > read your game files.").weak().small());
        }
        for id in list.iter().filter(|id| f.is_empty() || id.to_ascii_lowercase().contains(&f)).take(400) {
            if ui.selectable_label(value == id, short(id)).on_hover_text(id).clicked() {
                *value = id.clone();
                changed = true;
            }
        }
    });
    changed
}

/// An optional number: unticked = the base gun's (shown greyed).
fn opt_f32(ui: &mut egui::Ui, label: &str, v: &mut Option<f32>, base: Option<f32>, range: std::ops::RangeInclusive<f32>, speed: f64, help: &str) {
    ui.label(label).on_hover_text(help);
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        if ui.checkbox(&mut on, "").on_hover_text("Ticked: yours. Unticked: the base gun's").changed() {
            *v = if on { Some(base.unwrap_or(*range.start()).clamp(*range.start(), *range.end())) } else { None };
        }
        match v {
            Some(x) => {
                ui.add(egui::DragValue::new(x).range(range).speed(speed));
            }
            None => {
                ui.label(RichText::new(base.map(|b| format!("{b:.2} (game)")).unwrap_or_else(|| "the game's".into())).weak());
            }
        }
    });
    ui.end_row();
}

fn opt_bool(ui: &mut egui::Ui, label: &str, v: &mut Option<bool>, base: Option<bool>, help: &str) {
    ui.label(label).on_hover_text(help);
    let cur = match v {
        None => format!("game's ({})", base.map(|b| if b { "yes" } else { "no" }).unwrap_or("?")),
        Some(true) => "yes".into(),
        Some(false) => "no".into(),
    };
    egui::ComboBox::from_id_salt(label).selected_text(cur).show_ui(ui, |ui| {
        ui.selectable_value(v, None, "the game's");
        ui.selectable_value(v, Some(true), "yes");
        ui.selectable_value(v, Some(false), "no");
    });
    ui.end_row();
}

/// A list of game ids with remove buttons and a picker to add one.
fn id_list(ui: &mut egui::Ui, salt: &str, v: &mut Vec<String>, base: &[String], list: &[String]) {
    if v.is_empty() {
        let b: Vec<&str> = base.iter().map(|s| short(s)).collect();
        ui.label(RichText::new(if b.is_empty() { "the game's".to_string() } else { format!("the game's: {}", b.join(", ")) }).weak().small());
    }
    let mut remove = None;
    for (i, id) in v.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(short(id)).on_hover_text(id);
            if ui.small_button("✕").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        v.remove(i);
    }
    let mut add = String::new();
    if id_picker(ui, salt, &mut add, list, "add…") && !add.is_empty() && !v.contains(&add) {
        if v.is_empty() {
            v.extend(base.iter().cloned()); // start from the game's, then add
            v.retain(|x| x != &add);
        }
        v.push(add);
    }
}

/// Mode (custom model / reskin) and, for a reskin, the base's renderers to repaint.
pub fn reskin_ui(ui: &mut egui::Ui, mode: &mut String, hide_base: &mut bool, skins: &mut Vec<Skin>, info: Option<&RefInfo>) {
    let is_reskin = |m: &String| m == "reskin";
    ui.horizontal(|ui| {
        ui.label("Make");
        let mut reskin = is_reskin(mode);
        ui.radio_value(&mut reskin, false, "My own model").on_hover_text("Your model, working like the base (its points are where you start from)");
        ui.radio_value(&mut reskin, true, "A reskin").on_hover_text("The game's own model and behaviour, repainted with your textures");
        if reskin != is_reskin(mode) {
            *mode = if reskin { "reskin".into() } else { "custom".into() };
            *hide_base = !reskin;
        }
    });
    if !is_reskin(mode) {
        return;
    }
    let Some(info) = info else {
        ui.label(RichText::new("Read the base from your game files (Game reference) to see its pieces.").weak());
        return;
    };
    ui.label(RichText::new("Paint your own textures on the game model's UVs. Its textures are shown for reference only: packs carry only your files, never the game's.").weak().small());
    for r in &info.renderers {
        let idx = skins.iter().position(|k| k.renderer == r.path);
        let mut k = idx.map(|i| skins[i].clone()).unwrap_or_else(|| Skin { renderer: r.path.clone(), ..Skin::default() });
        let before = k.clone();
        egui::CollapsingHeader::new(format!("{}{}", r.name, if idx.is_some() { " •" } else { "" })).id_salt(("skin", &r.path)).show(ui, |ui| {
            for (i, s) in r.slots.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{i}. {}", s.material)).small());
                    if let Some(t) = &s.texture {
                        if ui.small_button("Game texture").on_hover_text("Shows the game's texture (in this PC's cache) to paint yours on its UVs").clicked() {
                            let p = gun_ref::cache_dir().join(t);
                            let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
                        }
                    }
                });
            }
            egui::Grid::new(("skin_grid", &r.path)).num_columns(2).spacing([6.0, 4.0]).show(ui, |ui| {
                ui.label("Material slot");
                egui::ComboBox::from_id_salt(("slot", &r.path)).selected_text(if k.slot < 0 { "all".to_string() } else { k.slot.to_string() }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut k.slot, -1, "all");
                    for i in 0..r.slots.len() as i32 {
                        ui.selectable_value(&mut k.slot, i, i.to_string());
                    }
                });
                ui.end_row();
                for (label, v) in [("Colour texture", &mut k.texture), ("Normal map", &mut k.normal)] {
                    ui.label(label);
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(v).desired_width(150.0).hint_text("the game's"));
                        if ui.small_button("…").clicked() {
                            if let Some(f) = rfd::FileDialog::new().add_filter("Image", &["png", "jpg", "jpeg"]).pick_file() {
                                *v = f.to_string_lossy().to_string();
                            }
                        }
                    });
                    ui.end_row();
                }
                ui.label("Tint");
                ui.color_edit_button_rgba_unmultiplied(&mut k.color);
                ui.end_row();
                opt_f32(ui, "Metallic", &mut k.metallic, None, 0.0..=1.0, 0.01, "0 = not metal, 1 = metal");
                opt_f32(ui, "Smoothness", &mut k.smoothness, None, 0.0..=1.0, 0.01, "0 = rough, 1 = glossy");
            });
            if gun_ref::is_game_asset(&k.texture) || gun_ref::is_game_asset(&k.normal) {
                ui.colored_label(egui::Color32::from_rgb(230, 120, 90), "That's the game's own file: export refuses it. Save your painted copy somewhere else.");
            }
        });
        if k != before {
            match idx {
                Some(i) => skins[i] = k,
                None => skins.push(k),
            }
        }
    }
}

/// Gun settings the game's mechanism takes (H3VR2Lib sets them on the base gun's own parts).
pub fn settings_ui(ui: &mut egui::Ui, spec: &mut GunSpec, info: Option<&RefInfo>, defs: &Defs) {
    let base = info.map(|i| i.settings.clone()).unwrap_or_default();
    let st = &mut spec.settings;
    egui::Grid::new("gun_settings").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label("Magazine size").on_hover_text("Rounds in your magazine (the base magazine, resized)");
        ui.horizontal(|ui| {
            let mut on = st.capacity.is_some();
            if ui.checkbox(&mut on, "").changed() {
                st.capacity = on.then(|| base.capacity.unwrap_or(17).max(1) as u32);
            }
            match &mut st.capacity {
                Some(c) => {
                    ui.add(egui::DragValue::new(c).range(1..=200));
                }
                None => {
                    ui.label(RichText::new("the base magazine's").weak());
                }
            }
        });
        ui.end_row();
        opt_f32(ui, "Recoil ×", &mut st.recoil, base.recoil, 0.0..=5.0, 0.01, "Multiplies the base gun's recoil");
        opt_f32(ui, "Barrel length (mm)", &mut st.barrel_length, base.barrel_length, 20.0..=1200.0, 1.0, "Longer = faster bullets (muzzle velocity comes from the round and the barrel)");
        opt_f32(ui, "Spread (MOA)", &mut st.inaccuracy, base.inaccuracy, 0.0..=60.0, 0.1, "How far shots wander, in minutes of angle");
        opt_f32(ui, "Spring", &mut st.spring, base.spring, 1.0..=20000.0, 5.0, "The main spring: stiffer = the slide / bolt returns faster (rate of fire)");
        opt_f32(ui, "Slide / bolt mass (g)", &mut st.bolt_mass, base.bolt_mass, 1.0..=5000.0, 1.0, "Lighter = cycles faster (rate of fire)");
        opt_f32(ui, "Hammer drop (s)", &mut st.hammer_drop_time, base.hammer_drop_time, 0.0..=1.0, 0.001, "How long the hammer takes to fall");
        opt_bool(ui, "Double action", &mut st.double_action, base.double_action, "Pulling the trigger cocks the hammer");
        opt_bool(ui, "Takes suppressors", &mut st.can_be_suppressed, base.can_be_suppressed, "Whether a suppressor on the muzzle quiets it");
    });
    ui.label("Ammo (round types the chamber takes)");
    id_list(ui, "rounds_pick", &mut st.rounds, &base.rounds, &defs.rounds);
    ui.label("Magazines that fit (magazine types)");
    id_list(ui, "mags_pick", &mut st.magazines, &base.magazines, &defs.containers);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("Action");
        egui::ComboBox::from_id_salt("gun_action")
            .selected_text(if spec.action == "semi" { "Self-loading (semi)" } else { "The base gun's" })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut spec.action, String::new(), "The base gun's");
                ui.selectable_value(&mut spec.action, "semi".to_string(), "Self-loading (semi)");
            })
            .response
            .on_hover_text("Self-loading: H3VR2Lib cycles the base's bolt by gas, so a pump base (Model 37) becomes a semi-auto tube-fed shotgun. Needs a Grip (support) on the fore-end and the Loading port point.");
    });
    ui.label("Fire modes (selector positions, in order)");
    if spec.fire_modes.is_empty() {
        ui.label(RichText::new(if base.fire_modes.is_empty() { "the game's".to_string() } else { format!("the game's: {}", base.fire_modes.join(", ")) }).weak().small());
    }
    let mut remove = None;
    for (i, m) in spec.fire_modes.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(format!("{}. {m}", i + 1));
            if ui.small_button("✕").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        spec.fire_modes.remove(i);
    }
    ui.horizontal(|ui| {
        for m in FIRE_MODES {
            if ui.small_button(format!("+ {m}")).clicked() {
                if spec.fire_modes.is_empty() {
                    spec.fire_modes = base.fire_modes.clone();
                }
                spec.fire_modes.push(m.to_string());
            }
        }
    });
    if spec.fire_modes.iter().any(|m| m == "Burst") || base.fire_modes.iter().any(|m| m == "Burst") {
        ui.horizontal(|ui| {
            ui.label("Shots per burst");
            ui.add(egui::DragValue::new(&mut spec.burst_shots).range(0..=10)).on_hover_text("0 = the base gun's");
        });
    }
    ui.label(RichText::new("Damage comes from the round type; velocity from the round and barrel length; rate of fire from the spring and slide / bolt mass.").weak().small());
}

/// Sounds: a game sound (searchable) or your own audio file per slot.
pub fn sounds_ui(ui: &mut egui::Ui, spec: &mut GunSpec, info: Option<&RefInfo>, defs: &Defs) {
    let base = info.map(|i| i.settings.audio.clone()).unwrap_or_default();
    egui::Grid::new("gun_sounds").num_columns(2).spacing([6.0, 4.0]).show(ui, |ui| {
        for (slot, label, file, game) in SOUND_SLOTS {
            if spec.is_attachment() && slot != "shot" && slot != "suppressed" {
                continue;
            }
            let mut v = spec.sounds.get(slot).cloned().unwrap_or_default();
            let before = v.clone();
            ui.label(label).on_hover_text(match base.get(slot) {
                Some(b) => format!("The base gun's: {}", short(b)),
                None => "Unset: the base gun's".into(),
            });
            ui.horizontal(|ui| {
                let own = !v.is_empty() && !v.starts_with("extref://");
                if own {
                    ui.label(RichText::new(std::path::Path::new(&v).file_name().and_then(|f| f.to_str()).unwrap_or(&v).to_string()).small()).on_hover_text(&v);
                    if ui.small_button("✕").clicked() {
                        v.clear();
                    }
                } else if game {
                    id_picker(ui, &format!("snd_{slot}"), &mut v, defs.sounds(slot), "the game's");
                } else {
                    ui.label(RichText::new("the game's").weak());
                }
                if file && ui.small_button("File…").on_hover_text("Your own sound (.wav / .ogg / .mp3), played at the muzzle").clicked() {
                    if let Some(f) = rfd::FileDialog::new().add_filter("Audio", &["wav", "ogg", "mp3", "flac"]).pick_file() {
                        v = f.to_string_lossy().to_string();
                    }
                }
            });
            ui.end_row();
            if v != before {
                if v.is_empty() {
                    spec.sounds.remove(slot);
                } else {
                    spec.sounds.insert(slot.to_string(), v);
                }
            }
        }
    });
}

/// Attachments: what it clicks onto.
pub fn attachment_ui(ui: &mut egui::Ui, spec: &mut GunSpec, info: Option<&RefInfo>, defs: &Defs) {
    let base: Vec<String> = info.map(|i| i.settings.attach.iter().flat_map(|a| a.mounts.iter().cloned()).collect()).unwrap_or_default();
    ui.label("Clicks onto (mount types)").on_hover_text("Rails (1913 Picatinny, M-LOK...), optic plates or muzzle threads. Game guns and guns made here take it where they have that mount.");
    id_list(ui, "attach_mounts_pick", &mut spec.attach_mounts, &base, &defs.mounts);
    ui.label(RichText::new("Its AP point is where it sits on the rail or thread (from the game attachment you started from).").weak().small());
}

/// A searchable list of the game's items in one group (Guns, Attachments, Items): the RefId picked.
pub fn prefab_menu(ui: &mut egui::Ui, group: &str) -> Option<String> {
    let list = gun_ref::prefabs();
    if list.is_empty() {
        ui.label(RichText::new("Read your game files first (Gun Maker > Game reference).").weak());
        return None;
    }
    let fid = egui::Id::new(("prefab_menu", group));
    let mut filter: String = ui.data(|d| d.get_temp(fid)).unwrap_or_default();
    ui.add(egui::TextEdit::singleline(&mut filter).hint_text("search…").desired_width(220.0));
    ui.data_mut(|d| d.insert_temp(fid, filter.clone()));
    let f = filter.to_ascii_lowercase();
    let mut out = None;
    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
        for p in list.iter().filter(|p| p.group == group && (f.is_empty() || p.name.to_ascii_lowercase().contains(&f))) {
            if ui.button(&p.name).clicked() {
                out = Some(p.key.clone());
            }
        }
    });
    out
}
