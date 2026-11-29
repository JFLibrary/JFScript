// vm -- the stack machine that runs compiled scripts: fuel, limits, exceptions, the
// mark-and-sweep collector, the host interface
//
//   let mut vm = Vm::new(&program, Limits::default());   the top-level code is pending
//   match vm.run(&mut host, 10_000) {                     run it with up to 10 000 fuel
//       Status::Done(v) => ..                             finished with the value v
//       Status::Yielded => ..                             fuel used up, or a native asked to
//                                                         yield: run() again continues
//       Status::Error(e) => ..                            an uncaught exception or a limit; the
//                                                         invocation is gone, globals stay
//   }
//   vm.call("on_request", &[arg])?;  then run() as above   (only while idle)
//   vm.call_value(f, &args)?                               a function value, e.g. a pinned
//                                                          callback
//   vm.global("hits") / set_global("config", v)            globals of the script; a name the
//                                                          script takes from the host gets its
//                                                          value here
//   vm.output() / take_output()                            what print() wrote
//   vm.resume(host, fuel)                                  the same as run(), after Yielded
//                                                          or Paused
//   Status::Paused(p)                                      a breakpoint, a step or a pause
//                                                          request stopped the run before
//                                                          its fuel was used (debug.rs);
//                                                          run() again goes on
//   Host::load(cx, path)                                   the host's files for import
//                                                          (module.rs; default: none)
//   vm.modules()                                           the program's name, the modules'
//                                                          paths
//   vm.add_script(name, src)  then run() as above          a further script with the same
//                                                          top-level names (module.rs)
//   cx.position() / cx.warn(text)                          (S1) in a native: the file, line
//                                                          and column of the script's call; a
//                                                          warning there that does not stop
//                                                          the script
//   vm.take_warnings() / warnings() / warnings_dropped()   the warnings (Warning: file, line,
//                                                          col, msg), oldest first
//   (S2) host objects (G4.1 of docs/RICHTUNG.md, docs/HOST.md):
//   cx.new_object(ty, id) / cx.new_value(ty, &data)        an object of the host: one per (ty,
//                                                          id) while it lives, == by identity;
//                                                          a value type's object with its data,
//                                                          == by type and data
//   cx.object(v) -> Option<Object> / cx.data(v)            its type and id / a value's data
//   Host::get / set / method / op / listen / to_str / drop obj.name, obj.name = v, obj.m(..),
//                                                          a + b, obj.on(..), print, the
//                                                          collector freed it
//   vm.listeners(obj, ev) / vm.emit(host, obj, ev, args)   the functions of obj.on(ev, f); each
//                                                          as an invocation of its own
//   cx.emit(..) / remove_listeners(obj) / take_dropped()   inside a native; when the host's
//                                                          object is gone; the drops polled
//   (S3) await (task.rs):
//   cx.promise() -> Promise { id, value }                  a promise for a long operation;
//   vm.resolve(id, v) / reject(id, e) / reject_msg(id, m)  settled later by its id
//   Status::Done(p)                                        the invocation waits in await for a
//                                                          promise: p is its own promise, the
//                                                          VM is idle
//   vm.wake() / waiting() / ready() / cancel_waiting(p)    continue the next one whose promise
//   vm.is_waiting(p)                                       settled (then run()), count, drop;
//                                                          p is a waiting one's promise
//   (S4) whose scripts (docs/HOST.md "Whose call"):
//   vm.set_origin(tag) / vm.origin() / cx.origin()         the host's tag of the script set the
//                                                          VM runs for (one VM per set): every
//                                                          call the host gets from the VM reads
//                                                          it; the VM never looks at it
//   (S5) hardware float (fpu.rs, docs/FLOAT.md):
//   vm.set_hardware_float(false) / vm.hardware_float()     keep the VM on num / the verdict of
//                                                          the last probe of the FPU
//
// Fuel is virtual CPU time: one unit per instruction, more for instructions that copy (string
// and list concatenation, literals, iterating a map), plus what natives charge.  run(host,
// fuel) stops before the next instruction once `fuel` is used, so a run may use a little more
// than asked (the extra of its last instruction); last_fuel() tells how much.  Splitting an
// invocation into runs of any size never changes its result, its output or its total fuel:
// all state lives in the VM, and the collector runs at allocations only.
//
// Values: nil and false are falsy, everything else is truthy.  int is i64 with wrapping +, -,
// * and unary minus; / and % truncate (like C, Go, Rust), x / 0 and x % 0 throw.  An int
// meeting a float becomes a float; float arithmetic gives num.rs's bits (bit-identical
// everywhere): (S5) on the FPU while the thread's probe passes (fpu.rs; the first float
// operation of a run probes, and the first after a native called back with Cx::call or after a
// call into the host: natives, properties, methods, operators, events, Host::load), else num's
// integer routines.  ==
// compares numbers exactly across int and float, str and bytes by content, lists, maps and
// functions by identity.  + also joins str, bytes and lists.  Map keys are str, int or bool;
// a missing key or field reads as nil; lists throw on an index outside 0..len.  for over a map
// visits the keys it had when the loop started (in insertion order, skipping removed ones);
// over a list it reads the length each round.  Calls pass missing arguments as nil and drop
// extra ones.
//
// Names the script does not declare come from the host: print, len, type, str, int and float
// are built in, the standard library (stdlib.rs: str.split, list.sort, math.sqrt, json.encode,
// math.pi ..) comes next; f(..) and obj.method(..) on any other host name call Host::call with
// the name ("log", "http.serve"); obj.m(..) on a value calls a function stored under m in a
// map, the built-in list.push / list.pop, the library's type.m, or Host::call("list.m", [obj,
// args..]).  set_global gives a host name a value (config), which then takes precedence.
// Reading a host name as a value (let f = log) needs Host::knows (library names need none);
// an unknown one throws "Unbekannter Name".  A native can call a function value back to its
// end with Cx::call (sort, map); a yield it asks for then waits until the native returns, and
// an exception that leaves the callback keeps the position it was thrown at.  cancel() drops
// a pending invocation.
//
// Runtime errors (wrong types, division by 0, a bad index) throw a str with a message (German,
// or in the language of set_language: msg.rs) that try/catch can catch; an uncaught one ends the invocation with an Error (message,
// line and column, a stack trace).  The limits (fuel per invocation, heap, call depth, stack)
// end it at once and cannot be caught.
//
// Collector: mark and sweep over the heap arena, from the stack, the globals, host values,
// pinned values, the last result, objects a native made during its call and objects the host
// made since the last run.  It runs when an allocation crosses the threshold (twice the live
// bytes after the last collection, at least 256 KiB, at most the heap limit), the host's own
// allocations between runs included: a callback that allocates nothing itself would never
// collect what the host made for it.  Values the host keeps between runs must be pinned (pin /
// unpin) or be reachable from the script; a value it took out of a pin or a map is only safe
// while the pin or the map still holds it.  Values the host passes in are checked (valid()): a
// stale value of a freed object gives an error or None, not a crash.
//
// Host objects (S2): Value::Host refers to a heap object that holds the host's type (an index
// into `types`, the names the host gave) and id, or a value type's data.  The VM keeps one
// object per (type, id) in `objects`; the sweep takes a freed one out and queues it in
// `dropped`, which goes to Host::drop before the next call of the host and when the
// invocation ends (not after a slice: the same point however a run is split).  obj.name,
// obj.name = v and the operators reach the host from the instructions' error paths: the
// instruction returns Exc::Hook from exec like an error, run() and nested_run let the host do
// its work (hooked) and call exec again, so code without host objects runs the instruction
// loop as before (its cold paths are out of line: op_error, neg_error, field_error);
// obj.m(..) and obj.on / obj.off branch in method().  The functions of obj.on(ev, f) are in
// `listeners` with their object (both roots) in the order they came; their bytes count toward
// the heap.
//
// Modules (module.rs): import(path) links a module's code into the VM's own (`code` starts as
// the program's and grows with each module; `units` are the program and its modules with
// their files and globals) and runs its top-level code as a frame of the importing invocation.
// Errors and traces name the file of every position.  The debugger (debug.rs) costs nothing
// while it has no breakpoint, step or pause request: run() uses exec as it is; with one, run()
// drives exec one instruction at a time (exec_debug) and checks between them where to stop.
//
// await (S3, task.rs): Op::Await leaves every value but a host object as it is; for a promise
// it leaves the loop through a cold function (await_value), so code without await runs as
// before.  A promise that is not settled returns Exc::Wait from exec (not inside Cx::call: an
// error there); run() moves the stack and the frames into a Task with the await's pc (it runs
// again after the wake) and returns Done with the invocation's promise.  The tasks' stacks and
// closures and the promises not settled yet are roots of the collector.  Limits::fuel holds for
// each stretch of an invocation between two waits (fuel_end: the count at the stretch's start
// plus the limit; wake() starts a new one), call_fuel counts on over all of them.
//
// The syntax pass (S3): Elem, Rest and Key read a pattern's items, its rest and its entries
// from a slot (a host object's property through Host::get, as obj.k), Append fills a
// comprehension's list, SkipIfSet keeps a parameter that has a value; all of them out of line
// (elem, rest, key, append), so the loop's code stays as it was.  CallNamed (call_named) places
// the arguments of a call with named arguments in its callee's parameter order -- a script
// function's names (Proto::pnames), a native's by the library's parameters (lsdoc::sig) or the
// forms of the program's description (Code::strict, compile_api), a host object's method by its
// type's forms -- and then calls as Call, CallHost, CallMethod or CallHostMethod do: hosts get
// values by position, nil in the gaps.  A name no parameter has throws with the call's position.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::code::{CallKind, Code, Const, NamedCall, Op, Program, Up};
use crate::debug::{Dbg, Pause};
use crate::heap::{self, Closure, Heap, HostObj, HostVal, Key, Map, Obj, Ref, StrObj, Value};
use crate::module::{Unit, UnitState};
use crate::fpu::Arith;
use crate::task::Tasks;
use crate::{jsonlib, num, stdlib};

/// the limits of a VM; crossing one ends the invocation (scripts cannot catch it)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Limits {
    /// heap bytes, counted the same way on every target (default 16 MiB)
    pub heap: u64,
    /// values on the stack: parameters, locals and temporaries of all calls (100 000)
    pub stack: u32,
    /// calls inside each other (500)
    pub depth: u32,
    /// fuel of one invocation (the top-level code, call, call_value) over all its runs
    /// (10 000 000)
    pub fuel: u64,
    /// bytes of print output kept; more is dropped (1 MiB)
    pub output: u32,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { heap: 16 << 20, stack: 100_000, depth: 500, fuel: 10_000_000, output: 1 << 20 }
    }
}

/// what an Error is about
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ErrorKind {
    /// an exception nobody caught: throw, or a runtime error such as a division by 0
    Uncaught,
    /// the invocation used more fuel than Limits::fuel
    Fuel,
    /// the heap would grow beyond Limits::heap
    Heap,
    /// more nested calls than Limits::depth
    Depth,
    /// more stack values than Limits::stack
    Stack,
    /// a native function failed for good (Fail::Fatal)
    Host,
    /// the request does not fit the VM's state: busy, nothing to run, no such function
    Usage,
    /// a bug of the VM or the compiler
    Internal,
}

/// a function and the position it was at when the error happened
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TraceLine {
    /// "" for top-level code (the program's, or a module's while import runs it: the
    /// outermost line is the program's), "fn" for an anonymous function
    pub func: String,
    /// the file of the position: Program::name, or a module's normalised path
    pub file: String,
    pub line: u32,
    pub col: u32,
}

/// why an invocation ended without a result
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Error {
    pub kind: ErrorKind,
    /// the message (German, or set_language's); for an uncaught throw the thrown value as text
    pub msg: String,
    /// the file of the position (Program::name or a module's path; "" when not in the script)
    pub file: String,
    /// where it happened (0 when not in the script)
    pub line: u32,
    pub col: u32,
    /// the calls, innermost first
    pub trace: Vec<TraceLine>,
}

impl core::fmt::Display for Error {
    /// "3:5: Fehler: Division durch 0", then a line per call: "  in teile (3:5)"; a call in
    /// another file than the error names it: "  in lade (lib/util.jfs:7:2)", "  im Modul (..)"
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "{}:{}: {}: {}", self.line, self.col, t!("Fehler"), self.msg)?;
        let last = self.trace.len().saturating_sub(1);
        for (i, t) in self.trace.iter().enumerate() {
            let at = if t.file == self.file { format!("{}:{}", t.line, t.col) } else { format!("{}:{}:{}", t.file, t.line, t.col) };
            if t.func.is_empty() {
                write!(f, "\n  {} ({})", if i == last { t!("im Hauptprogramm") } else { t!("im Modul") }, at)?;
            } else {
                write!(f, "\n  {}", tf!("in {} ({})", t.func, at))?;
            }
        }
        Ok(())
    }
}

/// (S1) a place in the scripts: the file (Program::name, a module's path or the name of a
/// script of Vm::add_script), line and column of the call (from 1; 0 when not in a script)
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Position {
    pub file: String,
    pub line: u32,
    pub col: u32,
}

/// (S1) a warning a native gave with Cx::warn: the script's call that reached it and the
/// host's text; the script goes on.  (S3) Also a warning of the language services on a module
/// or script the VM compiled for a program of compile_api: its file, line and column
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Warning {
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub msg: String,
}

impl core::fmt::Display for Warning {
    /// "3:5: Warnung: das Teil schwebt 2 cm über dem Boden" (the file in front is the host's)
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "{}:{}: {}: {}", self.line, self.col, t!("Warnung"), self.msg)
    }
}

/// the warnings a VM keeps until the host takes them (Vm::take_warnings); more are counted
pub const MAX_WARNINGS: usize = 1000;

/// the outcome of run()
#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    /// the invocation returned this value (valid until the next run); (S3) or it waits in
    /// await for a promise of the host that is not settled yet: then the value is the
    /// invocation's own promise (Vm::promise_state is Waiting), the VM is idle, and Vm::wake
    /// continues it once its promise settled (task.rs).  A host that makes no promises never
    /// gets that.
    Done(Value),
    /// fuel used up, or a native asked to yield; run() again continues
    Yielded,
    Error(Error),
    /// the debugger stopped the run (debug.rs): where and why; run() again continues
    Paused(Pause),
}

/// why a native function returned no value
#[derive(Clone, PartialEq, Debug)]
pub enum Fail {
    /// the host has no function of that name
    Unknown,
    /// throw this value in the script (catchable); Cx::error makes one from a message
    Throw(Value),
    /// end the invocation with this message (not catchable)
    Fatal(String),
}

/// the functions a script can call besides its own: Host::call gets the name as the script
/// wrote it ("log", "http.serve"), or "type.method" with the object as args[0] for methods of
/// the built-in types ("list.sum", "map.json"); return Err(Fail::Unknown) for names you do
/// not have.  The built-ins (print, len, type, str, int, float, list.push, list.pop) and the
/// standard library (script::library(): str.split, list.sort, json.encode ..) never get here.
pub trait Host {
    fn call(&mut self, cx: &mut Cx, name: &str, args: &[Value]) -> Result<Value, Fail>;

    /// whether `name` ("log", "http", "http.serve") may be read as a value (a native function
    /// value), as in `let f = log` or `list.each(log)`; reading an unknown name throws
    /// "Unbekannter Name".  Calls do not ask.
    fn knows(&self, name: &str) -> bool {
        let _ = name;
        false
    }

    /// the source of a module for import (module.rs): `path` is normalised ("/" between the
    /// parts, no "." or ".."), relative ones are relative to what the host calls its working
    /// directory; Err with the German reason ("die Datei gibt es nicht").  The VM compiles and
    /// caches it; the time a read takes can be charged with cx.charge.  Without this method a
    /// host has no modules.
    fn load(&mut self, cx: &mut Cx, path: &str) -> Result<String, String> {
        let _ = (cx, path);
        Err(String::from(t!("hier lassen sich keine Module laden")))
    }

    // ---- (S2) host objects; all optional: a host without objects never gets these calls

    /// `obj.name` on an object of the host (Cx::new_object, Cx::new_value): the property's
    /// value; Err(Fail::Unknown) for a name it does not have ("mesh hat keine Eigenschaft x"),
    /// Err(cx.error(..)) throws as a host function does.  Maps keep their fields; this is only
    /// asked for host objects.
    fn get(&mut self, cx: &mut Cx, obj: Object, name: &str) -> Result<Value, Fail> {
        let _ = (cx, obj, name);
        Err(Fail::Unknown)
    }

    /// `obj.name = value` (also `obj.name += value`: get, the operator, then set); a
    /// read-only property throws (`Err(cx.error("shape.id ist nur lesbar"))`)
    fn set(&mut self, cx: &mut Cx, obj: Object, name: &str, value: Value) -> Result<(), Fail> {
        let _ = (cx, obj, name, value);
        Err(Fail::Unknown)
    }

    /// `obj.name(args)` (args without obj).  The default asks Host::call with "type.name" and
    /// obj as args[0], the way methods of the built-in types reach a host ("mesh.bevel").
    /// `on` and `off` never get here: the VM keeps the listeners (Host::listen).
    fn method(&mut self, cx: &mut Cx, obj: Object, name: &str, args: &[Value]) -> Result<Value, Fail> {
        let mut all = Vec::with_capacity(args.len() + 1);
        all.push(obj.value);
        all.extend_from_slice(args);
        self.call(cx, &format!("{}.{}", obj.ty, name), &all)
    }

    /// `a op b` where a or b (or both) is a host object, `-a` with b nil (Operator::Neg); a
    /// comparison answers a bool.  Err(Fail::Unknown): "Der Operator + passt nicht zu vec und
    /// str".  `==` and `!=` never get here: they compare identity, a value type's objects
    /// their type and data.
    fn op(&mut self, cx: &mut Cx, op: Operator, a: Value, b: Value) -> Result<Value, Fail> {
        let _ = (cx, op, a, b);
        Err(Fail::Unknown)
    }

    /// `obj.on(event, f)` (on: true) or `obj.off(event, f)` (false), before the VM adds or
    /// removes f: Ok when obj has the event, Err(Fail::Unknown) when not ("element hat kein
    /// Ereignis x"); a host may also refuse with an error of its own (too many listeners) or
    /// start producing the event.  The VM keeps the functions (Vm::listeners, Vm::emit).
    fn listen(&mut self, cx: &mut Cx, obj: Object, event: &str, on: bool) -> Result<(), Fail> {
        let _ = (cx, obj, event, on);
        Err(Fail::Unknown)
    }

    /// the text of a host object for print, str(x) and "${x}"; None: "<mesh 3>", a value type
    /// "vec(1.0, 2.0, 3.0)" (what Vm::display shows without the host)
    fn to_str(&self, vm: &Vm, obj: Object) -> Option<String> {
        let _ = (vm, obj);
        None
    }

    /// the collector freed the object of obj.ty and obj.id (obj.value is nil): no script holds
    /// it any more, a later Cx::new_object with the same id makes a new one.  Comes before the
    /// next call of the host (a native or a hook) or when the invocation ends, at the same
    /// point however the run is split; collect() between runs leaves them for the next one
    /// (Vm::take_dropped takes them at once).  Value types' objects are not reported.
    fn drop(&mut self, obj: Object) {
        let _ = obj;
    }
}

/// (S2) an operator a host defines for its objects (Host::op)
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum Operator {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Lt,
    Le,
    Gt,
    Ge,
    /// the unary minus (-a)
    Neg,
}

impl Operator {
    /// "+", "-", "*", "/", "%", "<", "<=", ">", ">=" ("-" for Neg too)
    pub fn text(self) -> &'static str {
        match self {
            Operator::Add => "+",
            Operator::Sub | Operator::Neg => "-",
            Operator::Mul => "*",
            Operator::Div => "/",
            Operator::Rem => "%",
            Operator::Lt => "<",
            Operator::Le => "<=",
            Operator::Gt => ">",
            Operator::Ge => ">=",
        }
    }

    /// the operator of a text ("+" is Add; "-" is Sub, "neg" Neg)
    pub fn of(s: &str) -> Option<Operator> {
        Some(match s {
            "+" => Operator::Add,
            "-" => Operator::Sub,
            "*" => Operator::Mul,
            "/" => Operator::Div,
            "%" => Operator::Rem,
            "<" => Operator::Lt,
            "<=" => Operator::Le,
            ">" => Operator::Gt,
            ">=" => Operator::Ge,
            "neg" => Operator::Neg,
            _ => return None,
        })
    }
}

/// (S2) an object of the host as the host sees it: its type (the name given to new_object or
/// new_value), its id (0 for a value type's object) and the value itself (nil in Host::drop)
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Object {
    pub ty: &'static str,
    pub id: u64,
    pub value: Value,
}

/// (S2) what one listener did in Vm::emit: the fuel of its invocation and its error, if any
#[derive(Clone, PartialEq, Debug)]
pub struct Handled {
    pub fuel: u64,
    pub error: Option<Error>,
}

/// a function of obj.on(event, f) (S2)
#[derive(Clone, Debug)]
struct Listener {
    obj: Ref,
    event: Box<str>,
    f: Value,
}

impl Listener {
    /// the bytes a listener counts toward the heap
    fn size(&self) -> u64 {
        48 + self.event.len() as u64
    }
}

/// no host functions
impl Host for () {
    fn call(&mut self, _: &mut Cx, _: &str, _: &[Value]) -> Result<Value, Fail> {
        Err(Fail::Unknown)
    }
}

/// a value the host keeps alive (see Vm::pin)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pin(u32);

#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub proto: u32,
    /// None for top-level code (the program's, a module's)
    pub closure: Option<Ref>,
    /// stack index of slot 0 (the first parameter); the callee sits below it
    pub base: u32,
    /// the next instruction (pc - 1 is the current one, for callers the call)
    pub pc: u32,
}

/// what a call did (call_at, call_native, method)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Called {
    /// a native ran: its value replaced the callee and the arguments
    Native,
    /// a frame was pushed
    Frame,
    /// a frame of code linked after the running exec took its code (import, a function of a
    /// module imported in a callback): exec returns with relink set, its caller calls it again
    NewCode,
}

pub(crate) enum Exc {
    /// a runtime error: thrown as a str
    Msg(String),
    Throw(Value),
    Fatal(ErrorKind, String),
    /// (S2) the instruction met a host object: exec's callers ask the host (Vm::hooked) and
    /// call exec again; never leaves run() or Cx::call
    Hook,
    /// (S3) await of a promise that is not settled: run() lets the invocation wait (task.rs);
    /// never inside Cx::call (await throws there)
    Wait,
}

pub(crate) fn msg<T>(s: String) -> Result<T, Exc> {
    Err(Exc::Msg(s))
}

/// (G9) the message a hook makes when the host does not know the name, out of line: the text is
/// made (and translated) only on that path, the hook's own code stays small
#[cold]
#[inline(never)]
fn cold_msg<T>(text: impl FnOnce() -> String) -> Result<T, Exc> {
    Err(Exc::Msg(text()))
}

/// a host function or hook that returned a value that is not valid
#[cold]
#[inline(never)]
fn invalid_return(what: &str) -> Exc {
    Exc::Fatal(ErrorKind::Host, tf!("{} gab einen ungültigen Wert zurück", what))
}

pub(crate) fn internal<T>() -> Result<T, Exc> {
    Err(Exc::Fatal(ErrorKind::Internal, String::from(t!("Interner Fehler der Skript-VM"))))
}

/// the message of the fuel limit; waited: (S3) the invocation waited in await before (the
/// limit holds for the stretch since its last wait)
pub(crate) fn fuel_msg(limit: u64, waited: bool) -> String {
    if waited {
        tf!("Rechenzeit aufgebraucht: mehr als {} Schritte seit dem letzten await – eine Endlosschleife?", limit)
    } else {
        tf!("Rechenzeit aufgebraucht: mehr als {} Schritte in einem Aufruf – eine Endlosschleife?", limit)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Builtin {
    Print,
    Len,
    Type,
    Str,
    Int,
    Float,
    /// a function of the standard library (stdlib.rs)
    Lib(stdlib::LibFn),
    /// import(path) (module.rs): runs a module's code as a frame
    Import,
}

pub(crate) fn builtin_of(name: &str) -> Option<Builtin> {
    Some(match name {
        "print" => Builtin::Print,
        "len" => Builtin::Len,
        "type" => Builtin::Type,
        "str" => Builtin::Str,
        "int" => Builtin::Int,
        "float" => Builtin::Float,
        "import" => Builtin::Import,
        _ => return stdlib::find(name).map(Builtin::Lib),
    })
}

const TYPES: [&str; 9] = ["nil", "bool", "int", "float", "str", "bytes", "list", "map", "fn"];

const MIN_GC: u64 = 256 << 10;

/// Cx::call nested in Cx::call at most this deep (each level also nests Rust calls)
const MAX_NEST: u32 = 20;

/// a running script; Clone copies the whole state (heap included), Send moves it to another
/// thread
#[derive(Clone)]
pub struct Vm {
    /// the linked code: the program's, then the modules' (module.rs)
    pub(crate) code: Arc<Code>,
    pub(crate) lim: Limits,
    pub(crate) heap: Heap,
    pub(crate) stack: Vec<Value>,
    pub(crate) frames: Vec<Frame>,
    /// the globals of the program, then those of each module
    pub(crate) globals: Vec<Value>,
    /// values the host gave to host names (indexed like code.hosts and natives)
    pub(crate) hostv: Vec<Option<Value>>,
    pub(crate) consts: Vec<Value>,
    /// the type names as permanent strings
    tnames: [Value; 9],
    /// limit_text()
    limit: Value,
    /// heap objects below this index are the permanent constants
    permanent: u32,
    /// constants below this index are the program's (permanent); the modules' are roots
    pub(crate) kperm: u32,
    /// native function names (the program's host names first) and the built-in they are
    pub(crate) natives: Vec<(Arc<str>, Option<Builtin>)>,
    pins: Vec<Option<Value>>,
    pin_free: Vec<u32>,
    out: String,
    /// fuel of the current invocation before this run, and used in this run
    pub(crate) call_fuel: u64,
    pub(crate) used: u64,
    /// (S3) the invocation's fuel (call_fuel + used) at which Limits::fuel is used up: the fuel
    /// it had when its current stretch began (0, or where it woke from a wait) plus the limit
    pub(crate) fuel_end: u64,
    last: u64,
    pub(crate) running: bool,
    pub(crate) in_native: bool,
    yield_req: bool,
    /// objects allocated by the native running now (and values it keeps while it calls back);
    /// between runs those the host made since the last one
    pub(crate) nroots: Vec<Ref>,
    result: Value,
    next_gc: u64,
    gcs: u32,
    scratch: Vec<Value>,
    /// exec returns Done when a Return brings the frames down to this many (0, or where a
    /// native's Cx::call started)
    floor: usize,
    /// Cx::call inside Cx::call .. (S3: await cannot wait while it is above 0)
    pub(crate) nest: u32,
    /// the kind of a fatal error inside Cx::call, for the Fail::Fatal it becomes
    pub(crate) fatal_kind: Option<ErrorKind>,
    /// where an exception (Some) or a fatal error (None) left a callback of a native: the
    /// trace from there, for the Error when nothing catches it further out; with a message
    /// of its own for the Error (a module that does not compile)
    pub(crate) escaped: Option<(Option<Value>, Vec<TraceLine>, Option<String>)>,
    /// the program (0) and its modules
    pub(crate) units: Vec<Unit>,
    /// breakpoints, steps, pause requests (debug.rs)
    pub(crate) dbg: Option<Box<Dbg>>,
    /// exec ended because a native asked to yield (the debugger's single steps tell it apart)
    pub(crate) native_yield: bool,
    /// a frame of code the running exec does not hold yet was pushed (import, a function of
    /// a module linked in a callback): exec returned Yielded for it, its caller calls it again
    pub(crate) relink: bool,
    /// (S1) what natives warned about (Cx::warn), (S3) the warnings of the modules and scripts
    /// compiled for a compile_api program (module.rs), until the host takes them
    pub(crate) warnings: Vec<Warning>,
    pub(crate) warnings_dropped: u64,
    /// (S2) the host's type names (HostObj::ty indexes them) and their str for type(x) (made
    /// on demand, roots)
    types: Vec<&'static str>,
    tstrs: Vec<Value>,
    /// (S2) the live host object of each (type, id)
    objects: BTreeMap<(u32, u64), Ref>,
    /// (S2) host objects the collector freed, for Host::drop
    dropped: Vec<HostObj>,
    /// (S2) the functions of obj.on(event, f) in the order they came
    listeners: Vec<Listener>,
    /// (S3) promises and the invocations that wait in await (task.rs)
    pub(crate) tasks: Tasks,
    /// (S4) the host's tag of whose scripts the VM runs (set_origin, Cx::origin); 0 until set
    origin: u64,
    /// (S5) the arithmetic of floats: Some after a probe of this thread's FPU, None when a run
    /// starts and after the host had control (the next float operation probes: float_arith())
    arith: Option<Arith>,
    /// (S5) set_hardware_float: false keeps the VM on num
    hw_allowed: bool,
    /// (S5) the verdict of the last probe (hardware_float)
    hw_last: bool,
}

const WRITE_CAP: usize = 4 << 20; // bytes of one value text (shared nodes print once per use)

impl Vm {
    /// a VM for the program with its top-level code pending (run() runs it)
    pub fn new(prog: &Program, limits: Limits) -> Vm {
        let code = prog.code.clone();
        let mut heap = Heap::default();
        let mut consts = Vec::with_capacity(code.consts.len());
        for c in &code.consts {
            consts.push(match c {
                Const::Int(i) => Value::Int(*i),
                Const::Float(f) => Value::Float(*f),
                Const::Str(s) => Value::Str(heap.insert(Obj::Str(StrObj::new(s)))),
                Const::Call(_) => Value::Nil,
            });
        }
        let tnames = TYPES.map(|t| Value::Str(heap.insert(Obj::Str(StrObj::new(t)))));
        // (G9) in the language set when the VM is made
        let limit = Value::Str(heap.insert(Obj::Str(StrObj::new(t!("Speichergrenze erreicht")))));
        let permanent = heap.objs.len() as u32;
        heap.bytes = 0;
        let natives = code.hosts.iter().map(|h| (Arc::from(h.name.as_str()), builtin_of(&h.name))).collect();
        let unit = Unit { path: crate::module::norm_path("", &code.name), gbase: 0, gcount: code.globals.len() as u32, pbase: 0, state: UnitState::Ready, map: None, script: false };
        Vm {
            globals: vec![Value::Nil; code.globals.len()],
            hostv: vec![None; code.hosts.len()],
            kperm: code.consts.len() as u32,
            code,
            lim: limits,
            heap,
            stack: vec![Value::Nil],
            frames: vec![Frame { proto: 0, closure: None, base: 1, pc: 0 }],
            consts,
            tnames,
            limit,
            permanent,
            natives,
            pins: Vec::new(),
            pin_free: Vec::new(),
            out: String::new(),
            call_fuel: 0,
            fuel_end: limits.fuel,
            used: 0,
            last: 0,
            running: false,
            in_native: false,
            yield_req: false,
            nroots: Vec::new(),
            result: Value::Nil,
            next_gc: MIN_GC.min(limits.heap),
            gcs: 0,
            scratch: Vec::new(),
            floor: 0,
            nest: 0,
            fatal_kind: None,
            escaped: None,
            units: vec![unit],
            dbg: None,
            native_yield: false,
            relink: false,
            warnings: Vec::new(),
            warnings_dropped: 0,
            types: Vec::new(),
            tstrs: Vec::new(),
            objects: BTreeMap::new(),
            dropped: Vec::new(),
            listeners: Vec::new(),
            tasks: Tasks::default(),
            origin: 0,
            arith: None,
            hw_allowed: true,
            hw_last: false,
        }
    }

    // ---- (S5) hardware float

    /// (S5, G2 b of docs/RICHTUNG.md) allow (the default) or forbid float arithmetic on the FPU.
    /// The results are the same either way, bit for bit (docs/FLOAT.md): this is no second
    /// semantics, only the way back to num's integer routines for a host that wants them (a
    /// check, a platform that misbehaves).  Allowed, every run still probes the thread's FPU and
    /// takes num when the probe fails
    pub fn set_hardware_float(&mut self, allowed: bool) {
        self.hw_allowed = allowed;
        self.arith = None;
        self.hw_last = false;
    }

    /// (S5) whether the last probe let the VM compute on the FPU (false before the first float
    /// operation, and always after set_hardware_float(false))
    pub fn hardware_float(&self) -> bool {
        self.hw_last
    }

    /// (S5) forget the probe's verdict: when a run starts, when a native calls back into the
    /// script and after the host had control, because only code on this thread can change its
    /// FPU's modes; the next float operation probes again (a run without float work never does)
    #[inline]
    pub(crate) fn float_unknown(&mut self) {
        self.arith = None;
    }

    /// (S5) the arithmetic of the next float operation: the verdict of the probe since the host
    /// last had control, or a probe now
    #[inline]
    pub(crate) fn float_arith(&mut self) -> Arith {
        match self.arith {
            Some(a) => a,
            None => self.probe_float(),
        }
    }

    /// (S5) for code with &Vm: the probe's verdict if there is one, else num (the same bits)
    #[inline]
    pub(crate) fn arith_known(&self) -> Arith {
        self.arith.unwrap_or(Arith::Soft)
    }

    /// fpu::probe on this thread (a few nanoseconds)
    #[inline(never)]
    fn probe_float(&mut self) -> Arith {
        let a = if self.hw_allowed { Arith::now() } else { Arith::Soft };
        self.arith = Some(a);
        self.hw_last = a == Arith::Hard;
        a
    }

    // ---- (S4) whose scripts: the origin

    /// (S4, G5.1 of docs/RICHTUNG.md) tag the VM with the host's name for whose scripts it runs
    /// -- a script set's id, the frame of rights its slices run in.  Every call the host gets
    /// from this VM reads it: natives, properties, methods, operators, Host::listen and
    /// Host::load through Cx::origin, the listeners of emit and the invocations wake continues
    /// as well (they run in this VM), Host::to_str through Vm::origin.  The VM itself never
    /// looks at it: fuel, results and output are the same with any tag.  A clone keeps it; set
    /// it once after Vm::new (a later change holds for every call from then on, waiting
    /// invocations included)
    pub fn set_origin(&mut self, origin: u64) {
        self.origin = origin;
    }

    /// (S4) the tag of set_origin (0 until set)
    pub fn origin(&self) -> u64 {
        self.origin
    }

    // ---- invocations

    /// whether an invocation is pending (started or yielded)
    pub fn busy(&self) -> bool {
        !self.frames.is_empty()
    }

    /// start a call of the script's global function `name` (run() runs it)
    pub fn call(&mut self, name: &str, args: &[Value]) -> Result<(), Error> {
        match self.global(name) {
            Some(f @ Value::Func(_)) => self.call_value(f, args),
            _ => Err(usage(tf!("Unbekannte Funktion {}", name))),
        }
    }

    /// start a call of a function value (run() runs it)
    pub fn call_value(&mut self, f: Value, args: &[Value]) -> Result<(), Error> {
        if self.busy() {
            return Err(usage(String::from(t!("Die VM ist noch beschäftigt – erst run() bis zum Ende"))));
        }
        let Value::Func(r) = f else {
            return Err(usage(tf!("{} ist keine Funktion", self.type_of(f))));
        };
        if !self.valid(f) || !args.iter().all(|a| self.valid(*a)) {
            return Err(invalid());
        }
        self.stack.clear();
        self.stack.push(f);
        self.stack.extend_from_slice(args);
        self.call_fuel = 0;
        self.fuel_end = self.lim.fuel;
        let code = self.code.clone();
        if let Err(e) = self.push_frame(&code, r, 0, args.len()) {
            let err = match e {
                Exc::Fatal(kind, m) => Error { kind, msg: m, file: String::new(), line: 0, col: 0, trace: Vec::new() },
                _ => usage(String::from(t!("Aufruf nicht möglich"))),
            };
            self.abort();
            return Err(err);
        }
        Ok(())
    }

    /// run the pending invocation with up to `fuel` fuel (see the module comment)
    pub fn run(&mut self, host: &mut dyn Host, fuel: u64) -> Status {
        if !self.busy() {
            return Status::Error(usage(String::from(t!("Es läuft kein Aufruf – erst call()"))));
        }
        self.used = 0;
        self.running = true;
        // (S5) the FPU's modes on this thread are not known yet (the host may run the VM on any
        // thread): the first float operation probes
        self.float_unknown();
        // (what the host made for this run is on the stack now, or the host pinned it)
        self.nroots.clear();
        if let Some(d) = self.dbg.as_deref_mut() {
            d.run_starts();
        }
        if self.frames.len() == 1 && self.frames[0].closure.is_none() && self.frames[0].pc == 0 {
            // the top-level code: the stack check push_frame does for calls
            if 1 + self.code.protos[self.frames[0].proto as usize].max_stack as usize + 4 > self.lim.stack as usize {
                let e = self.error_here(ErrorKind::Stack, tf!("Der Stapel ist voll (mehr als {} Werte)", self.lim.stack));
                self.abort();
                self.running = false;
                return Status::Error(e);
            }
        }
        // a breakpoint, a step or a pause request: one instruction at a time (debug.rs)
        let debugging = self.dbg.as_ref().is_some_and(|d| d.active);
        let mut parked = false;
        let st = loop {
            let r = if debugging { self.exec_debug(host, fuel) } else { self.exec(host, fuel) };
            let e = match r {
                // new code linked: exec again with it
                Ok(Status::Yielded) if self.relink => continue,
                Ok(s) => break s,
                // (S2) a host object: the host does the instruction's work, then on
                Err(Exc::Hook) => match self.hooked(host) {
                    Ok(false) => continue,
                    Ok(true) => break Status::Yielded,
                    Err(e) => e,
                },
                // (S3) await of a promise that is not settled: the invocation waits (task.rs),
                // the VM is idle; Done gives the invocation's promise
                Err(Exc::Wait) => match self.park() {
                    Ok(p) => {
                        parked = true;
                        break Status::Done(p);
                    }
                    Err(e) => e,
                },
                Err(e) => e,
            };
            if let Err(err) = self.catch(e) {
                self.abort();
                break Status::Error(err);
            }
        };
        self.running = false;
        self.call_fuel += self.used;
        self.last = self.used;
        // (S2) the host objects the collector freed, when the invocation ends (not after a
        // slice: the host must hear of them at the same point however the run is split)
        if !self.dropped.is_empty() && matches!(st, Status::Done(_) | Status::Error(_)) {
            self.deliver(host);
        }
        // (S3) an invocation that had waited ended: its promise settles
        if !parked && matches!(st, Status::Done(_) | Status::Error(_)) && self.tasks.current_is_some() {
            self.task_ends(&st);
        }
        match st {
            Status::Done(v) => {
                self.result = v;
                if let Some(d) = self.dbg.as_deref_mut() {
                    d.invocation_ends();
                }
            }
            Status::Error(_) => {
                if let Some(d) = self.dbg.as_deref_mut() {
                    d.invocation_ends();
                }
            }
            _ => {}
        }
        st
    }

    /// continue an invocation after Status::Yielded or Status::Paused: the same as run(),
    /// named for readers of host code
    pub fn resume(&mut self, host: &mut dyn Host, fuel: u64) -> Status {
        self.run(host, fuel)
    }

    /// drop the pending invocation (a yielded callback of a device that was switched off, say);
    /// globals keep what it changed so far; (S3) one that had waited rejects its promise
    /// (cancel_waiting drops one that waits)
    pub fn cancel(&mut self) {
        self.abort();
        self.task_cancelled();
    }

    /// fuel used by the last run()
    pub fn last_fuel(&self) -> u64 {
        self.last
    }

    /// fuel used by the current (or last) invocation so far, (S3) over all its runs and waits
    pub fn call_fuel(&self) -> u64 {
        self.call_fuel
    }

    /// (S3) the fatal error of Limits::fuel, used up in the current stretch of the invocation
    #[cold]
    #[inline(never)]
    pub(crate) fn fuel_out(&self) -> Exc {
        Exc::Fatal(ErrorKind::Fuel, fuel_msg(self.lim.fuel, self.tasks.current_is_some()))
    }

    /// the limits the VM was made with
    pub fn limits(&self) -> Limits {
        self.lim
    }

    /// what print() wrote since the last take_output()
    pub fn output(&self) -> &str {
        &self.out
    }

    /// what print() wrote, emptying the buffer
    pub fn take_output(&mut self) -> String {
        core::mem::take(&mut self.out)
    }

    /// a global of the script or of the scripts added to it (not of its modules), or the value
    /// the host gave a host name
    pub fn global(&self, name: &str) -> Option<Value> {
        let n = self.units[0].gcount as usize;
        if let Some(i) = self.code.globals[..n].iter().position(|g| g == name) {
            return Some(self.globals[i]);
        }
        for u in self.units.iter().filter(|u| u.script) {
            let (b, n) = (u.gbase as usize, u.gcount as usize);
            if let Some(i) = self.code.globals[b..b + n].iter().position(|g| g == name) {
                return Some(self.globals[b + i]);
            }
        }
        let i = self.code.hosts.iter().position(|h| h.name == name)?;
        self.hostv[i]
    }

    /// set a global of the script, or give a name the script takes from the host a value (a
    /// map for config, say); false when the script uses no such name.  The value of a host
    /// name holds for the modules the script imports too, also for one the script itself does
    /// not use (false then, the value is kept).
    pub fn set_global(&mut self, name: &str, v: Value) -> bool {
        if !self.valid(v) {
            return false;
        }
        let n = self.units[0].gcount as usize;
        if let Some(i) = self.code.globals[..n].iter().position(|g| g == name) {
            self.globals[i] = v;
            return true;
        }
        let used = self.code.hosts.iter().position(|h| h.name == name && h.dotted.is_none());
        let i = match used {
            Some(i) => i,
            None if name.contains('.') => return false,
            None => {
                // a name of the host for the modules: kept as a native's value
                let Value::Native(i) = self.native(name) else { return false };
                i as usize
            }
        };
        self.hostv[i] = Some(v);
        used.is_some()
    }

    // ---- values for hosts

    /// whether a value belongs to this VM and is alive: a value of an object the collector
    /// freed (not pinned between runs), of another VM, or a cell is not
    pub fn valid(&self, v: Value) -> bool {
        match v {
            Value::Native(i) => (i as usize) < self.natives.len(),
            Value::Cell(_) => false,
            _ => match v.heap_ref() {
                None => true,
                Some(r) => matches!(
                    (v, self.heap.objs.get(r.0 as usize)),
                    (Value::Str(_), Some(Obj::Str(_)))
                        | (Value::Bytes(_), Some(Obj::Bytes(_)))
                        | (Value::List(_), Some(Obj::List(_)))
                        | (Value::Map(_), Some(Obj::Map(_)))
                        | (Value::Func(_), Some(Obj::Func(_)))
                        | (Value::Host(_), Some(Obj::Host(_) | Obj::HostValue(_) | Obj::Promise(_)))
                ),
            },
        }
    }

    /// the text of a str
    pub fn str(&self, v: Value) -> Option<&str> {
        match v {
            Value::Str(r) if self.valid(v) => Some(heap::text(&self.heap, r)),
            _ => None,
        }
    }

    /// the content of a bytes value
    pub fn bytes(&self, v: Value) -> Option<&[u8]> {
        match v {
            Value::Bytes(r) if self.valid(v) => Some(self.heap.bytes_of(r)),
            _ => None,
        }
    }

    /// the items of a list
    pub fn list(&self, v: Value) -> Option<&[Value]> {
        match v {
            Value::List(r) if self.valid(v) => Some(self.heap.list(r)),
            _ => None,
        }
    }

    /// m[key]; None when m is no map, the key is missing or of a type maps do not have
    pub fn map_get(&self, m: Value, key: Value) -> Option<Value> {
        let Value::Map(r) = m else { return None };
        if !self.valid(m) || !self.valid(key) {
            return None;
        }
        let k = self.heap.key(key)?;
        self.heap.map_find(r, k).map(|i| self.heap.map(r).entries[i].val)
    }

    /// m.key
    pub fn map_get_str(&self, m: Value, key: &str) -> Option<Value> {
        let Value::Map(r) = m else { return None };
        if !self.valid(m) {
            return None;
        }
        let k = Key::Str(key, heap::hash_str(key));
        self.heap.map_find(r, k).map(|i| self.heap.map(r).entries[i].val)
    }

    /// the entries of a map in order
    pub fn map_entries(&self, m: Value) -> Vec<(Value, Value)> {
        match m {
            Value::Map(r) if self.valid(m) => self.heap.map(r).iter().map(|e| (e.key, e.val)).collect(),
            _ => Vec::new(),
        }
    }

    /// "Speichergrenze erreicht" as a permanent str: what a host can still give a callback when
    /// the heap has no room for anything else; it takes none and is always valid
    pub fn limit_text(&self) -> Value {
        self.limit
    }

    /// a new str (valid until the next run unless the script keeps it or it is pinned)
    pub fn new_str(&mut self, s: &str) -> Result<Value, Error> {
        self.alloc(Obj::Str(StrObj::new(s))).map(Value::Str).map_err(plain)
    }

    /// a new bytes value
    pub fn new_bytes(&mut self, b: &[u8]) -> Result<Value, Error> {
        self.alloc(Obj::Bytes(b.into())).map(Value::Bytes).map_err(plain)
    }

    /// a new list of these items
    pub fn new_list(&mut self, items: Vec<Value>) -> Result<Value, Error> {
        if !items.iter().all(|v| self.valid(*v)) {
            return Err(invalid());
        }
        self.alloc(Obj::List(items)).map(Value::List).map_err(plain)
    }

    /// a new empty map
    pub fn new_map(&mut self) -> Result<Value, Error> {
        self.alloc(Obj::Map(Default::default())).map(Value::Map).map_err(plain)
    }

    /// m[k] = v (k: str, int or bool)
    pub fn map_set(&mut self, m: Value, k: Value, v: Value) -> Result<(), Error> {
        if !self.valid(m) || !self.valid(k) || !self.valid(v) {
            return Err(invalid());
        }
        self.set_key(m, k, v).map_err(plain)
    }

    /// remove m[k]; the old value
    pub fn map_remove(&mut self, m: Value, k: Value) -> Option<Value> {
        let Value::Map(r) = m else { return None };
        if !self.valid(m) || !self.valid(k) {
            return None;
        }
        let i = self.heap.key(k).and_then(|key| self.heap.map_find(r, key))?;
        self.heap.update(r, |o| match o {
            Obj::Map(map) => {
                let old = map.entries[i].val;
                map.remove_at(i);
                Some(old)
            }
            _ => None,
        })
    }

    /// append v to the list l
    pub fn list_push(&mut self, l: Value, v: Value) -> Result<(), Error> {
        let Value::List(r) = l else { return Err(usage(String::from(t!("list_push braucht eine Liste")))) };
        if !self.valid(l) || !self.valid(v) {
            return Err(invalid());
        }
        self.reserve(16).map_err(plain)?;
        self.heap.update(r, |o| {
            if let Obj::List(items) = o {
                items.push(v);
            }
        });
        Ok(())
    }

    /// l[i] = v (false when l is no list or i is out of range)
    pub fn list_set(&mut self, l: Value, i: usize, v: Value) -> bool {
        let Value::List(r) = l else { return false };
        if !self.valid(l) || !self.valid(v) {
            return false;
        }
        match self.heap.get_mut(r) {
            Obj::List(items) if i < items.len() => {
                items[i] = v;
                true
            }
            _ => false,
        }
    }

    /// replace the items of a list (sorting, filtering in place)
    pub fn list_replace(&mut self, l: Value, items: Vec<Value>) -> Result<(), Error> {
        let Value::List(r) = l else { return Err(usage(String::from(t!("list_replace braucht eine Liste")))) };
        if !self.valid(l) || !items.iter().all(|v| self.valid(*v)) {
            return Err(invalid());
        }
        let grow = 16 * items.len().saturating_sub(self.heap.list(r).len()) as u64;
        self.reserve(grow).map_err(plain)?;
        self.heap.update(r, |o| {
            if let Obj::List(v) = o {
                *v = items;
            }
        });
        Ok(())
    }

    /// a native function value for a host name ("timer.cancel")
    pub fn native(&mut self, name: &str) -> Value {
        if let Some(i) = self.natives.iter().position(|n| &*n.0 == name) {
            return Value::Native(i as u32);
        }
        self.natives.push((Arc::from(name), builtin_of(name)));
        self.hostv.resize(self.natives.len(), None);
        Value::Native(self.natives.len() as u32 - 1)
    }

    /// keep a value alive while the host holds it (a callback, say); an invalid value pins nil
    pub fn pin(&mut self, v: Value) -> Pin {
        let v = if self.valid(v) { v } else { Value::Nil };
        if let Some(i) = self.pin_free.pop() {
            self.pins[i as usize] = Some(v);
            return Pin(i);
        }
        self.pins.push(Some(v));
        Pin(self.pins.len() as u32 - 1)
    }

    /// the pinned value (nil after unpin)
    pub fn pinned(&self, p: Pin) -> Value {
        self.pins.get(p.0 as usize).copied().flatten().unwrap_or(Value::Nil)
    }

    /// let the collector have the value again
    pub fn unpin(&mut self, p: Pin) {
        if let Some(x) = self.pins.get_mut(p.0 as usize) {
            if x.take().is_some() {
                self.pin_free.push(p.0);
            }
        }
    }

    /// the value as print() shows it (strings as they are, inside lists and maps quoted)
    pub fn display(&self, v: Value) -> String {
        if !self.valid(v) {
            return String::from(t!("<ungültig>"));
        }
        let mut s = String::new();
        self.write_value(&mut s, v, false, 0, &mut Vec::new(), None);
        s
    }

    /// == of the script
    pub fn equal(&self, a: Value, b: Value) -> bool {
        if !self.valid(a) || !self.valid(b) {
            return false;
        }
        self.same(a, b)
    }

    /// v as JSON text like json.encode (indent 0: compact, else spaces per level); an Error
    /// (kind Uncaught, the message) for data JSON cannot hold
    pub fn json_encode(&mut self, v: Value, indent: u32) -> Result<String, Error> {
        if !self.valid(v) {
            return Err(invalid());
        }
        let saved = (self.used, self.call_fuel, self.fuel_end);
        (self.used, self.call_fuel, self.fuel_end) = (0, 0, self.lim.fuel);
        let r = jsonlib::encode(self, v, indent);
        (self.used, self.call_fuel, self.fuel_end) = saved;
        r.map_err(plain)
    }

    /// the value of a JSON text like json.decode (valid until the next run unless the script
    /// keeps it or it is pinned)
    pub fn json_decode(&mut self, text: &str) -> Result<Value, Error> {
        let saved = (self.used, self.call_fuel, self.fuel_end);
        (self.used, self.call_fuel, self.fuel_end) = (0, 0, self.lim.fuel);
        let r = jsonlib::decode(self, text.as_bytes());
        (self.used, self.call_fuel, self.fuel_end) = saved;
        r.map_err(plain)
    }

    /// display() with the host's text for its objects (Host::to_str), as print shows a value
    pub fn display_with(&self, v: Value, host: &dyn Host) -> String {
        if !self.valid(v) {
            return String::from(t!("<ungültig>"));
        }
        let mut s = String::new();
        self.write_value(&mut s, v, false, 0, &mut Vec::new(), Some(host));
        s
    }

    // ---- (S2) host objects

    /// the object of the host for (ty, id): the same value while the script holds it (== is
    /// identity), a new one after the collector freed it (Host::drop told the host).  Valid
    /// until the next run unless the script keeps it or it is pinned, like new_str.
    pub fn new_object(&mut self, ty: &'static str, id: u64) -> Result<Value, Error> {
        self.object_value(ty, id).map_err(plain)
    }

    /// a new object of the host's value type ty with its data (copied; the script cannot change
    /// it): == compares the type and the data, print shows "ty(data..)" unless Host::to_str
    /// says otherwise; Host::drop is not told when it goes
    pub fn new_value(&mut self, ty: &'static str, data: &[Value]) -> Result<Value, Error> {
        if !data.iter().all(|v| self.valid(*v)) {
            return Err(invalid());
        }
        self.value_object(ty, data).map_err(plain)
    }

    /// the type, id and value of a host object (None for other values)
    pub fn object(&self, v: Value) -> Option<Object> {
        match v {
            Value::Host(r) if self.valid(v) => Some(self.object_of(r)),
            _ => None,
        }
    }

    /// the data of a value type's object (None for other values)
    pub fn data(&self, v: Value) -> Option<&[Value]> {
        match v {
            Value::Host(r) if self.valid(v) => match &self.heap.objs[r.0 as usize] {
                Obj::HostValue(h) => Some(&h.data),
                _ => None,
            },
            _ => None,
        }
    }

    /// the live object of (ty, id), if the VM has one (no new one)
    pub fn find_object(&self, ty: &str, id: u64) -> Option<Value> {
        let t = self.types.iter().position(|x| *x == ty)? as u32;
        self.objects.get(&(t, id)).map(|r| Value::Host(*r))
    }

    /// the type name the script sees (type(v)): the host's for its objects
    #[inline(never)]
    pub fn type_of(&self, v: Value) -> &'static str {
        match v {
            Value::Host(r) if self.valid(v) => self.object_of(r).ty,
            _ => v.type_name(),
        }
    }

    /// the host objects the collector freed and Host::drop has not been told of yet, oldest
    /// first; they are not reported again (for a host that wants them now: after collect(), say)
    pub fn take_dropped(&mut self) -> Vec<Object> {
        let d = self.pending_drops();
        d.into_iter().map(|h| Object { ty: self.types[h.ty as usize], id: h.id, value: Value::Nil }).collect()
    }

    /// the functions of obj.on(event, f) on this object, in the order they came (a copy)
    pub fn listeners(&self, obj: Value, event: &str) -> Vec<Value> {
        match obj {
            Value::Host(r) if self.valid(obj) => self.listeners_of(r, event),
            _ => Vec::new(),
        }
    }

    /// whether any object has a listener for event (a cheap look before an event is made)
    pub fn has_listeners(&self, event: &str) -> bool {
        self.listeners.iter().any(|l| &*l.event == event)
    }

    /// the listeners of the VM (all objects, all events)
    pub fn listener_count(&self) -> usize {
        self.listeners.len()
    }

    /// forget every listener of obj, for an object the host deleted (a shape removed from its
    /// page): the functions and the object may then be collected; the number removed
    pub fn remove_listeners(&mut self, obj: Value) -> usize {
        let Value::Host(r) = obj else { return 0 };
        if !self.valid(obj) {
            return 0;
        }
        let before = self.listeners.len();
        let mut freed = 0;
        self.listeners.retain(|l| {
            let keep = l.obj != r;
            if !keep {
                freed += l.size();
            }
            keep
        });
        self.heap.bytes = self.heap.bytes.saturating_sub(freed);
        before - self.listeners.len()
    }

    /// call the listeners of `event` on obj with args (the event object, say), each as an
    /// invocation of its own (fuel and limits as for call_value) run to its end, in the order
    /// they came; one an earlier listener removed does not run.  An error ends only its
    /// listener (Handled::error), the next one runs.  Only while the VM is idle; a pause of the
    /// debugger does not stop it (a host with a debugger runs listeners() through call_value
    /// itself).  Bubbling is the host's: it calls emit for the object, then for its parent ..
    /// while its event object does not say stop.  (S3) A listener that waits in await counts as
    /// handled (no error, its fuel so far); it goes on through Vm::wake.
    pub fn emit(&mut self, host: &mut dyn Host, obj: Value, event: &str, args: &[Value]) -> Result<Vec<Handled>, Error> {
        if self.busy() {
            return Err(usage(String::from(t!("Die VM ist noch beschäftigt – erst run() bis zum Ende"))));
        }
        let Value::Host(r) = obj else { return Err(usage(tf!("emit braucht ein Objekt des Hosts, nicht {}", obj.type_name()))) };
        if !self.valid(obj) || !args.iter().all(|a| self.valid(*a)) {
            return Err(invalid());
        }
        let fs = self.listeners_of(r, event);
        let mut out = Vec::with_capacity(fs.len());
        if fs.is_empty() {
            return Ok(out);
        }
        // the arguments, the object and the listeners (one may take another away) stay alive
        // between the listeners' runs
        let pins: Vec<Pin> = args.iter().chain(core::iter::once(&obj)).chain(fs.iter()).map(|a| self.pin(*a)).collect();
        for f in fs {
            if !self.listeners.iter().any(|l| l.obj == r && &*l.event == event && self.same(l.f, f)) {
                continue;
            }
            let now: Vec<Value> = pins[..args.len()].iter().map(|p| self.pinned(*p)).collect();
            if let Err(e) = self.call_value(f, &now) {
                out.push(Handled { fuel: 0, error: Some(e) });
                continue;
            }
            let error = loop {
                match self.run(host, u64::MAX) {
                    Status::Done(_) => break None,
                    Status::Error(e) => break Some(e),
                    Status::Yielded | Status::Paused(_) => {}
                }
            };
            out.push(Handled { fuel: self.call_fuel, error });
        }
        for p in pins {
            self.unpin(p);
        }
        Ok(out)
    }

    /// the functions of event on object r
    fn listeners_of(&self, r: Ref, event: &str) -> Vec<Value> {
        self.listeners.iter().filter(|l| l.obj == r && &*l.event == event).map(|l| l.f).collect()
    }

    /// the index of a type name (a new one at its first use)
    fn type_index(&mut self, ty: &'static str) -> u32 {
        if let Some(i) = self.types.iter().position(|x| *x == ty) {
            return i as u32;
        }
        self.types.push(ty);
        self.tstrs.push(Value::Nil);
        self.types.len() as u32 - 1
    }

    /// what the host sees of the host object r
    #[inline(never)]
    pub(crate) fn object_of(&self, r: Ref) -> Object {
        match &self.heap.objs[r.0 as usize] {
            Obj::Host(h) => Object { ty: self.types[h.ty as usize], id: h.id, value: Value::Host(r) },
            Obj::HostValue(h) => Object { ty: self.types[h.ty as usize], id: 0, value: Value::Host(r) },
            // (S3) a promise (task.rs): its id is the one the host settles it by
            Obj::Promise(p) => Object { ty: "promise", id: p.id, value: Value::Host(r) },
            _ => Object { ty: "?", id: 0, value: Value::Host(r) },
        }
    }

    /// type(x) of a host object: its type name as a str (kept for the next time)
    #[inline(never)]
    fn type_str(&mut self, r: Ref) -> Result<Value, Exc> {
        let t = match &self.heap.objs[r.0 as usize] {
            Obj::Host(h) => Some(h.ty),
            Obj::HostValue(h) => Some(h.ty),
            Obj::Promise(_) => None,
            _ => return internal(),
        };
        let t = match t {
            Some(t) => t,
            None => self.type_index("promise"),
        } as usize;
        if self.tstrs[t] == Value::Nil {
            let v = self.alloc_str(String::from(self.types[t]))?;
            self.tstrs[t] = v;
        }
        Ok(self.tstrs[t])
    }

    /// new_object: the live object of (ty, id) or a new one
    pub(crate) fn object_value(&mut self, ty: &'static str, id: u64) -> Result<Value, Exc> {
        let t = self.type_index(ty);
        if let Some(&r) = self.objects.get(&(t, id)) {
            // (the script may no longer hold it: rooted like a new object until the native
            // returns or the next run)
            if self.in_native || !self.running {
                self.nroots.push(r);
            }
            return Ok(Value::Host(r));
        }
        let r = self.alloc(Obj::Host(HostObj { ty: t, id }))?;
        self.objects.insert((t, id), r);
        // (a drop of the earlier object of (ty, id) the host has not been told of stays in
        // `dropped`: pending_drops leaves it out while the object is back, so the host never
        // hears of the gap.  Removing it here cost a scan of `dropped` per new object, quadratic
        // when a collection in the middle of a native that makes thousands of objects freed
        // thousands: S5 measured 35 ms for an event handler reading 10 000 objects)
        Ok(Value::Host(r))
    }

    /// new_value without the checks
    pub(crate) fn value_object(&mut self, ty: &'static str, data: &[Value]) -> Result<Value, Exc> {
        let t = self.type_index(ty);
        let r = self.alloc(Obj::HostValue(HostVal { ty: t, data: data.into() }))?;
        Ok(Value::Host(r))
    }

    /// tell the host what the collector freed (Host::drop)
    #[inline(never)]
    #[cold]
    fn deliver(&mut self, host: &mut dyn Host) {
        for h in self.pending_drops() {
            host.drop(Object { ty: self.types[h.ty as usize], id: h.id, value: Value::Nil });
        }
    }

    /// the drops to tell the host, oldest first, `dropped` emptied: an object whose (ty, id) is
    /// alive again is left out (the host never hears of the gap), and of an object freed, made
    /// again and freed again only its last drop counts (as it did when a new object removed the
    /// earlier drop at once)
    fn pending_drops(&mut self) -> Vec<HostObj> {
        let d = core::mem::take(&mut self.dropped);
        if d.len() < 2 && d.iter().all(|h| !self.objects.contains_key(&(h.ty, h.id))) {
            return d;
        }
        let mut seen = alloc::collections::BTreeSet::new();
        let mut out: Vec<HostObj> = d.into_iter().rev().filter(|h| !self.objects.contains_key(&(h.ty, h.id)) && seen.insert((h.ty, h.id))).collect();
        out.reverse();
        out
    }

    /// a hook of the host (get, set, method, op, listen) like a native: what it allocates stays
    /// until it returns, its value is checked; Err(Fail::Unknown) throws unknown()
    fn hook(&mut self, host: &mut dyn Host, what: &str, f: impl FnOnce(&mut dyn Host, &mut Cx) -> Result<Value, Fail>, unknown: impl FnOnce() -> String) -> Result<Value, Exc> {
        if !self.dropped.is_empty() {
            self.deliver(host);
        }
        let (mark, was) = (self.nroots.len(), self.in_native);
        self.in_native = true;
        self.fatal_kind = None;
        let r = f(host, &mut Cx { vm: self });
        self.in_native = was;
        self.nroots.truncate(mark);
        // (S5) the host had control: the next float operation probes again
        self.float_unknown();
        if !matches!(r, Err(Fail::Throw(_) | Fail::Fatal(_))) {
            self.escaped = None;
        }
        match r {
            Ok(v) | Err(Fail::Throw(v)) if !self.valid(v) => Err(invalid_return(what)),
            Ok(v) => Ok(v),
            Err(Fail::Unknown) => cold_msg(unknown),
            Err(Fail::Throw(v)) => Err(Exc::Throw(v)),
            Err(Fail::Fatal(m)) => Err(Exc::Fatal(self.fatal_kind.take().unwrap_or(ErrorKind::Host), m)),
        }
    }

    /// an instruction that met a host object (Exc::Hook): its work through the host, with the
    /// operands still on the stack
    #[inline(never)]
    #[cold]
    fn hook_op(&mut self, code: &Code, host: &mut dyn Host, op: Op) -> Result<(), Exc> {
        let n = self.stack.len();
        let name = |k: u32| match &code.consts[k as usize] {
            Const::Str(s) => Ok(s.as_str()),
            _ => internal(),
        };
        match op {
            Op::GetField(_) | Op::GetHostField(_) => {
                let k = match op {
                    Op::GetField(k) => k,
                    Op::GetHostField(h) => match code.hosts[h as usize].dotted {
                        Some((_, k)) => k,
                        None => return internal(),
                    },
                    _ => return internal(),
                };
                let name = name(k)?;
                let Value::Host(r) = self.stack[n - 1] else { return internal() };
                let obj = self.object_of(r);
                let v = self.hook(host, name, |h, cx| h.get(cx, obj, name), || tf!("{} hat keine Eigenschaft {}", obj.ty, name))?;
                self.stack[n - 1] = v;
            }
            Op::SetField(k) => {
                let name = name(k)?;
                let (Value::Host(r), v) = (self.stack[n - 2], self.stack[n - 1]) else { return internal() };
                let obj = self.object_of(r);
                self.hook(host, name, |h, cx| h.set(cx, obj, name, v).map(|()| Value::Nil), || tf!("{} hat keine Eigenschaft {}", obj.ty, name))?;
                self.stack.truncate(n - 2);
            }
            // (S3) {x, y} = a host object: its properties
            Op::Key(s, k) => {
                let name = name(k)?;
                let base = self.frames.last().map_or(0, |f| f.base as usize);
                let Value::Host(r) = self.stack[base + s as usize] else { return internal() };
                let obj = self.object_of(r);
                let v = self.hook(host, name, |h, cx| h.get(cx, obj, name), || tf!("{} hat keine Eigenschaft {}", obj.ty, name))?;
                self.stack.push(v);
            }
            Op::Neg => {
                let a = self.stack[n - 1];
                let t = self.type_of(a);
                let v = self.hook(host, "-", |h, cx| h.op(cx, Operator::Neg, a, Value::Nil), || tf!("Das Minus passt nicht zu {}", t))?;
                self.stack[n - 1] = v;
            }
            _ => {
                let (a, b) = (self.stack[n - 2], self.stack[n - 1]);
                let o = match op {
                    Op::Add => Operator::Add,
                    Op::Sub => Operator::Sub,
                    Op::Mul => Operator::Mul,
                    Op::Div => Operator::Div,
                    Op::Rem => Operator::Rem,
                    Op::Lt => Operator::Lt,
                    Op::Le => Operator::Le,
                    Op::Gt => Operator::Gt,
                    Op::Ge => Operator::Ge,
                    _ => return internal(),
                };
                let cmp = matches!(op, Op::Lt | Op::Le | Op::Gt | Op::Ge);
                let (ta, tb) = (self.type_of(a), self.type_of(b));
                let what = || if cmp { t!("Der Vergleich") } else { t!("Der Operator") };
                let v = self.hook(host, o.text(), |h, cx| h.op(cx, o, a, b), || tf!("{} {} passt nicht zu {} und {}", what(), o.text(), ta, tb))?;
                let v = if cmp { Value::Bool(v.truthy()) } else { v };
                self.stack.truncate(n - 2);
                self.stack.push(v);
            }
        }
        Ok(())
    }

    /// obj.name(args) on the host object r: on / off here, the rest Host::method
    #[inline(never)]
    fn host_method(&mut self, host: &mut dyn Host, r: Ref, name: &str, args: &[Value]) -> Result<Value, Exc> {
        let obj = self.object_of(r);
        match name {
            "on" | "off" => self.listen(host, obj, name == "on", args),
            _ => self.hook(host, name, |h, cx| h.method(cx, obj, name, args), || tf!("{} hat keine Methode {}", obj.ty, name)),
        }
    }

    /// obj.on(event, f) / obj.off(event, f) (off without f: every function of the event)
    fn listen(&mut self, host: &mut dyn Host, obj: Object, on: bool, args: &[Value]) -> Result<Value, Exc> {
        let w = if on { "on" } else { "off" };
        let (ev, f) = (args.first().copied().unwrap_or(Value::Nil), args.get(1).copied().unwrap_or(Value::Nil));
        let Value::Str(er) = ev else { return msg(tf!("{}.{}: das Ereignis muss str sein, nicht {}", obj.ty, w, self.type_of(ev))) };
        if let Value::Native(_) = f {
            return msg(tf!("{}.{}: hier muss eine Funktion des Skripts stehen, etwa fn(e) {{ .. }}", obj.ty, w));
        }
        if !(matches!(f, Value::Func(_)) || (!on && f == Value::Nil)) {
            return msg(tf!("{}.{}: hier muss eine Funktion stehen, nicht {}", obj.ty, w, self.type_of(f)));
        }
        let event = String::from(heap::text(&self.heap, er));
        self.hook(host, w, |h, cx| h.listen(cx, obj, &event, on).map(|()| Value::Nil), || tf!("{} hat kein Ereignis {}", obj.ty, event))?;
        let Value::Host(r) = obj.value else { return internal() };
        if on {
            if self.listeners.iter().any(|l| l.obj == r && *l.event == *event && self.same(l.f, f)) {
                return Ok(Value::Nil);
            }
            let l = Listener { obj: r, event: event.into_boxed_str(), f };
            self.reserve(l.size())?;
            self.heap.bytes += l.size();
            self.listeners.push(l);
        } else {
            let mut freed = 0;
            let all = f == Value::Nil;
            let mut keep = core::mem::take(&mut self.listeners);
            keep.retain(|l| {
                let hit = l.obj == r && *l.event == *event && (all || self.same(l.f, f));
                if hit {
                    freed += l.size();
                }
                !hit
            });
            self.listeners = keep;
            self.heap.bytes = self.heap.bytes.saturating_sub(freed);
        }
        Ok(Value::Nil)
    }

    pub(crate) fn same(&self, a: Value, b: Value) -> bool {
        match (a, b) {
            (Value::Nil, Value::Nil) => true,
            (Value::Bool(x), Value::Bool(y)) => x == y,
            (Value::Int(x), Value::Int(y)) => x == y,
            (Value::Int(x), Value::Float(y)) | (Value::Float(y), Value::Int(x)) => num::cmp_int(x, y) == Some(Ordering::Equal),
            (Value::Float(x), Value::Float(y)) => num::eq(x, y),
            (Value::Str(x), Value::Str(y)) => x == y || heap::text(&self.heap, x) == heap::text(&self.heap, y),
            (Value::Bytes(x), Value::Bytes(y)) => x == y || self.heap.bytes_of(x) == self.heap.bytes_of(y),
            (Value::List(x), Value::List(y)) | (Value::Map(x), Value::Map(y)) | (Value::Func(x), Value::Func(y)) => x == y,
            (Value::Native(x), Value::Native(y)) => x == y,
            (Value::Host(x), Value::Host(y)) => x == y || self.same_data(x, y),
            _ => false,
        }
    }

    /// (S2) two objects of one value type with equal data
    #[inline(never)]
    #[cold]
    fn same_data(&self, x: Ref, y: Ref) -> bool {
        match (&self.heap.objs[x.0 as usize], &self.heap.objs[y.0 as usize]) {
            (Obj::HostValue(a), Obj::HostValue(b)) => {
                a.ty == b.ty && a.data.len() == b.data.len() && a.data.iter().zip(b.data.iter()).all(|(p, q)| self.same(*p, *q))
            }
            _ => false,
        }
    }

    // ---- the collector

    /// collect garbage now: everything the script cannot reach, except pinned values and the
    /// last result, is freed
    pub fn collect(&mut self) {
        self.nroots.clear();
        self.gc();
    }

    fn gc(&mut self) {
        let mut gray: Vec<u32> = Vec::new();
        let roots = self.stack.iter().chain(self.globals.iter()).chain(self.hostv.iter().flatten()).chain(self.pins.iter().flatten());
        // the modules' constants and maps
        let modules = self.consts[self.kperm as usize..].iter().chain(self.units.iter().filter_map(|u| u.map.as_ref()));
        for v in roots.chain(modules).chain(core::iter::once(&self.result)) {
            self.heap.mark(*v, &mut gray);
        }
        for r in &self.nroots {
            self.heap.mark_ref(*r, &mut gray);
        }
        for f in &self.frames {
            if let Some(c) = f.closure {
                self.heap.mark_ref(c, &mut gray);
            }
        }
        // (S2) the type names' strs, the listeners with their objects
        for v in &self.tstrs {
            self.heap.mark(*v, &mut gray);
        }
        for l in &self.listeners {
            self.heap.mark_ref(l.obj, &mut gray);
            self.heap.mark(l.f, &mut gray);
        }
        // (S3) the promises not settled yet, the waiting invocations' stacks and closures
        self.tasks.roots(&mut self.heap, &mut gray);
        self.heap.trace(&mut gray);
        let mut gone = Vec::new();
        self.heap.sweep(self.permanent, &mut gone);
        for h in gone {
            self.objects.remove(&(h.ty, h.id));
            self.dropped.push(h);
        }
        self.next_gc = (self.heap.bytes * 2).max(MIN_GC).min(self.lim.heap);
        self.gcs += 1;
    }

    /// accounted bytes of the collectable objects
    pub fn heap_bytes(&self) -> u64 {
        self.heap.bytes
    }

    /// objects on the heap (without the program's constants)
    pub fn heap_objects(&self) -> u32 {
        self.heap.count - self.permanent
    }

    /// collections so far
    pub fn collections(&self) -> u32 {
        self.gcs
    }

    /// make room for n more bytes: collect when the threshold is crossed (every live value is
    /// rooted: on the stack, in nroots), fail beyond the limit
    pub(crate) fn reserve(&mut self, n: u64) -> Result<(), Exc> {
        if self.heap.bytes + n > self.next_gc {
            self.gc();
        }
        if self.heap.bytes + n > self.lim.heap {
            return Err(Exc::Fatal(ErrorKind::Heap, tf!("Speichergrenze erreicht ({} Bytes)", self.lim.heap)));
        }
        Ok(())
    }

    /// a new object; the values it holds must be rooted elsewhere until it is (on the stack)
    pub(crate) fn alloc(&mut self, o: Obj) -> Result<Ref, Exc> {
        self.reserve(heap::size_of(&o))?;
        let r = self.heap.insert(o);
        if self.in_native || !self.running {
            self.nroots.push(r);
        }
        Ok(r)
    }

    pub(crate) fn alloc_str(&mut self, s: String) -> Result<Value, Exc> {
        let o = StrObj { hash: heap::hash_str(&s), chars: s.chars().count() as u32, s: s.into_boxed_str() };
        self.alloc(Obj::Str(o)).map(Value::Str)
    }

    // ---- errors

    fn abort(&mut self) {
        self.drop_frames(0);
        self.stack.clear();
        self.nroots.clear();
        self.in_native = false;
        self.yield_req = false;
        self.floor = 0;
        self.nest = 0;
        self.fatal_kind = None;
        self.escaped = None;
        if let Some(d) = self.dbg.as_deref_mut() {
            d.invocation_ends();
        }
    }

    /// cut the frames down to `keep`: a module whose top-level code is cut off failed
    /// (module.rs: the next import runs it again)
    pub(crate) fn drop_frames(&mut self, keep: usize) {
        for f in self.frames.iter().skip(keep) {
            if f.closure.is_none() && f.proto != 0 {
                let u = self.code.protos[f.proto as usize].unit as usize;
                self.units[u].state = UnitState::Failed;
            }
        }
        self.frames.truncate(keep);
    }

    /// the position in every frame, innermost first
    pub(crate) fn trace(&self) -> Vec<TraceLine> {
        let mut trace = Vec::new();
        for f in self.frames.iter().rev() {
            let p = &self.code.protos[f.proto as usize];
            let (file, line, col) = self.call_site(f);
            trace.push(TraceLine { func: p.name.clone(), file: String::from(file), line, col });
        }
        trace
    }

    /// the file, line and column of a frame's current instruction (for a caller: its call)
    fn call_site(&self, f: &Frame) -> (&str, u32, u32) {
        let p = &self.code.protos[f.proto as usize];
        let at = (f.pc as usize).saturating_sub(1).min(p.pos.len().saturating_sub(1));
        let (line, col) = p.pos.get(at).copied().unwrap_or((0, 0));
        (&self.units[p.unit as usize].path, line, col)
    }

    /// (S1) where the running native was called: the call of the innermost frame
    pub(crate) fn position(&self) -> Position {
        match self.frames.last() {
            Some(f) => {
                let (file, line, col) = self.call_site(f);
                Position { file: String::from(file), line, col }
            }
            None => Position::default(),
        }
    }

    /// the warnings natives gave (Cx::warn) since the last take_warnings, oldest first
    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// the warnings natives gave since the last take_warnings, (S3) with those of the modules
    /// and scripts compiled for a program of compile_api in the order they came, emptying the
    /// list; at most MAX_WARNINGS are kept in between, later ones only counted
    /// (warnings_dropped)
    pub fn take_warnings(&mut self) -> Vec<Warning> {
        core::mem::take(&mut self.warnings)
    }

    /// how many warnings did not fit (more than MAX_WARNINGS before a take_warnings), since
    /// the VM was made
    pub fn warnings_dropped(&self) -> u64 {
        self.warnings_dropped
    }

    /// an Error at the current instruction, with the trace of all frames
    fn error_here(&self, kind: ErrorKind, msg: String) -> Error {
        let trace = self.trace();
        let (file, line, col) = trace.first().map_or((String::new(), 0, 0), |t| (t.file.clone(), t.line, t.col));
        Error { kind, msg, file, line, col, trace }
    }

    /// the Error of an exception (Some) or a fatal error (None) nothing caught: where it left a
    /// callback when it came from one, else at the current instruction
    fn located(&mut self, v: Option<Value>, kind: ErrorKind, msg: String) -> Error {
        match self.escaped.take() {
            Some((ev, trace, own)) if ev == v && !trace.is_empty() => {
                let (file, line, col) = (trace[0].file.clone(), trace[0].line, trace[0].col);
                Error { kind, msg: own.unwrap_or(msg), file, line, col, trace }
            }
            _ => self.error_here(kind, msg),
        }
    }

    /// note where an exception or a fatal error leaves a callback (the innermost one wins)
    fn escape(&mut self, v: Option<Value>) {
        if !self.escaped.as_ref().is_some_and(|(ev, _, _)| *ev == v) {
            self.escaped = Some((v, self.trace(), None));
        }
    }

    /// the value a runtime error throws (its message as a str); Err when even that does not fit
    fn thrown(&mut self, e: Exc) -> Result<Value, (ErrorKind, String)> {
        match e {
            Exc::Fatal(kind, m) => Err((kind, m)),
            Exc::Throw(v) => Ok(v),
            Exc::Msg(m) => self.alloc_str(m.clone()).map_err(|_| (ErrorKind::Uncaught, m)),
            Exc::Hook | Exc::Wait => Err((ErrorKind::Internal, String::from(t!("Interner Fehler der Skript-VM")))),
        }
    }

    /// throw v to the innermost handler around the current instruction of a frame above the
    /// floor; false when there is none (the frames stay)
    fn unwind(&mut self, v: Value) -> bool {
        for fi in (self.floor..self.frames.len()).rev() {
            let f = self.frames[fi];
            let at = f.pc.saturating_sub(1);
            let p = &self.code.protos[f.proto as usize];
            if let Some(h) = p.handlers.iter().find(|h| h.start <= at && at < h.end).copied() {
                self.drop_frames(fi + 1);
                self.frames[fi].pc = h.target;
                self.stack.truncate((f.base + h.height) as usize);
                self.stack.push(v);
                return true;
            }
        }
        false
    }

    /// an exception of the invocation: caught by a handler, or the Error that ends it
    fn catch(&mut self, e: Exc) -> Result<(), Error> {
        let v = match self.thrown(e) {
            Ok(v) => v,
            Err((kind, m)) => return Err(self.located(None, kind, m)),
        };
        if self.unwind(v) {
            self.escaped = None;
            return Ok(());
        }
        let m = match v {
            Value::Str(r) => String::from(heap::text(&self.heap, r)),
            _ => self.display(v),
        };
        Err(self.located(Some(v), ErrorKind::Uncaught, m))
    }

    /// Cx::call: run f with args to its end inside a native; its result, or the exception it
    /// did not catch
    pub(crate) fn nested(&mut self, host: &mut dyn Host, f: Value, args: &[Value]) -> Result<Value, Fail> {
        if self.nest >= MAX_NEST {
            self.fatal_kind = Some(ErrorKind::Depth);
            return Err(Fail::Fatal(tf!("Zu tief verschachtelte Rückrufe (mehr als {})", MAX_NEST)));
        }
        if !self.valid(f) || !args.iter().all(|a| self.valid(*a)) {
            return Err(Fail::Fatal(String::from(t!("Ungültiger Wert für Cx::call"))));
        }
        let (fpos, entry) = (self.stack.len(), self.frames.len());
        self.stack.push(f);
        self.stack.extend_from_slice(args);
        let saved = (self.floor, self.in_native);
        self.floor = entry;
        self.in_native = false;
        self.nest += 1;
        // (S5) the native may have changed the FPU's modes before it called back: probe again
        self.float_unknown();
        let r = self.nested_run(host, f, fpos, args.len());
        self.nest -= 1;
        (self.floor, self.in_native) = saved;
        self.drop_frames(entry);
        self.stack.truncate(fpos);
        // the native may allocate before it returns the value
        if let Ok(v) | Err(Fail::Throw(v)) = &r {
            if let Some(rf) = v.heap_ref() {
                self.nroots.push(rf);
            }
        }
        r
    }

    fn nested_run(&mut self, host: &mut dyn Host, f: Value, fpos: usize, argc: usize) -> Result<Value, Fail> {
        let mut res: Result<Status, Exc> = match f {
            Value::Func(r) => match self.push_frame(&self.code.clone(), r, fpos, argc) {
                Ok(_) => self.exec(host, u64::MAX),
                Err(e) => Err(e),
            },
            Value::Native(i) => match self.call_native(host, i, fpos + 1, fpos) {
                Ok(Called::Native) => Ok(Status::Done(self.stack[fpos])),
                // import runs a module's code
                Ok(_) => self.exec(host, u64::MAX),
                Err(e) => Err(e),
            },
            v => msg(tf!("{} ist keine Funktion", self.type_of(v))),
        };
        let mut yielded = false;
        loop {
            let e = match res {
                Ok(Status::Done(v)) => {
                    self.yield_req |= yielded;
                    return Ok(v);
                }
                Ok(Status::Yielded) if self.relink => {
                    res = self.exec(host, u64::MAX);
                    continue;
                }
                Ok(Status::Yielded | Status::Paused(_)) => {
                    // a native asked to yield: that happens after the outer call
                    yielded = true;
                    res = self.exec(host, u64::MAX);
                    continue;
                }
                Ok(Status::Error(e)) => return Err(Fail::Fatal(e.msg)),
                // (S2) a host object: the host does the instruction's work, then on (a yield it
                // asks for waits until the native returns, as a callback's)
                Err(Exc::Hook) => match self.hooked(host) {
                    Ok(y) => {
                        yielded |= y;
                        res = self.exec(host, u64::MAX);
                        continue;
                    }
                    Err(e) => e,
                },
                Err(e) => e,
            };
            match self.thrown(e) {
                Err((kind, m)) => {
                    self.fatal_kind = Some(kind);
                    self.escape(None);
                    return Err(Fail::Fatal(m));
                }
                Ok(v) => {
                    if !self.unwind(v) {
                        self.escape(Some(v));
                        return Err(Fail::Throw(v));
                    }
                    self.escaped = None;
                }
            }
            res = self.exec(host, u64::MAX);
        }
    }

    // ---- calls

    /// code: the code exec holds (a function of a module linked after it is in self.code:
    /// NewCode)
    fn push_frame(&mut self, code: &Code, r: Ref, fpos: usize, argc: usize) -> Result<Called, Exc> {
        let proto = self.heap.closure(r).proto;
        let (params, need, called) = match code.protos.get(proto as usize) {
            Some(p) => (p.params, p.max_stack, Called::Frame),
            None => {
                let p = &self.code.protos[proto as usize];
                (p.params, p.max_stack, Called::NewCode)
            }
        };
        if self.frames.len() as u32 >= self.lim.depth {
            let m = tf!("Zu viele Aufrufe ineinander (mehr als {}) – endet die Rekursion?", self.lim.depth);
            return Err(Exc::Fatal(ErrorKind::Depth, m));
        }
        let base = fpos + 1;
        let want = params as usize;
        if base + need as usize + 4 > self.lim.stack as usize {
            return Err(Exc::Fatal(ErrorKind::Stack, tf!("Der Stapel ist voll (mehr als {} Werte)", self.lim.stack)));
        }
        if argc < want {
            self.stack.resize(base + want, Value::Nil);
        } else {
            self.stack.truncate(base + want);
        }
        self.frames.push(Frame { proto, closure: Some(r), base: base as u32, pc: 0 });
        Ok(called)
    }

    /// call the value at stack[fpos] with the argc values above it: a frame was pushed, or a
    /// native ran (its result replaced callee and arguments)
    fn call_at(&mut self, code: &Code, host: &mut dyn Host, fpos: usize, argc: usize) -> Result<Called, Exc> {
        match self.stack[fpos] {
            Value::Func(r) => self.push_frame(code, r, fpos, argc),
            Value::Native(i) => self.call_native(host, i, fpos + 1, fpos),
            v => msg(tf!("{} ist keine Funktion", self.type_of(v))),
        }
    }

    /// run native i with the stack values from `from` on; its result replaces the stack from
    /// `to` on.  NewCode when it pushed a frame instead (import runs a module's code; the
    /// frame's value lands at `to`)
    fn call_native(&mut self, host: &mut dyn Host, i: u32, from: usize, to: usize) -> Result<Called, Exc> {
        let (name, b) = self.natives[i as usize].clone();
        let mut args = core::mem::take(&mut self.scratch);
        args.clear();
        args.extend_from_slice(&self.stack[from..]);
        let r = match b {
            Some(Builtin::Lib(f)) => self.lib_call(host, f, &args),
            Some(Builtin::Import) => {
                let r = self.import(host, &args, to);
                args.clear();
                self.scratch = args;
                return r.map(|pushed| if pushed { Called::NewCode } else { Called::Native });
            }
            Some(b) => self.builtin(host, b, &args),
            None => self.host_call(host, &name, &args, None),
        };
        args.clear();
        self.scratch = args;
        let v = r?;
        self.stack.truncate(to);
        self.stack.push(v);
        Ok(Called::Native)
    }

    #[inline(never)]
    fn host_call(&mut self, host: &mut dyn Host, name: &str, args: &[Value], method: Option<(&str, &str)>) -> Result<Value, Exc> {
        if !self.dropped.is_empty() {
            self.deliver(host);
        }
        let (mark, was) = (self.nroots.len(), self.in_native);
        self.in_native = true;
        self.fatal_kind = None;
        let r = host.call(&mut Cx { vm: self }, name, args);
        self.in_native = was;
        self.nroots.truncate(mark);
        // (S5) the host had control: the next float operation probes again
        self.float_unknown();
        if !matches!(r, Err(Fail::Throw(_) | Fail::Fatal(_))) {
            self.escaped = None;
        }
        match r {
            Ok(v) | Err(Fail::Throw(v)) if !self.valid(v) => Err(invalid_return(name)),
            Ok(v) => Ok(v),
            Err(Fail::Unknown) => msg(match method {
                Some(("map", m)) => tf!("Die Map hat keine Funktion {}", m),
                Some((t, m)) => tf!("{} hat keine Methode {}", t, m),
                None if stdlib::constant(name).is_some() => tf!("{} ist keine Funktion", name),
                None => tf!("Unbekannte Funktion {}", name),
            }),
            Err(Fail::Throw(v)) => Err(Exc::Throw(v)),
            Err(Fail::Fatal(m)) => Err(Exc::Fatal(self.fatal_kind.take().unwrap_or(ErrorKind::Host), m)),
        }
    }

    /// a function of the standard library: like a host function, with the VM itself
    fn lib_call(&mut self, host: &mut dyn Host, f: stdlib::LibFn, args: &[Value]) -> Result<Value, Exc> {
        let (mark, was) = (self.nroots.len(), self.in_native);
        self.in_native = true;
        let r = f(self, host, args);
        self.in_native = was;
        self.nroots.truncate(mark);
        if r.is_ok() {
            self.escaped = None;
        }
        r
    }

    /// obj.name(args) with obj and the argc arguments on the stack (name: constant k)
    #[inline(never)]
    fn method(&mut self, code: &Code, host: &mut dyn Host, k: u32, argc: usize) -> Result<Called, Exc> {
        let opos = self.stack.len() - argc - 1;
        let obj = self.stack[opos];
        let Const::Str(name) = &code.consts[k as usize] else { return internal() };
        if let Some(f) = self.map_get_str(obj, name) {
            if !matches!(f, Value::Func(_) | Value::Native(_)) {
                return msg(tf!("Das Feld {} ist keine Funktion, sondern {}", name, self.type_of(f)));
            }
            self.stack[opos] = f;
            return self.call_at(code, host, opos, argc);
        }
        let v = match (obj, name.as_str()) {
            (Value::List(l), "push") => {
                self.reserve(16 * argc as u64)?;
                let items: Vec<Value> = self.stack[opos + 1..].to_vec();
                self.heap.update(l, |o| {
                    if let Obj::List(v) = o {
                        v.extend_from_slice(&items);
                    }
                });
                Value::Nil
            }
            (Value::List(l), "pop") => self.heap.update(l, |o| match o {
                Obj::List(v) => v.pop(),
                _ => None,
            }).unwrap_or(Value::Nil),
            (Value::Host(r), _) => {
                let mut args = core::mem::take(&mut self.scratch);
                args.clear();
                args.extend_from_slice(&self.stack[opos + 1..]);
                let v = self.host_method(host, r, name, &args);
                args.clear();
                self.scratch = args;
                v?
            }
            _ => {
                let t = obj.type_name();
                let mut args = core::mem::take(&mut self.scratch);
                args.clear();
                args.extend_from_slice(&self.stack[opos..]);
                let r = match stdlib::lookup(t, name) {
                    Some(f) => self.lib_call(host, f, &args),
                    None => self.host_call(host, &format!("{}.{}", t, name), &args, Some((t, name))),
                };
                args.clear();
                self.scratch = args;
                r?
            }
        };
        self.stack.truncate(opos);
        self.stack.push(v);
        Ok(Called::Native)
    }

    // ---- built-in functions

    // (builtin, arith, compare, concat and get_index have one caller each, exec or
    // call_native, and LLVM inlines them there: a second caller -- debug.rs's evaluator at
    // first -- cost the VM about 10 % of its speed, inline(always) about 5 %)
    fn builtin(&mut self, host: &mut dyn Host, b: Builtin, args: &[Value]) -> Result<Value, Exc> {
        let a = args.first().copied().unwrap_or(Value::Nil);
        match b {
            Builtin::Print => {
                let mut s = String::new();
                for (i, v) in args.iter().enumerate() {
                    if i > 0 {
                        s.push(' ');
                    }
                    self.write_value(&mut s, *v, false, 0, &mut Vec::new(), Some(&*host));
                }
                s.push('\n');
                self.used += s.len() as u64 / 64;
                let room = (self.lim.output as usize).saturating_sub(self.out.len());
                if s.len() <= room {
                    self.out.push_str(&s);
                } else {
                    let mut cut = room;
                    while !s.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    self.out.push_str(&s[..cut]);
                }
                Ok(Value::Nil)
            }
            Builtin::Len => Ok(Value::Int(match a {
                Value::Str(r) => self.heap.str(r).chars as i64,
                Value::Bytes(r) => self.heap.bytes_of(r).len() as i64,
                Value::List(r) => self.heap.list(r).len() as i64,
                Value::Map(r) => self.heap.map(r).live as i64,
                v => return msg(tf!("len braucht str, bytes, list oder map, nicht {}", self.type_of(v))),
            })),
            Builtin::Type => match a {
                Value::Host(r) => self.type_str(r),
                _ => {
                    let t = a.type_name();
                    Ok(TYPES.iter().position(|x| *x == t).map_or(Value::Nil, |i| self.tnames[i]))
                }
            },
            Builtin::Str => match a {
                Value::Str(_) => Ok(a),
                _ => {
                    let mut s = String::new();
                    self.write_value(&mut s, a, false, 0, &mut Vec::new(), Some(&*host));
                    self.used += s.len() as u64 / 64;
                    self.alloc_str(s)
                }
            },
            Builtin::Int => match a {
                Value::Int(_) => Ok(a),
                Value::Bool(b) => Ok(Value::Int(b as i64)),
                Value::Float(f) => match self.float_arith().to_i64(f) {
                    Some(i) => Ok(Value::Int(i)),
                    None => msg(tf!("int(…): {} passt nicht in int", self.display(a))),
                },
                Value::Str(r) => {
                    let s = heap::text(&self.heap, r);
                    match stdlib::parse_int(s, None) {
                        Some(i) => Ok(Value::Int(i)),
                        None => msg(tf!("int(…): \"{}\" ist keine ganze Zahl", s)),
                    }
                }
                v => msg(tf!("int(…) braucht eine Zahl oder einen Text, nicht {}", self.type_of(v))),
            },
            Builtin::Float => match a {
                Value::Float(_) => Ok(a),
                Value::Int(i) => Ok(Value::Float(self.float_arith().from_i64(i))),
                Value::Str(r) => {
                    let s = heap::text(&self.heap, r);
                    match s.trim().parse::<f64>() {
                        Ok(f) => Ok(Value::Float(if num::is_nan(f) { num::NAN } else { f })),
                        Err(_) => msg(tf!("float(…): \"{}\" ist keine Zahl", s)),
                    }
                }
                v => msg(tf!("float(…) braucht eine Zahl oder einen Text, nicht {}", self.type_of(v))),
            },
            // call_native runs these with the host
            Builtin::Lib(_) | Builtin::Import => internal(),
        }
    }

    // ---- the instruction loop

    /// the instructions of the pending invocation until `fuel` is used, it ends or a native
    /// asks to yield (the debugger runs it one instruction at a time: debug.rs exec_debug)
    pub(crate) fn exec(&mut self, host: &mut dyn Host, fuel: u64) -> Result<Status, Exc> {
        // the code as it is now; a call that pushes a frame of code linked later (import here
        // or in a callback of a native) sets relink, and exec returns Yielded with relink
        // still set: its caller calls it again, with the new code (Yielded then is no yield)
        let linked = self.code.clone();
        self.relink = false;
        self.exec_code(&linked, host, fuel)
    }

    /// (S2) exec returned Exc::Hook: the instruction before the current frame's pc met a host
    /// object, the host does its work; then exec goes on (its callers call it again, so the
    /// instruction loop stays as it was for code without host objects).  Ok(true): a hook
    /// asked to yield (the run ends here, as after a native)
    #[inline(never)]
    #[cold]
    pub(crate) fn hooked(&mut self, host: &mut dyn Host) -> Result<bool, Exc> {
        let code = self.code.clone();
        let Some(f) = self.frames.last() else { return internal() };
        let Some(&op) = code.protos.get(f.proto as usize).and_then(|p| p.code.get(f.pc as usize - 1)) else { return internal() };
        self.hook_op(&code, host, op)?;
        if self.yield_req {
            self.yield_req = false;
            self.native_yield = true;
            return Ok(true);
        }
        Ok(false)
    }

    fn exec_code(&mut self, code: &Code, host: &mut dyn Host, fuel: u64) -> Result<Status, Exc> {
        'frame: loop {
            let fi = self.frames.len() - 1;
            let fr = self.frames[fi];
            let p = &code.protos[fr.proto as usize];
            let ops = &p.code[..];
            let base = fr.base as usize;
            let mut pc = fr.pc as usize;
            loop {
                if self.used >= fuel {
                    self.frames[fi].pc = pc as u32;
                    return Ok(Status::Yielded);
                }
                if self.call_fuel + self.used >= self.fuel_end {
                    self.frames[fi].pc = pc as u32 + 1;
                    return Err(self.fuel_out());
                }
                let op = ops[pc];
                pc += 1;
                self.used += 1;
                let r: Result<(), Exc> = match op {
                    Op::Nil => {
                        self.stack.push(Value::Nil);
                        Ok(())
                    }
                    Op::True => {
                        self.stack.push(Value::Bool(true));
                        Ok(())
                    }
                    Op::False => {
                        self.stack.push(Value::Bool(false));
                        Ok(())
                    }
                    Op::Int(i) => {
                        self.stack.push(Value::Int(i as i64));
                        Ok(())
                    }
                    Op::Const(k) => {
                        self.stack.push(self.consts[k as usize]);
                        Ok(())
                    }
                    Op::Reserve(n) => {
                        self.stack.resize(self.stack.len() + n as usize, Value::Nil);
                        Ok(())
                    }
                    Op::Pop => {
                        self.stack.pop();
                        Ok(())
                    }
                    Op::PopN(n) => {
                        self.stack.truncate(self.stack.len() - n as usize);
                        Ok(())
                    }
                    Op::Dup => {
                        self.stack.push(self.stack[self.stack.len() - 1]);
                        Ok(())
                    }
                    Op::Dup2 => {
                        let n = self.stack.len();
                        self.stack.extend_from_within(n - 2..n);
                        Ok(())
                    }
                    Op::GetLocal(s) => {
                        self.stack.push(self.stack[base + s as usize]);
                        Ok(())
                    }
                    Op::SetLocal(s) => {
                        let v = self.stack.pop().unwrap_or(Value::Nil);
                        self.stack[base + s as usize] = v;
                        Ok(())
                    }
                    Op::GetCell(s) => match self.stack[base + s as usize] {
                        Value::Cell(c) => {
                            self.stack.push(self.heap.cell(c));
                            Ok(())
                        }
                        _ => internal(),
                    },
                    Op::SetCell(s) => {
                        let v = self.stack.pop().unwrap_or(Value::Nil);
                        match self.stack[base + s as usize] {
                            Value::Cell(c) => {
                                self.heap.set_cell(c, v);
                                Ok(())
                            }
                            _ => internal(),
                        }
                    }
                    Op::NewCell(s) => self.alloc(Obj::Cell(Value::Nil)).map(|c| self.stack[base + s as usize] = Value::Cell(c)),
                    Op::BoxLocal(s) => {
                        let v = self.stack[base + s as usize];
                        self.alloc(Obj::Cell(v)).map(|c| self.stack[base + s as usize] = Value::Cell(c))
                    }
                    Op::GetUp(i) => match fr.closure {
                        Some(f) => {
                            let c = self.heap.closure(f).ups[i as usize];
                            self.stack.push(self.heap.cell(c));
                            Ok(())
                        }
                        None => internal(),
                    },
                    Op::SetUp(i) => match fr.closure {
                        Some(f) => {
                            let v = self.stack.pop().unwrap_or(Value::Nil);
                            let c = self.heap.closure(f).ups[i as usize];
                            self.heap.set_cell(c, v);
                            Ok(())
                        }
                        None => internal(),
                    },
                    Op::GetGlobal(g) => {
                        self.stack.push(self.globals[g as usize]);
                        Ok(())
                    }
                    Op::SetGlobal(g) => {
                        self.globals[g as usize] = self.stack.pop().unwrap_or(Value::Nil);
                        Ok(())
                    }
                    Op::GetHost(h) => match self.hostv[h as usize] {
                        Some(v) => {
                            self.stack.push(v);
                            Ok(())
                        }
                        None => self.host_value(code, host, h),
                    },
                    Op::GetHostField(h) => match code.hosts[h as usize].dotted {
                        Some((b, k)) => match self.hostv[b as usize] {
                            Some(v) => {
                                self.stack.push(v);
                                self.get_field(k)
                            }
                            None => self.host_value(code, host, h),
                        },
                        None => internal(),
                    },
                    Op::AssignHost(h) => {
                        let n = &code.hosts[h as usize].name;
                        msg(tf!("{} ist nicht deklariert – lege die Variable mit let {} = … an", n, n))
                    }
                    Op::Closure(i) => self.closure(code, i, base, fr.closure),
                    Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem => self.arith(op),
                    Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => self.compare(op),
                    Op::Neg => {
                        let n = self.stack.len() - 1;
                        match self.stack[n] {
                            Value::Int(i) => {
                                self.stack[n] = Value::Int(i.wrapping_neg());
                                Ok(())
                            }
                            Value::Float(f) => {
                                self.stack[n] = Value::Float(num::neg(f));
                                Ok(())
                            }
                            v => Err(neg_error(v)),
                        }
                    }
                    Op::Not => {
                        let n = self.stack.len() - 1;
                        self.stack[n] = Value::Bool(!self.stack[n].truthy());
                        Ok(())
                    }
                    // (S3) a promise (a host object) waits or gives its value, the rest stays
                    Op::Await => match self.stack[self.stack.len() - 1] {
                        Value::Host(r) => self.await_value(r),
                        _ => Ok(()),
                    },
                    Op::And(t) | Op::Or(t) | Op::Coalesce(t) => {
                        let v = self.stack[self.stack.len() - 1];
                        let keep = match op {
                            Op::And(_) => !v.truthy(),
                            Op::Or(_) => v.truthy(),
                            _ => v != Value::Nil,
                        };
                        if keep {
                            pc = t as usize;
                        } else {
                            self.stack.pop();
                        }
                        Ok(())
                    }
                    Op::Jump(t) => {
                        pc = t as usize;
                        Ok(())
                    }
                    Op::JumpIfFalse(t) => {
                        if !self.stack.pop().unwrap_or(Value::Nil).truthy() {
                            pc = t as usize;
                        }
                        Ok(())
                    }
                    Op::Concat(n) => self.concat(host, n as usize),
                    Op::MakeList(n) => {
                        let start = self.stack.len() - n as usize;
                        let items = self.stack[start..].to_vec();
                        self.used += n as u64 / 8;
                        self.alloc(Obj::List(items)).map(|r| {
                            self.stack.truncate(start);
                            self.stack.push(Value::List(r));
                        })
                    }
                    Op::MakeMap(n) => self.make_map(n as usize),
                    Op::GetField(k) => self.get_field(k),
                    Op::SetField(k) => self.set_field(k),
                    Op::GetIndex => self.get_index(),
                    Op::SetIndex => self.set_index(),
                    Op::Call(argc) => {
                        self.frames[fi].pc = pc as u32;
                        let fpos = self.stack.len() - argc as usize - 1;
                        match self.call_at(code, host, fpos, argc as usize) {
                            Ok(Called::Frame) => continue 'frame,
                            Ok(Called::Native) => Ok(()),
                            Ok(Called::NewCode) => {
                                self.relink = true;
                                return Ok(Status::Yielded);
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Op::CallHost(h, argc) => {
                        self.frames[fi].pc = pc as u32;
                        let at = self.stack.len() - argc as usize;
                        let r = match self.hostv[h as usize] {
                            Some(v) => {
                                self.stack.insert(at, v);
                                self.call_at(code, host, at, argc as usize)
                            }
                            None => self.call_native(host, h, at, at),
                        };
                        match r {
                            Ok(Called::Frame) => continue 'frame,
                            Ok(Called::Native) => Ok(()),
                            Ok(Called::NewCode) => {
                                self.relink = true;
                                return Ok(Status::Yielded);
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Op::CallMethod(k, argc) => {
                        self.frames[fi].pc = pc as u32;
                        match self.method(code, host, k, argc as usize) {
                            Ok(Called::Frame) => continue 'frame,
                            Ok(Called::Native) => Ok(()),
                            Ok(Called::NewCode) => {
                                self.relink = true;
                                return Ok(Status::Yielded);
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Op::CallHostMethod(h, argc) => {
                        self.frames[fi].pc = pc as u32;
                        let at = self.stack.len() - argc as usize;
                        let r = match code.hosts[h as usize].dotted {
                            Some((b, k)) => match self.hostv[b as usize] {
                                Some(v) => {
                                    self.stack.insert(at, v);
                                    self.method(code, host, k, argc as usize)
                                }
                                None => self.call_native(host, h, at, at),
                            },
                            None => internal(),
                        };
                        match r {
                            Ok(Called::Frame) => continue 'frame,
                            Ok(Called::Native) => Ok(()),
                            Ok(Called::NewCode) => {
                                self.relink = true;
                                return Ok(Status::Yielded);
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Op::Return => {
                        let v = self.stack.pop().unwrap_or(Value::Nil);
                        let f = self.frames.pop().expect("frame");
                        self.stack.truncate(f.base as usize - 1);
                        if self.frames.len() <= self.floor {
                            return Ok(Status::Done(v));
                        }
                        self.stack.push(v);
                        continue 'frame;
                    }
                    Op::EndModule => {
                        // a module's top-level code ended: import gives its map
                        self.stack.pop();
                        let f = self.frames.pop().expect("frame");
                        self.stack.truncate(f.base as usize - 1);
                        let v = match self.module_done(f.proto) {
                            Ok(m) => m,
                            Err(e) => {
                                self.stack.push(Value::Nil);
                                return Err(e);
                            }
                        };
                        if self.frames.len() <= self.floor {
                            return Ok(Status::Done(v));
                        }
                        self.stack.push(v);
                        continue 'frame;
                    }
                    Op::Throw => Err(Exc::Throw(self.stack.pop().unwrap_or(Value::Nil))),
                    Op::IterPrep(b) => self.iter_prep(base + b as usize),
                    Op::IterNext(b, t) | Op::IterNext2(b, t) => match self.iter_next(base + b as usize, matches!(op, Op::IterNext2(..))) {
                        Ok(true) => Ok(()),
                        Ok(false) => {
                            pc = t as usize;
                            Ok(())
                        }
                        Err(e) => Err(e),
                    },
                    Op::RangePrep(b) => {
                        let at = base + b as usize;
                        match (self.stack[at], self.stack[at + 1]) {
                            (Value::Int(_), Value::Int(_)) => Ok(()),
                            (Value::Int(_), v) | (v, _) => msg(tf!("Ein Bereich a..b braucht ganze Zahlen, nicht {}", self.type_of(v))),
                        }
                    }
                    Op::RangeNext(b, t) => {
                        let at = base + b as usize;
                        match (self.stack[at], self.stack[at + 1]) {
                            (Value::Int(i), Value::Int(hi)) if i < hi => {
                                self.stack[at] = Value::Int(i + 1);
                                self.stack.push(Value::Int(i));
                            }
                            _ => pc = t as usize,
                        }
                        Ok(())
                    }
                    // (S3) patterns, comprehensions, defaults, named arguments
                    Op::Elem(s, i) => self.elem(base + s as usize, i as usize),
                    Op::Rest(s, i) => self.rest(base + s as usize, i as usize),
                    Op::Key(s, k) => self.key(base + s as usize, k),
                    Op::Append(s) => self.append(base + s as usize),
                    Op::SkipIfSet(s, t) => {
                        if self.stack[base + s as usize] != Value::Nil {
                            pc = t as usize;
                        }
                        Ok(())
                    }
                    Op::CallNamed(k) => {
                        self.frames[fi].pc = pc as u32;
                        match self.call_named(code, host, k) {
                            Ok(Called::Frame) => continue 'frame,
                            Ok(Called::Native) => Ok(()),
                            Ok(Called::NewCode) => {
                                self.relink = true;
                                return Ok(Status::Yielded);
                            }
                            Err(e) => Err(e),
                        }
                    }
                };
                if let Err(e) = r {
                    self.frames[fi].pc = pc as u32;
                    return Err(e);
                }
                if self.yield_req {
                    self.yield_req = false;
                    self.native_yield = true;
                    self.frames[fi].pc = pc as u32;
                    return Ok(Status::Yielded);
                }
            }
        }
    }

    // ---- instructions with more work

    /// a host name read as a value: a native function value when it is built in or the host
    /// knows it
    fn host_value(&mut self, code: &Code, host: &mut dyn Host, h: u32) -> Result<(), Exc> {
        let name = &code.hosts[h as usize].name;
        if let Some(v) = stdlib::constant(name) {
            self.stack.push(v);
            return Ok(());
        }
        if self.natives[h as usize].1.is_none() && !host.knows(name) {
            return msg(tf!("Unbekannter Name {}", name));
        }
        self.stack.push(Value::Native(h));
        Ok(())
    }

    fn closure(&mut self, code: &Code, i: u32, base: usize, cur: Option<Ref>) -> Result<(), Exc> {
        let p = &code.protos[i as usize];
        let mut ups = Vec::with_capacity(p.ups.len());
        for u in &p.ups {
            let c = match *u {
                Up::Local(s) => match self.stack[base + s as usize] {
                    Value::Cell(c) => c,
                    _ => return internal(),
                },
                Up::Up(n) => match cur {
                    Some(f) => self.heap.closure(f).ups[n as usize],
                    None => return internal(),
                },
            };
            ups.push(c);
        }
        let r = self.alloc(Obj::Func(Closure { proto: i, ups: ups.into_boxed_slice() }))?;
        self.stack.push(Value::Func(r));
        Ok(())
    }

    fn arith(&mut self, op: Op) -> Result<(), Exc> {
        let n = self.stack.len();
        let (a, b) = (self.stack[n - 2], self.stack[n - 1]);
        let v = match (a, b) {
            (Value::Int(x), Value::Int(y)) => Value::Int(match op {
                Op::Add => x.wrapping_add(y),
                Op::Sub => x.wrapping_sub(y),
                Op::Mul => x.wrapping_mul(y),
                Op::Div | Op::Rem if y == 0 => return msg(String::from(t!("Division durch 0"))),
                Op::Div => x.wrapping_div(y),
                _ => x.wrapping_rem(y),
            }),
            (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => Value::Float(float_op(self.float_arith(), op, a, b)),
            (Value::Str(x), Value::Str(y)) if op == Op::Add => {
                let (p, q) = (heap::text(&self.heap, x), heap::text(&self.heap, y));
                let mut s = String::with_capacity(p.len() + q.len());
                s.push_str(p);
                s.push_str(q);
                self.used += s.len() as u64 / 64;
                self.alloc_str(s)?
            }
            (Value::List(x), Value::List(y)) if op == Op::Add => {
                let mut v = self.heap.list(x).clone();
                v.extend_from_slice(self.heap.list(y));
                self.used += v.len() as u64 / 8;
                Value::List(self.alloc(Obj::List(v))?)
            }
            (Value::Bytes(x), Value::Bytes(y)) if op == Op::Add => {
                let mut v = self.heap.bytes_of(x).to_vec();
                v.extend_from_slice(self.heap.bytes_of(y));
                self.used += v.len() as u64 / 64;
                Value::Bytes(self.alloc(Obj::Bytes(v.into_boxed_slice()))?)
            }
            _ => return Err(op_error(op, a, b)),
        };
        self.stack.truncate(n - 2);
        self.stack.push(v);
        Ok(())
    }

    fn compare(&mut self, op: Op) -> Result<(), Exc> {
        let n = self.stack.len();
        let (a, b) = (self.stack[n - 2], self.stack[n - 1]);
        let r = match op {
            Op::Eq => self.same(a, b),
            Op::Ne => !self.same(a, b),
            _ => {
                let ord = match (a, b) {
                    (Value::Int(x), Value::Int(y)) => Some(x.cmp(&y)),
                    (Value::Int(x), Value::Float(y)) => num::cmp_int(x, y),
                    (Value::Float(x), Value::Int(y)) => num::cmp_int(y, x).map(Ordering::reverse),
                    (Value::Float(x), Value::Float(y)) => num::cmp(x, y),
                    (Value::Str(x), Value::Str(y)) => Some(heap::text(&self.heap, x).cmp(heap::text(&self.heap, y))),
                    _ => return Err(op_error(op, a, b)),
                };
                match (op, ord) {
                    (_, None) => false,
                    (Op::Lt, Some(o)) => o == Ordering::Less,
                    (Op::Le, Some(o)) => o != Ordering::Greater,
                    (Op::Gt, Some(o)) => o == Ordering::Greater,
                    (_, Some(o)) => o != Ordering::Less,
                }
            }
        };
        self.stack.truncate(n - 2);
        self.stack.push(Value::Bool(r));
        Ok(())
    }

    fn concat(&mut self, host: &mut dyn Host, n: usize) -> Result<(), Exc> {
        let start = self.stack.len() - n;
        let mut s = String::new();
        for i in start..self.stack.len() {
            match self.stack[i] {
                Value::Str(r) => s.push_str(heap::text(&self.heap, r)),
                v => self.write_value(&mut s, v, false, 0, &mut Vec::new(), Some(&*host)),
            }
            // (the limit holds while the text is built, not only when it is stored)
            crate::stdlib::cap(self, s.len() as u64)?;
        }
        self.used += s.len() as u64 / 64;
        let v = self.alloc_str(s)?;
        self.stack.truncate(start);
        self.stack.push(v);
        Ok(())
    }

    fn make_map(&mut self, n: usize) -> Result<(), Exc> {
        let start = self.stack.len() - 2 * n;
        let mut m = Map::default();
        for i in 0..n {
            let (k, v) = (self.stack[start + 2 * i], self.stack[start + 2 * i + 1]);
            let Some(key) = self.heap.key(k) else { return key_error(self.type_of(k)) };
            match m.find(&self.heap.objs, key) {
                Some(p) => m.entries[p].val = v,
                None => m.push(k, key.hash(), v),
            }
        }
        self.used += n as u64 / 4;
        let r = self.alloc(Obj::Map(alloc::boxed::Box::new(m)))?;
        self.stack.truncate(start);
        self.stack.push(Value::Map(r));
        Ok(())
    }

    /// the top of the stack replaced by its field (constant k)
    fn get_field(&mut self, k: u32) -> Result<(), Exc> {
        let n = self.stack.len() - 1;
        let Value::Str(kr) = self.consts[k as usize] else { return internal() };
        match self.stack[n] {
            Value::Map(m) => {
                let s = self.heap.str(kr);
                let v = self.heap.map_find(m, Key::Str(&s.s, s.hash)).map_or(Value::Nil, |i| self.heap.map(m).entries[i].val);
                self.stack[n] = v;
                Ok(())
            }
            v => Err(self.field_error(v, kr, false)),
        }
    }

    fn set_field(&mut self, k: u32) -> Result<(), Exc> {
        let n = self.stack.len();
        let (obj, v) = (self.stack[n - 2], self.stack[n - 1]);
        let key = self.consts[k as usize];
        match obj {
            Value::Map(_) => self.set_key(obj, key, v)?,
            _ => {
                let Value::Str(kr) = key else { return internal() };
                return Err(self.field_error(obj, kr, true));
            }
        }
        self.stack.truncate(n - 2);
        Ok(())
    }

    /// obj.k (set: obj.k = ..) of a value without fields: (S2) Exc::Hook for a host object (exec
    /// asks the host), else the error (out of line: see op_error)
    #[cold]
    #[inline(never)]
    fn field_error(&self, obj: Value, kr: Ref, set: bool) -> Exc {
        let k = heap::text(&self.heap, kr);
        match obj {
            Value::Host(_) => Exc::Hook,
            _ if set => Exc::Msg(tf!("Nur Maps haben Felder, nicht {} (Feld {})", obj.type_name(), k)),
            _ => Exc::Msg(tf!("{} hat kein Feld {}", obj.type_name(), k)),
        }
    }

    /// m[k] = v for a map m
    pub(crate) fn set_key(&mut self, m: Value, k: Value, v: Value) -> Result<(), Exc> {
        let Value::Map(r) = m else { return msg(tf!("{} ist keine Map", m.type_name())) };
        if self.heap.key(k).is_none() {
            return key_error(self.type_of(k));
        }
        self.reserve(48)?;
        self.heap.map_set(r, k, v);
        if self.heap.bytes > self.lim.heap {
            return Err(Exc::Fatal(ErrorKind::Heap, tf!("Speichergrenze erreicht ({} Bytes)", self.lim.heap)));
        }
        Ok(())
    }

    fn get_index(&mut self) -> Result<(), Exc> {
        let n = self.stack.len();
        let (obj, idx) = (self.stack[n - 2], self.stack[n - 1]);
        let v = match (obj, idx) {
            (Value::List(l), Value::Int(i)) => {
                let items = self.heap.list(l);
                match usize::try_from(i).ok().and_then(|i| items.get(i)) {
                    Some(v) => *v,
                    None => return msg(tf!("Index {} liegt außerhalb der Liste (Länge {})", i, items.len())),
                }
            }
            (Value::Map(m), k) => {
                let Some(key) = self.heap.key(k) else { return key_error(self.type_of(k)) };
                self.heap.map_find(m, key).map_or(Value::Nil, |i| self.heap.map(m).entries[i].val)
            }
            (Value::Str(s), Value::Int(i)) => {
                let so = self.heap.str(s);
                let (c, chars, ascii) = (heap::char_at(so, i), so.chars, so.chars as usize == so.s.len());
                if !ascii {
                    self.used += i.max(0) as u64 / 64;
                }
                match c {
                    Some(c) => {
                        let mut t = String::new();
                        t.push(c);
                        self.alloc_str(t)?
                    }
                    None => return msg(tf!("Index {} liegt außerhalb des Textes (Länge {})", i, chars)),
                }
            }
            (Value::Bytes(b), Value::Int(i)) => {
                let bs = self.heap.bytes_of(b);
                match usize::try_from(i).ok().and_then(|i| bs.get(i)) {
                    Some(x) => Value::Int(*x as i64),
                    None => return msg(tf!("Index {} liegt außerhalb der Bytes (Länge {})", i, bs.len())),
                }
            }
            (Value::List(_) | Value::Str(_) | Value::Bytes(_), i) => {
                return msg(tf!("Ein Index von {} muss int sein, nicht {}", obj.type_name(), self.type_of(i)));
            }
            _ => return msg(tf!("{} lässt sich nicht indizieren", self.type_of(obj))),
        };
        self.stack.truncate(n - 2);
        self.stack.push(v);
        Ok(())
    }

    fn set_index(&mut self) -> Result<(), Exc> {
        let n = self.stack.len();
        let (obj, idx, v) = (self.stack[n - 3], self.stack[n - 2], self.stack[n - 1]);
        match (obj, idx) {
            (Value::List(l), Value::Int(i)) => {
                let len = self.heap.list(l).len();
                match usize::try_from(i) {
                    Ok(i) if i < len => {
                        if let Obj::List(items) = self.heap.get_mut(l) {
                            items[i] = v;
                        }
                    }
                    _ => return msg(tf!("Index {} liegt außerhalb der Liste (Länge {})", i, len)),
                }
            }
            (Value::List(_), i) => return msg(tf!("Ein Index von list muss int sein, nicht {}", self.type_of(i))),
            (Value::Map(_), k) => self.set_key(obj, k, v)?,
            (Value::Str(_) | Value::Bytes(_), _) => return msg(tf!("{} lässt sich nicht ändern", obj.type_name())),
            _ => return msg(tf!("{} lässt sich nicht indizieren", self.type_of(obj))),
        }
        self.stack.truncate(n - 3);
        Ok(())
    }

    /// slots at, at + 1, at + 2: the value, its key snapshot (maps) or char index (str), the
    /// position
    fn iter_prep(&mut self, at: usize) -> Result<(), Exc> {
        match self.stack[at] {
            Value::List(_) | Value::Str(_) | Value::Bytes(_) => {}
            Value::Map(m) => {
                let keys: Vec<Value> = self.heap.map(m).iter().map(|e| e.key).collect();
                self.used += keys.len() as u64 / 8;
                let l = self.alloc(Obj::List(keys))?;
                self.stack[at + 1] = Value::List(l);
            }
            v => return msg(tf!("for braucht list, map, str oder bytes, nicht {}", self.type_of(v))),
        }
        if !matches!(self.stack[at], Value::Map(_)) {
            self.stack[at + 1] = Value::Int(0);
        }
        self.stack[at + 2] = Value::Int(0);
        Ok(())
    }

    /// push the next item (two: index or key first); false at the end
    fn iter_next(&mut self, at: usize, two: bool) -> Result<bool, Exc> {
        let Value::Int(pos) = self.stack[at + 2] else { return internal() };
        let pos = pos as usize;
        let (first, item) = match self.stack[at] {
            Value::List(l) => match self.heap.list(l).get(pos) {
                Some(v) => (Value::Int(pos as i64), *v),
                None => return Ok(false),
            },
            Value::Bytes(b) => match self.heap.bytes_of(b).get(pos) {
                Some(x) => (Value::Int(pos as i64), Value::Int(*x as i64)),
                None => return Ok(false),
            },
            Value::Map(m) => {
                let Value::List(keys) = self.stack[at + 1] else { return internal() };
                let mut p = pos;
                let found = loop {
                    let Some(&k) = self.heap.list(keys).get(p) else { break None };
                    p += 1;
                    let i = self.heap.key(k).and_then(|key| self.heap.map_find(m, key));
                    if let Some(i) = i {
                        break Some((k, self.heap.map(m).entries[i].val));
                    }
                };
                self.stack[at + 2] = Value::Int(p as i64);
                return match found {
                    Some((k, v)) => {
                        self.stack.push(k);
                        if two {
                            self.stack.push(v);
                        }
                        Ok(true)
                    }
                    None => Ok(false),
                };
            }
            Value::Str(s) => {
                let Value::Int(ci) = self.stack[at + 1] else { return internal() };
                let Some(c) = heap::text(&self.heap, s)[pos..].chars().next() else { return Ok(false) };
                let mut t = String::new();
                t.push(c);
                let v = self.alloc_str(t)?;
                self.stack[at + 1] = Value::Int(ci + 1);
                self.stack[at + 2] = Value::Int((pos + c.len_utf8()) as i64);
                if two {
                    self.stack.push(Value::Int(ci));
                }
                self.stack.push(v);
                return Ok(true);
            }
            _ => return internal(),
        };
        self.stack[at + 2] = Value::Int(pos as i64 + 1);
        if two {
            self.stack.push(first);
        }
        self.stack.push(item);
        Ok(true)
    }

    // ---- (S3) patterns, comprehensions, named arguments

    /// Op::Elem: item i of the list in stack slot `at` (nil past its end)
    #[inline(never)]
    fn elem(&mut self, at: usize, i: usize) -> Result<(), Exc> {
        match self.stack[at] {
            Value::List(l) => {
                let v = self.heap.list(l).get(i).copied().unwrap_or(Value::Nil);
                self.stack.push(v);
                Ok(())
            }
            v => msg(tf!("Das Muster [..] braucht eine Liste, nicht {}", self.type_of(v))),
        }
    }

    /// Op::Rest: a new list of the items of the list in slot `at` from index i on
    #[inline(never)]
    fn rest(&mut self, at: usize, i: usize) -> Result<(), Exc> {
        let Value::List(l) = self.stack[at] else {
            return msg(tf!("Das Muster [..] braucht eine Liste, nicht {}", self.type_of(self.stack[at])));
        };
        let items: Vec<Value> = self.heap.list(l).get(i..).unwrap_or(&[]).to_vec();
        self.used += items.len() as u64 / 8;
        let r = self.alloc(Obj::List(items))?;
        self.stack.push(Value::List(r));
        Ok(())
    }

    /// Op::Key: the entry of key k (constant) of the map in slot `at`, nil when missing; a host
    /// object's property through Host::get (Exc::Hook: hook_op)
    #[inline(never)]
    fn key(&mut self, at: usize, k: u32) -> Result<(), Exc> {
        let Value::Str(kr) = self.consts[k as usize] else { return internal() };
        match self.stack[at] {
            Value::Map(m) => {
                let s = self.heap.str(kr);
                let v = self.heap.map_find(m, Key::Str(&s.s, s.hash)).map_or(Value::Nil, |i| self.heap.map(m).entries[i].val);
                self.stack.push(v);
                Ok(())
            }
            Value::Host(_) => Err(Exc::Hook),
            v => msg(tf!("Das Muster {{..}} braucht eine Map oder ein Objekt des Hosts, nicht {}", self.type_of(v))),
        }
    }

    /// Op::Append: the top onto the list in slot `at` (a comprehension's result)
    #[inline(never)]
    fn append(&mut self, at: usize) -> Result<(), Exc> {
        let v = self.stack.pop().unwrap_or(Value::Nil);
        let Value::List(l) = self.stack[at] else { return internal() };
        // (v stays reachable from the stack while the collector may run)
        self.stack.push(v);
        self.reserve(16)?;
        self.stack.pop();
        self.heap.update(l, |o| {
            if let Obj::List(items) = o {
                items.push(v);
            }
        });
        Ok(())
    }

    /// Op::CallNamed: the arguments placed in the parameter order of what is called (bind_*),
    /// then the call as by position: Call, CallHost, CallMethod or CallHostMethod
    #[inline(never)]
    fn call_named(&mut self, code: &Code, host: &mut dyn Host, k: u32) -> Result<Called, Exc> {
        let Const::Call(nc) = &code.consts[k as usize] else { return internal() };
        let at = self.stack.len() - nc.positional as usize - nc.names.len();
        match nc.kind {
            CallKind::Value => {
                self.bind_value(at - 1, nc)?;
                let n = self.stack.len() - at;
                self.call_at(code, host, at - 1, n)
            }
            CallKind::Host(h) => match self.hostv[h as usize] {
                Some(v) => {
                    self.stack.insert(at, v);
                    self.bind_value(at, nc)?;
                    let n = self.stack.len() - at - 1;
                    self.call_at(code, host, at, n)
                }
                None => {
                    let name = self.natives[h as usize].0.clone();
                    self.bind_native(&name, at, nc.positional as usize, nc)?;
                    self.call_native(host, h, at, at)
                }
            },
            CallKind::Method(m) => {
                self.bind_method(code, at - 1, m, nc)?;
                let n = self.stack.len() - at;
                self.method(code, host, m, n)
            }
            CallKind::HostMethod(h) => match code.hosts[h as usize].dotted {
                Some((b, m)) => match self.hostv[b as usize] {
                    Some(v) => {
                        self.stack.insert(at, v);
                        self.bind_method(code, at, m, nc)?;
                        let n = self.stack.len() - at - 1;
                        self.method(code, host, m, n)
                    }
                    None => {
                        let name = self.natives[h as usize].0.clone();
                        self.bind_native(&name, at, nc.positional as usize, nc)?;
                        self.call_native(host, h, at, at)
                    }
                },
                None => internal(),
            },
        }
    }

    /// the arguments above the callee at stack[fpos] for it: a script function's by its
    /// parameters' names, a native's by its description
    fn bind_value(&mut self, fpos: usize, nc: &NamedCall) -> Result<(), Exc> {
        match self.stack[fpos] {
            Value::Func(r) => {
                let code = self.code.clone();
                let p = &code.protos[self.heap.closure(r).proto as usize];
                let who = if p.name == "fn" || p.name.is_empty() { None } else { Some(p.name.as_str()) };
                self.bind_script(who, &p.pnames, fpos + 1, nc)
            }
            Value::Native(i) => {
                let name = self.natives[i as usize].0.clone();
                self.bind_native(&name, fpos + 1, nc.positional as usize, nc)
            }
            // (call_at throws)
            _ => Ok(()),
        }
    }

    /// a script function's arguments: the positional ones first (the extra ones are dropped, as
    /// in any call), each named one in its parameter's place, nil in the gaps; who: the
    /// function's name (None: an anonymous one)
    fn bind_script(&mut self, who: Option<&str>, params: &[String], at: usize, nc: &NamedCall) -> Result<(), Exc> {
        let p = nc.positional as usize;
        let keep = p.min(params.len());
        let mut out: Vec<Value> = self.stack[at..at + keep].to_vec();
        let who = || who.unwrap_or_else(|| t!("Die Funktion"));
        for (j, name) in nc.names.iter().enumerate() {
            let v = self.stack[at + p + j];
            let Some(i) = params.iter().position(|x| x == name) else {
                let who = who();
                let mut m = tf!("{} hat keinen Parameter {}", who, name);
                if let Some(c) = crate::check::suggest_member(name, params.iter().map(|s| s.as_str()).filter(|s| !s.is_empty())) {
                    m = tf!("{} – meinst du {}?", m, c);
                }
                return msg(m);
            };
            if i < p {
                return msg(tf!("{}: der Parameter {} hat schon ein Argument", who(), name));
            }
            if out.len() <= i {
                out.resize(i + 1, Value::Nil);
            }
            out[i] = v;
        }
        self.stack.truncate(at);
        self.stack.extend_from_slice(&out);
        Ok(())
    }

    /// the arguments from stack[at] on (`positional` by position, then nc's names) for the
    /// native of that name: the library's parameters (lsdoc.rs), else the host's forms in its
    /// description (compile_api); in the form's parameter order, nil for what is left out
    /// before the last one given, a rest parameter's in their place
    fn bind_native(&mut self, name: &str, at: usize, positional: usize, nc: &NamedCall) -> Result<(), Exc> {
        let api = self.code.strict.as_ref().and_then(|s| s.api.clone());
        let lib = crate::lsdoc::sig(name);
        let (forms, host): (Vec<&crate::api::Sig>, bool) = match (&lib, &api) {
            (Some(s), _) => (alloc::vec![s], false),
            (None, Some(a)) => (a.sigs(name), true),
            (None, None) => return msg(tf!("{}: benannte Argumente gehen an Funktionen des Hosts nur mit seiner Beschreibung (script::Api, compile_api)", name)),
        };
        self.bind_forms(name, &forms, host, at, positional, nc)
    }

    /// the arguments of obj.name(..) with obj at stack[opos]: a map's function as a call of it,
    /// a host object's method by its type's forms (on / off: event, f), the library's method
    /// with obj as its first argument
    fn bind_method(&mut self, code: &Code, opos: usize, m: u32, nc: &NamedCall) -> Result<(), Exc> {
        let Const::Str(name) = &code.consts[m as usize] else { return internal() };
        let obj = self.stack[opos];
        if let Some(f) = self.map_get_str(obj, name) {
            if !matches!(f, Value::Func(_) | Value::Native(_)) {
                // (method() throws)
                return Ok(());
            }
            let saved = self.stack[opos];
            self.stack[opos] = f;
            let r = self.bind_value(opos, nc);
            self.stack[opos] = saved;
            return r;
        }
        match obj {
            Value::Host(r) => {
                let o = self.object_of(r);
                let shown = format!("{}.{}", o.ty, name);
                if name == "on" || name == "off" {
                    let s = crate::api::Sig { params: crate::api::parse_params("event, f"), ret: String::new() };
                    return self.bind_forms(&shown, &[&s], false, opos + 1, nc.positional as usize, nc);
                }
                let api = self.code.strict.as_ref().and_then(|s| s.api.clone());
                let forms: Vec<&crate::api::Sig> = match (&api, api.as_ref().and_then(|a| a.get_type(o.ty))) {
                    (Some(_), Some(t)) => t.sigs(name),
                    _ => return msg(tf!("{}: benannte Argumente gehen an Methoden des Hosts nur mit seiner Beschreibung (script::Api, compile_api)", shown)),
                };
                self.bind_forms(&shown, &forms, true, opos + 1, nc.positional as usize, nc)
            }
            _ => {
                let shown = format!("{}.{}", obj.type_name(), name);
                match crate::lsdoc::sig(&shown) {
                    // (the object is the method's first argument)
                    Some(s) => self.bind_forms(&shown, &[&s], false, opos, nc.positional as usize + 1, nc),
                    None => msg(tf!("{}: benannte Argumente gehen nur an Funktionen, deren Parameter bekannt sind", shown)),
                }
            }
        }
    }

    /// place the arguments from stack[at] on by the first form that takes them
    /// (api::bind_lenient: the types as type(x) gives them; host: the forms are the host's
    /// description, a parameter that may not be left out is not)
    fn bind_forms(&mut self, shown: &str, forms: &[&crate::api::Sig], host: bool, at: usize, positional: usize, nc: &NamedCall) -> Result<(), Exc> {
        let vals: Vec<Value> = self.stack[at..].to_vec();
        let tys: Vec<&'static str> = vals.iter().map(|v| self.type_of(*v)).collect();
        let args: Vec<crate::api::Arg> = (0..vals.len())
            .map(|i| match i.checked_sub(positional) {
                Some(j) => crate::api::Arg::named(&nc.names[j], tys[i]),
                None => crate::api::Arg::pos(tys[i]),
            })
            .collect();
        let b = match crate::api::bind_lenient(forms, &args, host) {
            Ok(b) => b,
            Err(Some((sig, m))) => return msg(crate::api::named_message(shown, sig, &args, m)),
            Err(None) => return msg(tf!("{} nimmt keine benannten Argumente", shown)),
        };
        let mut out: Vec<Value> = Vec::with_capacity(vals.len());
        if let Some(last) = b.params.iter().rposition(|v| !v.is_empty()) {
            for (j, idx) in b.params[..=last].iter().enumerate() {
                if b.sig.params[j].rest {
                    out.extend(idx.iter().map(|&i| vals[i]));
                } else {
                    out.push(idx.first().map_or(Value::Nil, |&i| vals[i]));
                }
            }
        }
        self.stack.truncate(at);
        self.stack.extend_from_slice(&out);
        Ok(())
    }

    // ---- text of values

    /// v as text (quoted: strings in quotes, as inside a list); host: asked for the text of its
    /// objects (Host::to_str), else the default ("<mesh 3>", "vec(1.0, 2.0)")
    pub(crate) fn write_value(&self, o: &mut String, v: Value, quoted: bool, depth: u32, seen: &mut Vec<Ref>, host: Option<&dyn Host>) {
        match v {
            Value::Nil => o.push_str("nil"),
            Value::Bool(b) => o.push_str(if b { "true" } else { "false" }),
            Value::Int(i) => o.push_str(&format!("{}", i)),
            Value::Float(f) => num::fmt(f, o),
            Value::Str(r) => {
                let s = heap::text(&self.heap, r);
                if quoted { quote(o, s) } else { o.push_str(s) }
            }
            Value::Bytes(r) => {
                let b = self.heap.bytes_of(r);
                o.push_str("bytes(");
                for (i, x) in b.iter().take(64).enumerate() {
                    if i > 0 {
                        o.push(' ');
                    }
                    o.push_str(&format!("{:02x}", x));
                }
                if b.len() > 64 {
                    o.push_str(" …");
                }
                o.push(')');
            }
            Value::List(r) => {
                if depth >= 32 || seen.contains(&r) {
                    o.push_str("[…]");
                    return;
                }
                seen.push(r);
                o.push('[');
                for (i, x) in self.heap.list(r).iter().enumerate() {
                    if o.len() > WRITE_CAP {
                        o.push('?');
                        break;
                    }
                    if i > 0 {
                        o.push_str(", ");
                    }
                    self.write_value(o, *x, true, depth + 1, seen, host);
                }
                o.push(']');
                seen.pop();
            }
            Value::Map(r) => {
                if depth >= 32 || seen.contains(&r) {
                    o.push_str("{…}");
                    return;
                }
                seen.push(r);
                o.push('{');
                for (i, e) in self.heap.map(r).iter().enumerate() {
                    if o.len() > WRITE_CAP {
                        o.push('?');
                        break;
                    }
                    if i > 0 {
                        o.push_str(", ");
                    }
                    match e.key {
                        Value::Str(k) if is_name(heap::text(&self.heap, k)) => o.push_str(heap::text(&self.heap, k)),
                        k => self.write_value(o, k, true, depth + 1, seen, host),
                    }
                    o.push_str(": ");
                    self.write_value(o, e.val, true, depth + 1, seen, host);
                }
                o.push('}');
                seen.pop();
            }
            Value::Host(r) => {
                // (S3) a promise is the VM's, not the host's
                if let Obj::Promise(p) = &self.heap.objs[r.0 as usize] {
                    self.write_promise(o, p, depth, seen, host);
                    return;
                }
                let obj = self.object_of(r);
                if let Some(t) = host.and_then(|h| h.to_str(self, obj)) {
                    o.push_str(&t);
                    return;
                }
                match &self.heap.objs[r.0 as usize] {
                    Obj::HostValue(hv) => {
                        o.push_str(obj.ty);
                        if depth >= 32 {
                            o.push_str("(…)");
                            return;
                        }
                        o.push('(');
                        for (i, x) in hv.data.iter().enumerate() {
                            if i > 0 {
                                o.push_str(", ");
                            }
                            self.write_value(o, *x, true, depth + 1, seen, host);
                        }
                        o.push(')');
                    }
                    _ => {
                        o.push('<');
                        o.push_str(obj.ty);
                        o.push_str(&format!(" {}>", obj.id));
                    }
                }
            }
            Value::Func(r) => {
                let p = &self.code.protos[self.heap.closure(r).proto as usize];
                if p.name == "fn" {
                    o.push_str("<fn>");
                } else {
                    o.push_str("<fn ");
                    o.push_str(&p.name);
                    o.push('>');
                }
            }
            Value::Native(i) => {
                o.push_str("<fn ");
                o.push_str(self.natives.get(i as usize).map_or("?", |n| &n.0));
                o.push('>');
            }
            Value::Cell(_) => o.push_str("<cell>"),
        }
    }
}

/// the context of a native function: values, allocation, fuel, yielding
pub struct Cx<'a> {
    pub(crate) vm: &'a mut Vm,
}

impl Cx<'_> {
    /// the text of a str (Vm::str)
    pub fn str(&self, v: Value) -> Option<&str> {
        self.vm.str(v)
    }

    /// the content of a bytes value
    pub fn bytes(&self, v: Value) -> Option<&[u8]> {
        self.vm.bytes(v)
    }

    /// the items of a list
    pub fn list(&self, v: Value) -> Option<&[Value]> {
        self.vm.list(v)
    }

    /// m[key]
    pub fn map_get(&self, m: Value, key: Value) -> Option<Value> {
        self.vm.map_get(m, key)
    }

    /// m.key
    pub fn map_get_str(&self, m: Value, key: &str) -> Option<Value> {
        self.vm.map_get_str(m, key)
    }

    /// the entries of a map in order
    pub fn map_entries(&self, m: Value) -> Vec<(Value, Value)> {
        self.vm.map_entries(m)
    }

    /// the value as print() shows it
    pub fn display(&self, v: Value) -> String {
        self.vm.display(v)
    }

    /// == of the script
    pub fn equal(&self, a: Value, b: Value) -> bool {
        self.vm.equal(a, b)
    }

    /// a new str (alive until the native returns; return it or store it in the script's data)
    pub fn new_str(&mut self, s: &str) -> Result<Value, Fail> {
        let r = self.vm.new_str(s);
        self.lift(r)
    }

    /// a new bytes value
    pub fn new_bytes(&mut self, b: &[u8]) -> Result<Value, Fail> {
        let r = self.vm.new_bytes(b);
        self.lift(r)
    }

    /// a new list of these items
    pub fn new_list(&mut self, items: Vec<Value>) -> Result<Value, Fail> {
        let r = self.vm.new_list(items);
        self.lift(r)
    }

    /// a new empty map
    pub fn new_map(&mut self) -> Result<Value, Fail> {
        let r = self.vm.new_map();
        self.lift(r)
    }

    /// m[k] = v (k: str, int or bool)
    pub fn map_set(&mut self, m: Value, k: Value, v: Value) -> Result<(), Fail> {
        let r = self.vm.map_set(m, k, v);
        self.lift(r)
    }

    /// remove m[k]; the old value
    pub fn map_remove(&mut self, m: Value, k: Value) -> Option<Value> {
        self.vm.map_remove(m, k)
    }

    /// append v to the list l
    pub fn list_push(&mut self, l: Value, v: Value) -> Result<(), Fail> {
        let r = self.vm.list_push(l, v);
        self.lift(r)
    }

    /// l[i] = v (false when l is no list or i is out of range)
    pub fn list_set(&mut self, l: Value, i: usize, v: Value) -> bool {
        self.vm.list_set(l, i, v)
    }

    /// replace the items of a list
    pub fn list_replace(&mut self, l: Value, items: Vec<Value>) -> Result<(), Fail> {
        let r = self.vm.list_replace(l, items);
        self.lift(r)
    }

    /// a native function value (for maps of functions the host returns)
    pub fn native(&mut self, name: &str) -> Value {
        self.vm.native(name)
    }

    /// call a function value (a callback the script passed) to its end and return its result;
    /// Err(Fail::Throw(v)) when it throws (return it to pass the exception on).  Pass the host
    /// itself (`cx.call(self, f, &args)`): the callback may call natives too.  It cannot yield
    /// in between (a yield request waits until the native returns), (S3) nor wait: an await of
    /// a promise that is not settled throws in it; fuel and the limits count as usual, and calls
    /// nest at most 20 deep.
    pub fn call(&mut self, host: &mut dyn Host, f: Value, args: &[Value]) -> Result<Value, Fail> {
        self.vm.nested(host, f, args)
    }

    /// an exception with a message, for `return Err(cx.error("…"))`
    pub fn error(&mut self, msg: &str) -> Fail {
        match self.vm.new_str(msg) {
            Ok(v) => Fail::Throw(v),
            Err(e) => self.lift::<()>(Err(e)).unwrap_err(),
        }
    }

    /// add fuel for the work of this call (the call itself costs 1); spend() also stops at the
    /// fuel limit
    pub fn charge(&mut self, fuel: u64) {
        self.vm.used += fuel;
    }

    /// the fuel of the current invocation so far, over all its runs and this call included:
    /// the moment of its CPU time a host gives what the native does (JFNetworker's scripts)
    pub fn fuel(&self) -> u64 {
        self.vm.call_fuel + self.vm.used
    }

    /// charge fuel for work and end the invocation with ErrorKind::Fuel once Limits::fuel is
    /// used up: a long operation calls this as it goes, so a huge job stops in the middle
    pub fn spend(&mut self, fuel: u64) -> Result<(), Fail> {
        let r = stdlib::spend(self.vm, fuel);
        r.map_err(|e| self.fail(e))
    }

    /// keep v alive until the native returns, for values it holds while it calls back (the
    /// callback may change the list they came from, and the collector may run)
    pub fn keep(&mut self, v: Value) {
        if self.vm.valid(v) {
            stdlib::keep(self.vm, v);
        }
    }

    /// v as JSON text like json.encode (indent 0: compact, else spaces per level); data that
    /// JSON cannot hold (nan, bytes, functions, cycles) throws
    pub fn json_encode(&mut self, v: Value, indent: u32) -> Result<String, Fail> {
        if !self.vm.valid(v) {
            return Err(Fail::Fatal(invalid().msg));
        }
        let r = jsonlib::encode(self.vm, v, indent);
        r.map_err(|e| self.fail(e))
    }

    /// the value of a JSON text like json.decode (maps in the order of the members); a syntax
    /// error throws "json.decode: … (Zeile 1, Spalte 5)"
    pub fn json_decode(&mut self, text: &str) -> Result<Value, Fail> {
        let r = jsonlib::decode(self.vm, text.as_bytes());
        r.map_err(|e| self.fail(e))
    }

    /// a fatal Error as Fail::Fatal; the kind (heap, fuel) goes along for the Error it becomes
    fn lift<T>(&mut self, r: Result<T, Error>) -> Result<T, Fail> {
        r.map_err(|e| {
            if e.kind != ErrorKind::Uncaught {
                self.vm.fatal_kind = Some(e.kind);
            }
            Fail::Fatal(e.msg)
        })
    }

    /// an exception of the VM as Fail: a runtime error throws its message
    pub(crate) fn fail(&mut self, e: Exc) -> Fail {
        match e {
            Exc::Msg(m) => self.error(&m),
            Exc::Throw(v) => Fail::Throw(v),
            Exc::Fatal(kind, m) => {
                self.vm.fatal_kind = Some(kind);
                Fail::Fatal(m)
            }
            Exc::Hook | Exc::Wait => {
                self.vm.fatal_kind = Some(ErrorKind::Internal);
                Fail::Fatal(String::from(t!("Interner Fehler der Skript-VM")))
            }
        }
    }

    /// end the run after this call returns (Status::Yielded; run() continues after the call)
    pub fn yield_now(&mut self) {
        self.vm.yield_req = true;
    }

    /// (S1) where the script called this native: the file, line and column of the call (from
    /// the line table; in a module its path).  In a callback the native runs through call()
    /// (list.map, a host's own), the call inside the callback; for a native called by a
    /// library function (list.map(log)), the call of that function.
    pub fn position(&self) -> Position {
        self.vm.position()
    }

    /// (S1) a warning at position() that does not stop the script: the host takes it with
    /// Vm::take_warnings (a host that never does keeps at most MAX_WARNINGS)
    pub fn warn(&mut self, msg: &str) {
        if self.vm.warnings.len() >= MAX_WARNINGS {
            self.vm.warnings_dropped += 1;
            return;
        }
        let Position { file, line, col } = self.vm.position();
        self.vm.warnings.push(Warning { file, line, col, msg: String::from(msg) });
    }

    /// (S4) on whose behalf this call runs: the VM's tag of Vm::set_origin (0 until set) --
    /// the script set whose frame of rights the host applies (docs/HOST.md "Whose call")
    pub fn origin(&self) -> u64 {
        self.vm.origin
    }

    /// add text to the print output
    pub fn print(&mut self, s: &str) {
        let room = (self.vm.lim.output as usize).saturating_sub(self.vm.out.len());
        let mut cut = s.len().min(room);
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        self.vm.out.push_str(&s[..cut]);
    }

    /// keep a value alive beyond this call (a callback, say); see Vm::pin
    pub fn pin(&mut self, v: Value) -> Pin {
        self.vm.pin(v)
    }

    /// the pinned value
    pub fn pinned(&self, p: Pin) -> Value {
        self.vm.pinned(p)
    }

    /// let the collector have the value again
    pub fn unpin(&mut self, p: Pin) {
        self.vm.unpin(p)
    }

    // ---- (S2) host objects

    /// the value as print() shows it, with the host's text for its objects (pass the host
    /// itself: `cx.display_with(v, self)`)
    pub fn display_with(&self, v: Value, host: &dyn Host) -> String {
        self.vm.display_with(v, host)
    }

    /// the object of the host for (ty, id), the same one while the script holds it (see
    /// Vm::new_object); alive until the native returns, like a new str
    pub fn new_object(&mut self, ty: &'static str, id: u64) -> Result<Value, Fail> {
        let r = self.vm.object_value(ty, id);
        r.map_err(|e| self.fail(e))
    }

    /// a new object of the host's value type ty with this data (see Vm::new_value)
    pub fn new_value(&mut self, ty: &'static str, data: &[Value]) -> Result<Value, Fail> {
        let r = self.vm.new_value(ty, data);
        self.lift(r)
    }

    /// the type, id and value of a host object (None for other values)
    pub fn object(&self, v: Value) -> Option<Object> {
        self.vm.object(v)
    }

    /// the data of a value type's object (None for other values)
    pub fn data(&self, v: Value) -> Option<&[Value]> {
        self.vm.data(v)
    }

    /// the type name the script sees (type(v)): the host's for its objects
    pub fn type_of(&self, v: Value) -> &'static str {
        self.vm.type_of(v)
    }

    /// the functions of obj.on(event, f) on this object, in the order they came
    pub fn listeners(&self, obj: Value, event: &str) -> Vec<Value> {
        self.vm.listeners(obj, event)
    }

    /// forget every listener of obj (see Vm::remove_listeners)
    pub fn remove_listeners(&mut self, obj: Value) -> usize {
        self.vm.remove_listeners(obj)
    }

    /// call the listeners of `event` on obj with args inside this native, each to its end
    /// through call() (the fuel of this invocation; el.click() of a script, say); one an
    /// earlier listener removed does not run; an exception of one ends it and is returned
    pub fn emit(&mut self, host: &mut dyn Host, obj: Value, event: &str, args: &[Value]) -> Result<(), Fail> {
        let Value::Host(r) = obj else { return Ok(()) };
        let fs = self.vm.listeners(obj, event);
        // (alive until the native returns: one listener may take another away)
        for f in &fs {
            self.keep(*f);
        }
        for f in fs {
            if !self.vm.listeners.iter().any(|l| l.obj == r && &*l.event == event && self.vm.same(l.f, f)) {
                continue;
            }
            self.vm.nested(host, f, args)?;
        }
        Ok(())
    }
}

fn usage(msg: String) -> Error {
    Error { kind: ErrorKind::Usage, msg, file: String::new(), line: 0, col: 0, trace: Vec::new() }
}

fn invalid() -> Error {
    usage(String::from(t!("Ungültiger Wert: von einer anderen VM, oder freigegeben, weil er nicht gepinnt war")))
}

pub(crate) fn plain(e: Exc) -> Error {
    match e {
        Exc::Msg(m) => Error { kind: ErrorKind::Uncaught, msg: m, file: String::new(), line: 0, col: 0, trace: Vec::new() },
        Exc::Throw(_) => usage(String::from(t!("Ausnahme"))),
        Exc::Fatal(kind, m) => Error { kind, msg: m, file: String::new(), line: 0, col: 0, trace: Vec::new() },
        Exc::Hook | Exc::Wait => Error { kind: ErrorKind::Internal, msg: String::from(t!("Interner Fehler der Skript-VM")), file: String::new(), line: 0, col: 0, trace: Vec::new() },
    }
}

fn key_error<T>(ty: &str) -> Result<T, Exc> {
    msg(tf!("Ein Map-Schlüssel muss str, int oder bool sein, nicht {}", ty))
}

/// (S5) a b of + - * / % with a float among them, on the FPU or with num (the same bits; % is
/// num's fmod either way).  Out of line: exec inlines arith, and its speed for the other
/// instructions depends on what LLVM inlines there (see builtin); out of line it stays as before
/// S5, and a float operation pays only the call
#[inline(never)]
fn float_op(f: Arith, op: Op, a: Value, b: Value) -> f64 {
    let (x, y) = (to_float(f, a), to_float(f, b));
    match op {
        Op::Add => f.add(x, y),
        Op::Sub => f.sub(x, y),
        Op::Mul => f.mul(x, y),
        Op::Div => f.div(x, y),
        _ => num::rem(x, y),
    }
}

fn to_float(f: Arith, v: Value) -> f64 {
    match v {
        Value::Int(i) => f.from_i64(i),
        Value::Float(f) => f,
        _ => num::NAN,
    }
}

/// a binary operator or comparison that does not fit its operands: (S2) Exc::Hook when one is a
/// host object (the host is asked: Vm::hooked), else the error.  Out of line, as the other cold paths of
/// the instructions: the code exec inlines stays small (the VM's speed depends on it)
#[cold]
#[inline(never)]
fn op_error(op: Op, a: Value, b: Value) -> Exc {
    if matches!(a, Value::Host(_)) || matches!(b, Value::Host(_)) {
        return Exc::Hook;
    }
    let what = if matches!(op, Op::Lt | Op::Le | Op::Gt | Op::Ge) { t!("Der Vergleich") } else { t!("Der Operator") };
    Exc::Msg(tf!("{} {} passt nicht zu {} und {}", what, op_text(op), a.type_name(), b.type_name()))
}

/// -v of a value without a minus: (S2) Exc::Hook for a host object, else the error
#[cold]
#[inline(never)]
fn neg_error(v: Value) -> Exc {
    match v {
        Value::Host(_) => Exc::Hook,
        v => Exc::Msg(tf!("Das Minus passt nicht zu {}", v.type_name())),
    }
}

fn op_text(op: Op) -> &'static str {
    match op {
        Op::Add => "+",
        Op::Sub => "-",
        Op::Mul => "*",
        Op::Div => "/",
        Op::Rem => "%",
        Op::Lt => "<",
        Op::Le => "<=",
        Op::Gt => ">",
        Op::Ge => ">=",
        Op::Eq => "==",
        _ => "!=",
    }
}

/// a map key that prints without quotes
fn is_name(s: &str) -> bool {
    let mut it = s.chars();
    it.next().is_some_and(|c| c.is_alphabetic() || c == '_') && it.all(|c| c.is_alphanumeric() || c == '_')
}

fn quote(o: &mut String, s: &str) {
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            '\r' => o.push_str("\\r"),
            c if c.is_control() => o.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
}
