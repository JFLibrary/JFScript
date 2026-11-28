// catalogue -- (S4 wave 2 a, G8.3 of docs/RICHTUNG.md) the object catalogue: the app's
// description (ide.runner.api().catalogue(), script/api.rs) as a tree -- the global names
// (functions, values, namespaces with their members) and the types with their properties,
// methods, events and operators, each with its declaration, its kind and its description; a
// search field filters it
//
//   Catalogue::new()              the Panel standard_panels() registers ("Objektkatalog")
//   cat.query                     the filter: the entries whose name, declaration or description
//                                 holds it (case does not matter), with the entries they belong
//                                 to, open
//   catalogue_rows(api, query, open) -> Vec<CatRow>   the tree's rows: the groups "Globale
//                                 Namen" and "Typen", the entries under them, their members
//                                 (what `open` has open)
//   cat.tree                      what is open, the chosen entry (its description below the tree)
//
// The texts are the description's own: they follow the UI language when the app gives the
// runner a description in it (Runner::set_api, as the demo does); the kinds' words ("Methode")
// are JFScript's (EntryKind::word, script::set_language).  The rows are made again when the
// description, the language, the filter or what is open changes.

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use script::api::Entry;
use script::Api;
use ui::*;

use crate::debugger::key_of_path;
use crate::{Ide, Panel};

/// a row of the catalogue's tree
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatRow {
    pub key: u64,
    pub depth: u16,
    pub kids: bool,
    /// the declaration ("add(kind: str, x: number, ..): shape"), a group's title
    pub label: String,
    /// the kind's word ("Methode"), a group's count
    pub detail: String,
    pub doc: String,
}

// whether an entry (lowercase query) matches
fn hit(e: &Entry, q: &str) -> bool {
    q.is_empty() || [&e.name, &e.label, &e.doc].iter().any(|s| s.to_lowercase().contains(q))
}

fn any_hit(e: &Entry, q: &str) -> bool {
    hit(e, q) || e.children.iter().any(|c| any_hit(c, q))
}

/// the catalogue's rows (see the module comment)
pub fn catalogue_rows(api: &Api, query: &str, open: &TreeState) -> Vec<CatRow> {
    fn add(e: &Entry, path: &str, depth: u16, q: &str, open: &TreeState, out: &mut Vec<CatRow>) {
        let key = key_of_path(path);
        // with a filter: the members that match (all of them when the entry itself does)
        let kids: Vec<(usize, &Entry)> = e.children.iter().enumerate().filter(|(_, c)| q.is_empty() || hit(e, q) || any_hit(c, q)).collect();
        out.push(CatRow { key, depth, kids: !kids.is_empty(), label: e.label.clone(), detail: String::from(e.kind.word()), doc: e.doc.clone() });
        let shown = open.expanded.contains(&key) || (!q.is_empty() && kids.iter().any(|(_, c)| any_hit(c, q)) && !hit(e, q));
        if shown {
            for (j, c) in kids {
                add(c, &format!("{}/{}", path, j), depth + 1, q, open, out);
            }
        }
    }
    let q = query.trim().to_lowercase();
    let cat = api.catalogue();
    let mut out = Vec::new();
    let types = |e: &Entry| matches!(e.kind, script::api::EntryKind::Type | script::api::EntryKind::ValueType);
    for (g, title, is_type) in [("g", t!("Globale Namen"), false), ("t", t!("Typen"), true)] {
        let entries: Vec<(usize, &Entry)> = cat.iter().enumerate().filter(|(_, e)| types(*e) == is_type && any_hit(*e, &q)).collect();
        if entries.is_empty() {
            continue;
        }
        let gk = key_of_path(g);
        out.push(CatRow { key: gk, depth: 0, kids: true, label: String::from(title), detail: format!("{}", entries.len()), doc: String::new() });
        if open.expanded.contains(&gk) || !q.is_empty() {
            for (i, e) in entries {
                add(e, &format!("{}/{}", g, i), 1, &q, open, &mut out);
            }
        }
    }
    out
}

/// the object catalogue (see the module comment)
pub struct Catalogue {
    pub tree: TreeState,
    pub query: String,
    /// the rows and what they were made from: the description, the language, the filter, what
    /// was open
    cache: Option<(Api, &'static str, String, BTreeSet<u64>, Vec<CatRow>)>,
}

impl Default for Catalogue {
    fn default() -> Catalogue {
        Catalogue::new()
    }
}

impl Catalogue {
    pub fn new() -> Catalogue {
        let mut tree = TreeState::default();
        tree.expanded.insert(key_of_path("g"));
        tree.expanded.insert(key_of_path("t"));
        Catalogue { tree, query: String::new(), cache: None }
    }

    /// the rows for the runner's description now
    pub fn rows(&mut self, ide: &Ide) -> Vec<CatRow> {
        let api = ide.runner.api();
        let lang = crate::texts::language();
        if let Some((a, l, q, open, rows)) = &self.cache {
            if a == api && *l == lang && *q == self.query && *open == self.tree.expanded {
                return rows.clone();
            }
        }
        let rows = catalogue_rows(api, &self.query, &self.tree);
        self.cache = Some((api.clone(), lang, self.query.clone(), self.tree.expanded.clone(), rows.clone()));
        rows
    }
}

impl Panel for Catalogue {
    fn title(&self) -> String {
        String::from(t!("Objektkatalog"))
    }

    fn view(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        ui.next_size(-1, 0);
        ui.textbox_icon(id + 1, IC_SEARCH, Some(t!("Suchen")), &mut self.query, 128);
        let rows = self.rows(ide);
        if rows.is_empty() {
            ui.next_size(-1, 0);
            ui.text(TS_CAPTION | TX_TERTIARY | TX_WRAP, if self.query.trim().is_empty() { t!("Die App beschreibt keine Objekte.") } else { t!("Nichts passt zur Suche.") });
            ui.spacer(-1);
            return;
        }
        // (the tree's rows take ids id + 1 + row: a hashed one, apart from the range)
        ui.id_push(id);
        let tid = ui.id("catalogue");
        ui.id_pop();
        let trows: Vec<TreeRow> = rows.iter().map(|r| TreeRow { key: r.key, depth: r.depth, has_children: r.kids, check: None, icon: 0, label: &r.label, detail: Some(&r.detail) }).collect();
        ui.next_size(-1, -1);
        ui.tree(tid, &mut self.tree, &trows, 22);
        // the chosen entry: its declaration, its kind, its description
        if let Some(r) = self.tree.cur.and_then(|k| rows.iter().find(|r| r.key == k)).filter(|r| r.depth > 0) {
            ui.next_size(-1, 0);
            ui.text(TS_BODY_STRONG | TX_WRAP, &r.label);
            ui.text(TS_CAPTION | TX_SECONDARY, &r.detail);
            if !r.doc.is_empty() {
                ui.next_size(-1, 0);
                ui.text(TS_BODY | TX_WRAP, &r.doc);
            }
        }
    }
}
