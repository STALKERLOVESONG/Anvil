//! The object list (outliner): folders and objects as a flat list of rows,
//! drawn only where they're visible, so a map with thousands of objects
//! costs the same per frame as a small one. Search, right-click menus, and
//! revealing what's selected in a view.

use crate::app::{outliner_pick, AnvilApp};
use crate::map::Map;
use eframe::egui::{self, Key, RichText};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Folder { id: u64, count: usize },
    Object(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    pub depth: u16,
}

/// Folders and objects grouped once: which folders and objects are in each
/// folder (None = the top level), in map order. Folders whose parent was
/// deleted, and objects whose folder was, count as top level.
struct Tree {
    folders: HashMap<Option<u64>, Vec<u64>>,
    objects: HashMap<Option<u64>, Vec<u64>>,
}

impl Tree {
    fn of(map: &Map) -> Tree {
        let ids: HashSet<u64> = map.folders.iter().map(|f| f.id).collect();
        let mut folders: HashMap<Option<u64>, Vec<u64>> = HashMap::new();
        for f in &map.folders {
            let parent = f.parent.filter(|p| ids.contains(p) && *p != f.id);
            folders.entry(parent).or_default().push(f.id);
        }
        let mut objects: HashMap<Option<u64>, Vec<u64>> = HashMap::new();
        for o in &map.objects {
            objects.entry(o.folder.filter(|f| ids.contains(f))).or_default().push(o.id);
        }
        Tree { folders, objects }
    }

    /// Visits folders depth first (subfolders, then objects), never
    /// entering a folder twice (a broken file could loop).
    fn walk(&self, parent: Option<u64>, depth: u16, seen: &mut HashSet<u64>, visit: &mut dyn FnMut(Option<u64>, u16, bool) -> bool) {
        for &f in self.folders.get(&parent).map(|v| v.as_slice()).unwrap_or(&[]) {
            if depth > 64 || !seen.insert(f) {
                continue;
            }
            if visit(Some(f), depth, true) {
                self.walk(Some(f), depth + 1, seen, visit);
            }
        }
        visit(parent, depth, false);
    }

    /// How many objects each folder holds, its subfolders' included.
    fn counts(&self) -> HashMap<u64, usize> {
        fn count(t: &Tree, f: u64, seen: &mut HashSet<u64>, out: &mut HashMap<u64, usize>) -> usize {
            if !seen.insert(f) {
                return 0;
            }
            let mut n = t.objects.get(&Some(f)).map(|v| v.len()).unwrap_or(0);
            for &c in t.folders.get(&Some(f)).map(|v| v.as_slice()).unwrap_or(&[]) {
                n += count(t, c, seen, out);
            }
            out.insert(f, n);
            n
        }
        let mut out = HashMap::new();
        let mut seen = HashSet::new();
        let tops: Vec<u64> = self.folders.get(&None).cloned().unwrap_or_default();
        for f in tops {
            count(self, f, &mut seen, &mut out);
        }
        out
    }
}

/// Every object in the order the list shows them (folders first, nested,
/// then loose objects), collapsed folders included.
pub fn order(map: &Map) -> Vec<u64> {
    let t = Tree::of(map);
    let mut out = Vec::with_capacity(map.objects.len());
    t.walk(None, 0, &mut HashSet::new(), &mut |at, _, is_folder| {
        if !is_folder {
            out.extend(t.objects.get(&at).map(|v| v.as_slice()).unwrap_or(&[]));
        }
        true
    });
    out
}

/// The rows the list shows: folders (with how many objects they hold) and,
/// inside open ones, their contents. With a search, just the matching
/// objects (name or type, any case), in list order.
pub fn rows(map: &Map, closed: &HashSet<u64>, search: &str) -> Vec<Row> {
    let search = search.trim().to_lowercase();
    if !search.is_empty() {
        let index: HashMap<u64, usize> = map.objects.iter().enumerate().map(|(i, o)| (o.id, i)).collect();
        return order(map)
            .into_iter()
            .filter(|id| {
                let o = &map.objects[index[id]];
                o.name.to_lowercase().contains(&search) || o.type_label().to_lowercase().contains(&search)
            })
            .map(|id| Row { kind: RowKind::Object(id), depth: 0 })
            .collect();
    }
    let t = Tree::of(map);
    let counts = t.counts();
    let mut out = Vec::with_capacity(map.objects.len() + map.folders.len());
    t.walk(None, 0, &mut HashSet::new(), &mut |at, depth, is_folder| {
        match (at, is_folder) {
            (Some(f), true) => {
                out.push(Row { kind: RowKind::Folder { id: f, count: counts.get(&f).copied().unwrap_or(0) }, depth });
                !closed.contains(&f)
            }
            _ => {
                // a folder's objects sit one step in from it
                let d = if at.is_some() { depth } else { 0 };
                out.extend(t.objects.get(&at).map(|v| v.as_slice()).unwrap_or(&[]).iter().map(|id| Row { kind: RowKind::Object(*id), depth: d }));
                true
            }
        }
    });
    out
}

/// The folders an object is inside, innermost first.
pub fn ancestors(map: &Map, id: u64) -> Vec<u64> {
    let mut out = Vec::new();
    let mut cur = map.get(id).and_then(|o| map.folder_of(o));
    while let Some(f) = cur {
        if out.contains(&f) || out.len() > 64 {
            break;
        }
        out.push(f);
        cur = map.folder(f).and_then(|x| x.parent);
    }
    out
}

#[derive(Default)]
struct Act {
    click: Option<u64>,
    toggle_hidden: Option<u64>,
    toggle_open: Option<u64>,
    select_folder: Option<u64>,
    hide_folder: Option<u64>,
    ungroup: Option<u64>,
    rename: Option<u64>,
    focus: Option<u64>,
    delete: Option<u64>,
}

impl AnvilApp {
    /// The Objects panel: header with count, search and Group, then the list.
    pub(crate) fn objects_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong("Objects");
            ui.label(RichText::new(format!("{}", self.map.objects.len())).weak());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Group").on_hover_text("Put the selection in a new folder (Ctrl+G)").clicked() {
                    self.group_selection();
                }
            });
        });
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.outliner_search).hint_text("Search objects…").desired_width(ui.available_width() - 26.0));
            if !self.outliner_search.is_empty() && ui.small_button("✕").on_hover_text("Clear the search").clicked() {
                self.outliner_search.clear();
                r.request_focus();
            }
        });
        ui.add_space(2.0);
        self.outliner(ui);
    }

    fn outliner(&mut self, ui: &mut egui::Ui) {
        let add = ui.input(|i| i.modifiers.command || i.modifiers.shift);
        if let Some((fid, mut name)) = self.rename_folder.take() {
            let mut keep = true;
            ui.horizontal(|ui| {
                ui.label("Folder name");
                let r = ui.text_edit_singleline(&mut name);
                if ui.button("OK").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                    if let Some(f) = self.map.folders.iter_mut().find(|f| f.id == fid) {
                        f.name = name.clone();
                        self.dirty = true;
                    }
                    keep = false;
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
            if keep {
                self.rename_folder = Some((fid, name));
            }
        }

        // what's selected in a view shows in the list: open its folders, scroll to it
        let sel_key = selection_key(&self.selection);
        let mut reveal = None;
        if sel_key != self.outliner_seen_sel {
            self.outliner_seen_sel = sel_key;
            if !self.outliner_clicked && self.outliner_search.is_empty() {
                if let Some(&first) = self.selection.first() {
                    for f in ancestors(&self.map, first) {
                        self.outliner_closed.remove(&f);
                    }
                    reveal = Some(first);
                }
            }
        }
        self.outliner_clicked = false;

        let rows = rows(&self.map, &self.outliner_closed, &self.outliner_search);
        if rows.is_empty() {
            ui.label(RichText::new(if self.outliner_search.is_empty() { "No objects yet" } else { "Nothing matches" }).weak());
            return;
        }
        let selected: HashSet<u64> = self.selection.iter().copied().collect();
        let index: HashMap<u64, usize> = self.map.objects.iter().enumerate().map(|(i, o)| (o.id, i)).collect();
        let row_h = ui.spacing().interact_size.y + 2.0;
        let mut area = egui::ScrollArea::vertical().id_salt("outliner_scroll").auto_shrink([false, false]);
        if let Some(target) = reveal {
            if let Some(i) = rows.iter().position(|r| r.kind == RowKind::Object(target)) {
                let y = i as f32 * (row_h + ui.spacing().item_spacing.y);
                let (top, view) = self.outliner_view;
                if y < top || y + row_h > top + view {
                    area = area.vertical_scroll_offset((y - view * 0.4).max(0.0));
                }
            }
        }
        let mut act = Act::default();
        let out = area.show_rows(ui, row_h, rows.len(), |ui, range| {
            for row in &rows[range] {
                let indent = row.depth as f32 * 14.0;
                match row.kind {
                    RowKind::Folder { id, count } => {
                        let Some(f) = self.map.folder(id) else { continue };
                        let open = !self.outliner_closed.contains(&id);
                        ui.horizontal(|ui| {
                            ui.set_height(row_h);
                            ui.add_space(indent);
                            if ui.add(egui::Button::new(if open { "⏷" } else { "⏵" }).frame(false).small()).on_hover_text(if open { "Collapse" } else { "Expand" }).clicked() {
                                act.toggle_open = Some(id);
                            }
                            let all_hidden = count > 0 && self.map.folder_objects(id).iter().all(|o| self.map.get(*o).is_some_and(|o| o.hidden));
                            if crate::hiding::eye_button(ui, !all_hidden).on_hover_text("Hide / show everything in the folder").clicked() {
                                act.hide_folder = Some(id);
                            }
                            let r = ui.selectable_label(false, RichText::new(format!("{}  ", f.name)).strong()).on_hover_text("Click: select everything in this folder. Right-click: more");
                            ui.label(RichText::new(count.to_string()).weak().small());
                            if r.clicked() {
                                act.select_folder = Some(id);
                            }
                            r.context_menu(|ui| {
                                if ui.button("Select contents").clicked() {
                                    act.select_folder = Some(id);
                                    ui.close_menu();
                                }
                                if ui.button("Rename…").clicked() {
                                    act.rename = Some(id);
                                    ui.close_menu();
                                }
                                if ui.button(if all_hidden { "Show" } else { "Hide" }).clicked() {
                                    act.hide_folder = Some(id);
                                    ui.close_menu();
                                }
                                if ui.button("Ungroup (keep contents)").clicked() {
                                    act.ungroup = Some(id);
                                    ui.close_menu();
                                }
                            });
                        });
                    }
                    RowKind::Object(id) => {
                        let Some(o) = index.get(&id).map(|i| &self.map.objects[*i]) else { continue };
                        ui.horizontal(|ui| {
                            ui.set_height(row_h);
                            ui.add_space(indent + 16.0);
                            if crate::hiding::eye_button(ui, !o.hidden).clicked() {
                                act.toggle_hidden = Some(id);
                            }
                            let mut text = egui::text::LayoutJob::default();
                            let style = ui.style();
                            let strong = if o.hidden { ui.visuals().weak_text_color() } else { ui.visuals().text_color() };
                            let body = egui::TextStyle::Body.resolve(style);
                            text.append(&o.name, 0.0, egui::TextFormat { font_id: body.clone(), color: strong, ..Default::default() });
                            text.append(o.type_label(), 8.0, egui::TextFormat { font_id: egui::TextStyle::Small.resolve(style), color: ui.visuals().weak_text_color(), ..Default::default() });
                            let r = ui.selectable_label(selected.contains(&id), text);
                            if r.clicked() {
                                act.click = Some(id);
                            }
                            if r.double_clicked() {
                                act.focus = Some(id);
                            }
                            r.context_menu(|ui| {
                                if ui.button("Focus  (F)").clicked() {
                                    act.focus = Some(id);
                                    ui.close_menu();
                                }
                                if ui.button(if o.hidden { "Show" } else { "Hide" }).clicked() {
                                    act.toggle_hidden = Some(id);
                                    ui.close_menu();
                                }
                                if ui.button("Delete").clicked() {
                                    act.delete = Some(id);
                                    ui.close_menu();
                                }
                            });
                        });
                    }
                }
            }
        });
        self.outliner_view = (out.state.offset.y, out.inner_rect.height());

        if let Some(f) = act.toggle_open {
            if !self.outliner_closed.remove(&f) {
                self.outliner_closed.insert(f);
            }
        }
        if let Some(id) = act.toggle_hidden {
            self.push_undo();
            if let Some(o) = self.map.get_mut(id) {
                o.hidden = !o.hidden;
            }
        }
        if let Some(fid) = act.select_folder {
            let ids = self.map.folder_objects(fid);
            if add {
                let have: HashSet<u64> = self.selection.iter().copied().collect();
                self.selection.extend(ids.into_iter().filter(|id| !have.contains(id)));
            } else {
                self.selection = ids;
            }
            self.outliner_clicked = true;
        }
        if let Some(fid) = act.hide_folder {
            self.push_undo();
            let ids: HashSet<u64> = self.map.folder_objects(fid).into_iter().collect();
            let hide = self.map.objects.iter().any(|o| ids.contains(&o.id) && !o.hidden);
            for o in self.map.objects.iter_mut().filter(|o| ids.contains(&o.id)) {
                o.hidden = hide;
            }
        }
        if let Some(fid) = act.ungroup {
            self.push_undo();
            self.map.remove_folder(fid);
        }
        if let Some(fid) = act.rename {
            let name = self.map.folder(fid).map(|f| f.name.clone()).unwrap_or_default();
            self.rename_folder = Some((fid, name));
        }
        if let Some(id) = act.click {
            let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
            // Studio: Ctrl+click adds one, Shift+click a range; Classic the other way round
            let (one, range) = if self.keymap.list_ctrl_toggles() { (ctrl, shift) } else { (shift, ctrl) };
            let order = order(&self.map);
            self.selection = outliner_pick(&self.selection, &order, self.outliner_anchor, id, one, range);
            self.outliner_anchor = Some(id);
            self.outliner_clicked = true;
        }
        if let Some(id) = act.focus {
            self.selection = vec![id];
            self.outliner_clicked = true;
            self.focus();
        }
        if let Some(id) = act.delete {
            self.selection = vec![id];
            self.outliner_clicked = true;
            self.delete_selection();
        }
    }
}

/// A cheap fingerprint of the selection (to notice when it changes).
fn selection_key(sel: &[u64]) -> u64 {
    sel.iter().fold(sel.len() as u64, |h, id| (h ^ id).wrapping_mul(0x100_0000_01b3))
}
