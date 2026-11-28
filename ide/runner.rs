// runner -- the script sets of an app and their invocations: fuel and limits per call, a fuel
// budget per UI frame, events and timers as invocations, await, the frame of rights of each set
// (G5.1, G5.5 of docs/RICHTUNG.md)
//
//   Runner::new(api, budget, app_manifest)   the app's description (script::Api; the runner adds
//                              its timer namespace: host::library) and PERMISSIONS (None: the app
//                              has none)
//   add_set(kind, name, scripts, loader) -> SetId   a script set: the user's scripts
//                              (SetKind::User: on at once) or a document's (SetKind::Document: off
//                              until enable, G5.2).  One VM per set, tagged with the SetId
//                              (Vm::set_origin: the app's host reads cx.origin()); the first
//                              script is the program (compile_api with the description), the others
//                              follow through add_script, each an invocation.  A script that does
//                              not compile leaves the set without a VM (errors())
//   replace(set, scripts)      the same set anew (Ausführen): a new VM, the frame and its granted
//                              rules stay;  remove_set(set)
//   enable(set, on)            a document's scripts run (on) or are off: nothing of them runs
//                              while off, their main code waits until the first enable
//   stop(set)                  ends what runs: the pending invocation, the queue, the timers, the
//                              invocations that wait in await; the set is off until enable or
//                              replace (Stopp)
//   call(set, name, args)      queue a call of a global function of the set (a button, a shortcut)
//   emit(ty, id, event, args)  an event of the app's object (ty, id): every listener of every set
//                              that is on and holds the object becomes an invocation; bubbling is
//                              the app's (it emits for the parent next)
//   console_line(set, line)    a console's input in the set's context: an expression's value comes
//                              back as a Result line (each line `let __konsole = (line)`, one
//                              variable for all), a statement runs as a further script of the
//                              set (Vm::add_script: its top-level names stay for later lines; a
//                              VM takes 65 535 of them, apart from its modules); the
//                              user's set takes lines also after stop (they run, nothing else
//                              does), a document's set that is off takes none
//   tick(now_ms, &mut host) -> TickStats   one UI frame: due timers, then slices of the sets
//                              with work, round robin, until Budget::frame_fuel is used; the rest
//                              waits for the next tick.  Every slice runs in the set's frame
//                              (rights.rs: plat::policy::on_behalf)
//   has_work() / next_due()    whether a tick has something to run now / when the next timer is due
//   take_lines() -> Vec<Line>  print output, warnings, errors, results and notes, oldest first
//   questions() / answer(id, allow)   a document's refused accesses (rights.rs) and the answer
//   sets() / set(id) / vm(id) / vm_mut(id) / state(id) / paused(id) / resume(id)   for the
//                              panels (the debugger of wave 2 steps through vm_mut and resume)
//
// Invocations of a set run one after the other: its main code, its further scripts, calls, timer
// and event handlers, console lines, each with Limits::fuel of its own (for each stretch between
// two awaits) and the VM's other limits; one that is too long ends with ErrorKind::Fuel and a line
// that says so, the next one runs.  An invocation that waits in await lets the next one run; when
// its promise settles (Vm::resolve by the app, timer.sleep), it goes on before the queued ones
// (like JavaScript's microtasks).  A Status::Paused (a breakpoint of the debugger) holds the set
// until resume(); the other sets go on.
//
// The frame budget is per tick across all sets: each set with work gets an equal share in turn,
// what one does not use goes to the others; a slice counts at least Budget::slice_min (starting
// an invocation costs something even when the script does nothing), so a flood of tiny events
// cannot hang the frame either.  Splitting never changes what a script computes (the VM's
// guarantee): only when.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use script::{Api, Diagnostic, Error, ErrorKind, Host, Limits, Pause, Pin, Status, Value, Vm};

use crate::host::{self, Loader, SetHost, TimerKind, Timers};
use crate::rights::{rule_for, Frame, Question};

/// a script set's number: also its VM's origin tag (Vm::set_origin, cx.origin())
pub type SetId = u64;

/// fuel of one invocation (for each stretch between two awaits) by default
pub const CALL_FUEL: u64 = 10_000_000;
/// fuel of one UI frame across all sets by default (about 2.5 ms in a release build)
pub const FRAME_FUEL: u64 = 400_000;
/// what a slice counts at least
pub const SLICE_MIN: u64 = 1_000;
/// queued invocations of one set at most (more events are dropped, with a line)
pub const QUEUE_MAX: usize = 10_000;
/// lines kept until take_lines
pub const LINES_MAX: usize = 10_000;
/// the global a console expression's value lands in (every line's the same)
pub const CONSOLE_VAR: &str = "__konsole";

/// the runner's limits
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// the VM's limits of each set: Limits::fuel is the fuel of one invocation
    pub limits: Limits,
    /// fuel of one tick across all sets
    pub frame_fuel: u64,
    /// what a slice counts at least
    pub slice_min: u64,
    /// queued invocations of a set at most
    pub queue_max: usize,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget { limits: Limits { fuel: CALL_FUEL, ..Limits::default() }, frame_fuel: FRAME_FUEL, slice_min: SLICE_MIN, queue_max: QUEUE_MAX }
    }
}

/// whose scripts a set holds
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetKind {
    /// the user's own scripts: the app's PERMISSIONS as their bound, on at once
    User,
    /// the scripts of a document (the app's number for it): no rights of their own, off until
    /// enable (G5.2)
    Document(u64),
}

/// a script of a set: its name (a file name; errors and import use it) and its text
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Script {
    pub name: String,
    pub text: String,
}

impl Script {
    pub fn new(name: &str, text: &str) -> Script {
        Script { name: String::from(name), text: String::from(text) }
    }
}

/// SHA-256 of scripts in their order, each its name and its text with their lengths in front:
/// the same scripts give the same hash, any change another (G5.2: a document's scripts are trusted
/// by this hash, and a changed script asks again)
pub fn scripts_hash(scripts: &[Script]) -> [u8; 32] {
    let mut h = crypto::Sha256::new();
    for s in scripts {
        for part in [s.name.as_bytes(), s.text.as_bytes()] {
            h.update(&(part.len() as u64).to_le_bytes());
            h.update(part);
        }
    }
    h.finalize()
}

/// what a line of take_lines is
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// print output
    Out,
    /// a warning (Cx::warn, the language services' on a module)
    Warn,
    /// an error that ended an invocation, a script that does not compile
    Error,
    /// the value of a console expression
    Result,
    /// a note of the runner (a refusal, a question, an answer)
    Info,
}

/// a line for the console
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub set: SetId,
    pub kind: LineKind,
    pub text: String,
}

/// an argument of emit or call, made in each set's VM
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// a host object (Cx::new_object)
    Object(&'static str, u64),
}

/// what started an invocation
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    /// the program's top-level code
    Main,
    /// a further script of the set (its name)
    Script(String),
    /// call(set, name, ..)
    Call(String),
    /// a timer (its id)
    Timer(u64),
    /// a listener of this event
    Event(String),
    /// the console's line n
    Console(u32),
}

/// a set's state for the UI
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetState {
    /// off (a document's scripts before enable, after stop)
    Off,
    /// does not compile
    Broken,
    /// nothing runs or waits
    Idle,
    /// an invocation runs (over several ticks) or is queued
    Running,
    /// nothing runs, but invocations wait in await or timers are set
    Waiting,
    /// the debugger stopped it
    Paused,
}

/// what the last tick did
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickStats {
    /// ticks so far
    pub tick: u64,
    /// fuel the slices used
    pub fuel: u64,
    /// fuel counted against the frame budget (with slice_min)
    pub counted: u64,
    pub slices: u32,
    /// invocations started
    pub started: u32,
    /// invocations that ended (done or error)
    pub ended: u32,
    /// work is left for the next tick
    pub busy: bool,
}

enum Start {
    Script { name: String, src: String },
    Call { name: String, args: Vec<Pin> },
    Value { f: Pin, args: Vec<Pin> },
}

struct Pending {
    start: Start,
    cause: Cause,
    /// a console expression: the global its value lands in, and the length of the text put
    /// before the line (for the columns of its errors)
    var: Option<(String, u32)>,
}

#[derive(Clone)]
struct Active {
    cause: Cause,
    var: Option<(String, u32)>,
}

/// a script set (see the module comment)
pub struct ScriptSet {
    id: SetId,
    kind: SetKind,
    name: String,
    scripts: Vec<Script>,
    loader: Loader,
    vm: Option<Vm>,
    errors: Vec<Diagnostic>,
    enabled: bool,
    active: Option<Active>,
    paused: Option<Pause>,
    queue: VecDeque<Pending>,
    /// invocations that wait in await: their promise (pinned) and what they are
    waiting: Vec<(Pin, u64, Active)>,
    timers: Timers,
    frame: Frame,
    console_n: u32,
    /// invocations that ended, and with an error
    pub done: u64,
    pub failed: u64,
    /// fuel of all its invocations
    pub fuel: u64,
}

impl ScriptSet {
    pub fn id(&self) -> SetId {
        self.id
    }
    pub fn kind(&self) -> SetKind {
        self.kind
    }
    /// the name the user knows ("Skripte des Anwenders", "Zeichnung.board")
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn scripts(&self) -> &[Script] {
        &self.scripts
    }
    /// scripts_hash of its scripts
    pub fn hash(&self) -> [u8; 32] {
        scripts_hash(&self.scripts)
    }
    /// the compile errors of its scripts (empty when it has a VM)
    pub fn errors(&self) -> &[Diagnostic] {
        &self.errors
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    /// the frame of rights it runs in
    pub fn frame(&self) -> &Frame {
        &self.frame
    }
    pub fn vm(&self) -> Option<&Vm> {
        self.vm.as_ref()
    }
    /// the cause of the invocation that runs now (or is pending), if any
    pub fn running(&self) -> Option<&Cause> {
        self.active.as_ref().map(|a| &a.cause)
    }
    /// invocations waiting in await
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }
    /// invocations queued
    pub fn queued(&self) -> usize {
        self.queue.len()
    }
    /// timers set (with sleeps)
    pub fn timers(&self) -> usize {
        self.timers.list.len()
    }

    /// the state for the UI
    pub fn state(&self) -> SetState {
        let Some(vm) = &self.vm else { return SetState::Broken };
        if !self.enabled {
            SetState::Off
        } else if self.paused.is_some() {
            SetState::Paused
        } else if self.active.is_some() || !self.queue.is_empty() || vm.ready() > 0 {
            SetState::Running
        } else if !self.waiting.is_empty() || !self.timers.list.is_empty() {
            SetState::Waiting
        } else {
            SetState::Idle
        }
    }

    fn has_work(&self) -> bool {
        self.may_run() && self.paused.is_none() && self.vm.as_ref().is_some_and(|vm| self.active.is_some() || vm.ready() > 0 || !self.queue.is_empty())
    }

    // on, or the user's set after stop while a console line runs or is next (the user's own
    // input; nothing else of an off set runs, and a document's set that is off takes no lines)
    fn may_run(&self) -> bool {
        let console = |c: &Cause| matches!(c, Cause::Console(_));
        self.enabled
            || (self.kind == SetKind::User
                && match &self.active {
                    Some(a) => console(&a.cause),
                    None => self.queue.front().is_some_and(|p| console(&p.cause)),
                })
    }

    // drop every queued invocation (its pins), the timers, the waiting invocations
    fn clear(&mut self) {
        let Some(vm) = self.vm.as_mut() else {
            self.queue.clear();
            self.waiting.clear();
            return;
        };
        for p in self.queue.drain(..) {
            match p.start {
                Start::Call { args, .. } => args.into_iter().for_each(|a| vm.unpin(a)),
                Start::Value { f, args } => {
                    vm.unpin(f);
                    args.into_iter().for_each(|a| vm.unpin(a));
                }
                _ => {}
            }
        }
        for (pin, _, _) in self.waiting.drain(..) {
            let p = vm.pinned(pin);
            vm.cancel_waiting(p);
            vm.unpin(pin);
        }
        self.timers.clear(vm);
    }
}

/// the script sets of an app (see the module comment)
pub struct Runner {
    sets: Vec<ScriptSet>,
    api: Api,
    /// values every new VM gets under a host name (set_global)
    globals: Vec<(String, Arg)>,
    manifest: Option<String>,
    budget: Budget,
    next_id: SetId,
    now: u64,
    rr: usize,
    lines: VecDeque<Line>,
    questions: Vec<Question>,
    next_q: u32,
    last: TickStats,
    /// the sets that got a new VM since take_built (Ide tells its panels: Panel::set_built)
    built: Vec<SetId>,
}

impl Runner {
    /// the runner of an app: its description (the runner adds timer.*), its limits, its
    /// PERMISSIONS (the text; None when it has none)
    pub fn new(api: Api, budget: Budget, app_manifest: Option<&str>) -> Runner {
        Runner {
            sets: Vec::new(),
            api: host::library(api),
            globals: Vec::new(),
            manifest: app_manifest.map(String::from),
            budget,
            next_id: 1,
            now: 0,
            rr: 0,
            lines: VecDeque::new(),
            questions: Vec::new(),
            next_q: 1,
            last: TickStats::default(),
            built: Vec::new(),
        }
    }

    /// the sets that got a new VM (add_set, replace) since the last call, oldest first; nothing
    /// of them has run yet, since only tick runs
    pub fn take_built(&mut self) -> Vec<SetId> {
        core::mem::take(&mut self.built)
    }

    /// the description scripts are compiled with (the app's and timer.*)
    pub fn api(&self) -> &Api {
        &self.api
    }

    /// a new description (the UI language changed): for the editor, the console and the sets
    /// made or replaced from now on
    pub fn set_api(&mut self, api: Api) {
        self.api = host::library(api);
    }

    /// a value every set's VM gets under a name of the description (`board`: the app's object
    /// model), made in each VM as it is made; the sets there now get it too
    pub fn set_global(&mut self, name: &str, v: Arg) {
        self.globals.retain(|g| g.0 != name);
        self.globals.push((String::from(name), v.clone()));
        for s in self.sets.iter_mut() {
            if let Some(vm) = s.vm.as_mut() {
                give(vm, name, &v);
            }
        }
    }

    /// the limits
    pub fn budget(&self) -> Budget {
        self.budget
    }

    /// change the limits (frame_fuel and slice_min at once, the VM's for sets made later)
    pub fn set_budget(&mut self, b: Budget) {
        self.budget = b;
    }

    /// what the last tick did
    pub fn last_tick(&self) -> TickStats {
        self.last
    }

    /// the clock of the last tick (ms)
    pub fn now(&self) -> u64 {
        self.now
    }

    // ---- sets

    /// a new set (see the module comment) -> its id
    pub fn add_set(&mut self, kind: SetKind, name: &str, scripts: Vec<Script>, loader: Loader) -> SetId {
        let id = self.next_id;
        self.next_id += 1;
        // the frame's name is unique per set: plat's refusals are told apart by it
        let frame = match kind {
            SetKind::User => {
                let dir = match &loader {
                    Loader::Folder(d) => d.as_str(),
                    _ => "",
                };
                Frame::user(&format!("{} #{}", name, id), self.manifest.as_deref(), dir)
            }
            SetKind::Document(_) => Frame::document(&format!("{} #{}", name, id)),
        };
        let mut set = ScriptSet {
            id,
            kind,
            name: String::from(name),
            scripts: Vec::new(),
            loader,
            vm: None,
            errors: Vec::new(),
            enabled: kind == SetKind::User,
            active: None,
            paused: None,
            queue: VecDeque::new(),
            waiting: Vec::new(),
            timers: Timers::default(),
            frame,
            console_n: 0,
            done: 0,
            failed: 0,
            fuel: 0,
        };
        self.build(&mut set, scripts);
        self.sets.push(set);
        id
    }

    // a new VM of the set's scripts (the program, then the others queued)
    fn build(&mut self, set: &mut ScriptSet, scripts: Vec<Script>) {
        if !self.built.contains(&set.id) {
            self.built.push(set.id);
        }
        set.scripts = scripts;
        set.errors.clear();
        set.vm = None;
        set.active = None;
        set.paused = None;
        let Some(first) = set.scripts.first() else {
            // no script: an empty program (a console without a script still has a context)
            let p = script::compile_api(&set.name, "", &self.api).map(|c| c.program).ok();
            if let Some(p) = p {
                let mut vm = Vm::new(&p, self.budget.limits);
                vm.set_origin(set.id);
                for (n, a) in &self.globals {
                    give(&mut vm, n, a);
                }
                set.vm = Some(vm);
                set.active = Some(Active { cause: Cause::Main, var: None });
            }
            return;
        };
        match script::compile_api(&first.name, &first.text, &self.api) {
            Ok(c) => {
                for w in &c.warnings {
                    self.line(set.id, LineKind::Warn, format!("{}:{}:{}: {}", w.file, w.line, w.col, w.msg));
                }
                let mut vm = Vm::new(&c.program, self.budget.limits);
                vm.set_origin(set.id);
                for (n, a) in &self.globals {
                    give(&mut vm, n, a);
                }
                set.vm = Some(vm);
                set.active = Some(Active { cause: Cause::Main, var: None });
                for s in set.scripts.iter().skip(1) {
                    set.queue.push_back(Pending { start: Start::Script { name: s.name.clone(), src: s.text.clone() }, cause: Cause::Script(s.name.clone()), var: None });
                }
            }
            Err(d) => {
                for x in d.iter().take(10) {
                    self.line(set.id, LineKind::Error, format!("{}:{}:{}: {}", x.file, x.line, x.col, x.msg));
                }
                set.errors = d;
            }
        }
    }

    /// the set anew from these scripts (see the module comment); a user's set is on afterwards
    pub fn replace(&mut self, id: SetId, scripts: Vec<Script>) -> bool {
        let Some(i) = self.index(id) else { return false };
        let mut set = self.sets.remove(i);
        set.clear();
        if let Some(vm) = set.vm.as_mut() {
            vm.cancel();
        }
        if set.kind == SetKind::User {
            set.enabled = true;
        }
        set.console_n = 0;
        self.questions.retain(|q| q.set != id);
        self.build(&mut set, scripts);
        self.sets.insert(i, set);
        true
    }

    /// forget a set (its VM, its questions)
    pub fn remove_set(&mut self, id: SetId) -> bool {
        let Some(i) = self.index(id) else { return false };
        let mut set = self.sets.remove(i);
        set.clear();
        self.questions.retain(|q| q.set != id);
        true
    }

    fn index(&self, id: SetId) -> Option<usize> {
        self.sets.iter().position(|s| s.id == id)
    }

    /// every set, in the order they were made
    pub fn sets(&self) -> &[ScriptSet] {
        &self.sets
    }

    pub fn set(&self, id: SetId) -> Option<&ScriptSet> {
        self.sets.iter().find(|s| s.id == id)
    }

    /// a set's VM (the panels read it: variables, the catalogue's values)
    pub fn vm(&self, id: SetId) -> Option<&Vm> {
        self.set(id).and_then(|s| s.vm.as_ref())
    }

    /// a set's VM to change between ticks: breakpoints, steps, resolve a promise the app made
    /// (the next tick wakes what waited for it)
    pub fn vm_mut(&mut self, id: SetId) -> Option<&mut Vm> {
        self.sets.iter_mut().find(|s| s.id == id).and_then(|s| s.vm.as_mut())
    }

    pub fn state(&self, id: SetId) -> Option<SetState> {
        self.set(id).map(|s| s.state())
    }

    /// the pause the debugger stopped a set in
    pub fn paused(&self, id: SetId) -> Option<&Pause> {
        self.set(id).and_then(|s| s.paused.as_ref())
    }

    /// go on after a pause (set a step on vm_mut first to step); the next tick runs it
    pub fn resume(&mut self, id: SetId) -> bool {
        match self.sets.iter_mut().find(|s| s.id == id) {
            Some(s) if s.paused.is_some() => {
                s.paused = None;
                true
            }
            _ => false,
        }
    }

    /// a set's scripts run (on) or not (off); off keeps its state (enable again goes on)
    pub fn enable(&mut self, id: SetId, on: bool) -> bool {
        match self.sets.iter_mut().find(|s| s.id == id) {
            Some(s) => {
                s.enabled = on;
                true
            }
            None => false,
        }
    }

    /// end what runs and waits in the set (see the module comment); it is off afterwards
    pub fn stop(&mut self, id: SetId) -> bool {
        let Some(s) = self.sets.iter_mut().find(|s| s.id == id) else { return false };
        let busy = s.active.is_some() || !s.queue.is_empty() || !s.waiting.is_empty() || !s.timers.list.is_empty();
        s.clear();
        if let Some(vm) = s.vm.as_mut() {
            vm.cancel();
        }
        s.active = None;
        s.paused = None;
        s.enabled = false;
        if busy {
            let n = s.name.clone();
            self.line(id, LineKind::Info, tf!("{}: angehalten", n));
        }
        true
    }

    // ---- invocations

    /// queue a call of the set's global function name with args
    pub fn call(&mut self, id: SetId, name: &str, args: &[Arg]) -> Result<(), String> {
        let qmax = self.budget.queue_max;
        let Some(s) = self.sets.iter_mut().find(|s| s.id == id) else { return Err(String::from(t!("Diese Skripte gibt es nicht"))) };
        let Some(vm) = s.vm.as_mut() else { return Err(String::from(t!("Die Skripte lassen sich nicht übersetzen"))) };
        if s.queue.len() >= qmax {
            return Err(String::from(t!("Zu viele Aufrufe warten")));
        }
        let args = make_args(vm, args).map_err(|e| e.msg)?;
        s.queue.push_back(Pending { start: Start::Call { name: String::from(name), args }, cause: Cause::Call(String::from(name)), var: None });
        Ok(())
    }

    /// an event of the app's object (ty, id) -> the listeners queued (see the module comment)
    pub fn emit(&mut self, ty: &'static str, id: u64, event: &str, args: &[Arg]) -> usize {
        let qmax = self.budget.queue_max;
        let mut queued = 0;
        let mut dropped = Vec::new();
        for s in self.sets.iter_mut().filter(|s| s.enabled) {
            let Some(vm) = s.vm.as_mut() else { continue };
            let Some(obj) = vm.find_object(ty, id) else { continue };
            let fs = vm.listeners(obj, event);
            for f in fs {
                if s.queue.len() >= qmax {
                    dropped.push(s.id);
                    break;
                }
                let Ok(a) = make_args(vm, args) else { continue };
                let f = vm.pin(f);
                s.queue.push_back(Pending { start: Start::Value { f, args: a }, cause: Cause::Event(String::from(event)), var: None });
                queued += 1;
            }
        }
        for set in dropped {
            self.line(set, LineKind::Warn, tf!("Zu viele Aufrufe warten: das Ereignis {} geht verloren", event));
        }
        queued
    }

    /// a console's line in the set's context (see the module comment) -> its number
    pub fn console_line(&mut self, id: SetId, line: &str) -> Result<u32, String> {
        let qmax = self.budget.queue_max;
        let Some(s) = self.sets.iter_mut().find(|s| s.id == id) else { return Err(String::from(t!("Diese Skripte gibt es nicht"))) };
        if s.vm.is_none() {
            return Err(String::from(t!("Die Skripte lassen sich nicht übersetzen")));
        }
        if !s.enabled && s.kind != SetKind::User {
            return Err(String::from(t!("Diese Skripte sind aus")));
        }
        if s.queue.len() >= qmax {
            return Err(String::from(t!("Zu viele Aufrufe warten")));
        }
        s.console_n += 1;
        let n = s.console_n;
        let name = tf!("Konsole {}", n);
        let (src, var) = if script::debug::check_expr(line).is_ok() {
            // (one variable for every line: a later script's let of the same name assigns it,
            // so the lines add no globals and keep only the last value alive)
            let head = format!("let {} = (", CONSOLE_VAR);
            let len = head.chars().count() as u32;
            (format!("{}{})", head, line), Some((String::from(CONSOLE_VAR), len)))
        } else {
            (String::from(line), None)
        };
        s.queue.push_back(Pending { start: Start::Script { name, src }, cause: Cause::Console(n), var });
        Ok(n)
    }

    /// whether a tick has something to run now
    pub fn has_work(&self) -> bool {
        self.sets.iter().any(|s| s.has_work())
    }

    /// when the next timer of a set that is on falls due (ms on the tick's clock)
    pub fn next_due(&self) -> Option<u64> {
        self.sets.iter().filter(|s| s.enabled && s.paused.is_none()).filter_map(|s| s.timers.next_due()).min()
    }

    /// one UI frame (see the module comment)
    pub fn tick(&mut self, now: u64, app: &mut dyn Host) -> TickStats {
        self.now = self.now.max(now);
        let mut st = TickStats { tick: self.last.tick + 1, ..TickStats::default() };
        self.fire_timers();
        let mut budget = self.budget.frame_fuel;
        let min = self.budget.slice_min.max(1);
        while budget > 0 {
            let n = self.sets.len();
            let order: Vec<usize> = (0..n).map(|k| (self.rr + k) % n).filter(|&i| self.sets[i].has_work()).collect();
            if order.is_empty() {
                break;
            }
            self.rr = (self.rr + 1) % n.max(1);
            let share = (budget / order.len() as u64).max(min);
            for i in order {
                if budget == 0 {
                    break;
                }
                if !self.sets[i].has_work() {
                    continue;
                }
                let (used, started, ended) = self.slice(i, share.min(budget), app);
                let counted = used.max(min).min(budget);
                budget -= counted;
                st.fuel += used;
                st.counted += counted;
                st.slices += 1;
                st.started += started;
                st.ended += ended;
            }
        }
        st.busy = self.has_work();
        self.last = st;
        st
    }

    // the due timers of the sets that are on: their functions queued, sleeps resolved
    fn fire_timers(&mut self) {
        let (now, qmax) = (self.now, self.budget.queue_max);
        for s in self.sets.iter_mut().filter(|s| s.enabled && s.paused.is_none()) {
            let Some(vm) = s.vm.as_mut() else { continue };
            loop {
                // the earliest due one (of equal times the one set first)
                let Some(i) = (0..s.timers.list.len()).filter(|&i| s.timers.list[i].due <= now).min_by_key(|&i| (s.timers.list[i].due, s.timers.list[i].id)) else { break };
                let id = s.timers.list[i].id;
                let (sleep, call) = match &s.timers.list[i].what {
                    TimerKind::Sleep { promise } => (Some(*promise), None),
                    TimerKind::Call { f, every } => (None, Some((*f, *every))),
                };
                let (keep, pending) = match (sleep, call) {
                    (Some(promise), _) => {
                        vm.resolve(promise, Value::Nil);
                        (false, None)
                    }
                    (None, Some((f, Some(ms)))) => {
                        let v = vm.pinned(f);
                        let call = vm.pin(v);
                        let t = &mut s.timers.list[i];
                        t.due += ms;
                        if t.due <= now {
                            t.due = now + ms;
                        }
                        (true, Some(call))
                    }
                    (None, Some((f, None))) => (false, Some(f)),
                    (None, None) => (false, None),
                };
                if !keep {
                    s.timers.list.remove(i);
                }
                if let Some(f) = pending {
                    if s.queue.len() >= qmax {
                        vm.unpin(f);
                        continue;
                    }
                    s.queue.push_back(Pending { start: Start::Value { f, args: Vec::new() }, cause: Cause::Timer(id), var: None });
                }
            }
        }
    }

    // one slice of set i with up to fuel -> (fuel used, invocations started, ended)
    fn slice(&mut self, i: usize, fuel: u64, app: &mut dyn Host) -> (u64, u32, u32) {
        let now = self.now;
        let id = self.sets[i].id;
        let mut out: Vec<Line> = Vec::new();
        let mut started = 0;
        // the next invocation when none is pending
        if !self.sets[i].vm.as_ref().is_some_and(|vm| vm.busy()) {
            match self.start_next(i, &mut out) {
                Some(true) => started = 1,
                Some(false) => {
                    for l in out {
                        self.push(l);
                    }
                    return (0, 1, 1);
                }
                None => return (0, 0, 0),
            }
        }
        let set = &mut self.sets[i];
        let ScriptSet { vm, frame, timers, loader, .. } = set;
        let Some(vm) = vm.as_mut() else { return (0, started, 0) };
        let mut sh = SetHost { app, timers, loader, now };
        let (st, refused) = frame.run(|| vm.run(&mut sh, fuel));
        let used = vm.last_fuel();
        set.fuel += used;
        // what it printed and warned about (before what ended it)
        let text = vm.take_output();
        for l in text.split('\n') {
            if !l.is_empty() {
                out.push(Line { set: id, kind: LineKind::Out, text: String::from(l) });
            }
        }
        for w in vm.take_warnings() {
            out.push(Line { set: id, kind: LineKind::Warn, text: format!("{}:{}:{}: {}", w.file, w.line, w.col, w.msg) });
        }
        let mut ended = 0;
        match st {
            Status::Yielded => {}
            Status::Paused(p) => set.paused = Some(p),
            Status::Done(v) => {
                let act = set.active.take();
                if vm.is_waiting(v) {
                    // it waits in await: the next one may run; it goes on after its promise
                    let pid = vm.object(v).map_or(0, |o| o.id);
                    let pin = vm.pin(v);
                    set.waiting.push((pin, pid, act.unwrap_or(Active { cause: Cause::Main, var: None })));
                } else {
                    ended = 1;
                    set.done += 1;
                    if let Some((var, _)) = act.and_then(|a| a.var) {
                        if let Some(r) = vm.global(&var).filter(|r| *r != Value::Nil) {
                            let text = match r {
                                Value::Str(_) => vm.repr(r),
                                _ => vm.display_with(r, &*sh.app),
                            };
                            out.push(Line { set: id, kind: LineKind::Result, text: format!("= {}", text) });
                        }
                    }
                }
            }
            Status::Error(e) => {
                ended = 1;
                set.done += 1;
                set.failed += 1;
                let act = set.active.take();
                let console = matches!(act.as_ref().map(|a| &a.cause), Some(Cause::Console(_)));
                if e.kind == ErrorKind::Fuel {
                    out.push(Line { set: id, kind: LineKind::Error, text: tf!("{}: das Skript rechnete zu lange und wurde beendet – die App läuft weiter", set.name) });
                }
                out.push(Line { set: id, kind: LineKind::Error, text: error_text(&e, console) });
            }
        }
        // the refusals of its frame: questions (a document's), notes
        let asks = set.frame.asks();
        let set_name = set.name.clone();
        let mut ask: Vec<(&'static str, String, String)> = Vec::new();
        for d in refused {
            let target = d.target.clone();
            if !asks {
                // the user's scripts: plat asks itself where the app's manifest has an ask line
                let open = plat::policy::questions().iter().any(|q| q.kind == d.kind && q.target == d.target && q.plugin == d.plugin);
                let text = if open { tf!("Zugriff wartet auf deine Antwort: {} {}", d.kind, target) } else { tf!("Zugriff verweigert: {} {}", d.kind, target) };
                out.push(Line { set: id, kind: LineKind::Info, text });
                continue;
            }
            match rule_for(d.kind, &target) {
                None => out.push(Line { set: id, kind: LineKind::Info, text: tf!("Zugriff verweigert: {} {} – {}", d.kind, target, crate::rights::why_not(d.kind, &target)) }),
                Some(rule) => match self.sets[i].frame.decided(&rule) {
                    None => ask.push((d.kind, target, rule)),
                    Some(true) => out.push(Line { set: id, kind: LineKind::Info, text: tf!("Zugriff verweigert: {} {} – die Rechte der App erlauben es nicht", d.kind, target) }),
                    Some(false) => out.push(Line { set: id, kind: LineKind::Info, text: tf!("Zugriff verweigert: {} {}", d.kind, target) }),
                },
            }
        }
        for (kind, target, rule) in ask {
            if self.questions.iter().any(|q| q.set == id && q.rule == rule) {
                continue;
            }
            out.push(Line { set: id, kind: LineKind::Info, text: tf!("Zugriff verweigert, bis du ihn erlaubst: {} {}", kind, target) });
            let q = Question { id: self.next_q, set: id, set_name: set_name.clone(), kind, target, rule };
            self.next_q += 1;
            self.questions.push(q);
        }
        for l in out {
            self.push(l);
        }
        (used, started, ended)
    }

    // start set i's next invocation -> Some(true) started, Some(false) it failed at once (its
    // lines in out), None nothing to start
    fn start_next(&mut self, i: usize, out: &mut Vec<Line>) -> Option<bool> {
        let set = &mut self.sets[i];
        let id = set.id;
        let vm = set.vm.as_mut()?;
        // an invocation whose promise settled goes on first
        if vm.ready() > 0 {
            if let Some(p) = vm.wake() {
                let pid = vm.object(p).map_or(0, |o| o.id);
                let act = match set.waiting.iter().position(|w| w.1 == pid) {
                    Some(k) => {
                        let (pin, _, act) = set.waiting.remove(k);
                        vm.unpin(pin);
                        act
                    }
                    None => Active { cause: Cause::Main, var: None },
                };
                set.active = Some(act);
                return Some(true);
            }
        }
        let p = set.queue.pop_front()?;
        let r: Result<(), Vec<Diagnostic>> = match p.start {
            Start::Script { name, src } => vm.add_script(&name, &src),
            Start::Call { name, args } => {
                let a: Vec<Value> = args.iter().map(|x| vm.pinned(*x)).collect();
                let r = vm.call(&name, &a);
                args.into_iter().for_each(|x| vm.unpin(x));
                r.map_err(|e| alloc::vec![diag_of(&e)])
            }
            Start::Value { f, args } => {
                let fv = vm.pinned(f);
                let a: Vec<Value> = args.iter().map(|x| vm.pinned(*x)).collect();
                let r = vm.call_value(fv, &a);
                vm.unpin(f);
                args.into_iter().for_each(|x| vm.unpin(x));
                r.map_err(|e| alloc::vec![diag_of(&e)])
            }
        };
        match r {
            Ok(()) => {
                for w in vm.take_warnings() {
                    out.push(Line { set: id, kind: LineKind::Warn, text: format!("{}:{}:{}: {}", w.file, w.line, w.col, w.msg) });
                }
                set.active = Some(Active { cause: p.cause, var: p.var });
                Some(true)
            }
            Err(ds) => {
                let shift = p.var.as_ref().map_or(0, |v| v.1);
                let console = matches!(p.cause, Cause::Console(_));
                set.done += 1;
                set.failed += 1;
                for d in ds.iter().take(10) {
                    let col = if d.line == 1 { d.col.saturating_sub(shift).max(1) } else { d.col };
                    let text = if (console && d.line <= 1) || d.line == 0 {
                        format!("{}: {}", t!("Fehler"), d.msg)
                    } else {
                        format!("{}:{}:{}: {}", d.file, d.line, col, d.msg)
                    };
                    out.push(Line { set: id, kind: LineKind::Error, text });
                }
                Some(false)
            }
        }
    }

    fn line(&mut self, set: SetId, kind: LineKind, text: String) {
        self.push(Line { set, kind, text });
    }

    fn push(&mut self, l: Line) {
        if self.lines.len() >= LINES_MAX {
            self.lines.pop_front();
        }
        self.lines.push_back(l);
    }

    /// the lines since the last call, oldest first
    pub fn take_lines(&mut self) -> Vec<Line> {
        self.lines.drain(..).collect()
    }

    // ---- questions (rights.rs)

    /// the open questions about refused accesses of documents' scripts, oldest first
    pub fn questions(&self) -> &[Question] {
        &self.questions
    }

    /// the user's answer: allow adds the question's rule to the set's frame (the script tries
    /// again), refuse keeps it out; both hold until the set goes
    pub fn answer(&mut self, qid: u32, allow: bool) -> bool {
        let Some(k) = self.questions.iter().position(|q| q.id == qid) else { return false };
        let q = self.questions.remove(k);
        let Some(s) = self.sets.iter_mut().find(|s| s.id == q.set) else { return false };
        let text = if allow {
            match s.frame.grant(&q.rule) {
                Ok(()) => tf!("Erlaubt für {}: {} – das Skript kann es noch einmal versuchen", s.name, q.rule),
                Err(e) => tf!("Lässt sich nicht erlauben: {} ({})", q.rule, e),
            }
        } else {
            s.frame.refuse(&q.rule);
            tf!("Abgelehnt für {}: {}", s.name, q.rule)
        };
        self.line(q.set, LineKind::Info, text);
        true
    }
}

/// an Error as a Diagnostic (a start that failed)
fn diag_of(e: &Error) -> Diagnostic {
    Diagnostic { line: e.line, col: e.col, end_col: e.col, error: true, msg: e.msg.clone(), file: e.file.clone() }
}

/// the text of an error that ended an invocation: a console line's in one line, else with the file
/// and the calls
fn error_text(e: &Error, console: bool) -> String {
    if console || e.line == 0 {
        format!("{}: {}", t!("Fehler"), e.msg)
    } else if e.file.is_empty() {
        format!("{}", e)
    } else {
        format!("{}:{}", e.file, e)
    }
}

/// a value of set_global into a VM (between runs: the VM keeps it as the host name's value)
fn give(vm: &mut Vm, name: &str, a: &Arg) {
    if let Ok(p) = make_args(vm, core::slice::from_ref(a)) {
        let v = vm.pinned(p[0]);
        vm.set_global(name, v);
        vm.unpin(p[0]);
    }
}

/// the arguments made in the VM and pinned
fn make_args(vm: &mut Vm, args: &[Arg]) -> Result<Vec<Pin>, Error> {
    let mut out = Vec::with_capacity(args.len());
    for a in args {
        let v = match a {
            Arg::Nil => Value::Nil,
            Arg::Bool(b) => Value::Bool(*b),
            Arg::Int(n) => Value::Int(*n),
            Arg::Float(f) => Value::Float(*f),
            Arg::Str(s) => match vm.new_str(s) {
                Ok(v) => v,
                Err(e) => {
                    out.into_iter().for_each(|p| vm.unpin(p));
                    return Err(e);
                }
            },
            Arg::Object(ty, id) => match vm.new_object(ty, *id) {
                Ok(v) => v,
                Err(e) => {
                    out.into_iter().for_each(|p| vm.unpin(p));
                    return Err(e);
                }
            },
        };
        out.push(vm.pin(v));
    }
    Ok(out)
}
