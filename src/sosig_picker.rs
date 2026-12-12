//! Sosig picker for the "sosig_spawn" game prefab: pick a sosig by its readable name instead of typing
//! an id. The list is the short types H3VR2Lib knows (bundled, so a fresh install works) plus every other
//! SosigProfile in the player's own game files once they've been read (HdogViewer's catalog, queried with
//! Python's sqlite3 in the background and kept in the gameref cache as sosig_profiles.json).
//!
//! What it writes is what H3VR2Lib reads: a bundled type sets `sosig` (and clears `profile`); a profile
//! from the game files, or a custom id, sets `profile` to its extref, which overrides `sosig`.

use eframe::egui::{self, RichText};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;

pub const PROFILE_BASE: &str = "extref://footlong.base/SosigProfile/";

#[derive(Clone, Debug, PartialEq)]
pub struct SosigChoice {
    /// The short type (`sosig` option) or, for profiles, the full extref (`profile` option).
    pub value: String,
    pub is_profile: bool,
    pub name: String,
    pub group: String,
    pub desc: String,
}

/// The short types H3VR2Lib maps to game profiles (LevelSosigs.Profiles): (type, name, group, profile, about).
const BUNDLED: &[(&str, &str, &str, &str, &str)] = &[
    ("office_worker", "Office Worker", "Workers & civilians", "Worker_Office", "Office staff. Good for shop clerks and office workers."),
    ("engineer", "Engineer", "Workers & civilians", "Worker_Engineer", "Facility engineer."),
    ("scientist", "Scientist", "Workers & civilians", "Worker_Scientist", "Lab scientist."),
    ("pt_worker", "Part-time Worker", "Workers & civilians", "Worker_PT", "Part-time worker."),
    ("blank", "Blank", "Workers & civilians", "SoSec_BodyBlank", "Plain sosig body with no outfit. Good for customers and pedestrians."),
    ("npc_starter", "NPC: Starter Meat", "NPCs", "NPC_StarterMeat", "One of the game's NPC sosigs."),
    ("npc_canned", "NPC: Canned Meat", "NPCs", "NPC_CannedMeat", "One of the game's NPC sosigs."),
    ("npc_fashion", "NPC: Fashion Meat", "NPCs", "NPC_FashionMeat", "One of the game's NPC sosigs."),
    ("npc_festive", "NPC: Festive Meat", "NPCs", "NPC_FestiveMeat", "One of the game's NPC sosigs."),
    ("npc_fore", "NPC: Fore Meat", "NPCs", "NPC_ForeMeat", "One of the game's NPC sosigs."),
    ("npc_hoarding", "NPC: Hoarding Meat", "NPCs", "NPC_HoardingMeat", "One of the game's NPC sosigs."),
    ("npc_pocket", "NPC: Pocket Meat", "NPCs", "NPC_PocketMeat", "One of the game's NPC sosigs."),
    ("guard_t0", "Security Guard (tier 0)", "Security (SoSec)", "SoSecGuard_T0", "SoSec guard, the weakest tier."),
    ("guard_t1", "Security Guard (tier 1)", "Security (SoSec)", "SoSecGuard_T1", "SoSec guard, middle tier. The default."),
    ("guard_t2", "Security Guard (tier 2)", "Security (SoSec)", "SoSecGuard_T2", "SoSec guard, the toughest tier."),
    ("guard_responder", "Security Responder", "Security (SoSec)", "SoSecGuard_Responder", "SoSec guard who responds to alarms."),
    ("guard_sweeper", "Security Sweeper", "Security (SoSec)", "SoSecGuard_Sweeper", "SoSec guard who sweeps areas."),
    ("sergeant", "Security Sergeant", "Security (SoSec)", "SoSecSergeant", "SoSec sergeant."),
    ("enforcer", "Security Enforcer", "Security (SoSec)", "SoSecEnforcer", "SoSec enforcer."),
    ("operator_t0", "Operator (tier 0)", "Operators", "OperatorGuard_T0", "Operator guard, the weakest tier."),
    ("operator_t1", "Operator (tier 1)", "Operators", "OperatorGuard_T1", "Operator guard, middle tier."),
    ("operator_t2", "Operator (tier 2)", "Operators", "OperatorGuard_T2", "Operator guard, the toughest tier."),
    ("ranger", "Containment Ranger", "Alert response", "Containment_Ranger", "Containment ranger."),
    ("medic", "Alert Response: Medic", "Alert response", "AlertResponse_Medic", "Alert response team medic."),
    ("officer", "Alert Response: Officer", "Alert response", "AlertResponse_Officer", "Alert response team officer."),
    ("rifler", "Alert Response: Rifler", "Alert response", "AlertResponse_Rifler", "Alert response team rifleman."),
    ("scout", "Alert Response: Scout", "Alert response", "AlertResponse_Scout", "Alert response team scout."),
    ("greydog", "Greydog", "Greydogs (enemies)", "Greydog_Basic_Melee", "Basic melee greydog."),
    ("greydog_grenadier", "Greydog Grenadier", "Greydogs (enemies)", "Greydog_Basic_Grenadier", "Greydog that throws grenades."),
    ("greydog_fast", "Fast Greydog", "Greydogs (enemies)", "Greydog_Fast", "Fast greydog."),
    ("greydog_heavy", "Heavy Greydog", "Greydogs (enemies)", "Greydog_Heavy", "Heavy greydog."),
    ("greydog_mini", "Mini Greydog", "Greydogs (enemies)", "Greydog_Mini", "Small greydog."),
    ("greydog_exploding", "Exploding Greydog", "Greydogs (enemies)", "Greydog_Exploding", "Greydog that explodes."),
];

/// Other profiles in the game that have no short type, known ahead of reading the game files.
const BUNDLED_EXTRA: &[&str] = &["Boss_Warehouse", "Worker_NoAi", "SoSecGuard_NoAi", "SProfile_SoSecGuard_T2_SecCard", "SProfile_AlertResponse_Range",
    "SProfile_Greydog_Basic_Melee_Onboarding"];

const GROUP_MORE: &str = "More profiles from the game";
const GROUP_TEST: &str = "Test / dev profiles";

/// "SProfile_Greydog_Basic_Melee_Onboarding" -> "Greydog Basic Melee Onboarding"; "SoSecGuard_NoAi" -> "SoSec Guard No Ai".
pub fn humanize(profile: &str) -> String {
    let s = profile.trim().rsplit('/').next().unwrap_or("").trim_start_matches("SProfile_");
    let mut out = String::new();
    let cs: Vec<char> = s.chars().collect();
    for (i, &c) in cs.iter().enumerate() {
        if c == '_' {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            continue;
        }
        // a new word at a lower->Upper step, except inside "SoSec" (kept as the game spells it)
        if i > 0 && c.is_ascii_uppercase() && cs[i - 1].is_ascii_lowercase() && !out.ends_with("So") && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push(c);
    }
    out.trim().to_string()
}

/// A typed custom id as an extref: full extrefs stay, bare profile names get the SosigProfile path.
pub fn normalize_custom(t: &str) -> String {
    let t = t.trim();
    if t.is_empty() || t.contains("://") {
        t.to_string()
    } else {
        format!("{PROFILE_BASE}{t}")
    }
}

/// The picker's list: the bundled types, then every other profile (the game's, when read, else the known extras).
pub fn build_choices(game: &[String]) -> Vec<SosigChoice> {
    let mut out: Vec<SosigChoice> = BUNDLED
        .iter()
        .map(|(v, n, g, p, d)| SosigChoice { value: v.to_string(), is_profile: false, name: n.to_string(), group: g.to_string(), desc: format!("{d} (SProfile_{p})") })
        .collect();
    let covered: Vec<String> = BUNDLED.iter().map(|b| format!("SProfile_{}", b.3)).collect();
    let extra: Vec<String> = if game.is_empty() { BUNDLED_EXTRA.iter().map(|s| s.to_string()).collect() } else { game.to_vec() };
    let mut more: Vec<SosigChoice> = extra
        .iter()
        .map(|p| p.trim().trim_start_matches(PROFILE_BASE).trim_start_matches("SosigProfile/").to_string())
        .filter(|p| !p.is_empty() && !covered.contains(p))
        .map(|p| {
            let test = p.to_lowercase().contains("test");
            SosigChoice {
                value: format!("{PROFILE_BASE}{p}"),
                is_profile: true,
                name: humanize(&p),
                group: (if test { GROUP_TEST } else { GROUP_MORE }).to_string(),
                desc: format!("The game's {p} profile."),
            }
        })
        .collect();
    more.sort_by(|a, b| (a.group == GROUP_TEST, &a.name).cmp(&(b.group == GROUP_TEST, &b.name)));
    more.dedup_by(|a, b| a.value == b.value);
    out.extend(more);
    out
}

// ------------------------------------------------------------------ the game's profiles (gameref cache)

fn cache_file() -> PathBuf {
    crate::gun_ref::cache_dir().join("sosig_profiles.json")
}

/// HdogViewer's catalog of the base game pack (the biggest one, if there are several).
fn catalog_file() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    std::fs::read_dir(local.join("HdogViewer").join("cache"))
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("footlong.base"))
        .map(|e| e.path().join("catalog.sqlite"))
        .filter(|p| p.is_file())
        .max_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
}

/// Profile names read from the game files ("SProfile_Worker_Office", ...); empty until they've been read.
pub fn game_profiles() -> Vec<String> {
    static LIST: Mutex<Option<(Option<std::time::SystemTime>, Vec<String>)>> = Mutex::new(None);
    let f = cache_file();
    let stamp = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
    let mut g = LIST.lock().unwrap();
    if let Some((s, l)) = g.as_ref() {
        if *s == stamp {
            return l.clone();
        }
    }
    let l: Vec<String> = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    *g = Some((stamp, l.clone()));
    l
}

const QUERY: &str = "import sqlite3,sys,json,pathlib\n\
c=sqlite3.connect(pathlib.Path(sys.argv[1]).as_uri()+'?mode=ro',uri=True)\n\
r=c.execute(\"select distinct container from objects where script_class='SosigProfile' and container like 'SosigProfile/%'\")\n\
print(json.dumps(sorted(x[0][len('SosigProfile/'):] for x in r)))\n";

/// Reads the game's profile list in the background when the catalog is newer than the cache (once a run).
pub fn refresh_in_background() {
    static STARTED: Mutex<bool> = Mutex::new(false);
    {
        let mut s = STARTED.lock().unwrap();
        if *s {
            return;
        }
        *s = true;
    }
    let Some(cat) = catalog_file() else { return };
    let newer = |a: &PathBuf, b: &PathBuf| match (std::fs::metadata(a).and_then(|m| m.modified()), std::fs::metadata(b).and_then(|m| m.modified())) {
        (Ok(x), Ok(y)) => x > y,
        _ => true,
    };
    if !newer(&cat, &cache_file()) {
        return;
    }
    let python = crate::gun_ref::config().python;
    std::thread::spawn(move || {
        let mut cmd = std::process::Command::new(python);
        cmd.arg("-c").arg(QUERY).arg(&cat);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let Ok(out) = cmd.output() else { return };
        let Ok(list) = serde_json::from_slice::<Vec<String>>(&out.stdout) else { return };
        if !list.is_empty() {
            let _ = std::fs::create_dir_all(crate::gun_ref::cache_dir());
            let _ = std::fs::write(cache_file(), serde_json::to_string_pretty(&list).unwrap_or_default());
        }
    });
}

// ------------------------------------------------------------------ side and behaviour

/// Friendly / neutral civilian / hostile / infected, as the `team` + `neutral` options.
pub const SIDES: &[(&str, &str, bool, &str)] = &[
    ("Friendly", "friendly", false, "On the player's side."),
    ("Neutral (civilian)", "hostile", true, "Doesn't attack on sight, only once threatened. For shop staff, customers, pedestrians."),
    ("Hostile", "hostile", false, "Attacks the player on sight."),
    ("Infected", "infected", false, "The infected team."),
];

/// Which SIDES row a team + neutral pair shows as.
pub fn side_of(team: &str, neutral: bool) -> usize {
    match (team, neutral) {
        ("friendly", _) => 0,
        ("infected", _) => 3,
        (_, true) => 1,
        _ => 2,
    }
}

pub const BEHAVIOURS: &[(&str, &str)] = &[
    ("default", "Game default"),
    ("idle", "Idle (stands here)"),
    ("wander", "Wander around"),
    ("guard", "Guard (watches the arrow's way)"),
    ("patrol", "Patrol (walks the points)"),
];

// ------------------------------------------------------------------ UI

fn s(v: Option<&Value>) -> String {
    v.and_then(|v| v.as_str()).unwrap_or("").to_string()
}

/// The sosig spawn's Sosig / Side / Behaviour rows (in the inspector grid). Returns true if anything changed.
pub fn sosig_rows(ui: &mut egui::Ui, options: &mut serde_json::Map<String, Value>) -> bool {
    refresh_in_background();
    let mut ch = false;
    let choices = build_choices(&game_profiles());
    let sosig = s(options.get("sosig"));
    let profile = s(options.get("profile"));
    let id = ui.make_persistent_id("insp_sosig_pick");
    let (mut filter, mut custom): (String, bool) = ui.data_mut(|d| d.get_temp(id).unwrap_or_default());
    let current = if profile.is_empty() {
        choices.iter().find(|c| !c.is_profile && c.value == sosig)
    } else {
        choices.iter().find(|c| c.is_profile && c.value == profile)
    };
    let custom_now = custom || (!profile.is_empty() && current.is_none());
    let label = match current {
        Some(c) if !custom => c.name.clone(),
        _ if custom_now => "Custom id…".to_string(),
        _ => sosig.clone(),
    };

    ui.label("Sosig");
    let mut picked: Option<SosigChoice> = None;
    let mut want_custom = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(label)
        .width(230.0)
        .height(380.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Search sosigs…").desired_width(210.0));
            if !r.has_focus() && filter.is_empty() {
                r.request_focus();
            }
            let q = filter.to_lowercase();
            let mut group = "";
            for c in &choices {
                if !q.is_empty() && !c.name.to_lowercase().contains(&q) && !c.value.to_lowercase().contains(&q) && !c.group.to_lowercase().contains(&q) {
                    continue;
                }
                if c.group != group {
                    group = &c.group;
                    ui.add_space(3.0);
                    ui.label(RichText::new(group).strong().small());
                }
                let sel = current.is_some_and(|x| x.value == c.value) && !custom_now;
                if ui.selectable_label(sel, &c.name).on_hover_text(&c.desc).clicked() {
                    picked = Some(c.clone());
                }
            }
            ui.separator();
            if ui.selectable_label(custom_now, "Custom id…").on_hover_text("Type any SosigProfile name or extref").clicked() {
                want_custom = true;
            }
            if picked.is_some() || want_custom {
                ui.memory_mut(|m| m.close_popup());
            }
        });
    ui.end_row();
    if let Some(c) = picked {
        if c.is_profile {
            options.insert("profile".into(), json!(c.value));
        } else {
            options.insert("sosig".into(), json!(c.value));
            options.insert("profile".into(), json!(""));
        }
        custom = false;
        filter.clear();
        ch = true;
    }
    if want_custom {
        custom = true;
        filter.clear();
    }
    let custom_now = custom || (!s(options.get("profile")).is_empty() && current.is_none() && !ch);
    if custom_now {
        ui.label("Profile id");
        let mut t = s(options.get("profile"));
        let r = ui.add(egui::TextEdit::singleline(&mut t).hint_text("SProfile_… or extref://…").desired_width(230.0));
        if r.changed() {
            options.insert("profile".into(), json!(t));
            ch = true;
        }
        if r.lost_focus() {
            options.insert("profile".into(), json!(normalize_custom(&t)));
            ch = true;
        }
        ui.end_row();
    } else if let Some(c) = current {
        ui.label("");
        ui.label(RichText::new(&c.desc).small().weak());
        ui.end_row();
    }
    ui.data_mut(|d| d.insert_temp(id, (filter, custom)));

    // side
    let team = s(options.get("team"));
    let neutral = options.get("neutral").and_then(|v| v.as_bool()).unwrap_or(false);
    let mut side = side_of(if team.is_empty() { "hostile" } else { &team }, neutral);
    ui.label("Side");
    let before = side;
    egui::ComboBox::from_id_salt("insp_sosig_side").selected_text(SIDES[side].0).width(230.0).show_ui(ui, |ui| {
        for (i, row) in SIDES.iter().enumerate() {
            ui.selectable_value(&mut side, i, row.0).on_hover_text(row.3);
        }
    });
    if side != before {
        options.insert("team".into(), json!(SIDES[side].1));
        options.insert("neutral".into(), json!(SIDES[side].2));
        ch = true;
    }
    ui.end_row();

    // behaviour
    let mut b = s(options.get("behaviour"));
    if b.is_empty() {
        b = "default".into();
    }
    let shown = BEHAVIOURS.iter().find(|x| x.0 == b).map(|x| x.1).unwrap_or(b.as_str()).to_string();
    ui.label("Behaviour");
    let old = b.clone();
    egui::ComboBox::from_id_salt("insp_sosig_behaviour").selected_text(shown).width(230.0).show_ui(ui, |ui| {
        for (v, l) in BEHAVIOURS {
            ui.selectable_value(&mut b, v.to_string(), *l);
        }
    });
    if b != old {
        options.insert("behaviour".into(), json!(b));
        ch = true;
    }
    ui.end_row();
    ch
}

/// Options the sosig rows above show (the inspector's generic rows skip them), and the ones only one
/// behaviour uses (shown just for that behaviour).
pub fn hide_generic(key: &str, behaviour: &str) -> bool {
    match key {
        "sosig" | "profile" | "team" | "neutral" | "behaviour" => true,
        "wanderRadius" => behaviour != "wander",
        "patrol" | "patrolLoop" => behaviour != "patrol",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_sosig_type_has_a_readable_name_and_back() {
        let d = crate::footlong_prefabs::get("sosig_spawn").expect("sosig_spawn in the catalog");
        let o = d.options.iter().find(|o| o.key == "sosig").expect("sosig option");
        let names: Vec<&str> = BUNDLED.iter().map(|b| b.0).collect();
        for v in &o.values {
            assert!(names.contains(&v.as_str()), "no readable name for sosig type {v}");
        }
        for n in &names {
            assert!(o.values.iter().any(|v| v == n), "picker type {n} isn't in the catalog's enum");
        }
        assert!(BUNDLED.iter().all(|b| !b.1.contains('_')), "names should be readable");
    }

    #[test]
    fn game_profiles_add_to_the_list_without_duplicates() {
        let game: Vec<String> = ["SProfile_Worker_Office", "Boss_Warehouse", "SProfile_ReloadTestSosig", "SoSecGuard_NoAi"].iter().map(|s| s.to_string()).collect();
        let c = build_choices(&game);
        assert_eq!(c.iter().filter(|x| x.value.ends_with("SProfile_Worker_Office")).count(), 0, "covered by office_worker");
        assert_eq!(c.iter().filter(|x| !x.is_profile).count(), BUNDLED.len());
        let boss = c.iter().find(|x| x.value == format!("{PROFILE_BASE}Boss_Warehouse")).unwrap();
        assert_eq!((boss.name.as_str(), boss.group.as_str()), ("Boss Warehouse", GROUP_MORE));
        assert_eq!(c.iter().find(|x| x.value.ends_with("ReloadTestSosig")).unwrap().group, GROUP_TEST);
        assert_eq!(c.last().unwrap().group, GROUP_TEST, "test profiles last");
        // no game files read yet: the known extras still show
        assert!(build_choices(&[]).iter().any(|x| x.value.ends_with("Boss_Warehouse")));
    }

    #[test]
    fn names_ids_and_sides() {
        assert_eq!(humanize("SProfile_Greydog_Basic_Melee_Onboarding"), "Greydog Basic Melee Onboarding");
        assert_eq!(humanize("SoSecGuard_NoAi"), "SoSec Guard No Ai");
        assert_eq!(normalize_custom(" SProfile_Worker_PT "), format!("{PROFILE_BASE}SProfile_Worker_PT"));
        assert_eq!(normalize_custom("extref://footlong.base/SosigProfile/X"), "extref://footlong.base/SosigProfile/X");
        assert_eq!(normalize_custom(""), "");
        for (i, row) in SIDES.iter().enumerate() {
            assert_eq!(side_of(row.1, row.2), i, "{} round-trips", row.0);
        }
        assert_eq!(side_of("friendly", true), 0);
        assert!(hide_generic("wanderRadius", "idle") && !hide_generic("wanderRadius", "wander") && !hide_generic("noLoot", "idle"));
    }
}
