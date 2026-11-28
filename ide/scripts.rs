// scripts -- the window "Skripte" (G8.2 of docs/RICHTUNG.md), a tab of the IDE's panels: the
// user's scripts (the scripts folder) and the open documents' scripts, each with its state; run
// a script or one of its functions; turn a set on and off; whether a document is trusted, and
// taking the trust back; a function bound to a button of the tool bar and to a shortcut.  It
// carries the trust bar (trust.rs) and passes the bar's hooks on, so an app registers one panel.
//
//   ScriptsPanel::new()            the panel (lib.rs standard_panels registers it)
//     title                        "Skripte"
//     view                         the window (below)
//     bar / document_opened        the trust bar (TrustBar::show / opened)
//     toolbar                      a button per binding with one (ids id + k, k the binding's
//                                  place, at most BINDINGS_MAX)
//     keys                         the bound shortcuts (Ctrl+Shift+1 .. 9 by the window)
//   panel.bindings() / bind(owner, script, func, button, key) / call(ide, owner, script, func)
//                                  the bindings and running a function, as the window does them
//   Binding { owner, script, func, button, key }   a function of a script bound to a button
//                                  and/or a shortcut; Owner::User: kept in config://ide-
//                                  bindings.txt across restarts; Owner::Document(set): in memory
//                                  while the document's set lives (closing it drops them)
//   parse_bindings(text) / bindings_text(list)   the file (below)
//   functions(src) -> names        the top-level functions without parameters (those a button or
//                                  a shortcut can run, as VBA's list of macros has the Subs
//                                  without arguments)
//   Chord::parse("ctrl+shift+1") / chord.text() / chords()   a shortcut; the ones offered
//
// The window: one list of the scripts -- the user's ("main.jfs – bereit"; the editor's script
// too when it is not saved yet; a file that is not the user's set's program "nicht geladen")
// and every document's ("Zeichnung.board: start.jfs – aus") --, under it for the chosen one its
// set ("Eingeschaltet": Runner::enable; "Skript ausführen": the user's set anew from that
// script, as Ausführen does with the editor's; "Neu starten": a document's set anew while it is
// on), for a document whether it is trusted ("Vertrauen entfernen"), the script's functions
// ("save_note()"), and for the chosen function "Funktion ausführen", "In der Symbolleiste" and a
// shortcut.  "Vertraute Dokumente (N)" opens the trust store's list.
//
// Running: a function of a user's script runs in the user's set; when the set holds another
// program, it is made anew from that script first (its top-level code runs, then the call); a
// set turned off is turned on (the user asked for it).  A document's function runs only while
// its set is on: turning a document's scripts on is the trust bar's or the window's switch,
// never a binding's.
//
// The file of bindings (UTF-8 text, config://ide-bindings.txt; the user's scripts only):
//
//   jfscript-ide bindings 1
//   # comment lines and empty lines are skipped
//   <script file>\t<function>\t<"button" or "-">\t<shortcut ("ctrl+shift+1") or "-">
//
// The first line must be the header (else nothing is read); a line that does not parse is
// skipped (damaged); a script is a file of the scripts folder (no '/', '\\', control
// character, not "." or ".."), a function a JFScript name; a shortcut bound twice stays with
// the first; at most BINDINGS_MAX, FILE_MAX bytes.  Writing puts the header and what was read.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use ui::*;

use crate::runner::{Script, SetId, SetKind};
use crate::trust::{self, Trust, TrustBar};
use crate::{Ide, Panel};

/// the first line of the file of bindings
pub const BINDINGS_HEADER: &str = "jfscript-ide bindings 1";
/// the file's name in the IDE's folder (trust::config_dir)
pub const BINDINGS_FILE: &str = "ide-bindings.txt";
/// bindings at most (the tool bar's ids)
pub const BINDINGS_MAX: usize = 64;
/// bytes of the file at most (a bigger one counts as damaged)
pub const FILE_MAX: usize = 1 << 20;
/// ms between two readings of the scripts folder
pub const SCAN_MS: u32 = 1000;
/// files of the scripts folder listed at most
pub const FILES_MAX: usize = 200;
/// bytes of a user's script read at most
pub const SCRIPT_MAX: usize = 1 << 20;

// the modifiers a shortcut is told apart by
const MODS: u32 = MOD_SHIFT | MOD_CTRL | MOD_ALT;

/// a shortcut: a key (VK_*) and its modifiers (MOD_CTRL, MOD_SHIFT, MOD_ALT)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub vk: u32,
    pub mods: u32,
}

impl Chord {
    /// "ctrl+shift+1", "alt+x", "f7" -> the shortcut; a letter or a digit needs Ctrl or Alt
    /// (else it is typing)
    pub fn parse(s: &str) -> Option<Chord> {
        let s = s.trim().to_ascii_lowercase();
        let mut parts: Vec<&str> = s.split('+').collect();
        let key = parts.pop()?;
        let mut mods = 0;
        for p in parts {
            mods |= match p {
                "ctrl" => MOD_CTRL,
                "shift" => MOD_SHIFT,
                "alt" => MOD_ALT,
                _ => return None,
            };
        }
        let vk = match key.as_bytes() {
            [c] if c.is_ascii_digit() => VK_0 + (c - b'0') as u32,
            [c] if c.is_ascii_lowercase() => VK_A + (c - b'a') as u32,
            [b'f', rest @ ..] if !rest.is_empty() && rest.len() <= 2 && rest.iter().all(u8::is_ascii_digit) => {
                let n: u32 = key[1..].parse().ok()?;
                if !(1..=12).contains(&n) {
                    return None;
                }
                VK_F1 + n - 1
            }
            _ => return None,
        };
        if mods & (MOD_CTRL | MOD_ALT) == 0 && !(VK_F1..=VK_F12).contains(&vk) {
            return None;
        }
        Some(Chord { vk, mods })
    }

    /// the file's form ("ctrl+shift+1")
    pub fn text(&self) -> String {
        let mut s = String::new();
        for (m, w) in [(MOD_CTRL, "ctrl+"), (MOD_ALT, "alt+"), (MOD_SHIFT, "shift+")] {
            if self.mods & m != 0 {
                s.push_str(w);
            }
        }
        match self.vk {
            VK_0..=VK_9 => s.push((b'0' + (self.vk - VK_0) as u8) as char),
            VK_A..=VK_Z => s.push((b'a' + (self.vk - VK_A) as u8) as char),
            VK_F1..=VK_F12 => s.push_str(&format!("f{}", self.vk - VK_F1 + 1)),
            _ => s.push('?'),
        }
        s
    }
}

/// the shortcuts the window offers: Ctrl+Shift+1 .. Ctrl+Shift+9
pub fn chords() -> [Chord; 9] {
    core::array::from_fn(|k| Chord { vk: VK_1 + k as u32, mods: MOD_CTRL | MOD_SHIFT })
}

/// whose script a binding runs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// the user's scripts (a file of the scripts folder): kept across restarts
    User,
    /// a document's set: while it lives
    Document(SetId),
}

/// a function of a script bound to a button and / or a shortcut
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub owner: Owner,
    /// the script's name (a file of the scripts folder, a document's script)
    pub script: String,
    /// the function (no parameters)
    pub func: String,
    /// a button in the tool bar
    pub button: bool,
    pub key: Option<Chord>,
}

/// a script's name the file of bindings takes: a file of the scripts folder
pub fn script_name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 255 && s != "." && s != ".." && !s.chars().any(|c| c.is_control() || c == '/' || c == '\\')
}

/// the file of bindings -> the user's bindings and whether something was skipped (see the module
/// comment)
pub fn parse_bindings(text: &str) -> (Vec<Binding>, bool) {
    let mut out: Vec<Binding> = Vec::new();
    let mut damaged = false;
    let mut lines = text.strip_prefix('\u{feff}').unwrap_or(text).split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
    let mut header = false;
    for l in lines.by_ref() {
        if l.trim().is_empty() {
            continue;
        }
        header = l.trim_end() == BINDINGS_HEADER;
        break;
    }
    if !header {
        return (out, !text.trim().is_empty());
    }
    for l in lines {
        if l.trim().is_empty() || l.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = l.split('\t').collect();
        let parsed = match f.as_slice() {
            [sname, fname, button, key] if script_name_ok(sname) && script::ls::is_name(fname) && matches!(*button, "button" | "-") => {
                let key = match *key {
                    "-" => Some(None),
                    k => Chord::parse(k).map(Some),
                };
                key.map(|key| Binding { owner: Owner::User, script: String::from(*sname), func: String::from(*fname), button: *button == "button", key })
            }
            _ => None,
        };
        let Some(mut b) = parsed.filter(|b| b.button || b.key.is_some()) else {
            damaged = true;
            continue;
        };
        if out.len() >= BINDINGS_MAX || out.iter().any(|o| o.script == b.script && o.func == b.func) {
            damaged = true;
            continue;
        }
        if b.key.is_some() && out.iter().any(|o| o.key == b.key) {
            // a shortcut bound twice stays with the first
            damaged = true;
            b.key = None;
            if !b.button {
                continue;
            }
        }
        out.push(b);
    }
    (out, damaged)
}

/// the file of bindings of a list (the user's bindings in it)
pub fn bindings_text(list: &[Binding]) -> String {
    let mut s = format!("{}\n# {}\n", BINDINGS_HEADER, "the user's script functions on the tool bar and on shortcuts (jfscript-ide, docs/IDE.md): script, function, button or -, shortcut or - (tab separated)");
    for b in list.iter().filter(|b| b.owner == Owner::User) {
        s.push_str(&format!("{}\t{}\t{}\t{}\n", b.script, b.func, if b.button { "button" } else { "-" }, b.key.map_or(String::from("-"), |k| k.text())));
    }
    s
}

/// the top-level functions of a script without parameters, in their order (a fn in a block or
/// in another fn is no global the VM can call; a name declared twice once)
pub fn functions(src: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in script::ls::index(src).symbols {
        let top = s.parent.is_none() && s.scope == (0, src.len() as u32);
        if s.kind == script::ls::SymKind::Fn && top && s.params.is_empty() && !out.contains(&s.name) {
            out.push(s.name);
        }
    }
    out
}

/// a row of the window's list of scripts
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    owner: Owner,
    name: String,
    label: String,
}

/// the window "Skripte" with the trust bar (see the module comment)
pub struct ScriptsPanel {
    /// the trust bar and the store it reads
    pub trust: TrustBar,
    bindings: Vec<Binding>,
    /// the file of bindings had something that did not parse
    damaged: bool,
    /// the file of bindings was read (the first hook reads it)
    loaded: bool,
    /// the scripts folder's .jfs files, and when it was read (ui.now())
    files: Vec<String>,
    scanned: Option<u32>,
    /// the chosen script and its function
    chosen: Option<(Owner, String)>,
    func: Option<String>,
    /// the functions of the chosen script: for this script and this source
    funcs: Vec<String>,
    funcs_of: Option<(Owner, String, String)>,
    // the widgets' states
    list_sel: i32,
    func_sel: i32,
    key_sel: i32,
    trusted_open: i32,
}

impl Default for ScriptsPanel {
    fn default() -> ScriptsPanel {
        ScriptsPanel::new()
    }
}

impl ScriptsPanel {
    pub fn new() -> ScriptsPanel {
        ScriptsPanel {
            trust: TrustBar::new(),
            bindings: Vec::new(),
            damaged: false,
            loaded: false,
            files: Vec::new(),
            scanned: None,
            chosen: None,
            func: None,
            funcs: Vec::new(),
            funcs_of: None,
            list_sel: -1,
            func_sel: -1,
            key_sel: 0,
            trusted_open: 0,
        }
    }

    /// the bindings: the user's (from the file) and the open documents'
    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// whether the file of bindings had something that did not parse
    pub fn damaged(&self) -> bool {
        self.damaged
    }

    // the user's bindings from the file, once; the scripts folder protected from documents'
    // questions (rights::protect)
    fn load(&mut self, ide: &Ide) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.reload();
        crate::rights::protect(&ide.config().user_dir);
    }

    /// read the user's bindings again (the documents' stay)
    pub fn reload(&mut self) {
        let text = match plat::read_file(&trust::config_file(BINDINGS_FILE)) {
            Some(b) if b.len() > FILE_MAX => {
                self.damaged = true;
                String::new()
            }
            Some(b) => String::from_utf8_lossy(&b).into_owned(),
            None => String::new(),
        };
        let (list, damaged) = parse_bindings(&text);
        self.damaged |= damaged;
        let docs: Vec<Binding> = self.bindings.drain(..).filter(|b| b.owner != Owner::User).collect();
        self.bindings = list;
        self.bindings.extend(docs);
        self.loaded = true;
    }

    // the user's bindings to the file -> false (and a note) when it could not be written
    fn save(&mut self, ide: &mut Ide) -> bool {
        let path = trust::config_file(BINDINGS_FILE);
        trust::make_parent(&path);
        let ok = plat::write_file(&path, bindings_text(&self.bindings).as_bytes());
        if ok {
            self.damaged = false;
        } else {
            ide.console.note(&tf!("Die Belegungen ließen sich nicht speichern ({})", path));
        }
        ok
    }

    /// the documents' bindings whose set is gone go (every hook does this first)
    pub fn prune(&mut self, ide: &Ide) {
        self.bindings.retain(|b| match b.owner {
            Owner::User => true,
            Owner::Document(s) => ide.runner.set(s).is_some(),
        });
        if let Some((Owner::Document(s), _)) = &self.chosen {
            if ide.runner.set(*s).is_none() {
                self.chosen = None;
                self.func = None;
            }
        }
    }

    /// bind a script's function: a button and / or a shortcut (both off: the binding goes); a
    /// shortcut another binding has moves here; the user's are saved -> false when the file
    /// could not be written or there is no room
    pub fn bind(&mut self, ide: &mut Ide, owner: Owner, script: &str, func: &str, button: bool, key: Option<Chord>) -> bool {
        self.load(ide);
        // (a user's binding that loses its shortcut changes the file too)
        let mut user = owner == Owner::User;
        if key.is_some() {
            for b in self.bindings.iter_mut().filter(|b| !(b.owner == owner && b.script == script && b.func == func)) {
                if b.key == key {
                    b.key = None;
                    user |= b.owner == Owner::User;
                }
            }
            self.bindings.retain(|b| b.button || b.key.is_some());
        }
        let k = self.bindings.iter().position(|b| b.owner == owner && b.script == script && b.func == func);
        match (k, button || key.is_some()) {
            (Some(k), true) => {
                self.bindings[k].button = button;
                self.bindings[k].key = key;
            }
            (Some(k), false) => {
                self.bindings.remove(k);
            }
            (None, true) => {
                if self.bindings.len() >= BINDINGS_MAX {
                    ide.console.note(&tf!("Mehr als {} Belegungen gibt es nicht", BINDINGS_MAX));
                    return false;
                }
                self.bindings.push(Binding { owner, script: String::from(script), func: String::from(func), button, key });
            }
            (None, false) => {}
        }
        // a binding of a document's script stays in memory; a user's goes to the file
        !user || self.save(ide)
    }

    /// the binding of a function, if it has one
    pub fn binding(&self, owner: Owner, script: &str, func: &str) -> Option<&Binding> {
        self.bindings.iter().find(|b| b.owner == owner && b.script == script && b.func == func)
    }

    // ---- running

    // a user's script by its name: the editor's text for the editor's script, else the file's
    fn user_text(&self, ide: &Ide, name: &str) -> Option<String> {
        if name == ide.editor.name {
            return Some(ide.editor.text());
        }
        if !script_name_ok(name) {
            return None;
        }
        let dir = &ide.config().user_dir;
        let b = plat::read_file(&format!("{}/{}", dir.trim_end_matches(['/', '\\']), name))?;
        (b.len() <= SCRIPT_MAX).then(|| String::from_utf8_lossy(&b).into_owned())
    }

    /// a user's script as the user's set, anew (the editor's script: Ide::run_user) -> whether it
    /// was found
    pub fn run_script(&mut self, ide: &mut Ide, name: &str) -> bool {
        if name == ide.editor.name {
            ide.run_user();
            return true;
        }
        let Some(text) = self.user_text(ide, name) else {
            ide.console.note(&tf!("{}: das Skript gibt es nicht, oder es lässt sich nicht lesen", name));
            return false;
        };
        let user = ide.user;
        ide.runner.replace(user, vec![Script::new(name, &text)]);
        ide.console.note(&tf!("{} läuft", name));
        ide.flush();
        true
    }

    /// run a function of a script (see the module comment) -> whether the call was queued
    pub fn call(&mut self, ide: &mut Ide, owner: Owner, script: &str, func: &str) -> bool {
        let set = match owner {
            Owner::User => {
                let user = ide.user;
                let loaded = ide.runner.set(user).and_then(|s| s.scripts().first()).is_some_and(|s| s.name == script);
                if !loaded && !self.run_script(ide, script) {
                    return false;
                }
                if !ide.runner.set(user).is_some_and(|s| s.enabled()) {
                    ide.runner.enable(user, true);
                }
                user
            }
            Owner::Document(set) => {
                let Some(s) = ide.runner.set(set) else { return false };
                if !s.enabled() {
                    let n = String::from(s.name());
                    ide.console.note(&tf!("{}: die Skripte von „{}“ sind aus", func, n));
                    return false;
                }
                set
            }
        };
        match ide.runner.call(set, func, &[]) {
            Ok(()) => true,
            Err(e) => {
                ide.console.note(&format!("{}: {}", func, e));
                false
            }
        }
    }

    // ---- the window

    // the scripts folder's .jfs files, again every SCAN_MS
    fn scan(&mut self, ui: &Ui, ide: &Ide) {
        let now = ui.now();
        if self.scanned.is_some_and(|t| now.wrapping_sub(t) < SCAN_MS) {
            return;
        }
        self.scanned = Some(now);
        self.funcs_of = None;
        let mut files: Vec<String> = Vec::new();
        let dir = ide.config().user_dir.clone();
        if !dir.is_empty() {
            plat::dir_list(&dir, &mut |name, is_dir, _| {
                if !is_dir && name.ends_with(".jfs") && script_name_ok(name) && files.len() < FILES_MAX {
                    files.push(String::from(name));
                }
            });
        }
        files.sort();
        self.files = files;
    }

    // the rows: the user's scripts (the editor's first when it is no file yet), the documents'
    fn rows(&self, ide: &Ide) -> Vec<Row> {
        let mut rows = Vec::new();
        let user = ide.runner.set(ide.user);
        let program = user.and_then(|s| s.scripts().first()).map(|s| s.name.as_str());
        let state = user.map(|s| Ide::state_text(s.state())).unwrap_or("-");
        let mut names: Vec<&str> = Vec::new();
        if !self.files.iter().any(|f| *f == ide.editor.name) {
            names.push(&ide.editor.name);
        }
        names.extend(self.files.iter().map(|s| s.as_str()));
        for n in names {
            let st = if Some(n) == program { state } else { t!("nicht geladen") };
            rows.push(Row { owner: Owner::User, name: String::from(n), label: format!("{} – {}", n, st) });
        }
        for s in ide.runner.sets().iter().filter(|s| matches!(s.kind(), SetKind::Document(_))) {
            let st = Ide::state_text(s.state());
            for x in s.scripts() {
                rows.push(Row { owner: Owner::Document(s.id()), name: x.name.clone(), label: format!("{}: {} – {}", s.name(), x.name, st) });
            }
        }
        rows
    }

    // the functions of the chosen script (again when its source changed)
    fn chosen_funcs(&mut self, ide: &Ide) {
        let Some((owner, name)) = self.chosen.clone() else {
            self.funcs.clear();
            self.funcs_of = None;
            return;
        };
        let src = match owner {
            Owner::User => self.user_text(ide, &name),
            Owner::Document(set) => ide.runner.set(set).and_then(|s| s.scripts().iter().find(|x| x.name == name)).map(|x| x.text.clone()),
        }
        .unwrap_or_default();
        if self.funcs_of.as_ref().is_some_and(|f| f.0 == owner && f.1 == name && f.2 == src) {
            return;
        }
        self.funcs = functions(&src);
        self.funcs_of = Some((owner, name, src));
    }

    // the set a row's script runs in
    fn set_of(ide: &Ide, owner: Owner) -> SetId {
        match owner {
            Owner::User => ide.user,
            Owner::Document(s) => s,
        }
    }

    fn window(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let rows = self.rows(ide);
        // the list of scripts
        self.list_sel = self.chosen.as_ref().and_then(|c| rows.iter().position(|r| r.owner == c.0 && r.name == c.1)).map_or(-1, |i| i as i32);
        let n = rows.len() as i32;
        ui.next_size(-1, n.clamp(1, 5) * 24);
        let (first, end) = ui.list_begin(ui.id("scripts"), &mut self.list_sel, n, 24);
        for i in first..end {
            ui.list_item(i, &rows[i as usize].label);
        }
        let (ev, _) = ui.list_end(&mut self.list_sel);
        if ev & EV_ACT != 0 {
            self.chosen = rows.get(self.list_sel.max(0) as usize).filter(|_| self.list_sel >= 0).map(|r| (r.owner, r.name.clone()));
            self.func = None;
            ui.repass();
        }
        let Some((owner, name)) = self.chosen.clone() else {
            ui.next_size(-1, 0);
            ui.text(TS_CAPTION | TX_SECONDARY | TX_WRAP, t!("Wähle ein Skript: seine Funktionen lassen sich ausführen und an Schaltflächen und Tastenkürzel hängen."));
            return;
        };
        let set = ScriptsPanel::set_of(ide, owner);
        let Some(s) = ide.runner.set(set) else { return };
        let (on, set_name) = (s.enabled(), String::from(s.name()));
        // its set: on and off, run
        ui.box_begin(0, BOX_H | BOX_XCENTER, 8);
        let mut v = on as i32;
        if ui.checkbox(ui.id("on"), t!("Eingeschaltet"), &mut v) & EV_ACT != 0 {
            ide.runner.enable(set, v != 0);
            ide.console.note(&if v != 0 { tf!("{}: eingeschaltet", set_name) } else { tf!("{}: ausgeschaltet", set_name) });
            ui.repass();
        }
        match owner {
            Owner::User => {
                ui.next_flags(ST_NOFOCUS);
                if ui.button(ui.id("run"), t!("Skript ausführen")) & EV_ACT != 0 {
                    self.run_script(ide, &name);
                    ui.repass();
                }
            }
            Owner::Document(_) => {
                if !on {
                    ui.disabled_push();
                }
                ui.next_flags(ST_NOFOCUS);
                if ui.button(ui.id("restart"), t!("Neu starten")) & EV_ACT != 0 {
                    let scripts = ide.runner.set(set).map(|s| s.scripts().to_vec()).unwrap_or_default();
                    ide.runner.replace(set, scripts);
                    ide.console.note(&tf!("{} läuft", set_name));
                    ide.flush();
                    ui.repass();
                }
                if !on {
                    ui.disabled_pop();
                }
            }
        }
        ui.box_end();
        // a document's trust
        if let Owner::Document(_) = owner {
            let trusted = self.trust.trusted(ide, set);
            let line = if trusted {
                t!("Vertraut: läuft beim Öffnen ohne Frage")
            } else if self.trust.trust_of(set) == Some(Trust::Asking) {
                t!("Nicht vertraut: die Leiste fragt")
            } else if on {
                t!("Nicht vertraut: diesmal eingeschaltet")
            } else {
                t!("Nicht vertraut: aus")
            };
            ui.next_size(-1, 0);
            ui.text(TS_CAPTION | TX_SECONDARY | TX_WRAP, line);
            if trusted {
                ui.next_flags(ST_NOFOCUS);
                if ui.button(ui.id("untrust"), t!("Vertrauen entfernen")) & EV_ACT != 0 {
                    self.trust.untrust(ide, set);
                    ui.repass();
                }
            }
        }
        // its functions
        self.chosen_funcs(ide);
        let n = self.funcs.len() as i32;
        if n == 0 {
            ui.text(TS_CAPTION | TX_SECONDARY, t!("Keine Funktion ohne Parameter"));
            return;
        }
        ui.text(TS_CAPTION, t!("Funktionen"));
        self.func_sel = self.func.as_ref().and_then(|f| self.funcs.iter().position(|x| x == f)).map_or(-1, |i| i as i32);
        ui.next_size(-1, n.clamp(1, 4) * 24);
        let (first, end) = ui.list_begin(ui.id("funcs"), &mut self.func_sel, n, 24);
        for i in first..end {
            ui.list_item(i, &format!("{}()", self.funcs[i as usize]));
        }
        let (ev, _) = ui.list_end(&mut self.func_sel);
        if ev & EV_ACT != 0 {
            self.func = self.funcs.get(self.func_sel.max(0) as usize).filter(|_| self.func_sel >= 0).cloned();
            ui.repass();
        }
        let Some(func) = self.func.clone() else { return };
        let doc_off = matches!(owner, Owner::Document(_)) && !on;
        // run it, bind it
        ui.box_begin(0, BOX_H | BOX_XCENTER, 8);
        if doc_off {
            ui.disabled_push();
        }
        ui.next_flags(ST_NOFOCUS);
        if ui.button(ui.id("call"), t!("Funktion ausführen")) & EV_ACT != 0 {
            self.call(ide, owner, &name, &func);
            ui.repass();
        }
        if doc_off {
            ui.disabled_pop();
        }
        let b = self.binding(owner, &name, &func).cloned();
        let mut button = b.as_ref().is_some_and(|b| b.button) as i32;
        if ui.checkbox(ui.id("button"), t!("In der Symbolleiste"), &mut button) & EV_ACT != 0 {
            self.bind(ide, owner, &name, &func, button != 0, b.as_ref().and_then(|b| b.key));
            ui.repass();
        }
        ui.box_end();
        // its shortcut
        let mut keys: Vec<Chord> = chords().to_vec();
        if let Some(k) = b.as_ref().and_then(|b| b.key).filter(|k| !keys.contains(k)) {
            keys.push(k);
        }
        let mut names: Vec<String> = vec![String::from(t!("Kein Tastenkürzel"))];
        names.extend(keys.iter().map(|k| ui.key_text(k.vk, k.mods)));
        let list: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        self.key_sel = b.as_ref().and_then(|b| b.key).and_then(|k| keys.iter().position(|x| *x == k)).map_or(0, |i| i as i32 + 1);
        ui.box_begin(0, BOX_H | BOX_XCENTER, 8);
        ui.text(TS_BODY, t!("Tastenkürzel:"));
        if ui.combobox(ui.id("key"), &mut self.key_sel, &list) & EV_ACT != 0 {
            let key = if self.key_sel <= 0 { None } else { keys.get(self.key_sel as usize - 1).copied() };
            self.bind(ide, owner, &name, &func, b.as_ref().is_some_and(|b| b.button), key);
            ui.repass();
        }
        ui.box_end();
    }
}

impl Panel for ScriptsPanel {
    fn title(&self) -> String {
        String::from(t!("Skripte"))
    }

    fn view(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        self.load(ide);
        self.prune(ide);
        self.scan(ui, ide);
        ui.id_push(id);
        ui.next_size(-1, -1);
        ui.scroll_begin(ui.id("scroll"), SC_V);
        ui.box_begin(0, BOX_V, 6);
        self.window(ui, ide);
        // the trusted documents
        let n = self.trust.store.entries().len();
        if self.damaged {
            ui.next_size(-1, 0);
            ui.text(TS_CAPTION | TX_SECONDARY | TX_WRAP, &tf!("Die Belegungen waren beschädigt; gelesen ist, was lesbar war ({}).", trust::config_file(BINDINGS_FILE)));
        }
        ui.next_flags(ST_NOFOCUS);
        if ui.toggle_button(ui.id("trusted"), &tf!("Vertraute Dokumente ({})", n), &mut self.trusted_open) & EV_ACT != 0 && self.trusted_open != 0 {
            self.trust.reload();
        }
        if self.trusted_open != 0 {
            let lid = ui.id("trusted-list");
            self.trust.trusted_list(ui, lid, ide);
        }
        ui.box_end();
        ui.scroll_end();
        ui.id_pop();
    }

    fn bar(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        self.trust.show(ui, id, ide);
    }

    fn document_opened(&mut self, ide: &mut Ide, set: SetId) {
        self.load(ide);
        self.trust.opened(ide, set);
    }

    fn toolbar(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        self.load(ide);
        self.prune(ide);
        let mut hit = None;
        for (k, b) in self.bindings.iter().enumerate().take(BINDINGS_MAX).filter(|(_, b)| b.button) {
            let off = match b.owner {
                Owner::User => false,
                Owner::Document(s) => !ide.runner.set(s).is_some_and(|s| s.enabled()),
            };
            if off {
                ui.disabled_push();
            }
            ui.next_flags(ST_NOFOCUS);
            let ev = ui.button(id + k as u32, &b.func);
            let key = b.key.map_or(String::new(), |c| format!(" ({})", ui.key_text(c.vk, c.mods)));
            ui.tooltip(&format!("{}: {}(){}", b.script, b.func, key));
            if off {
                ui.disabled_pop();
            }
            if ev & EV_ACT != 0 {
                hit = Some(k);
            }
        }
        if let Some(k) = hit {
            let b = self.bindings[k].clone();
            self.call(ide, b.owner, &b.script, &b.func);
            ui.repass();
        }
    }

    fn keys(&mut self, ui: &mut Ui, ide: &mut Ide) {
        self.load(ide);
        self.prune(ide);
        let mods = ui.mods() & MODS;
        let hit = self.bindings.iter().position(|b| b.key.is_some_and(|c| c.mods == mods && ui.key_peek(c.vk)));
        if let Some(k) = hit {
            let b = self.bindings[k].clone();
            if let Some(c) = b.key {
                ui.key(c.vk);
            }
            self.call(ide, b.owner, &b.script, &b.func);
            ui.repass();
        }
    }
}
