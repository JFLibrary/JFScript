// host -- what the runner adds to the app's host for every script set: timers (timer.after,
// timer.every, timer.cancel, timer.sleep with await) and the set's modules (import), around the
// app's object model
//
//   library(api) -> Api          the app's description with the runner's names (the namespace
//                                timer), for compile_api, the editor and the console
//   SetHost { app, set, now }    a Host for one slice of one set: timer.* here, Host::load from the
//                                set's Loader, every other call and hook to the app's host (which
//                                reads cx.origin() for the set)
//
// timer.after(ms, f) and timer.every(ms, f) give an id; f runs later as an invocation of its own
// (fuel and limits as any call, in the frame budget of the tick it falls due in); timer.every
// waits at least EVERY_MIN ms between two runs and goes on from its last due time.
// timer.cancel(id) drops one.  timer.sleep(ms) gives a promise that resolves (nil) after ms:
// `await timer.sleep(500)`.  The clock is the one the app hands to Runner::tick (ui.now(): the
// virtual clock in headless runs, so a test script runs the same every time).  At most
// TIMERS_MAX per set.
//
// A native of the app that calls a script function back (cx.call(self, f, ..)) hands it its own
// host, not this one: inside such a callback timer.* are unknown.  The library's callbacks
// (list.map ..) get this host and know them.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use script::{Api, Cx, Fail, Host, Object, Operator, Pin, Value, Vm};

/// the shortest period of timer.every (ms)
pub const EVERY_MIN: u64 = 10;
/// timers (with sleeps) of one set at most
pub const TIMERS_MAX: usize = 1000;

/// the app's description with the runner's own names
pub fn library(api: Api) -> Api {
    api.namespace("timer", t!("Zeitgeber des Skripts: Funktionen später ausführen, warten."))
        .func("timer.after(ms: int, f: fn): int", t!("Ruft f einmal nach ms Millisekunden auf; gibt die Nummer des Zeitgebers."))
        .func("timer.every(ms: int, f: fn): int", t!("Ruft f alle ms Millisekunden auf (mindestens 10); gibt die Nummer des Zeitgebers."))
        .func("timer.cancel(id: int): bool", t!("Hält einen Zeitgeber an; false, wenn es ihn nicht mehr gibt."))
        .func("timer.sleep(ms: int): promise", t!("Ein Promise, das nach ms Millisekunden erfüllt ist: await timer.sleep(500)."))
}

/// where a set's modules come from (import)
#[derive(Clone, Debug)]
pub enum Loader {
    /// none: the app's Host::load answers
    None,
    /// files below this folder (the user's scripts folder), read through plat in the set's frame
    Folder(String),
    /// these scripts by name (a document's)
    Scripts(Vec<(String, String)>),
}

/// a timer of a set
pub(crate) struct Timer {
    pub id: u64,
    pub due: u64,
    pub what: TimerKind,
}

pub(crate) enum TimerKind {
    /// call f (once, or again every ms)
    Call { f: Pin, every: Option<u64> },
    /// resolve the promise of timer.sleep
    Sleep { promise: u64 },
}

/// a set's timers
#[derive(Default)]
pub(crate) struct Timers {
    pub list: Vec<Timer>,
    pub next: u64,
}

impl Timers {
    /// drop every timer (their functions unpinned)
    pub fn clear(&mut self, vm: &mut Vm) {
        for t in self.list.drain(..) {
            if let TimerKind::Call { f, .. } = t.what {
                vm.unpin(f);
            }
        }
    }

    /// the earliest due time
    pub fn next_due(&self) -> Option<u64> {
        self.list.iter().map(|t| t.due).min()
    }
}

/// the host of one slice of one set (see the module comment)
pub(crate) struct SetHost<'a> {
    pub app: &'a mut dyn Host,
    pub timers: &'a mut Timers,
    pub loader: &'a Loader,
    pub now: u64,
}

fn int_arg(args: &[Value], i: usize) -> Option<i64> {
    match args.get(i) {
        Some(Value::Int(n)) => Some(*n),
        Some(Value::Float(f)) => script::num::to_i64(script::num::trunc(*f)),
        _ => None,
    }
}

impl SetHost<'_> {
    fn timer(&mut self, cx: &mut Cx, name: &str, args: &[Value]) -> Result<Value, Fail> {
        if name == "timer.cancel" {
            let Some(id) = int_arg(args, 0) else { return Err(cx.error(&tf!("{}: die Nummer muss eine Zahl sein", name))) };
            let Some(i) = self.timers.list.iter().position(|t| t.id == id as u64) else { return Ok(Value::Bool(false)) };
            if let TimerKind::Call { f, .. } = self.timers.list.remove(i).what {
                cx.unpin(f);
            }
            return Ok(Value::Bool(true));
        }
        let Some(ms) = int_arg(args, 0).filter(|m| *m >= 0) else { return Err(cx.error(&tf!("{}: ms muss eine Zahl ab 0 sein", name))) };
        if self.timers.list.len() >= TIMERS_MAX {
            return Err(cx.error(&tf!("{}: zu viele Zeitgeber (mehr als {})", name, TIMERS_MAX)));
        }
        let ms = ms as u64;
        self.timers.next += 1;
        let id = self.timers.next;
        let what = if name == "timer.sleep" {
            let p = cx.promise()?;
            self.timers.list.push(Timer { id, due: self.now + ms, what: TimerKind::Sleep { promise: p.id } });
            return Ok(p.value);
        } else {
            let f = args.get(1).copied().unwrap_or(Value::Nil);
            if !matches!(f, Value::Func(_)) {
                return Err(cx.error(&tf!("{}: f muss eine Funktion sein, nicht {}", name, cx.type_of(f))));
            }
            let every = (name == "timer.every").then_some(ms.max(EVERY_MIN));
            TimerKind::Call { f: cx.pin(f), every }
        };
        let due = self.now + if name == "timer.every" { ms.max(EVERY_MIN) } else { ms };
        self.timers.list.push(Timer { id, due, what });
        Ok(Value::Int(id as i64))
    }
}

impl Host for SetHost<'_> {
    fn call(&mut self, cx: &mut Cx, name: &str, args: &[Value]) -> Result<Value, Fail> {
        match name {
            "timer.after" | "timer.every" | "timer.cancel" | "timer.sleep" => self.timer(cx, name, args),
            _ => self.app.call(cx, name, args),
        }
    }

    fn knows(&self, name: &str) -> bool {
        matches!(name, "timer.after" | "timer.every" | "timer.cancel" | "timer.sleep") || self.app.knows(name)
    }

    fn load(&mut self, cx: &mut Cx, path: &str) -> Result<String, String> {
        match self.loader {
            Loader::None => self.app.load(cx, path),
            Loader::Folder(dir) => {
                let file = format!("{}/{}", dir.trim_end_matches(['/', '\\']), path);
                match plat::read_file(&file) {
                    Some(b) => {
                        cx.charge(b.len() as u64 / 64);
                        String::from_utf8(b).map_err(|_| String::from(t!("die Datei ist kein UTF-8")))
                    }
                    None => Err(String::from(t!("die Datei gibt es nicht, oder sie darf nicht gelesen werden"))),
                }
            }
            Loader::Scripts(list) => list.iter().find(|(n, _)| n == path).map(|(_, s)| s.clone()).ok_or_else(|| String::from(t!("das Dokument hat kein Skript dieses Namens"))),
        }
    }

    fn get(&mut self, cx: &mut Cx, obj: Object, name: &str) -> Result<Value, Fail> {
        self.app.get(cx, obj, name)
    }

    fn set(&mut self, cx: &mut Cx, obj: Object, name: &str, value: Value) -> Result<(), Fail> {
        self.app.set(cx, obj, name, value)
    }

    fn method(&mut self, cx: &mut Cx, obj: Object, name: &str, args: &[Value]) -> Result<Value, Fail> {
        self.app.method(cx, obj, name, args)
    }

    fn op(&mut self, cx: &mut Cx, op: Operator, a: Value, b: Value) -> Result<Value, Fail> {
        self.app.op(cx, op, a, b)
    }

    fn listen(&mut self, cx: &mut Cx, obj: Object, event: &str, on: bool) -> Result<(), Fail> {
        self.app.listen(cx, obj, event, on)
    }

    fn to_str(&self, vm: &Vm, obj: Object) -> Option<String> {
        self.app.to_str(vm, obj)
    }

    fn drop(&mut self, obj: Object) {
        self.app.drop(obj)
    }
}
