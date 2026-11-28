// debugger -- (S4 wave 2 a, G8.1 of docs/RICHTUNG.md) the debugger view of jfscript-ide:
// breakpoints in the editor's gutter, the steps, and while a set is paused where it stopped, the
// call stack, the variables as a tree and the watch expressions (docs/IDE.md "The debugger and
// the catalogue")
//
//   Debugger::new()               the Panel standard_panels() registers (its tab "Debugger")
//   dbg.toggle(ide, line)         a breakpoint on / off on a line (from 1) of the editor's script
//                                 (a click in the gutter; F9 at the caret's line)
//   dbg.set_condition(ide, line, cond) -> Result   the breakpoint of the line stops only when
//                                 the jfs expression cond is true ("": always); Err: cond is not
//                                 one expression (Ctrl+Shift+F9 and "Bedingung …" open a flyout)
//   dbg.remove(ide, i) / clear(ide) / breakpoints()   (file, line, condition) by file and line
//   dbg.op(ide, Op)               Continue (Fortsetzen, F5), Pause (Anhalten, Ctrl+F9: the user's
//                                 set stops at its next statement), Step(Into: F11 | Over: F10 |
//                                 Out: Shift+F11), Stop (Stopp, Shift+F5)
//   dbg.paused(ide) -> Option<(SetId, Pause)>   the pause it shows: the set it followed last,
//                                 else the first paused one
//   dbg.frames(ide) / dbg.frame / select_frame(ide, i)   the calls, innermost first; the chosen
//                                 one (a click: its line in the editor, its variables)
//   dbg.var_rows(ide) -> Vec<VarRow>   the variables of the chosen call as the tree's rows
//                                 (Lokal, Erfasst, Global; a list or map opens through
//                                 vm.children; dbg.vars holds what is open)
//   dbg.add_watch(expr) / remove_watch(i) / watch_values(ide)   the watch expressions, read in
//                                 the chosen call (vm.eval: read only, nothing of the script
//                                 changes)
//   dbg.follow_editor(ide)        the breakpoints take the lines the editor's text moved them to
//   key_of_path(path)             the key of a row of the trees (tests open rows with it)
//
// Breakpoints belong to the debugger, by file name and line, and hold for the user's scripts:
// set_built puts them into each new VM of the user's set (Ausführen), and every frame and every
// tick the VM gets what changed.  Only the breakpoints it placed itself are the debugger's: it
// takes out no other.  The editor shows those of its file; they move with the lines as the text
// changes (CodeDoc follows the edits, the debugger takes the lines back, a condition stays with
// its breakpoint).  The listeners of events and the timers run as invocations of their own
// through call_value, so they stop at breakpoints as the main code does.  A paused set holds,
// while the other sets go on and the window answers (Runner::tick); Stopp ends it.  A new pause
// marks its line in the editor (the execution line), scrolls there in the next frame
// (ui.code_reveal) and shows the debugger's tab.

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use script::{FrameInfo, Pause, PauseReason, Step, Value, Vm};
use ui::*;

use crate::{Ide, Panel, SetId, SetState, ID_EDITOR, ID_PANEL0};

/// what a button or a key of the debugger does
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Fortsetzen (F5): the paused set goes on
    Continue,
    /// Anhalten (Ctrl+F9): the user's set stops at its next statement (of what runs now, or of
    /// its next invocation: a timer, a listener, a console line); the other sets go on
    Pause,
    /// Einzelschritt (F11), Prozedurschritt (F10), Ausführen bis Rücksprung (Shift+F11)
    Step(Step),
    /// Stopp (Shift+F5): the set the debugger shows ends what it runs (Runner::stop)
    Stop,
}

/// a breakpoint of the debugger
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bp {
    /// the script's file name ("main.jfs")
    pub file: String,
    /// from 1
    pub line: u32,
    pub cond: Option<String>,
}

/// a row of the variables' tree
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VarRow {
    pub key: u64,
    pub depth: u16,
    pub kids: bool,
    /// "name = value" (the value as inside a list, cut at 80 characters)
    pub label: String,
    /// the value's type ("list", "int", "shape")
    pub detail: String,
}

/// rows of the variables' tree at most
pub const ROWS_MAX: usize = 400;
/// children of one value at most (a row "… N weitere" says how many are left out)
pub const CHILDREN_MAX: usize = 200;
/// levels of values in values at most
pub const DEPTH_MAX: u16 = 8;
/// watch expressions at most
pub const WATCHES_MAX: usize = 50;

// the condition's flyout: + FLY .. + FLY + 3 of the panel's tool bar range
const FLY: u32 = 0x30;

/// a pause as the debugger tells pauses apart: two stops at one place differ in the fuel the
/// set used and the invocations it ended
#[derive(Clone, Debug, PartialEq, Eq)]
struct PauseKey {
    set: SetId,
    pause: Pause,
    fuel: u64,
    done: u64,
}

/// the condition's flyout: the line, its text, why it was refused
struct Cond {
    line: u32,
    text: String,
    refusal: Option<String>,
}

/// the debugger (see the module comment)
pub struct Debugger {
    bps: Vec<Bp>,
    /// what it put into a VM: (set, the breakpoint's id there, the breakpoint)
    placed: Vec<(SetId, u32, Bp)>,
    /// the file whose breakpoints the editor shows
    shown: Option<String>,
    /// the pause shown last
    seen: Option<PauseKey>,
    /// the set it follows (its pause is shown first)
    set: Option<SetId>,
    /// a line (from 0) of the editor to scroll to in the next frame
    reveal: Option<usize>,
    /// Anhalten asked, no pause yet
    pause_asked: bool,
    /// the chosen call (0: the innermost)
    pub frame: usize,
    /// what is open in the variables' tree
    pub vars: TreeState,
    pub watches: Vec<String>,
    rows_cache: Option<(PauseKey, usize, BTreeSet<u64>, Vec<VarRow>)>,
    watch_cache: Option<(PauseKey, usize, Vec<String>, Vec<String>)>,
    watch_text: String,
    watch_sel: i32,
    bp_sel: i32,
    tab: i32,
    cond: Option<Cond>,
    fly_n: u32,
    /// its place among the Ide's panels and its tool bar's first id (from Panel::toolbar)
    index: Option<usize>,
    tb: u32,
}

impl Default for Debugger {
    fn default() -> Debugger {
        Debugger::new()
    }
}

/// the key of a tree's row from its path ("G/list/0"; FNV-1a): the variables' rows (groups
/// "L", "U", "G", then the names and the children's numbers) and the catalogue's ("g", "t",
/// then the entries' numbers)
pub fn key_of_path(s: &str) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01B3);
    }
    h
}

/// a key with exactly these modifiers (Shift, Ctrl, Alt), taken, whatever Caps Lock and Num Lock
/// are (the platforms put them into the modifiers, ui.capture_shortcut compares all bits)
fn chord(ui: &mut Ui, vk: u32, mods: u32) -> bool {
    [0, MOD_NUM, MOD_CAPS, MOD_NUM | MOD_CAPS].iter().any(|l| ui.capture_shortcut(vk, mods | l))
}

/// "Hauptprogramm", "Funktion ohne Namen", "greet"
fn func_name(f: &str) -> &str {
    match f {
        "" => t!("Hauptprogramm"),
        "fn" => t!("Funktion ohne Namen"),
        f => f,
    }
}

/// the last part of a path
fn short(file: &str) -> &str {
    file.rsplit('/').next().unwrap_or(file)
}

/// a call of the stack as its row shows it: "fn (main.jfs:3)"
pub fn frame_text(f: &FrameInfo) -> String {
    format!("{} ({}:{})", func_name(&f.func), short(&f.file), f.line)
}

/// the variables of call `frame` as rows of the tree: the groups Lokal, Erfasst and Global
/// (each with the number of its names), the children of the values `open` has open
pub fn var_rows(vm: &Vm, frame: usize, open: &TreeState) -> Vec<VarRow> {
    fn add(vm: &Vm, open: &TreeState, path: &str, name: &str, v: Value, depth: u16, out: &mut Vec<VarRow>) {
        if out.len() >= ROWS_MAX {
            return;
        }
        let key = key_of_path(path);
        let kids = vm.children(v);
        out.push(VarRow { key, depth, kids: !kids.is_empty(), label: format!("{} = {}", name, vm.preview(v, 80)), detail: String::from(vm.type_of(v)) });
        if depth < DEPTH_MAX && open.expanded.contains(&key) {
            let n = kids.len();
            for (i, (cn, cv)) in kids.into_iter().enumerate().take(CHILDREN_MAX) {
                add(vm, open, &format!("{}/{}", path, i), &cn, cv, depth + 1, out);
            }
            if n > CHILDREN_MAX && out.len() < ROWS_MAX {
                out.push(VarRow { key: key_of_path(&format!("{}/+", path)), depth: depth + 1, kids: false, label: tf!("… {} weitere", n - CHILDREN_MAX), detail: String::new() });
            }
        }
    }
    let mut out = Vec::new();
    let groups: [(&str, &str, Vec<(String, Value)>); 3] = [("L", t!("Lokal"), vm.locals(frame)), ("U", t!("Erfasst"), vm.upvalues(frame)), ("G", t!("Global"), vm.frame_globals(frame))];
    for (g, title, vars) in groups {
        if vars.is_empty() {
            continue;
        }
        let gk = key_of_path(g);
        out.push(VarRow { key: gk, depth: 0, kids: true, label: format!("{} ({})", title, vars.len()), detail: String::new() });
        if open.expanded.contains(&gk) {
            for (name, v) in vars {
                add(vm, open, &format!("{}/{}", g, name), &name, v, 1, &mut out);
            }
        }
    }
    out
}

impl Debugger {
    pub fn new() -> Debugger {
        let mut vars = TreeState::default();
        vars.expanded.insert(key_of_path("L"));
        vars.expanded.insert(key_of_path("U"));
        Debugger {
            bps: Vec::new(),
            placed: Vec::new(),
            shown: None,
            seen: None,
            set: None,
            reveal: None,
            pause_asked: false,
            frame: 0,
            vars,
            watches: Vec::new(),
            rows_cache: None,
            watch_cache: None,
            watch_text: String::new(),
            watch_sel: -1,
            bp_sel: -1,
            tab: 0,
            cond: None,
            fly_n: 0,
            index: None,
            tb: 0,
        }
    }

    // ---- breakpoints

    /// the breakpoints, by file and line
    pub fn breakpoints(&self) -> &[Bp] {
        &self.bps
    }

    fn find(&self, file: &str, line: u32) -> Option<usize> {
        self.bps.iter().position(|b| b.file == file && b.line == line)
    }

    fn sort(&mut self) {
        self.bps.sort_by(|a, b| (a.file.as_str(), a.line).cmp(&(b.file.as_str(), b.line)));
    }

    // after a change of the list: the editor and the VM
    fn changed(&mut self, ide: &mut Ide) {
        self.sort();
        self.to_editor(ide);
        self.sync(ide);
    }

    /// a breakpoint on line (from 1) of the editor's script, or off when it has one
    pub fn toggle(&mut self, ide: &mut Ide, line: u32) {
        let file = ide.editor.name.clone();
        match self.find(&file, line) {
            Some(i) => {
                self.bps.remove(i);
            }
            None => self.bps.push(Bp { file, line: line.max(1), cond: None }),
        }
        self.changed(ide);
    }

    /// the condition of the breakpoint on line (a new one when there is none); "" none
    pub fn set_condition(&mut self, ide: &mut Ide, line: u32, cond: &str) -> Result<(), String> {
        let c = cond.trim();
        if !c.is_empty() {
            script::debug::check_expr(c)?;
        }
        let file = ide.editor.name.clone();
        let cond = if c.is_empty() { None } else { Some(String::from(c)) };
        match self.find(&file, line) {
            Some(i) => self.bps[i].cond = cond,
            None => self.bps.push(Bp { file, line: line.max(1), cond }),
        }
        self.changed(ide);
        Ok(())
    }

    /// take out breakpoint i of breakpoints()
    pub fn remove(&mut self, ide: &mut Ide, i: usize) {
        if i < self.bps.len() {
            self.bps.remove(i);
            self.changed(ide);
        }
    }

    /// take out every breakpoint
    pub fn clear(&mut self, ide: &mut Ide) {
        self.bps.clear();
        self.changed(ide);
    }

    /// how often each breakpoint stopped in the user's VM (as breakpoints() lists them)
    pub fn hits(&self, ide: &Ide) -> Vec<u32> {
        let have = ide.runner.vm(ide.user).map(|vm| vm.breakpoints()).unwrap_or_default();
        self.bps
            .iter()
            .map(|b| {
                let id = self.placed.iter().find(|p| p.0 == ide.user && &p.2 == b).map(|p| p.1);
                id.and_then(|id| have.iter().find(|h| h.id == id)).map_or(0, |h| h.hits)
            })
            .collect()
    }

    // the editor's gutter: the breakpoints of its file
    fn to_editor(&mut self, ide: &mut Ide) {
        let name = ide.editor.name.clone();
        let want: Vec<(usize, u8)> = self.bps.iter().filter(|b| b.file == name).map(|b| (b.line as usize - 1, if b.cond.is_some() { BP_COND } else { BP_ON })).collect();
        if ide.editor.doc.breakpoints() != want.as_slice() {
            ide.editor.doc.set_breakpoints(&want);
        }
        self.shown = Some(name);
    }

    /// the editor's text changed: its breakpoints moved with their lines (or went with them);
    /// every frame does this (Panel::keys)
    pub fn follow_editor(&mut self, ide: &mut Ide) {
        let name = ide.editor.name.clone();
        if self.shown.as_deref() != Some(name.as_str()) {
            self.to_editor(ide);
            return;
        }
        let doc: Vec<(usize, u8)> = ide.editor.doc.breakpoints().to_vec();
        let old: Vec<Bp> = self.bps.iter().filter(|b| b.file == name).cloned().collect();
        if doc.len() == old.len() && doc.iter().zip(&old).all(|(d, b)| d.0 + 1 == b.line as usize) {
            return;
        }
        self.bps.retain(|b| b.file != name);
        let mut used = vec![false; old.len()];
        for (k, &(l, kind)) in doc.iter().enumerate() {
            let line = l as u32 + 1;
            // the same count: in order; else the nearest one not taken, of the same kind first
            let pick = if doc.len() == old.len() {
                Some(k)
            } else {
                (0..old.len()).filter(|&j| !used[j]).min_by_key(|&j| ((old[j].cond.is_some() != (kind == BP_COND)) as u32, old[j].line.abs_diff(line)))
            };
            let cond = pick.and_then(|j| {
                used[j] = true;
                old[j].cond.clone()
            });
            self.bps.push(Bp { file: name.clone(), line, cond });
        }
        self.changed(ide);
    }

    // the user's VM gets the breakpoints as the list has them (only what this debugger placed
    // is changed)
    fn sync(&mut self, ide: &mut Ide) {
        let user = ide.user;
        self.placed.retain(|p| p.0 == user);
        let Some(vm) = ide.runner.vm_mut(user) else {
            self.placed.clear();
            return;
        };
        let have = vm.breakpoints();
        // a new VM has none of them
        self.placed.retain(|(_, id, b)| have.iter().any(|h| h.id == *id && h.line == b.line && h.cond == b.cond));
        let mut keep = Vec::with_capacity(self.placed.len());
        for p in core::mem::take(&mut self.placed) {
            if self.bps.contains(&p.2) {
                keep.push(p);
            } else {
                vm.remove_breakpoint(p.1);
            }
        }
        self.placed = keep;
        for b in &self.bps {
            if self.placed.iter().any(|p| &p.2 == b) {
                continue;
            }
            if let Ok(id) = vm.set_breakpoint(&b.file, b.line, b.cond.as_deref()) {
                self.placed.push((user, id, b.clone()));
            }
        }
    }

    // ---- pauses and steps

    /// the pause shown (see the module comment)
    pub fn paused(&self, ide: &Ide) -> Option<(SetId, Pause)> {
        let r = &ide.runner;
        let set = self.set.filter(|s| r.paused(*s).is_some()).or_else(|| r.sets().iter().map(|s| s.id()).find(|s| r.paused(*s).is_some()))?;
        Some((set, r.paused(set)?.clone()))
    }

    fn pause_key(&self, ide: &Ide) -> Option<PauseKey> {
        let (set, pause) = self.paused(ide)?;
        let s = ide.runner.set(set)?;
        Some(PauseKey { set, pause, fuel: s.fuel, done: s.done })
    }

    // whether the user's set runs or waits (Anhalten has something to stop)
    fn running(ide: &Ide) -> bool {
        matches!(ide.runner.state(ide.user), Some(SetState::Running | SetState::Waiting))
    }

    // a new pause: its line, the first call, the debugger's tab; none: no execution line
    fn follow(&mut self, ide: &mut Ide) {
        match self.pause_key(ide) {
            Some(k) if self.seen.as_ref() != Some(&k) => {
                self.set = Some(k.set);
                self.frame = 0;
                self.pause_asked = false;
                let line = (k.pause.line as usize).saturating_sub(1);
                let here = k.set == ide.user && k.pause.file == ide.editor.name;
                ide.editor.doc.set_exec_line(if here { Some(line) } else { None });
                self.reveal = if here { Some(line) } else { None };
                if let Some(i) = self.index {
                    ide.panel = i as i32;
                }
                self.seen = Some(k);
            }
            Some(_) => {}
            None => {
                self.seen = None;
                if ide.editor.doc.exec_line().is_some() {
                    ide.editor.doc.set_exec_line(None);
                }
            }
        }
    }

    /// a button's or a key's work (see Op) -> whether it did something
    pub fn op(&mut self, ide: &mut Ide, op: Op) -> bool {
        match op {
            Op::Continue | Op::Step(_) => {
                let Some((set, _)) = self.paused(ide) else { return false };
                if let (Op::Step(k), Some(vm)) = (op, ide.runner.vm_mut(set)) {
                    vm.step(k);
                }
                ide.runner.resume(set);
                self.set = Some(set);
                self.seen = None;
                ide.editor.doc.set_exec_line(None);
                true
            }
            Op::Pause => {
                let Some(vm) = ide.runner.vm_mut(ide.user) else { return false };
                vm.request_pause();
                self.pause_asked = true;
                true
            }
            Op::Stop => {
                let set = self.paused(ide).map_or(ide.user, |p| p.0);
                if set == ide.user {
                    ide.stop_user();
                } else {
                    ide.runner.stop(set);
                    ide.flush();
                }
                self.pause_asked = false;
                self.seen = None;
                ide.editor.doc.set_exec_line(None);
                true
            }
        }
    }

    /// the calls of the paused set, innermost first (none while nothing is paused)
    pub fn frames(&self, ide: &Ide) -> Vec<FrameInfo> {
        self.paused(ide).and_then(|(s, _)| ide.runner.vm(s)).map(|vm| vm.frames()).unwrap_or_default()
    }

    /// choose call i: its variables, its line in the editor (when it is the editor's file)
    pub fn select_frame(&mut self, ide: &mut Ide, i: usize) {
        let frames = self.frames(ide);
        let Some(f) = frames.get(i) else { return };
        self.frame = i;
        let user = self.paused(ide).is_some_and(|p| p.0 == ide.user);
        if user && f.file == ide.editor.name && f.line > 0 && (f.line as usize) <= ide.editor.doc.line_count() {
            let l = f.line as usize - 1;
            let text = ide.editor.doc.line(l);
            let byte = text.char_indices().nth((f.col as usize).saturating_sub(1)).map_or(text.len(), |c| c.0);
            ide.editor.doc.set_selection(TextSel::at(TextPos::new(l, byte)));
            self.reveal = Some(l);
        }
    }

    /// the variables' rows of the chosen call (see var_rows; none while nothing is paused)
    pub fn var_rows(&mut self, ide: &Ide) -> Vec<VarRow> {
        let Some(k) = self.pause_key(ide) else { return Vec::new() };
        if let Some((ck, f, open, rows)) = &self.rows_cache {
            if *ck == k && *f == self.frame && *open == self.vars.expanded {
                return rows.clone();
            }
        }
        let rows = ide.runner.vm(k.set).map(|vm| var_rows(vm, self.frame, &self.vars)).unwrap_or_default();
        self.rows_cache = Some((k, self.frame, self.vars.expanded.clone(), rows.clone()));
        rows
    }

    // ---- watch expressions

    /// a watch expression (false: empty, there already, or too many)
    pub fn add_watch(&mut self, expr: &str) -> bool {
        let x = expr.trim();
        if x.is_empty() || self.watches.iter().any(|w| w == x) || self.watches.len() >= WATCHES_MAX {
            return false;
        }
        self.watches.push(String::from(x));
        true
    }

    pub fn remove_watch(&mut self, i: usize) {
        if i < self.watches.len() {
            self.watches.remove(i);
        }
    }

    /// each watch expression with its value in the chosen call ("x = 3", "x: why not"; "x = –"
    /// while nothing is paused)
    pub fn watch_values(&mut self, ide: &mut Ide) -> Vec<String> {
        let Some(k) = self.pause_key(ide) else { return self.watches.iter().map(|w| format!("{} = –", w)).collect() };
        if let Some((ck, f, ws, vals)) = &self.watch_cache {
            if *ck == k && *f == self.frame && *ws == self.watches {
                return vals.clone();
            }
        }
        let frame = self.frame;
        let vals: Vec<String> = match ide.runner.vm_mut(k.set) {
            Some(vm) => self
                .watches
                .iter()
                .map(|w| match vm.eval(frame, w) {
                    Ok(v) => format!("{} = {}", w, vm.preview(v, 120)),
                    Err(m) => format!("{}: {}", w, m),
                })
                .collect(),
            None => Vec::new(),
        };
        self.watch_cache = Some((k, frame, self.watches.clone(), vals.clone()));
        vals
    }

    // ---- the view

    // the line above it: where and why it stopped, or what the debugger can do
    fn head(&self, ide: &Ide, p: Option<&(SetId, Pause)>) -> String {
        match p {
            Some((set, p)) => {
                let name = ide.runner.set(*set).map_or("", |s| s.name());
                let why = match p.reason {
                    PauseReason::Breakpoint => t!("Haltepunkt"),
                    PauseReason::Step => t!("Schritt"),
                    PauseReason::Pause => t!("Anhalten"),
                };
                let mut h = tf!("{} hält in {}, Zeile {} ({})", name, short(&p.file), p.line, why);
                if let Some(e) = &p.error {
                    h.push_str(" – ");
                    h.push_str(&tf!("die Bedingung scheiterte: {}", e));
                }
                h
            }
            None if self.pause_asked => String::from(t!("Anhalten: das Skript hält bei seinem nächsten Schritt.")),
            None if Debugger::running(ide) => String::from(t!("Das Skript läuft: ein Haltepunkt oder Anhalten hält es an.")),
            None => String::from(t!("Ein Klick links neben eine Zeilennummer oder F9 setzt einen Haltepunkt; Ausführen startet das Skript.")),
        }
    }

    // the condition's flyout for a line of the editor's script (drawn by the tool bar)
    fn open_cond(&mut self, ui: &mut Ui, line: u32) {
        if self.tb == 0 {
            return;
        }
        let file = self.shown.clone().unwrap_or_default();
        let text = self.find(&file, line).and_then(|i| self.bps[i].cond.clone()).unwrap_or_default();
        self.cond = Some(Cond { line, text, refusal: None });
        self.fly_n = 0;
        ui.popup_open(self.tb + FLY);
        ui.focus(self.tb + FLY + 1);
    }

    fn cond_flyout(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        let fid = id + FLY;
        if !ui.popup_is_open(fid) {
            self.cond = None;
            self.fly_n = 0;
        }
        let mut done = 0; // 1 OK, 2 Abbrechen
        if ui.flyout_begin(fid, FL_ALIGN_END)
            && let Some(c) = self.cond.as_mut()
        {
            ui.box_begin(0, BOX_V | pad(8), 6);
            ui.text(TS_BODY_STRONG, &tf!("Haltepunkt in Zeile {}: hält, wenn", c.line));
            ui.next_size(280, 0);
            let tev = ui.textbox(fid + 1, Some(t!("Bedingung, z. B. n > 3")), &mut c.text, 256);
            self.fly_n += 1;
            if tev & EV_COMMIT != 0 && ui.focused() == fid + 1 && self.fly_n > 1 {
                done = 1;
            }
            ui.next_size(280, 0);
            ui.text(TS_CAPTION | TX_SECONDARY | TX_WRAP, t!("Ein Ausdruck in jfs; leer: ein Haltepunkt ohne Bedingung."));
            if let Some(m) = &c.refusal {
                ui.next_size(280, 0);
                ui.text(TS_CAPTION | TX_WRAP, m);
            }
            ui.box_begin(0, BOX_H | BOX_END, 8);
            if ui.accent_button(fid + 2, t!("OK")) & EV_ACT != 0 {
                done = 1;
            }
            if ui.button(fid + 3, t!("Abbrechen")) & EV_ACT != 0 {
                done = 2;
            }
            ui.box_end();
            ui.box_end();
        }
        ui.flyout_end();
        match done {
            1 => {
                if let Some((line, text)) = self.cond.as_ref().map(|c| (c.line, c.text.clone())) {
                    match self.set_condition(ide, line, &text) {
                        Ok(()) => {
                            self.cond = None;
                            ui.popup_close();
                        }
                        Err(m) => {
                            if let Some(c) = self.cond.as_mut() {
                                c.refusal = Some(tf!("Bedingung: {}", m));
                            }
                        }
                    }
                }
                ui.repass();
            }
            2 => {
                self.cond = None;
                ui.popup_close();
            }
            _ => {}
        }
    }

    fn vars_view(&mut self, ui: &mut Ui, tree: u32, ide: &Ide, paused: bool) {
        let rows = self.var_rows(ide);
        if rows.is_empty() {
            ui.next_size(-1, 0);
            ui.text(TS_CAPTION | TX_TERTIARY | TX_WRAP, if paused { t!("Dieser Aufruf hat keine Variablen.") } else { t!("Die Variablen zeigt der Debugger, während ein Skript angehalten ist.") });
            ui.spacer(-1);
            return;
        }
        let trows: Vec<TreeRow> = rows.iter().map(|r| TreeRow { key: r.key, depth: r.depth, has_children: r.kids, check: None, icon: 0, label: &r.label, detail: Some(&r.detail) }).collect();
        ui.next_size(-1, -1);
        ui.tree(tree, &mut self.vars, &trows, 22);
    }

    fn watch_view(&mut self, ui: &mut Ui, id: u32, list: u32, ide: &mut Ide) {
        let mut add = false;
        let mut remove = false;
        ui.box_begin(0, BOX_H | BOX_XCENTER, 4);
        ui.next_size(-1, 0);
        let tev = ui.textbox(id + 0x10, Some(t!("Ausdruck, z. B. liste[0]")), &mut self.watch_text, 256);
        if tev & EV_COMMIT != 0 && ui.focused() == id + 0x10 {
            add = true;
        }
        ui.next_icon(IC_ADD);
        ui.next_flags(ST_COMPACT | ST_SUBTLE | ST_ICON_ONLY);
        if ui.button(id + 0x11, t!("Ausdruck hinzufügen")) & EV_ACT != 0 {
            add = true;
        }
        ui.tooltip(t!("Ausdruck hinzufügen"));
        let has = self.watch_sel >= 0 && (self.watch_sel as usize) < self.watches.len();
        ui.next_icon(IC_DELETE);
        ui.next_flags(ST_COMPACT | ST_SUBTLE | ST_ICON_ONLY | if has { 0 } else { ST_DISABLED });
        if ui.button(id + 0x12, t!("Ausdruck entfernen")) & EV_ACT != 0 {
            remove = true;
        }
        ui.tooltip(t!("Ausdruck entfernen"));
        ui.box_end();
        let vals = self.watch_values(ide);
        if vals.is_empty() {
            ui.next_size(-1, 0);
            ui.text(TS_CAPTION | TX_TERTIARY | TX_WRAP, t!("Ausdrücke werden im gewählten Aufruf gelesen, ohne das Skript zu ändern."));
            ui.spacer(-1);
        } else {
            let mut sel = self.watch_sel.min(vals.len() as i32 - 1);
            ui.next_size(-1, -1);
            let (first, end) = ui.list_begin(list, &mut sel, vals.len() as i32, 22);
            for i in first..end {
                ui.list_item(i, &vals[i as usize]);
            }
            let (_, s) = ui.list_end(&mut sel);
            self.watch_sel = s;
        }
        if add && self.add_watch(&self.watch_text.clone()) {
            self.watch_text.clear();
            ui.repass();
        }
        if remove && has {
            self.remove_watch(self.watch_sel as usize);
            self.watch_sel = -1;
            ui.repass();
        }
    }

    fn bps_view(&mut self, ui: &mut Ui, id: u32, list: u32, ide: &mut Ide) {
        let hits = self.hits(ide);
        if self.bps.is_empty() {
            ui.next_size(-1, 0);
            ui.text(TS_CAPTION | TX_TERTIARY | TX_WRAP, t!("Noch kein Haltepunkt."));
            ui.spacer(-1);
        } else {
            let mut sel = self.bp_sel.min(self.bps.len() as i32 - 1);
            ui.next_size(-1, -1);
            let (first, end) = ui.list_begin(list, &mut sel, self.bps.len() as i32, 22);
            for i in first..end {
                let b = &self.bps[i as usize];
                let mut s = format!("{}:{}", short(&b.file), b.line);
                if let Some(c) = &b.cond {
                    s.push_str(" – ");
                    s.push_str(&tf!("wenn {}", c));
                }
                if let Some(&n) = hits.get(i as usize).filter(|n| **n > 0) {
                    s.push_str(&format!(" ({}×)", n));
                }
                ui.list_item(i, &s);
            }
            let (_, s) = ui.list_end(&mut sel);
            self.bp_sel = s;
        }
        let sel = (self.bp_sel >= 0).then(|| self.bp_sel as usize).filter(|&i| i < self.bps.len());
        ui.box_begin(0, BOX_H | BOX_XCENTER, 4);
        // (a condition for a breakpoint of the editor's file)
        let cond_line = sel.map(|i| &self.bps[i]).filter(|b| self.shown.as_deref() == Some(b.file.as_str())).map(|b| b.line);
        ui.next_flags(ST_COMPACT | if cond_line.is_some() && self.tb != 0 { 0 } else { ST_DISABLED });
        if ui.button(id + 0x20, t!("Bedingung …")) & EV_ACT != 0
            && let Some(l) = cond_line
        {
            self.open_cond(ui, l);
        }
        ui.next_icon(IC_DELETE);
        ui.next_flags(ST_COMPACT | ST_SUBTLE | ST_ICON_ONLY | if sel.is_some() { 0 } else { ST_DISABLED });
        if ui.button(id + 0x21, t!("Haltepunkt entfernen")) & EV_ACT != 0
            && let Some(i) = sel
        {
            self.remove(ide, i);
            self.bp_sel = -1;
            ui.repass();
        }
        ui.tooltip(t!("Haltepunkt entfernen"));
        ui.next_flags(ST_COMPACT | if self.bps.is_empty() { ST_DISABLED } else { 0 });
        if ui.button(id + 0x22, t!("Alle entfernen")) & EV_ACT != 0 {
            self.clear(ide);
            self.bp_sel = -1;
            ui.repass();
        }
        ui.box_end();
    }

    // a button of the tool bar with its icon and its key in the tooltip -> clicked
    fn tool(ui: &mut Ui, id: u32, icon: u32, label: &str, key: (u32, u32), on: bool) -> bool {
        ui.next_icon(icon);
        ui.next_flags(ST_NOFOCUS | ST_SUBTLE | ST_ICON_ONLY | if on { 0 } else { ST_DISABLED });
        let ev = ui.button(id, label);
        let tip = format!("{} ({})", label, ui.key_text(key.0, key.1));
        ui.tooltip(&tip);
        ev & EV_ACT != 0
    }
}

impl Panel for Debugger {
    fn title(&self) -> String {
        String::from(t!("Debugger"))
    }

    fn set_built(&mut self, ide: &mut Ide, set: SetId) {
        if set == ide.user {
            self.sync(ide);
        }
    }

    fn ticked(&mut self, ide: &mut Ide) {
        self.sync(ide);
        self.follow(ide);
    }

    fn keys(&mut self, ui: &mut Ui, ide: &mut Ide) {
        ide.editor.gutter = true;
        // the gutter's clicks of the last pass, then the lines the text moved them to
        for l in core::mem::take(&mut ide.editor.breakpoint_clicks) {
            self.toggle(ide, l as u32 + 1);
        }
        self.follow_editor(ide);
        self.sync(ide);
        self.follow(ide);
        let ed = ide.config().id + ID_EDITOR;
        let in_editor = (ed..ed + 16).contains(&ui.focused());
        let paused = self.paused(ide).is_some();
        let running = Debugger::running(ide);
        let caret = ide.editor.doc.selection().caret.line as u32 + 1;
        let mut did = false;
        if in_editor && chord(ui, VK_F9, 0) {
            self.toggle(ide, caret);
            did = true;
        }
        if in_editor && chord(ui, VK_F9, MOD_CTRL | MOD_SHIFT) {
            self.open_cond(ui, caret);
            did = true;
        }
        if chord(ui, VK_F5, 0) {
            if paused {
                self.op(ide, Op::Continue);
            } else {
                // Ausführen (inside a panel's hook the panels are out: the breakpoints here)
                ide.run_user();
                self.sync(ide);
            }
            did = true;
        }
        if paused {
            for (vk, m, s) in [(VK_F11, 0, Step::Into), (VK_F10, 0, Step::Over), (VK_F11, MOD_SHIFT, Step::Out)] {
                if chord(ui, vk, m) {
                    self.op(ide, Op::Step(s));
                    did = true;
                }
            }
        }
        if running && !paused && chord(ui, VK_F9, MOD_CTRL) {
            self.op(ide, Op::Pause);
            did = true;
        }
        if (paused || running) && chord(ui, VK_F5, MOD_SHIFT) {
            self.op(ide, Op::Stop);
            did = true;
        }
        if let Some(l) = self.reveal.take() {
            ui.code_reveal(ed, l);
        }
        if did {
            ui.repass();
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        self.tb = id;
        self.index = Some((id.wrapping_sub(ide.config().id + ID_PANEL0 + 0xC0) / 0x100) as usize);
        let paused = self.paused(ide).is_some();
        let running = Debugger::running(ide);
        let mut op = None;
        if Debugger::tool(ui, id, IC_PLAY, t!("Fortsetzen"), (VK_F5, 0), paused) {
            op = Some(Op::Continue);
        }
        if Debugger::tool(ui, id + 1, IC_PAUSE, t!("Anhalten"), (VK_F9, MOD_CTRL), running && !paused) {
            op = Some(Op::Pause);
        }
        if Debugger::tool(ui, id + 2, IC_DOWN, t!("Einzelschritt"), (VK_F11, 0), paused) {
            op = Some(Op::Step(Step::Into));
        }
        if Debugger::tool(ui, id + 3, IC_FORWARD, t!("Prozedurschritt"), (VK_F10, 0), paused) {
            op = Some(Op::Step(Step::Over));
        }
        if Debugger::tool(ui, id + 4, IC_UP, t!("Ausführen bis Rücksprung"), (VK_F11, MOD_SHIFT), paused) {
            op = Some(Op::Step(Step::Out));
        }
        if let Some(o) = op {
            self.op(ide, o);
            ui.repass();
        }
        self.cond_flyout(ui, id, ide);
    }

    fn view(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        let paused = self.paused(ide);
        ui.next_size(-1, 0);
        ui.text(TS_BODY | TX_WRAP, &self.head(ide, paused.as_ref()));
        // the lists and the tree take ids id + 1 + row: hashed ones, apart from the range
        ui.id_push(id);
        let (stack, vars, watch, bps) = (ui.id("stack"), ui.id("vars"), ui.id("watch"), ui.id("bps"));
        ui.id_pop();
        ui.text(TS_CAPTION | TX_SECONDARY, t!("Aufrufliste"));
        let frames = self.frames(ide);
        if frames.is_empty() {
            ui.next_size(-1, 0);
            ui.text(TS_CAPTION | TX_TERTIARY | TX_WRAP, t!("Nur während ein Skript angehalten ist."));
        } else {
            if self.frame >= frames.len() {
                self.frame = 0;
            }
            let mut sel = self.frame as i32;
            ui.next_size(-1, 22 * frames.len().clamp(2, 5) as i32 + 4);
            let (first, end) = ui.list_begin(stack, &mut sel, frames.len() as i32, 22);
            for i in first..end {
                ui.list_item(i, &frame_text(&frames[i as usize]));
            }
            let (ev, s) = ui.list_end(&mut sel);
            if ev & (EV_ACT | EV_DOUBLE) != 0 && s >= 0 {
                self.select_frame(ide, s as usize);
                ui.repass();
            }
        }
        let names = [t!("Variablen"), t!("Überwachen"), t!("Haltepunkte")];
        ui.tabs(id + 1, &mut self.tab, &names);
        ui.next_size(-1, -1);
        ui.box_begin(0, BOX_V, 4);
        match self.tab {
            0 => self.vars_view(ui, vars, ide, paused.is_some()),
            1 => self.watch_view(ui, id, watch, ide),
            _ => self.bps_view(ui, id, bps, ide),
        }
        ui.box_end();
    }
}
