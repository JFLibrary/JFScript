// ide -- the crate jfscript-ide: JFScript's tools inside a JFLib app (stage S4 of
// docs/RICHTUNG.md, G5.1, G5.2, G5.5, G8.1): the runner of the app's script sets with fuel per
// call and per frame, the frame of rights of each set (plat::policy::on_behalf), the console,
// the editor with the language services.  Built only from JFLib's general widgets
// (ui.code_editor with CodeAssist, ui.terminal, buttons, info bars); JFLib has nothing of it.
// The panels (debugger, catalogue, the window "Skripte" with the trust bar) plug in through the
// Panel trait.  The architecture, the panels and the app's side: docs/IDE.md.
//
//   Ide::new(api, cfg, script) -> Ide   the app's description (script::Api), its Config (ids,
//                                  timer, budget, PERMISSIONS, the user's scripts folder) and the
//                                  user's script for the editor; the user's set exists at once
//                                  (empty), so the console works before the first run
//   ide.frame_begin(ui)            every App::frame first: the UI language (texts::sync, also
//                                  script::set_language), the runner's timer armed when it has
//                                  work
//   ide.command(ui, id, arg, &mut host) -> bool   in App::command: the runner's timer
//                                  (UIC_TIMER, Config::timer) is a tick (Runner::tick with the
//                                  app's host), its lines go to the console
//   ide.toolbar(ui) / questions_bar(ui) / editor_pane(ui) / console_pane(ui) / panels_pane(ui)
//                                  the parts, placed where the app wants them; view(ui) is
//                                  editor, panels and console in a split
//   ide.run_user() / stop_user()   Ausführen / Stopp of the user's script (the editor's text)
//   ide.open_document(doc, name, scripts) -> SetId / close_document(doc) / document_set(doc)
//                                  a document's scripts: a set that is off (G5.2) until the trust
//                                  bar (trust.rs) or the window "Skripte" enables it
//   ide.emit(ty, id, event, args)  an event of the app's object model to the scripts' listeners
//   ide.add_panel(Box<dyn Panel>)  a tool of the app's own besides standard_panels
//   ide.runner / editor / console  the parts themselves (runner.rs, editor.rs, console.rs)
//
// A new VM of a set (Runner::take_built) reaches every panel's set_built before it runs, also one
// a panel built in its own hook: deliver_built after the hooks, at the latest at the next tick.
//
// Modules: runner (sets, invocations, budget, events, timers, await, questions), host (timer.*,
// import, the app's host around them), rights (the frame of rights of a set), console, editor,
// ask (the questions' bar), texts (de / en, locales/ide.tsv); the panels debugger, catalogue,
// scripts (the window "Skripte") and trust (the trust bar and its store).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[macro_use]
pub mod texts;
pub mod ask;
pub mod console;
pub mod editor;
pub mod host;
pub mod rights;
pub mod runner;

// the panels (docs/IDE.md "Panels"): the debugger view and the object catalogue, the window
// "Skripte" and the trust bar
pub mod catalogue;
pub mod debugger;
pub mod scripts;
pub mod trust;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use script::{Api, Host};
use ui::*;

pub use console::Console;
pub use editor::Editor;
pub use host::Loader;
pub use rights::{Frame, Question};
pub use runner::{Arg, Budget, Cause, Line, LineKind, Runner, Script, ScriptSet, SetId, SetKind, SetState, TickStats};

/// the widget ids the Ide takes from Config::id on
pub const IDS: u32 = 0x1000;
/// the editor: Config::id + ID_EDITOR .. + 15
pub const ID_EDITOR: u32 = 0x000;
/// the console: + ID_CONSOLE .. + 7 (the input line + ID_CONSOLE + 1)
pub const ID_CONSOLE: u32 = 0x020;
/// the tool bar: Ausführen + 0x30, Stopp + 0x31
pub const ID_TOOLBAR: u32 = 0x030;
/// the questions' bar: + 0x40 .. + 0x48
pub const ID_ASK: u32 = 0x040;
/// the panels' tabs
pub const ID_PANELS: u32 = 0x050;
/// the split of the default view
pub const ID_SPLIT: u32 = 0x060;
/// panel k gets + ID_PANEL0 + 0x100 k .. + 0xFF: its view from + 0, its bar from + 0x80, its
/// tool bar buttons from + 0xC0
pub const ID_PANEL0: u32 = 0x100;
/// ms between two ticks while the runner has work (one frame)
pub const FRAME_MS: u32 = 16;

/// what the app tells the Ide
#[derive(Clone, Debug)]
pub struct Config {
    /// the first of IDS widget ids
    pub id: u32,
    /// the id of the ui timer the runner ticks with (UIC_TIMER)
    pub timer: u32,
    pub budget: Budget,
    /// the app's PERMISSIONS (None: it has none; everything is allowed to the app and its user's
    /// scripts, a document's still get nothing)
    pub manifest: Option<String>,
    /// the user's scripts folder (import reads there; readable in the user's frame)
    pub user_dir: String,
}

/// a tool of the IDE (the debugger, the catalogue, the window "Skripte"); every method gets the
/// Ide (without its panels)
pub trait Panel {
    /// the name of its tab, in the UI language
    fn title(&self) -> String;
    /// its view in the place it gets (ids id .. id + 0x7F of the panel's range)
    fn view(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide);
    /// a bar the app shows above its document (the trust bar); ids id .. id + 0x3F (id is the
    /// panel's range + 0x80); nothing by default
    fn bar(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        let _ = (ui, id, ide);
    }
    /// after every tick (the lines are in the console already): a pause to show, say
    fn ticked(&mut self, ide: &mut Ide) {
        let _ = ide;
    }
    /// a document's scripts came (open_document): they are off; the trust store may enable them
    fn document_opened(&mut self, ide: &mut Ide, set: SetId) {
        let _ = (ide, set);
    }
    /// a set has a new VM (run_user, open_document, runner.replace from a panel) before anything
    /// of it ran: breakpoints go into it here
    fn set_built(&mut self, ide: &mut Ide, set: SetId) {
        let _ = (ide, set);
    }
    /// every frame, from Ide::frame_begin: shortcuts (ui.key ..: F9, F10, a key bound to a script)
    fn keys(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let _ = (ui, ide);
    }
    /// buttons after Ausführen and Stopp in Ide::toolbar (the debugger's steps, a button bound to a
    /// script); ids id .. id + 0x3F of the panel's range
    fn toolbar(&mut self, ui: &mut Ui, id: u32, ide: &mut Ide) {
        let _ = (ui, id, ide);
    }
}

/// the panels every app gets (docs/IDE.md "Panels")
fn standard_panels() -> Vec<Box<dyn Panel>> {
    let p: [Box<dyn Panel>; 3] = [Box::new(debugger::Debugger::new()), Box::new(catalogue::Catalogue::new()), Box::new(scripts::ScriptsPanel::new())];
    p.into()
}

/// the tools together (see the module comment)
pub struct Ide {
    pub runner: Runner,
    pub editor: Editor,
    pub console: Console,
    /// the user's set
    pub user: SetId,
    cfg: Config,
    panels: Vec<Box<dyn Panel>>,
    /// how deep each_panel runs (the panels are out while it is above 0)
    panel_depth: u32,
    panel: i32,
    /// documents and their sets
    docs: Vec<(u64, SetId)>,
    /// the deadline the timer is armed for (the Ide's clock), None: not armed
    armed: Option<u64>,
    /// the Ide's clock in ms (ui.now() widened) and the ui.now() it was taken at
    clock: u64,
    ui_now: Option<u32>,
}

impl Ide {
    /// see the module comment; script: the user's script in the editor (its name, its text)
    pub fn new(api: Api, cfg: Config, script: Script) -> Ide {
        // (the user's set is named in the UI language)
        texts::sync();
        let mut runner = Runner::new(api, cfg.budget, cfg.manifest.as_deref());
        let user = runner.add_set(SetKind::User, t!("Skripte des Anwenders"), Vec::new(), Loader::Folder(cfg.user_dir.clone()));
        let mut console = Console::new();
        console.set = Some(user);
        let mut editor = Editor::new(&script.name, &script.text);
        editor.modules = cfg.user_dir.clone();
        Ide {
            runner,
            editor,
            console,
            user,
            cfg,
            panels: standard_panels(),
            panel_depth: 0,
            panel: 0,
            docs: Vec::new(),
            armed: None,
            clock: 0,
            ui_now: None,
        }
    }

    /// the Config
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// add a tool (see Panel)
    pub fn add_panel(&mut self, p: Box<dyn Panel>) {
        self.panels.push(p);
    }

    /// the panels' count
    pub fn panel_count(&self) -> usize {
        self.panels.len()
    }

    // f with every panel and the Ide without them; afterwards (outside any panel) the sets that
    // got a new VM meanwhile are told to every panel (deliver_built)
    fn each_panel(&mut self, mut f: impl FnMut(&mut dyn Panel, &mut Ide)) {
        let mut ps = core::mem::take(&mut self.panels);
        self.panel_depth += 1;
        for p in ps.iter_mut() {
            f(p.as_mut(), self);
        }
        self.panel_depth -= 1;
        ps.append(&mut self.panels);
        self.panels = ps;
        self.deliver_built();
    }

    // Panel::set_built for every set that got a new VM (Runner::take_built) -- also for one a
    // panel built in its own hook (the window "Skripte"), where the panels are out: then later,
    // when the outermost each_panel is done; always before the next tick runs anything
    fn deliver_built(&mut self) {
        if self.panel_depth > 0 {
            return;
        }
        loop {
            let built = self.runner.take_built();
            if built.is_empty() {
                break;
            }
            for set in built {
                if self.runner.set(set).is_some() {
                    self.each_panel(|p, ide| p.set_built(ide, set));
                }
            }
        }
    }

    // a panel being outside its hooks (panels_pane takes the chosen one out by hand)
    fn with_panel_out<R>(&mut self, f: impl FnOnce(&mut Ide) -> R) -> R {
        self.panel_depth += 1;
        let r = f(self);
        self.panel_depth -= 1;
        r
    }

    // ---- the clock and the timer

    fn now(&mut self, ui: &Ui) -> u64 {
        let n = ui.now();
        if let Some(prev) = self.ui_now {
            self.clock += n.wrapping_sub(prev) as u64;
        }
        self.ui_now = Some(n);
        self.clock
    }

    // the timer for the next tick: one frame after a tick while there is work (at once when work
    // came between ticks), else the next timer's time
    fn arm(&mut self, ui: &mut Ui, after_tick: bool) {
        let now = self.now(ui);
        let frame = FRAME_MS as u64;
        let want = if self.runner.has_work() {
            match self.armed {
                _ if after_tick => now + frame,
                Some(a) if a <= now + frame => return,
                _ => now,
            }
        } else {
            match self.runner.next_due() {
                Some(d) => d.max(now),
                None => return,
            }
        };
        if self.armed.is_some_and(|a| a <= want) {
            return;
        }
        ui.timer(self.cfg.timer, (want - now).min(u32::MAX as u64) as u32);
        self.armed = Some(want);
    }

    /// every App::frame first (see the module comment)
    pub fn frame_begin(&mut self, ui: &mut Ui) {
        texts::sync();
        self.each_panel(|p, ide| p.keys(ui, ide));
        self.arm(ui, false);
    }

    /// App::command: the runner's tick -> true when it was the Ide's
    pub fn command(&mut self, ui: &mut Ui, id: u32, arg: u32, host: &mut dyn Host) -> bool {
        if id != UIC_TIMER || arg != self.cfg.timer {
            return false;
        }
        self.armed = None;
        let now = self.now(ui);
        self.tick(now, host);
        self.arm(ui, true);
        true
    }

    /// one tick at now (ms) without the UI (Ide::command does this; tests call it directly):
    /// the runner's frame, its lines to the console, the panels told
    pub fn tick(&mut self, now: u64, host: &mut dyn Host) -> TickStats {
        self.deliver_built();
        let st = self.runner.tick(now, host);
        self.flush();
        self.each_panel(|p, ide| p.ticked(ide));
        st
    }

    /// the runner's lines to the console (a document's with its name in front); a run-time error
    /// of the user's script also into the editor
    pub fn flush(&mut self) {
        for l in self.runner.take_lines() {
            let prefix = match self.runner.set(l.set) {
                Some(s) if l.set != self.user => alloc::format!("[{}] ", s.name()),
                _ => String::new(),
            };
            if l.set == self.user && l.kind == LineKind::Error {
                if let Some((line, col, msg)) = position_of(&l.text, &self.editor.name) {
                    self.editor.show_error(line, col, &msg);
                }
            }
            self.console.write(&l, &prefix);
        }
    }

    // ---- the user's script and the documents

    /// Ausführen: the editor's script as the user's set, anew
    pub fn run_user(&mut self) -> SetId {
        let s = Script::new(&self.editor.name, &self.editor.text());
        self.runner.replace(self.user, alloc::vec![s]);
        self.console.note(&tf!("{} läuft", self.editor.name));
        self.deliver_built();
        self.user
    }

    /// Stopp: what the user's scripts run and wait for ends
    pub fn stop_user(&mut self) {
        self.runner.stop(self.user);
        self.flush();
    }

    /// a document's scripts (see the module comment); a second call for the same document
    /// replaces its set
    pub fn open_document(&mut self, doc: u64, name: &str, scripts: Vec<Script>) -> SetId {
        self.close_document(doc);
        let loader = Loader::Scripts(scripts.iter().map(|s| (s.name.clone(), s.text.clone())).collect());
        let set = self.runner.add_set(SetKind::Document(doc), name, scripts, loader);
        self.docs.push((doc, set));
        self.flush();
        self.deliver_built();
        self.each_panel(|p, ide| p.document_opened(ide, set));
        set
    }

    /// the document is gone: its scripts too
    pub fn close_document(&mut self, doc: u64) {
        if let Some(k) = self.docs.iter().position(|d| d.0 == doc) {
            let (_, set) = self.docs.remove(k);
            self.runner.remove_set(set);
            if self.console.set == Some(set) {
                self.console.set = Some(self.user);
            }
        }
    }

    /// the set of a document's scripts
    pub fn document_set(&self, doc: u64) -> Option<SetId> {
        self.docs.iter().find(|d| d.0 == doc).map(|d| d.1)
    }

    /// an event of the app's object model (Runner::emit)
    pub fn emit(&mut self, ty: &'static str, id: u64, event: &str, args: &[Arg]) -> usize {
        self.runner.emit(ty, id, event, args)
    }

    // ---- the parts

    /// a short word for a set's state
    pub fn state_text(st: SetState) -> &'static str {
        match st {
            SetState::Off => t!("aus"),
            SetState::Broken => t!("lässt sich nicht übersetzen"),
            SetState::Idle => t!("bereit"),
            SetState::Running => t!("läuft"),
            SetState::Waiting => t!("wartet"),
            SetState::Paused => t!("angehalten"),
        }
    }

    /// Ausführen, Stopp and the state of the user's scripts with the last frame's fuel
    pub fn toolbar(&mut self, ui: &mut Ui) {
        let id = self.cfg.id + ID_TOOLBAR;
        ui.box_begin(0, BOX_H | BOX_XCENTER, 8);
        ui.next_flags(ST_NOFOCUS);
        if ui.accent_button(id, t!("Ausführen")) & EV_ACT != 0 {
            self.run_user();
            ui.repass();
        }
        let st = self.runner.state(self.user).unwrap_or(SetState::Idle);
        let running = matches!(st, SetState::Running | SetState::Waiting | SetState::Paused);
        if !running {
            ui.disabled_push();
        }
        ui.next_flags(ST_NOFOCUS);
        if ui.button(id + 1, t!("Stopp")) & EV_ACT != 0 {
            self.stop_user();
            ui.repass();
        }
        if !running {
            ui.disabled_pop();
        }
        let base = self.cfg.id + ID_PANEL0;
        let mut k = 0u32;
        self.each_panel(|p, ide| {
            p.toolbar(ui, base + 0x100 * k + 0xC0, ide);
            k += 1;
        });
        ui.text(TS_BODY, &tf!("Skript: {}", Ide::state_text(st)));
        let t = self.runner.last_tick();
        ui.text(TS_CAPTION | TX_SECONDARY, &tf!("Bild {}: {} von {} Brennstoff", t.tick, t.counted, self.runner.budget().frame_fuel));
        ui.box_end();
    }

    /// the oldest open question of a document's scripts (ask.rs) -> true when one is shown
    pub fn questions_bar(&mut self, ui: &mut Ui) -> bool {
        ask::bar(ui, self.cfg.id + ID_ASK, &mut self.runner)
    }

    /// the panels' bars (the trust bar of wave 2), above the app's document
    pub fn bars(&mut self, ui: &mut Ui) {
        let base = self.cfg.id + ID_PANEL0;
        let mut k = 0u32;
        self.each_panel(|p, ide| {
            p.bar(ui, base + 0x100 * k + 0x80, ide);
            k += 1;
        });
    }

    /// the editor, filling the place it gets
    pub fn editor_pane(&mut self, ui: &mut Ui) -> u32 {
        ui.next_size(-1, -1);
        self.editor.view(ui, self.cfg.id + ID_EDITOR, self.runner.api(), 0)
    }

    /// the console, filling the place it gets
    pub fn console_pane(&mut self, ui: &mut Ui) {
        ui.next_size(-1, -1);
        self.console.view(ui, self.cfg.id + ID_CONSOLE, &mut self.runner);
    }

    /// the panels' tabs and the chosen one (nothing without panels)
    pub fn panels_pane(&mut self, ui: &mut Ui) {
        if self.panels.is_empty() {
            return;
        }
        let titles: Vec<String> = self.panels.iter().map(|p| p.title()).collect();
        let names: Vec<&str> = titles.iter().map(|s| s.as_str()).collect();
        ui.tabs(self.cfg.id + ID_PANELS, &mut self.panel, &names);
        let k = self.panel.clamp(0, self.panels.len() as i32 - 1) as usize;
        let id = self.cfg.id + ID_PANEL0 + 0x100 * k as u32;
        let mut ps = core::mem::take(&mut self.panels);
        ui.next_size(-1, -1);
        ui.box_begin(0, BOX_V, 4);
        self.with_panel_out(|ide| ps[k].view(ui, id, ide));
        ui.box_end();
        ps.append(&mut self.panels);
        self.panels = ps;
        self.deliver_built();
    }

    /// the default arrangement: the questions' bar, the tool bar, then the editor over the
    /// console (and the panels beside the editor when there are any)
    pub fn view(&mut self, ui: &mut Ui, split: &mut i32) {
        self.questions_bar(ui);
        self.bars(ui);
        self.toolbar(ui);
        ui.next_size(-1, -1);
        ui.split_begin(self.cfg.id + ID_SPLIT, *split, true);
        if self.panels.is_empty() {
            self.editor_pane(ui);
        } else {
            ui.next_size(-1, -1);
            ui.box_begin(0, BOX_H, 8);
            ui.next_size(-1, -1);
            ui.box_begin(0, BOX_V, 0);
            self.editor_pane(ui);
            ui.box_end();
            ui.next_size(320, -1);
            ui.box_begin(0, BOX_V, 4);
            self.panels_pane(ui);
            ui.box_end();
            ui.box_end();
        }
        ui.split_next();
        self.console_pane(ui);
        ui.split_end(split);
    }
}

/// "main.jfs:3:5: Fehler: msg ..." -> (3, 5, msg) when the line names this file
fn position_of(text: &str, file: &str) -> Option<(usize, usize, String)> {
    let rest = text.strip_prefix(file)?.strip_prefix(':')?;
    let mut parts = rest.splitn(3, ':');
    let line = parts.next()?.trim().parse::<usize>().ok()?;
    let col = parts.next()?.trim().parse::<usize>().ok()?;
    let msg = parts.next()?.lines().next()?.trim();
    let msg = msg.split_once(": ").map_or(msg, |(_, m)| m);
    Some((line, col, String::from(msg)))
}
