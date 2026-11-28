// scriptorigint -- (S4) checks of the origin (Vm::set_origin, Cx::origin; docs/HOST.md "Whose
// call"): one host serves two VMs, each tagged with the script set it runs for, and records the
// tag in every call it gets -- natives, properties read and set, methods, operators,
// Host::listen, Host::load for an import, Host::to_str (Vm::origin), a callback of a native
// (Cx::call), the listeners of Vm::emit and of Cx::emit, a script of add_script, an invocation
// that Vm::wake continues after await.  The default is 0, a clone keeps the tag, a tag changed
// later holds for the calls after it, and the same script uses the same fuel and prints the same
// with any tag.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use script::{Cx, Fail, Host, Limits, Object, Operator, Status, Value, Vm};

use crate::T;

/// one host for several VMs: what each call saw as its origin, as "what@origin"
#[derive(Default)]
struct Board {
    seen: Vec<String>,
    /// later(): the promises made, with the origin of their call
    jobs: Vec<(u64, u64)>,
}

impl Board {
    fn note(&mut self, what: &str, origin: u64) {
        self.seen.push(format!("{}@{}", what, origin));
    }
}

impl Host for Board {
    fn call(&mut self, cx: &mut Cx, name: &str, args: &[Value]) -> Result<Value, Fail> {
        let o = cx.origin();
        match name {
            "shape" => {
                self.note("call", o);
                cx.new_object("shape", 1)
            }
            "note" => {
                let what = args.first().and_then(|v| cx.str(*v)).map(String::from).unwrap_or_default();
                self.note(&what, o);
                Ok(Value::Nil)
            }
            // a native that calls its argument back
            "apply" => {
                self.note("apply", o);
                let f = args.first().copied().unwrap_or(Value::Nil);
                cx.call(self, f, &[])
            }
            // a native that fires "changed" on the shape inside the call
            "touch" => {
                self.note("touch", o);
                let s = cx.new_object("shape", 1)?;
                cx.emit(self, s, "changed", &[])?;
                Ok(Value::Nil)
            }
            "later" => {
                let p = cx.promise()?;
                self.jobs.push((p.id, o));
                Ok(p.value)
            }
            _ => Err(Fail::Unknown),
        }
    }

    fn load(&mut self, cx: &mut Cx, path: &str) -> Result<String, String> {
        self.note("load", cx.origin());
        match path {
            "lib.jfs" => Ok(String::from("note(\"module\")\nlet k = 1\n")),
            _ => Err(String::from("die Datei gibt es nicht")),
        }
    }

    fn get(&mut self, cx: &mut Cx, _: Object, name: &str) -> Result<Value, Fail> {
        self.note("get", cx.origin());
        match name {
            "x" => Ok(Value::Int(5)),
            _ => Err(Fail::Unknown),
        }
    }

    fn set(&mut self, cx: &mut Cx, _: Object, name: &str, _: Value) -> Result<(), Fail> {
        self.note("set", cx.origin());
        if name == "x" { Ok(()) } else { Err(Fail::Unknown) }
    }

    fn method(&mut self, cx: &mut Cx, _: Object, name: &str, _: &[Value]) -> Result<Value, Fail> {
        self.note("method", cx.origin());
        if name == "select" { Ok(Value::Bool(true)) } else { Err(Fail::Unknown) }
    }

    fn op(&mut self, cx: &mut Cx, op: Operator, _: Value, _: Value) -> Result<Value, Fail> {
        self.note("op", cx.origin());
        if op == Operator::Add { Ok(Value::Int(0)) } else { Err(Fail::Unknown) }
    }

    fn listen(&mut self, cx: &mut Cx, _: Object, event: &str, _: bool) -> Result<(), Fail> {
        self.note("listen", cx.origin());
        if event == "changed" { Ok(()) } else { Err(Fail::Unknown) }
    }

    fn to_str(&self, vm: &Vm, obj: Object) -> Option<String> {
        Some(format!("<{} {}@{}>", obj.ty, obj.id, vm.origin()))
    }
}

fn vm_of(src: &str) -> Vm {
    let globals = ["shape", "note", "apply", "touch", "later"];
    match script::compile_with("main.jfs", src, &globals) {
        Ok(p) => Vm::new(&p, Limits::default()),
        Err(d) => {
            plat::write_stdout(format!("FAIL scriptorigin: does not compile: {:?}\n", d).as_bytes());
            Vm::new(&script::compile("").expect("empty"), Limits::default())
        }
    }
}

/// run the pending invocation until it ends or waits
fn go(vm: &mut Vm, h: &mut Board) -> Status {
    loop {
        match vm.run(h, 1000) {
            Status::Yielded | Status::Paused(_) => {}
            s => return s,
        }
    }
}

const SCRIPT: &str = r#"
let s = shape()
s.x = s.x + 1
s.select()
let z = s + 1
print(s)
import("lib.jfs")
apply(fn() { note("callback") })
s.on("changed", fn() { note("listener") })
touch()
"#;

pub fn run(t: &mut T) {
    let mut h = Board::default();
    // the default
    let mut a = vm_of(SCRIPT);
    t.eq("origin: the default is 0", a.origin(), 0);
    a.set_origin(7);
    t.eq("origin: set", a.origin(), 7);
    let mut b = vm_of(SCRIPT);
    b.set_origin(9);
    // every call of the host during a run sees its VM's tag
    let st = go(&mut a, &mut h);
    t.check("origin: the script of a runs", matches!(st, Status::Done(_)));
    let want: Vec<&str> = vec![
        "call@7", "get@7", "set@7", "method@7", "op@7", "load@7", "module@7", "apply@7", "callback@7", "listen@7", "touch@7", "listener@7",
    ];
    t.eq("origin: every call of a", h.seen.clone(), want.iter().map(|s| String::from(*s)).collect::<Vec<_>>());
    t.eq("origin: to_str through Vm::origin", a.take_output(), String::from("<shape 1@7>\n"));
    h.seen.clear();
    let st = go(&mut b, &mut h);
    t.check("origin: the script of b runs", matches!(st, Status::Done(_)));
    t.check("origin: every call of b", h.seen.len() == want.len() && h.seen.iter().all(|s| s.ends_with("@9")));
    t.eq("origin: to_str of b", b.take_output(), String::from("<shape 1@9>\n"));
    // the listeners a script registered earlier, fired by the host between runs
    for (vm, tag) in [(&mut a, 7u64), (&mut b, 9u64)] {
        h.seen.clear();
        let s = vm.new_object("shape", 1).expect("shape");
        let done = vm.emit(&mut h, s, "changed", &[]).expect("emit");
        t.check(&format!("origin: emit in {}", tag), done.len() == 1 && done[0].error.is_none());
        t.eq(&format!("origin: a listener of {} sees its tag", tag), h.seen.clone(), vec![format!("listener@{}", tag)]);
    }
    // a further script of the VM (a console line)
    h.seen.clear();
    a.add_script("console", "note(\"line\")").expect("add_script");
    t.check("origin: add_script runs", matches!(go(&mut a, &mut h), Status::Done(_)));
    t.eq("origin: add_script", h.seen.clone(), vec![String::from("line@7")]);
    // await: the native that made the promise and the invocation wake continues
    h.seen.clear();
    h.jobs.clear();
    a.add_script("wait", "let v = await later()\nnote(\"woke ${v}\")").expect("add_script");
    let st = go(&mut a, &mut h);
    t.check("origin: the invocation waits", matches!(st, Status::Done(p) if a.is_waiting(p)));
    t.eq("origin: the promise's call knows its set", h.jobs.iter().map(|j| j.1).collect::<Vec<_>>(), vec![7]);
    let id = h.jobs[0].0;
    t.check("origin: resolved", a.resolve(id, Value::Int(3)));
    t.check("origin: woken", a.wake().is_some());
    t.check("origin: it ends", matches!(go(&mut a, &mut h), Status::Done(_)));
    t.eq("origin: after wake", h.seen.clone(), vec![String::from("woke 3@7")]);
    // a clone keeps the tag; changing the clone's leaves the original's
    let mut c = a.clone();
    t.eq("origin: a clone keeps it", c.origin(), 7);
    c.set_origin(11);
    t.eq("origin: the clone's own", (a.origin(), c.origin()), (7, 11));
    h.seen.clear();
    c.add_script("clone", "note(\"c\")").expect("add_script");
    t.check("origin: the clone runs", matches!(go(&mut c, &mut h), Status::Done(_)));
    a.add_script("orig", "note(\"a\")").expect("add_script");
    t.check("origin: the original runs", matches!(go(&mut a, &mut h), Status::Done(_)));
    t.eq("origin: clone and original apart", h.seen.clone(), vec![String::from("c@11"), String::from("a@7")]);
    // the tag changes nothing of the run: fuel, output and the result are the same
    let fuel_of = |tag: u64| {
        let src = "let n = 0\nfor i in 0..2000 { n += i * 2 }\nprint(n)\nn";
        let mut vm = vm_of(src);
        vm.set_origin(tag);
        let mut h = Board::default();
        let st = go(&mut vm, &mut h);
        (vm.call_fuel(), vm.take_output(), matches!(st, Status::Done(_)))
    };
    t.eq("origin: same fuel and output with any tag", fuel_of(0), fuel_of(u64::MAX));
}
