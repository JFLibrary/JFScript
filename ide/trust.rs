// trust -- the trust bar for a document's scripts and the store of the documents the user trusts
// (G5.2 of docs/RICHTUNG.md): a document's scripts are off when it opens; the bar "Dieses Dokument
// enthält Skripte" offers "Einmal ausführen" (on for this opening) and "Diesem Dokument
// vertrauen" (on, and the hash of its scripts kept: the next opening runs them without the bar).
// A changed script is another hash, so the bar asks again.  Closing the bar leaves them off.
// Trusted or not, they run in the narrowest frame (rights.rs: nothing but their document without
// a question).  There are no trusted folders.
//
//   set_config_dir(dir) / config_file(name)   where the IDE keeps its files: "config://" (the
//                                  app's settings folder) unless the app says otherwise (tests:
//                                  a temporary folder, mem://)
//   TrustStore::load(path) / parse(text)   the store (format below); a missing file is empty, a
//                                  damaged one gives what is readable and damaged() is true --
//                                  never more trust than the file holds intact
//   store.trusted(&hash) / add(hash, name) / remove(&hash) / entries() / text() / save()
//   hex(&hash) / unhex(text)       the hash as the file writes it (64 hex digits)
//   TrustBar::new()                the bar's state: which documents wait for an answer, how each
//                                  runs this time (Trust); a Panel of its own (bar,
//                                  document_opened; its view lists the trusted documents) -- the
//                                  window "Skripte" (scripts.rs) carries one and passes its hooks on
//   bar.opened(ide, set)           the set of a new document (off): trusted -> on at once,
//                                  else it waits for the bar
//   bar.show(ui, id, ide)          the bar of the oldest document that waits (ids id .. id + 8,
//                                  the bar's close button id + 1)
//   bar.trust_of(set) / trusted(ide, set) / untrust(ide, set)   for the window "Skripte"
//
// The store (UTF-8 text, config://ide-trust.txt):
//
//   jfscript-ide trust 1
//   # comment lines and empty lines are skipped
//   <SHA-256 of the document's scripts, 64 hex digits>\t<the document's name, only to show>
//
// ScriptSet::hash() is the SHA-256 of the scripts' names and texts in order (runner::scripts_hash).
// Reading is strict: the first line must be the header (else nothing is trusted), a line whose
// first field is not 64 hex digits is skipped (and damaged() says so), at most ENTRIES_MAX lines
// and FILE_MAX bytes are read.  Writing (plat::write_file: a sibling renamed over the file) puts
// the header and the entries that were readable: a damaged line is gone after the next save.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use rt::sync::SpinLock;
use ui::*;

use crate::runner::{SetId, SetKind};
use crate::{Ide, Panel};

/// the store's first line
pub const HEADER: &str = "jfscript-ide trust 1";
/// the file's name in the IDE's folder
pub const FILE: &str = "ide-trust.txt";
/// trusted documents at most (the oldest go first)
pub const ENTRIES_MAX: usize = 4096;
/// bytes of the store at most (a bigger file counts as damaged)
pub const FILE_MAX: usize = 1 << 20;
/// characters of a document's name kept in the store
pub const NAME_MAX: usize = 200;

static CONFIG_DIR: SpinLock<Option<String>> = SpinLock::new(None);

/// where the IDE keeps its files (the trust store, the bindings of scripts.rs); "config://" by
/// default.  No question of a document's script opens it (rights::protect; the app's own
/// folders never)
pub fn set_config_dir(dir: &str) {
    crate::rights::protect(dir);
    *CONFIG_DIR.lock() = Some(String::from(dir));
}

/// the IDE's folder (set_config_dir)
pub fn config_dir() -> String {
    CONFIG_DIR.lock().clone().unwrap_or_else(|| String::from("config://"))
}

/// a file of the IDE's folder
pub fn config_file(name: &str) -> String {
    let d = config_dir();
    if d.ends_with('/') { format!("{}{}", d, name) } else { format!("{}/{}", d, name) }
}

/// the folder a file is in, made when it is missing (an OS folder; a mount makes its own)
pub(crate) fn make_parent(path: &str) {
    if let Some((dir, _)) = path.rsplit_once('/') {
        if !dir.is_empty() && !dir.ends_with(':') && !dir.ends_with(":/") {
            plat::mkdir(dir);
        }
    }
}

/// a hash as 64 hex digits
pub fn hex(h: &[u8; 32]) -> String {
    let mut s = String::with_capacity(64);
    for b in h {
        s.push(char::from_digit((b >> 4) as u32, 16).unwrap_or('0'));
        s.push(char::from_digit((b & 15) as u32, 16).unwrap_or('0'));
    }
    s
}

/// 64 hex digits (either case) as a hash
pub fn unhex(s: &str) -> Option<[u8; 32]> {
    let b = s.as_bytes();
    if b.len() != 64 {
        return None;
    }
    let mut h = [0u8; 32];
    for (i, pair) in b.chunks(2).enumerate() {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        h[i] = (hi * 16 + lo) as u8;
    }
    Some(h)
}

/// a name as the file keeps it: one line, no tab, at most NAME_MAX characters
fn clean_name(name: &str) -> String {
    name.chars().map(|c| if c.is_control() { ' ' } else { c }).take(NAME_MAX).collect::<String>().trim().into()
}

/// the documents whose scripts run without the bar (see the module comment)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustStore {
    path: String,
    entries: Vec<([u8; 32], String)>,
    damaged: bool,
}

impl TrustStore {
    /// an empty store kept at path
    pub fn new(path: &str) -> TrustStore {
        TrustStore { path: String::from(path), ..TrustStore::default() }
    }

    /// the store of a file: missing = empty; damaged = what is readable (see the module comment)
    pub fn load(path: &str) -> TrustStore {
        let mut s = match plat::read_file(path) {
            None => TrustStore::default(),
            Some(b) if b.len() > FILE_MAX => TrustStore { damaged: true, ..TrustStore::default() },
            Some(b) => TrustStore::parse(&String::from_utf8_lossy(&b)),
        };
        s.path = String::from(path);
        s
    }

    /// the store of a text (no path)
    pub fn parse(text: &str) -> TrustStore {
        let mut s = TrustStore::default();
        let mut lines = text.strip_prefix('\u{feff}').unwrap_or(text).split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
        let mut header = false;
        for l in lines.by_ref() {
            if l.trim().is_empty() {
                continue;
            }
            header = l.trim_end() == HEADER;
            break;
        }
        if !header {
            // an empty file is an empty store; anything else is not ours
            s.damaged = !text.trim().is_empty();
            return s;
        }
        for l in lines {
            if l.trim().is_empty() || l.starts_with('#') {
                continue;
            }
            let (h, name) = l.split_once('\t').unwrap_or((l, ""));
            match unhex(h.trim()) {
                Some(h) if s.entries.len() < ENTRIES_MAX => {
                    if !s.entries.iter().any(|e| e.0 == h) {
                        s.entries.push((h, clean_name(name)));
                    }
                }
                _ => s.damaged = true,
            }
        }
        s
    }

    /// the file it is kept in
    pub fn path(&self) -> &str {
        &self.path
    }

    /// whether the file had something it could not read (header, a line, its size)
    pub fn damaged(&self) -> bool {
        self.damaged
    }

    /// whether a set's scripts with this hash are trusted
    pub fn trusted(&self, h: &[u8; 32]) -> bool {
        self.entries.iter().any(|e| e.0 == *h)
    }

    /// the trusted hashes with their documents' names, oldest first
    pub fn entries(&self) -> &[([u8; 32], String)] {
        &self.entries
    }

    /// trust a hash (the name to show); the oldest goes when ENTRIES_MAX are kept
    pub fn add(&mut self, h: [u8; 32], name: &str) {
        self.entries.retain(|e| e.0 != h);
        if self.entries.len() >= ENTRIES_MAX {
            self.entries.remove(0);
        }
        self.entries.push((h, clean_name(name)));
    }

    /// no longer trust a hash -> whether it was trusted
    pub fn remove(&mut self, h: &[u8; 32]) -> bool {
        let n = self.entries.len();
        self.entries.retain(|e| e.0 != *h);
        self.entries.len() != n
    }

    /// whether a document of this name was trusted with other scripts (the bar says they changed)
    pub fn other_hash(&self, name: &str, h: &[u8; 32]) -> bool {
        let name = clean_name(name);
        !name.is_empty() && self.entries.iter().any(|e| e.1 == name && e.0 != *h)
    }

    /// the file's text
    pub fn text(&self) -> String {
        let mut s = format!("{}\n# {}\n", HEADER, "the documents whose scripts run without asking (jfscript-ide, docs/IDE.md): the SHA-256 of their scripts, a tab, the document's name (only to show)");
        for (h, name) in &self.entries {
            s.push_str(&hex(h));
            s.push('\t');
            s.push_str(name);
            s.push('\n');
        }
        s
    }

    /// write the file -> false when it could not be written
    pub fn save(&mut self) -> bool {
        if self.path.is_empty() {
            return false;
        }
        make_parent(&self.path);
        let ok = plat::write_file(&self.path, self.text().as_bytes());
        if ok {
            self.damaged = false;
        }
        ok
    }
}

/// how a document's scripts run in this opening
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    /// trusted (their hash was in the store when it opened): on without the bar
    Trusted,
    /// off, the bar asks
    Asking,
    /// "Einmal ausführen" (or something else turned them on): on for this opening
    Once,
    /// "Diesem Dokument vertrauen": on, and trusted from now on
    TrustedNow,
    /// the bar was closed: off
    Refused,
}

/// the trust bar's state (see the module comment)
pub struct TrustBar {
    /// the store as last read (document_opened reads it again)
    pub store: TrustStore,
    /// the documents' sets this bar knows and how they run; (set, how, their scripts changed
    /// since a document of that name was trusted)
    seen: Vec<(SetId, Trust, bool)>,
    /// the trusted list's selection (the Panel's view)
    sel: i32,
}

impl Default for TrustBar {
    fn default() -> TrustBar {
        TrustBar::new()
    }
}

impl TrustBar {
    pub fn new() -> TrustBar {
        TrustBar { store: TrustStore::default(), seen: Vec::new(), sel: -1 }
    }

    /// the store, read again from its file
    pub fn reload(&mut self) {
        self.store = TrustStore::load(&config_file(FILE));
    }

    /// how a document's set runs in this opening (None: not a document this bar saw)
    pub fn trust_of(&self, set: SetId) -> Option<Trust> {
        self.seen.iter().find(|s| s.0 == set).map(|s| s.1)
    }

    /// whether a set's scripts are trusted now (their hash in the store)
    pub fn trusted(&self, ide: &Ide, set: SetId) -> bool {
        ide.runner.set(set).is_some_and(|s| self.store.trusted(&s.hash()))
    }

    /// trust a document's scripts from now on (the bar's "Diesem Dokument vertrauen", without
    /// the bar) -> whether the store was written
    pub fn trust(&mut self, ide: &mut Ide, set: SetId) -> bool {
        let Some(s) = ide.runner.set(set) else { return false };
        let (h, name) = (s.hash(), String::from(s.name()));
        self.reload();
        self.store.add(h, &name);
        let ok = self.store.save();
        if ok {
            ide.console.note(&tf!("„{}“ ist jetzt vertraut: seine Skripte laufen beim nächsten Öffnen ohne Frage", name));
        } else {
            ide.console.note(&tf!("Das Vertrauen ließ sich nicht speichern ({})", self.store.path()));
        }
        ok
    }

    /// no longer trust a set's scripts (the window "Skripte"); they run on as they do now ->
    /// whether the store was written
    pub fn untrust(&mut self, ide: &mut Ide, set: SetId) -> bool {
        let Some(s) = ide.runner.set(set) else { return false };
        let (h, name) = (s.hash(), String::from(s.name()));
        self.remove_hash(ide, &h, &name)
    }

    /// no longer trust a hash -> whether the store was written
    pub fn remove_hash(&mut self, ide: &mut Ide, h: &[u8; 32], name: &str) -> bool {
        self.reload();
        self.store.remove(h);
        let ok = self.store.save();
        if ok {
            ide.console.note(&tf!("„{}“ ist nicht mehr vertraut: beim nächsten Öffnen fragt die Leiste wieder", name));
        } else {
            ide.console.note(&tf!("Das Vertrauen ließ sich nicht speichern ({})", self.store.path()));
        }
        ok
    }

    /// see the module comment
    pub fn opened(&mut self, ide: &mut Ide, set: SetId) {
        let Some(s) = ide.runner.set(set) else { return };
        if !matches!(s.kind(), SetKind::Document(_)) || s.scripts().is_empty() {
            return;
        }
        let (h, name) = (s.hash(), String::from(s.name()));
        self.reload();
        self.seen.retain(|x| x.0 != set);
        if self.store.trusted(&h) {
            ide.runner.enable(set, true);
            ide.console.note(&tf!("„{}“ ist vertraut: seine Skripte laufen", name));
            self.seen.push((set, Trust::Trusted, false));
        } else {
            let changed = self.store.other_hash(&name, &h);
            self.seen.push((set, Trust::Asking, changed));
        }
    }

    // forget sets that are gone; one that waits and was turned on elsewhere runs this time
    fn prune(&mut self, ide: &Ide) {
        self.seen.retain(|x| ide.runner.set(x.0).is_some());
        for x in self.seen.iter_mut() {
            if x.1 == Trust::Asking && ide.runner.set(x.0).is_some_and(|s| s.enabled()) {
                x.1 = Trust::Once;
            }
        }
    }

    /// the bar of the oldest document that waits (see the module comment) -> whether one shows
    pub fn show(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) -> bool {
        self.prune(ide);
        let Some(&(set, _, changed)) = self.seen.iter().find(|x| x.1 == Trust::Asking) else { return false };
        let Some(name) = ide.runner.set(set).map(|s| String::from(s.name())) else { return false };
        let msg = if changed {
            tf!("Die Skripte von „{}“ haben sich geändert, seit du dem Dokument vertraut hast; sie sind aus.", name)
        } else {
            tf!("Die Skripte von „{}“ sind aus.", name)
        };
        ui.box_begin(id + 8, BOX_V, 4);
        let closed = ui.infobar(id, IB_WARNING, t!("Dieses Dokument enthält Skripte"), &msg) & EV_ACT != 0;
        ui.next_size(-1, 0);
        ui.text(TS_BODY | TX_WRAP, t!("Auch eingeschaltet dürfen sie nur mit dem Dokument arbeiten; für alles andere fragen sie."));
        ui.box_begin(0, BOX_H, 8);
        let once = ui.button(id + 5, t!("Einmal ausführen")) & EV_ACT != 0;
        let trust = ui.button(id + 6, t!("Diesem Dokument vertrauen")) & EV_ACT != 0;
        ui.box_end();
        ui.box_end();
        let how = if trust {
            self.trust(ide, set);
            Trust::TrustedNow
        } else if once {
            ide.console.note(&tf!("Die Skripte von „{}“ laufen, diesmal", name));
            Trust::Once
        } else if closed {
            ide.console.note(&tf!("Die Skripte von „{}“ bleiben aus", name));
            Trust::Refused
        } else {
            return true;
        };
        if how != Trust::Refused {
            ide.runner.enable(set, true);
        }
        if let Some(x) = self.seen.iter_mut().find(|x| x.0 == set) {
            x.1 = how;
        }
        ui.repass();
        true
    }

    /// the trusted documents as a list, the chosen one can go (the Panel's view; the window
    /// "Skripte" shows it in an expander); ids in the scope of id
    pub fn trusted_list(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        ui.id_push(id);
        let n = self.store.entries().len() as i32;
        if self.store.damaged() {
            ui.next_size(-1, 0);
            ui.text(TS_CAPTION | TX_SECONDARY | TX_WRAP, &tf!("Die Liste war beschädigt; gelesen ist, was lesbar war ({}).", self.store.path()));
        }
        if n == 0 {
            ui.text(TS_CAPTION | TX_SECONDARY, t!("Keinem Dokument wird vertraut."));
        } else {
            ui.next_size(-1, n.min(4) * 24);
            let (first, end) = ui.list_begin(ui.id("trusted"), &mut self.sel, n, 24);
            for i in first..end {
                let (h, name) = &self.store.entries()[i as usize];
                let label = format!("{} – {}…", if name.is_empty() { "?" } else { name.as_str() }, &hex(h)[..12]);
                ui.list_item(i, &label);
            }
            ui.list_end(&mut self.sel);
            let chosen = (self.sel >= 0 && self.sel < n).then(|| self.store.entries()[self.sel as usize].clone());
            if chosen.is_none() {
                ui.disabled_push();
            }
            ui.next_flags(ST_NOFOCUS);
            if ui.button(ui.id("forget"), t!("Aus der Liste nehmen")) & EV_ACT != 0 {
                if let Some((h, name)) = chosen.clone() {
                    self.remove_hash(ide, &h, &name);
                    self.sel = -1;
                    ui.repass();
                }
            }
            if chosen.is_none() {
                ui.disabled_pop();
            }
        }
        ui.id_pop();
    }
}

impl Panel for TrustBar {
    fn title(&self) -> String {
        String::from(t!("Vertrauen"))
    }
    fn view(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        ui.text(TS_BODY_STRONG, t!("Vertraute Dokumente"));
        self.trusted_list(ui, id, ide);
    }
    fn bar(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        self.show(ui, id, ide);
    }
    fn document_opened(&mut self, ide: &mut Ide, set: SetId) {
        self.opened(ide, set);
    }
}
