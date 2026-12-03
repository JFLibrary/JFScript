// scripttypet -- (S7, G3 b of docs/RICHTUNG.md) checks of the type annotations: the forms and their
// errors, code that is half typed, the run-time identity (a script with its annotations against
// the same one with them blanked out: the same bytecode, line table, output, fuel, errors and
// traces; also for the runner's scripts and the benchmark's, annotated here by a machine), each
// warning of typechk.rs and what must get none, with and without the host's description, the
// language services, tokens, the formatter, the new messages in all five languages; (S7b) what
// conditions tell (and scripts that run through where a careless reading would warn), the results
// of the library against the VM (every entry of lsdoc.rs), the types of imported modules, a promise
// for a host's promise<T>, functions that only throw

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

use script::api::Type;
use script::ast::{ExprKind, MarkKind, Node, Pattern, StmtKind, TypeMark};
use script::ls::{self, CompleteCx, Context, HostItem};
use script::{Api, Cx, Fail, Host, Limits, Status, TokKind, Value, Vm};

use crate::T;

pub fn run(t: &mut T) {
    parsing(t);
    errors(t);
    partial(t);
    depth(t);
    identity(t);
    identity_of_scripts(t);
    warnings(t);
    quiet(t);
    described(t);
    modules(t);
    completion(t);
    hovers(t);
    names(t);
    tokens(t);
    formatter(t);
    conditions(t);
    conditions_quiet(t);
    run_through(t);
    conditions_in_the_services(t);
    library_results(t);
    results_in_the_services(t);
    imports(t);
    imports_quiet(t);
    module_maps(t);
    promise_for_promise_of(t);
    only_throws(t);
    languages(t);
}

// ---------------------------------------------------------------- helpers

/// the S-expression of a script, or "ERR" and its errors
fn sx(src: &str) -> String {
    match script::parse("t.jfs", src) {
        Ok(p) => p.sexpr(),
        Err(d) => format!("ERR {}", text(&d).join("; ")),
    }
}

fn text(d: &[script::Diagnostic]) -> Vec<String> {
    d.iter().map(|x| x.to_string()).collect()
}

/// check()'s diagnostics without "Warnung: " ("3:5: ..")
fn warns(src: &str) -> Vec<String> {
    script::check(src).iter().map(|d| if d.error { d.to_string() } else { format!("{}:{}: {}", d.line, d.col, d.msg) }).collect()
}

/// the same of ls::check with the description
fn api_warns(src: &str) -> Vec<String> {
    ls::check(src, &model()).iter().map(|d| if d.error { d.to_string() } else { format!("{}:{}: {}", d.line, d.col, d.msg) }).collect()
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| String::from(*s)).collect()
}

/// the byte offset of the k-th (from 0) occurrence of needle, plus `off`
fn at(src: &str, needle: &str, k: usize, off: usize) -> u32 {
    let mut from = 0;
    for _ in 0..k {
        from = src[from..].find(needle).map_or(src.len(), |i| from + i + 1);
    }
    (src[from..].find(needle).map_or(src.len(), |i| from + i) + off) as u32
}

/// a small object model like modeltool's
fn model() -> Api {
    Api::new("modeltool")
        .func("vec(x: float, y: float, z: float = 0): vec", "Ein neuer Vektor.")
        .func("cube(size: float = 1): mesh", "Ein Würfel.")
        .func("find(name: str): shape | nil", "Die Form mit diesem Namen.")
        .func("load(path: str): promise<mesh>", "Lädt ein Netz.")
        .func("area(m: mesh): number", "Die Oberfläche.")
        .value("doc: shape", "Die offene Seite.")
        .typ(Type::new("vec", "Ein Vektor.").value().prop("readonly x: float", "").prop("readonly y: float", "").method("length(): float", "Die Länge.").op("vec + vec: vec", "").op("vec * float: vec", ""))
        .typ(Type::new("mesh", "Ein Netz.").prop("readonly faces: int", "Die Zahl der Flächen.").method("bevel(width: float, segments: int = 1): mesh", "Mit abgeschrägten Kanten."))
        .typ(Type::new("shape", "Eine Form.").prop("text: str", "").prop("kids: list<shape>", "").event("click: click_event", ""))
        .typ(Type::new("click_event", "Ein Klick.").prop("target: shape", ""))
}

/// the source with every token of its annotations blanked out (a blank per character)
fn blank(src: &str) -> String {
    let marks: Vec<TypeMark> = script::parse_partial("t.jfs", src).0.types;
    let mut out = String::with_capacity(src.len());
    for (i, c) in src.char_indices() {
        let k = marks.partition_point(|m| m.end as usize <= i);
        let inside = marks.get(k).is_some_and(|m| m.start as usize <= i);
        out.push(if inside { ' ' } else { c });
    }
    out
}

/// a host that answers log
#[derive(Default)]
struct Quiet;

impl Host for Quiet {
    fn call(&mut self, _: &mut Cx, name: &str, _: &[Value]) -> Result<Value, Fail> {
        if name == "log" { Ok(Value::Nil) } else { Err(Fail::Unknown) }
    }
}

/// what a run gives: the output, the result or the error with its trace, the fuel
fn outcome(p: &script::Program) -> String {
    let mut vm = Vm::new(p, Limits { fuel: 30_000_000, ..Limits::default() });
    let r = loop {
        match vm.run(&mut Quiet, 1 << 20) {
            Status::Yielded | Status::Paused(_) => {}
            Status::Done(v) => break vm.display(v),
            Status::Error(e) => break format!("{} {}:{} {:?}", e, e.line, e.col, e.trace),
        }
    };
    format!("{}\n{}\n{}", vm.take_output(), r, vm.call_fuel())
}

/// "" when a script and the one without its annotations are the same program and run the same;
/// else what differs
fn same(src: &str, run: bool) -> String {
    let plain = blank(src);
    let (a, b) = match (script::compile_named("t.jfs", src), script::compile_named("t.jfs", &plain)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(a), Err(b)) => return if text(&a) == text(&b) { String::new() } else { format!("errors {:?} / {:?}", text(&a), text(&b)) },
        (a, b) => return format!("compiles only {}: {:?}", if a.is_ok() { "annotated" } else { "blanked" }, a.err().or(b.err()).map(|d| text(&d))),
    };
    if a.disasm() != b.disasm() {
        return String::from("the bytecode");
    }
    if format!("{:?}", a.line_table()) != format!("{:?}", b.line_table()) {
        return String::from("the line table");
    }
    if run {
        let (x, y) = (outcome(&a), outcome(&b));
        if x != y {
            return format!("the run: {:?} / {:?}", x, y);
        }
    }
    String::new()
}

// ---------------------------------------------------------------- parsing

fn parsing(t: &mut T) {
    let cases: &[(&str, &str)] = &[
        ("let x: int = 5", "(let (: x int) 5)"),
        ("let names: list<str> = []", "(let (: names list<str>) (list))"),
        ("fn area(r: float, h?: float, scale: float = 1): float { return r }", "(fn area ((: r float) (: h? float) (= (: scale float) 1)) (: float) (block (return r)))"),
        ("let f = fn(a: int): str { return str(a) }", "(let f (fn ((: a int)) (: str) (block (return (call str a)))))"),
        ("fn norm({x, y}: vec): float { return x }", "(fn norm ((: {x y} vec)) (: float) (block (return x)))"),
        ("let [a, b]: list<int> = pair", "(let (: [a b] list<int>) pair)"),
        ("let found: str | nil = nil", "(let (: found str | nil) nil)"),
        ("let x: int", "(let (: x int))"),
        ("let x: int\nx = 1", "(let (: x int))\n(= x 1)"),
        ("fn f(a?, b?: int) {}", "(fn f (a? (: b? int)) (block))"),
        ("fn f(a? = 1, b?: int = 2) {}", "(fn f ((= a? 1) (= (: b? int) 2)) (block))"),
        ("fn f(a?\n) {}", "(fn f (a?) (block))"),
        ("fn f([a, b]: list<int> = [1, 2], {w}: map = {}) {}", "(fn f ((= (: [a b] list<int>) (list 1 2)) (= (: {w} map) (map))) (block))"),
        ("fn f(cb: fn, x: nil): fn { return cb }", "(fn f ((: cb fn) (: x nil)) (: fn) (block (return cb)))"),
        ("let p: promise<list<shape | nil>> | nil = q", "(let (: p promise<list<shape | nil>> | nil) q)"),
        // the lexer's >= and >>
        ("let x: list<int>= []", "(let (: x list<int>) (list))"),
        ("let x: list<list<int>> = []", "(let (: x list<list<int>>) (list))"),
        ("let x: list<list<int>>= []", "(let (: x list<list<int>>) (list))"),
        ("fn f(a: list<int>= []) {}", "(fn f ((= (: a list<int>) (list))) (block))"),
        // line breaks and blanks
        ("let x : list < int > | nil = 1", "(let (: x list<int> | nil) 1)"),
        ("let x\n  : int\n  = 5", "(let (: x int) 5)"),
        ("let x:\n  int = 5\nlet y = 1", "(let (: x int) 5)\n(let y 1)"),
        ("let x: int\n  | nil = 5", "(let (: x int | nil) 5)"),
        ("fn f(\n  a: int,\n  b: str\n)\n: int\n{\n  return a\n}", "(fn f ((: a int) (: b str)) (: int) (block (return a)))"),
        ("let x: int /* c */ = 5 // d", "(let (: x int) 5)"),
        // the next line is a statement of its own
        ("let x: int\n[1, 2].map(f)", "(let (: x int))\n(method (list 1 2) map f)"),
        ("let f: fn\n(g)(1)", "(let (: f fn))\n(call g 1)"),
        ("let x: int; let y: str = \"\"", "(let (: x int))\n(let (: y str) \"\")"),
        ("fn f() { let x: int }", "(fn f () (block (let (: x int))))"),
        // a conditional with a fn literal; the : of the conditional is not the result's
        ("x = c ? fn(a): int { return 1 } : b", "(= x (? c (fn (a) (: int) (block (return 1))) b))"),
        ("x = c ? fn(a) { return 1 } : b", "(= x (? c (fn (a) (block (return 1))) b))"),
        ("x = c ? fn(a: int) { return 1 }\n  : fn(): str { return \"\" }", "(= x (? c (fn ((: a int)) (block (return 1))) (fn () (: str) (block (return \"\")))))"),
        ("x = {f: fn(a?: int): int { return c ? a : 1 }, b: 2}", "(= x (map (\"f\" (fn ((: a? int)) (: int) (block (return (? c a 1))))) (\"b\" 2)))"),
        ("fn f(a = c ? 1 : 2, b: int = c ? 1 : 2) {}", "(fn f ((= a (? c 1 2)) (= (: b int) (? c 1 2))) (block))"),
        // what it meant before: a map pattern renames, a call's name: is an argument
        ("let {a: b} = m", "(let {a:b} m)"),
        ("let {a: b, c: [d]}: map = m", "(let (: {a:b c:[d]} map) m)"),
        ("f(x: int)", "(call f (: x int))"),
        ("let int = 1\nlet x: int = int", "(let int 1)\n(let (: x int) int)"),
        ("let x: Größe = 1", "(let (: x Größe) 1)"),
        // in blocks and strings
        ("while c { let x: int = 1; let y: str }", "(while c (block (let (: x int) 1) (let (: y str))))"),
        ("s = \"a${fn(x: int | nil): int { return x }(1)}b\"", "(= s (interp \"a\" (call (fn ((: x int | nil)) (: int) (block (return x))) 1) \"b\"))"),
    ];
    for (src, want) in cases {
        t.eq(&format!("parse {:?}", src), sx(src), String::from(*want));
    }
    let (p, _) = script::parse_partial("", "let x: list<int>= [1]\nfn f(a?: T): nil {}");
    let m: Vec<(u32, u32, MarkKind)> = p.types.iter().map(|m| (m.start, m.end, m.kind)).collect();
    use MarkKind::*;
    t.eq("marks", m, vec![(5, 6, Colon), (7, 11, Word), (11, 12, Op), (12, 15, Word), (15, 16, Op), (28, 29, Optional), (29, 30, Colon), (31, 32, Word), (33, 34, Colon), (35, 38, Word)]);
    t.check("no marks without annotations", script::parse("", "let x = c ? {a: 1} : f(b: 2)\nlet {a: b} = x\nfor k, v in x {}").is_ok_and(|p| p.types.is_empty()));
}

fn errors(t: &mut T) {
    let cases: &[(&str, &[&str])] = &[
        ("let x: = 5", &["1:8: Fehler: Hier fehlt ein Typ, z. B. int, str oder list<int>"]),
        ("let x: 5 = 3", &["1:8: Fehler: Hier fehlt ein Typ, z. B. int, str oder list<int>"]),
        ("let x:\nlet y = 1", &["1:7: Fehler: Hier fehlt ein Typ, z. B. int, str oder list<int>"]),
        ("let x: \"a\" = 1", &["1:8: Fehler: Hier fehlt ein Typ, z. B. int, str oder list<int>"]),
        ("let x: int | = 1", &["1:14: Fehler: Hier fehlt ein Typ, z. B. int, str oder list<int>"]),
        ("let x: int || str = 1", &["1:12: Fehler: Zwischen zwei Typen steht ein einzelnes |"]),
        ("let x: int str = 1", &["1:12: Fehler: Hier fehlt = nach dem Typ"]),
        ("let x: list<int = 1", &["1:17: Fehler: Hier fehlt > nach dem Typ"]),
        ("let x: list<> = 1", &["1:13: Fehler: Hier fehlt ein Typ, z. B. int, str oder list<int>"]),
        ("let x: map<str, int> = {}", &["1:8: Fehler: map<…> gibt es nicht – einen Typ in < > haben nur list und promise"]),
        ("let x: int[] = []", &["1:8: Fehler: int[] gibt es nicht – schreibe list<int>"]),
        ("let x: int? = nil", &["1:11: Fehler: int? gibt es nicht – schreibe int | nil"]),
        ("let x?: int = 1", &["1:6: Fehler: ? gibt es nur bei Parametern – eine Variable, die nil sein darf, schreibt man let x: int | nil"]),
        ("let x: {a: int} = {}", &["1:8: Fehler: Einen Typ für eine Map mit ihren Feldern gibt es nicht – schreibe map"]),
        ("let f: fn(int): int = g", &["1:10: Fehler: Funktionstypen mit Parametern gibt es nicht – schreibe fn"]),
        ("let x: if = 1", &["1:8: Fehler: Hier fehlt ein Typ, z. B. int, str oder list<int>"]),
        ("fn f(a: ) {}", &["1:9: Fehler: Hier fehlt ein Typ, z. B. int, str oder list<int>"]),
        ("fn f(a): { return 1 }", &["1:10: Fehler: Hier fehlt ein Typ, z. B. int, str oder list<int>"]),
        ("fn f([a]?: list) {}", &["1:9: Fehler: ? gibt es nur nach einem Namen – ein Muster bekommt einen Vorgabewert: {x, y} = …"]),
        ("fn f(a: int {\n  return a\n}", &["1:13: Fehler: Hier fehlt eine schließende Klammer )"]),
        ("let [a: int, b] = l", &["1:7: Fehler: In einem Muster gibt es keine Typen – der Typ steht nach dem ganzen Muster: let [a, b]: list<int> = …"]),
        ("let {a, b}: map", &["1:16: Fehler: Hier fehlt = mit dem Wert, den das Muster zerlegt"]),
        ("for x: int in l {}", &["1:6: Fehler: Eine Laufvariable hat keinen Typ: den gibt die Liste vor (let xs: list<int> = …)"]),
        ("try {} catch e: str {}", &["1:15: Fehler: Die Variable von catch hat keinen Typ: throw wirft jeden Wert"]),
        // a | elsewhere is what it was, the first of its line
        ("x = a | b", &["1:7: Fehler: Unerwartetes Zeichen | (für „oder“ schreibe ||)"]),
        ("let x: int | str = a | b", &["1:22: Fehler: Unerwartetes Zeichen | (für „oder“ schreibe ||)"]),
        ("x = 1 |\ny = & 2", &["1:7: Fehler: Unerwartetes Zeichen | (für „oder“ schreibe ||)", "2:5: Fehler: Unerwartetes Zeichen & (für „und“ schreibe &&)"]),
        ("x: int = 5", &["1:2: Fehler: Unerwarteter Doppelpunkt – fehlt ein Operator oder ein Zeilenumbruch?"]),
        ("let x ? 1 : 2", &["1:7: Fehler: Hier fehlt = nach dem Namen"]),
    ];
    for (src, want) in cases {
        t.eq(&format!("error {:?}", src), text(&script::parse_partial("", src).1), strs(want));
    }
    // a type is an error only where its syntax is wrong: compile takes every name
    t.check("compile ignores the types", script::compile("let x: gibts_nicht = 5\nfn f(a: int): str { return a }\nf(\"x\")").is_ok());
}

/// code that is half typed keeps the rest of its tree
fn partial(t: &mut T) {
    let cases: &[(&str, &str)] = &[
        ("let x: \nlet y = 1", "(let x)\n(let y 1)"),
        ("let x: li", "(let (: x li))"),
        ("let x: list<\nlet y = 1", "(let (: x list))\n(let y 1)"),
        ("let x: int |\nprint(1)", "(let (: x int))\n(call print 1)"),
        ("fn f(a: ) { return a }\nlet y = 1", "(fn f (a) (block (return a)))\n(let y 1)"),
        ("fn f(a: li, b) { return b }", "(fn f ((: a li) b) (block (return b)))"),
        ("fn f(a: list<int, b: str) { return b }", "(fn f ((: a list<int>) (: b str)) (block (return b)))"),
        ("fn f(a): { return a }", "(fn f (a) (block (return a)))"),
        ("let p: mesh = (\nprint(p)", "(let (: p mesh) (call print p))"),
        ("let p: mesh = ]\nprint(p)", "(let (: p mesh))\n(call print p)"),
        ("fn f(a: int", "(fn f () (block))"),
        ("{\n  let x:\n  foo()\n}", "(block (let x) (call foo))"),
    ];
    for (src, want) in cases {
        let (p, d) = script::parse_partial("", src);
        t.eq(&format!("partial {:?}", src), p.sexpr(), String::from(*want));
        if !src.contains("li") {
            t.check(&format!("partial {:?} has an error", src), !d.is_empty());
        }
    }
}

fn depth(t: &mut T) {
    let nest = |n: usize| format!("let x: {}int{} = 1", "list<".repeat(n), ">".repeat(n));
    t.check("8 levels", script::parse("", &nest(8)).is_ok());
    t.eq("9 levels", text(&script::parse_partial("", &nest(9)).1), strs(&["1:52: Fehler: Der Typ ist zu tief verschachtelt (höchstens 8 Ebenen)"]));
    t.check("100000 levels", script::check(&nest(100_000)).len() == 1);
    let long = |n: usize| format!("let x: a{} = 1", " | a".repeat(n - 1));
    t.check("32 names", script::parse("", &long(32)).is_ok());
    t.eq("33 names", text(&script::parse_partial("", &long(33)).1), strs(&["1:136: Fehler: Der Typ ist zu lang (höchstens 32 Namen)"]));
    t.check("100000 names", script::check(&long(100_000)).len() == 1);
    t.check("32 names in all", !script::parse_partial("", "let x: list<a|a|a|a|a|a|a|a|list<a|a|a|a|a|a|a|a|a|a|a>> | list<a|a|a|a|a|a|a|a|a|a|a> = 1").1.is_empty());
    // inside the deepest nesting of blocks
    let deep = format!("{}let x: list<list<list<list<int>>>> = [[[[1]]]]{}", "{".repeat(60), "}".repeat(60));
    t.eq("in deep blocks", warns(&deep), Vec::new());
    // the deepest nesting of scriptt.rs with types in the script, so that check also infers the
    // types and looks at the values, on a thread with 256 KB of stack (exact on Linux)
    let res = Arc::new(AtomicU32::new(0));
    let r2 = res.clone();
    let h = plat::thread_spawn(256 << 10, Box::new(move || {
        let n = script::MAX_DEPTH as usize - 1;
        let srcs = [
            format!("let x: int = {}1{}", "(".repeat(n), ")".repeat(n)),
            format!("let x: {}int{} = {}1{}", "list<".repeat(8), ">".repeat(8), "[".repeat(n), "]".repeat(n)),
            format!("let a: list<int> = []\n{}{}", "for i in a { ".repeat(n), "}".repeat(n)),
            format!("{}{}", "f(fn(a: list<list<list<int>>>): int { ".repeat(n / 3 - 1), "})".repeat(n / 3 - 1)),
            format!("let x: str = {}1{}", "\"${".repeat(n), "}\"".repeat(n)),
            format!("let x: int = {}1", "-".repeat(n)),
            format!("let x: int = {}1{}", "c ? ".repeat(n / 2), " : 1".repeat(n / 2)),
            format!("fn f(a: int): int {{ return 1 }}\nlet x: int = {}1{}", "f(".repeat(n / 2), ")".repeat(n / 2)),
            // (S7b) conditions, results of the library, a fn that only throws, at the same depth
            format!("fn f(a?: int) {{ {}let b: int = a{} }}", "if a != nil { ".repeat(n - 3), " }".repeat(n - 3)),
            format!("fn f(a?: int) {{ if a{} {{ let b: int = a }} }}", " && a".repeat(n - 5)),
            format!("fn f(a?: int) {{ if {}a{} {{ }} }}", "!(".repeat(n / 2 - 3), ")".repeat(n / 2 - 3)),
            format!("let x: str = \"a\"{}", ".upper()".repeat(n - 2)),
            format!("fn e() {{ throw 1 }}\n{}fn f(): int {{ e() }}{}", "{ ".repeat(n - 4), " }".repeat(n - 4)),
        ];
        let mut bits = 1 << 31;
        for (i, s) in srcs.iter().enumerate() {
            if script::parse_partial("t.jfs", s).1.is_empty() && script::check(s).iter().all(|d| !d.error) {
                bits |= 1 << i;
            }
        }
        r2.store(bits, Ordering::SeqCst);
    }));
    if let Some(h) = h {
        h.join();
    }
    t.eq("deepest nesting with types on 256 KB", res.load(Ordering::SeqCst), (1 << 31) | 0b1_1111_1111_1111);
}

// ---------------------------------------------------------------- the same program, the same run

fn identity(t: &mut T) {
    let cases: &[&str] = &[
        "let x: int = 5\nprint(x / 2)",
        "let x: str = 5\nprint(x + 1)",
        "fn f(a?: int = 2, b? = 3): int { return a * b }\nprint(f(), f(4), f(nil, 5), f(b: 1))",
        "fn area(r: float, h?: float, scale: float = 1): float { return r * (h ?? r) * scale }\nprint(area(2), area(2, 3), area(1, scale: 4), area(h: 2, r: 3))",
        "let f = fn(a: int): str { return str(a) }\nprint(f(1), f(nil))",
        "fn norm({x, y}: vec): float { return math.hypot(x, y) }\nprint(norm({x: 3, y: 4}))\nnorm(5)",
        "let [a, b]: list<int> = [1, 2]\n[a, b] = [b, a]\nprint(a, b)",
        "let x: list<int>= [1]\nlet y: list<list<int>>= [x]\nprint(y[0][0], y[1])",
        "fn f(a: int): int {\n  if a == 0 { throw \"null\" }\n  return f(a - 1)\n}\ntry { f(3) } catch e { print(e) }\nf(2)",
        "fn f(a\n  : int\n  ,\n  b: Größe | nil = a): nil\n{\n  return a.x.y\n}\nf(1)",
        "let g = true ? fn(a): int { return a } : 2\nprint(g(7))\ng(1)(2)",
        "for i in 0..3 { let s: str | nil = i > 1 ? \"g\" : nil; print(s ?? \"-\") }",
        "let m: map = {f: fn(a?: int): int { return (a ?? 1) / 0 }}\nm.f()",
        "let x: int\nprint(x)\nx = \"a\"\nprint(x, \"${fn(y: int): int { return y }}\")",
        "fn f(a: int, b: int = a * 2, ...): int {}",
        "let n: float = 7\nfn half(x: float): float { return x / 2 }\nprint(half(n), half(7.0))",
        "let x: int = y\nlet y: int = 1",
    ];
    for src in cases {
        t.eq(&format!("identity {:?}", src), same(src, true), String::new());
    }
    // the same steps in the debugger: lines, locals, names
    let src = "fn f(a: int, [b, c]: list<int>): int {\n  let d: int = a + b\n  return d + c\n}\nprint(f(1, [2, 3]))";
    let steps = |src: &str| -> String {
        let p = script::compile_named("t.jfs", src).expect("compiles");
        let mut vm = Vm::new(&p, Limits::default());
        vm.request_pause();
        let mut o = String::new();
        loop {
            match vm.run(&mut Quiet, 1000) {
                Status::Paused(p) => {
                    let l: Vec<String> = vm.locals(0).into_iter().map(|(n, v)| format!("{}={}", n, vm.preview(v, 20))).collect();
                    o.push_str(&format!("{}:{} {:?} {:?}\n", p.line, p.col, l, vm.eval(0, "a").map(|v| vm.display(v)).ok()));
                    vm.step(script::Step::Into);
                }
                Status::Yielded => {}
                Status::Done(_) => return o,
                Status::Error(e) => return format!("{}{}", o, e),
            }
        }
    };
    let (a, b) = (steps(src), steps(&blank(src)));
    t.eq("the debugger's steps", &a, &b);
    t.check("the debugger's locals", a.contains("2:16 ") && a.contains("d=3"));
}

/// the types the machine writes into a script, in turn
const TYPES: &[&str] = &["int", "str | nil", "list<list<float>>", "mesh", "any", "fn", "promise<str>", "nil", "Größe"];

/// the source with an annotation after every let, parameter and parameter list it may have one at
fn annotated(src: &str) -> String {
    let Ok(p) = script::parse("", src) else { return String::from(src) };
    let mut at: Vec<(u32, bool)> = Vec::new();
    let param = |p: &Pattern| {
        let x = p.inner();
        // (a shorthand's or a nested pattern has none of its own; a name without a default may have ?)
        (x.span.end, matches!(x.kind, script::ast::PatKind::Name(_)) && p.default().is_none())
    };
    script::ast::visit(&p.body, &mut |n| {
        let f = match n {
            Node::Stmt(s) => match &s.kind {
                StmtKind::Let { pat, .. } => {
                    at.push((pat.span.end, false));
                    return;
                }
                StmtKind::Fn(f) => f,
                _ => return,
            },
            Node::Expr(e) => match &e.kind {
                ExprKind::Fn(f) => f,
                _ => return,
            },
            Node::Pattern(_) => return,
        };
        at.extend(f.params.iter().map(param));
        at.push((f.body.span.start, false));
    });
    at.sort_unstable();
    let mut out = String::with_capacity(src.len() * 2);
    let mut from = 0usize;
    for (i, (b, opt)) in at.iter().enumerate() {
        out.push_str(&src[from..*b as usize]);
        from = *b as usize;
        out.push_str(if *opt && i % 2 == 0 { "?: " } else { ": " });
        out.push_str(TYPES[i % TYPES.len()]);
        out.push(' ');
    }
    out.push_str(&src[from..]);
    out
}

/// the runner's scripts and the benchmark's programs, annotated by the machine
fn identity_of_scripts(t: &mut T) {
    let files: &[(&str, &str, bool)] = &[
        ("await.jfs", include_str!("../../jfs/tests/cases/await.jfs"), true),
        ("config.jfs", include_str!("../../jfs/tests/cases/config.jfs"), true),
        ("dbg.jfs", include_str!("../../jfs/tests/cases/dbg.jfs"), true),
        ("disk_put.jfs", include_str!("../../jfs/tests/cases/disk_put.jfs"), true),
        ("error.jfs", include_str!("../../jfs/tests/cases/error.jfs"), true),
        ("hello.jfs", include_str!("../../jfs/tests/cases/hello.jfs"), true),
        ("jfnetworker.jfs", include_str!("../../jfs/tests/cases/jfnetworker.jfs"), true),
        ("log.jfs", include_str!("../../jfs/tests/cases/log.jfs"), true),
        ("modmain.jfs", include_str!("../../jfs/tests/cases/modmain.jfs"), true),
        ("rand.jfs", include_str!("../../jfs/tests/cases/rand.jfs"), true),
        ("recurse.jfs", include_str!("../../jfs/tests/cases/recurse.jfs"), true),
        ("syntax_s3.jfs", include_str!("../../jfs/tests/cases/syntax_s3.jfs"), true),
        ("timers.jfs", include_str!("../../jfs/tests/cases/timers.jfs"), true),
        ("unit_await.jfs", include_str!("../../jfs/tests/cases/unit_await.jfs"), true),
        ("unit_fail.jfs", include_str!("../../jfs/tests/cases/unit_fail.jfs"), true),
        ("unit_ok.jfs", include_str!("../../jfs/tests/cases/unit_ok.jfs"), true),
        ("warnmain.jfs", include_str!("../../jfs/tests/cases/warnmain.jfs"), true),
        ("mod/util.jfs", include_str!("../../jfs/tests/cases/mod/util.jfs"), true),
        ("mod/base.jfs", include_str!("../../jfs/tests/cases/mod/base.jfs"), true),
    ];
    let mut marks = 0;
    for &(name, src, run) in files.iter().chain(&crate::scriptmodt::BENCH.map(|(n, s)| (n, s, true))) {
        let a = annotated(src);
        let Ok(p) = script::parse("", &a) else {
            t.check(&format!("annotated {} parses", name), false);
            continue;
        };
        marks += p.types.len();
        // tokens() finds every type word (its look at the tokens is no parser)
        let words = p.types.iter().filter(|m| m.kind == MarkKind::Word).count();
        t.eq(&format!("type words of {}", name), script::tokens(&a).iter().filter(|x| x.2 == TokKind::Type).count(), words);
        t.eq(&format!("identity of {}", name), same(&a, run), String::new());
        // .. and what is left without them is the script itself
        t.check(&format!("blanked {}", name), script::parse("", &blank(&a)).map(|p| p.sexpr()).ok() == script::parse("", src).map(|p| p.sexpr()).ok());
    }
    t.check(&format!("many annotations ({})", marks), marks > 300);
}

// ---------------------------------------------------------------- warnings

fn warnings(t: &mut T) {
    let cases: &[(&str, &[&str])] = &[
        // the value of a let
        ("let x: int = \"a\"", &["1:14: x muss int sein, nicht str"]),
        ("let x: int = 1.5", &["1:14: x muss int sein, nicht float"]),
        ("let x: int = nil", &["1:14: x muss int sein, nicht nil"]),
        ("let x: str = {a: 1}", &["1:14: x muss str sein, nicht map"]),
        ("let x: bytes = \"a\"", &["1:16: x muss bytes sein, nicht str"]),
        ("let x: str | nil = 5", &["1:20: x muss str | nil sein, nicht int"]),
        ("let x: number = \"5\"", &["1:17: x muss number sein, nicht str"]),
        ("let [a, b]: list<int> = 5", &["1:25: [a, b] muss list<int> sein, nicht int"]),
        ("let f: fn = 5", &["1:13: f muss fn sein, nicht int"]),
        ("let f: int = fn() {}", &["1:14: f muss int sein, nicht fn"]),
        // a conditional's branches, ??, list items, a list from a loop
        ("let x: int = c() ? 1 : \"a\"\nfn c() {}", &["1:24: x muss int sein, nicht str"]),
        ("let x: int = c() ?? \"a\"\nfn c() {}", &["1:21: x muss int sein, nicht str"]),
        ("let x: list<int> = [1, \"a\", nil]", &["1:24: x[1] muss int sein, nicht str", "1:29: x[2] muss int sein, nicht nil"]),
        ("let x: list<list<str>> | nil = [[\"a\"], [2]]", &["1:41: x[1][0] muss str sein, nicht int"]),
        ("let x: list<int> = [str(y) for y in 0..3]", &["1:21: x[0] muss int sein, nicht str"]),
        // later assignments, also from another function, with an operator, through a pattern
        ("let x: int = 1\nx = \"a\"", &["2:5: x muss int sein, nicht str"]),
        ("let x: int = 1\nfn f() { x = nil }", &["2:14: x muss int sein, nicht nil"]),
        ("let x: int = 1\nx += 0.5", &["2:6: x muss int sein, nicht float"]),
        ("let x: int = 1\nlet y: str = \"\"\n[x, y] = [2, 3]", &["3:14: y muss str sein, nicht int"]),
        ("fn f(a: int) { a = \"x\" }", &["1:20: a muss int sein, nicht str"]),
        ("let [a, b]: list<int> = [1, 2]\na = \"x\"", &["2:5: a muss int sein, nicht str"]),
        // the type of a declared variable is known to others, whatever it got
        ("let x: str = \"\"\nlet y: int = x", &["2:14: y muss int sein, nicht str"]),
        ("let x: str = any()\nlet y: int = x\nfn any() {}", &["2:14: y muss int sein, nicht str"]),
        // defaults
        ("fn f(a: int = \"x\") {}", &["1:15: a muss int sein, nicht str"]),
        ("fn f([a]: list<int> = [\"x\"]) {}", &["1:24: [a][0] muss int sein, nicht str"]),
        // arguments
        ("fn f(a: int, b: str = \"\") {}\nf(\"x\", 2)", &["2:3: f: a muss int sein, nicht str", "2:8: f: b muss str sein, nicht int"]),
        ("fn f(a: int, b?: str) {}\nf(1, b: 2)\nf(b: \"\", a: \"\")", &["2:9: f: b muss str sein, nicht int", "3:13: f: a muss int sein, nicht str"]),
        ("let f = fn(a: int) {}\nf(\"x\")", &["2:3: f: a muss int sein, nicht str"]),
        ("fn f(a: int) {}\nf(nil)", &["2:3: f: a muss int sein, nicht nil"]),
        ("fn f({x}: map) {}\nf([1])", &["2:3: f: {x} muss map sein, nicht list"]),
        ("fn out() {\n  fn f(a: int) {}\n  f(\"x\")\n}", &["3:5: f: a muss int sein, nicht str"]),
        // left out
        ("fn f(a: int, b: str) {}\nf(1)\nf()\nf(b: \"\")", &["2:1: f: der Parameter b fehlt", "3:1: f: der Parameter a fehlt", "4:1: f: der Parameter a fehlt"]),
        // results
        ("fn f(): int { return \"a\" }", &["1:22: f soll int zurückgeben, nicht str"]),
        ("fn f(): int { return }", &["1:15: f soll int zurückgeben, nicht nil"]),
        ("fn f(a): list<int> {\n  if a { return [1, \"a\"] }\n  for x in a { return 5 }\n  return []\n}", &["2:21: f(..)[1] muss int sein, nicht str", "3:23: f soll list<int> zurückgeben, nicht int"]),
        ("let f = fn(): int { return \"a\" }", &["1:28: fn soll int zurückgeben, nicht str"]),
        ("fn f(): int { return 1 }\nlet s: str = f()", &["2:14: s muss str sein, nicht int"]),
        ("fn f(): int { return f() ? 1 : \"x\" }", &["1:32: f soll int zurückgeben, nicht str"]),
        ("fn f(): int { print(1) }", &["1:4: f soll int zurückgeben, hat aber kein return mit einem Wert"]),
        ("let f = fn(): int { if x() { print(1) } }\nfn x() {}", &["1:9: fn soll int zurückgeben, hat aber kein return mit einem Wert"]),
        // built-ins
        ("let s: str = len(\"a\")\nlet n: int = str(5)", &["1:14: s muss str sein, nicht int", "2:14: n muss int sein, nicht str"]),
        // list<T> and unions
        ("let a: list<str> = []\nlet b: list<int> = a", &["2:20: b muss list<int> sein, nicht list<str>"]),
        ("fn f(a?: int) { let s: str = a }", &["1:30: s muss str sein, nicht int | nil"]),
        ("let a: str | bool = \"\"\nlet b: int | float = a", &["2:22: b muss int | float sein, nicht str | bool"]),
    ];
    for (src, want) in cases {
        t.eq(&format!("warn {:?}", src), warns(src), strs(want));
        // ls::check without a description says the same, compile does not care
        t.eq(&format!("ls::check {:?}", src), text(&ls::check(src, &CompleteCx::default())), text(&script::check(src)));
        t.check(&format!("compile {:?}", src), script::compile(src).is_ok());
    }
}

/// what must not be warned about
fn quiet(t: &mut T) {
    let cases: &[&str] = &[
        "let x: int = 5\nlet y: float = 5\nlet z: number = 5\nlet w: number = 0.5\nlet v: any = \"a\"\nlet u: int | str = \"a\"",
        "let names: list<str> = []\nlet a: list = [1, \"a\"]\nlet b: list<int> = a\nlet c: list<any> = [1, \"a\"]",
        // not known: calls, members, indexes, parameters, names assigned different types
        "fn f(a) { return a }\nlet x: int = f(\"a\")\nlet y: str = x.foo\nlet m = {}\nlet w: int = m.a",
        "let v = 5\nv = \"a\"\nlet x: str = v",
        "let x: int\nx = 5",
        "let x: int | nil\nx = nil",
        // a union or number that may fit
        "fn f(a?: int, n: number) { let i: int = a\n  let j: int = n }",
        "fn f(a?: int = 1) { let i: int = a }\nf()\nf(nil)",
        "let l: list<int | nil> = [1, nil]\nlet k: list<int> = l",
        // a type name nobody described may be anything
        "let x: mesh = 5\nlet y: str = x\nfn f(p: mesh): wert { return 5 }\nf(1)\nf()\nlet z: unknown = nil",
        // nil for an optional parameter or one with a default, extra arguments, a left-out any
        "fn f(a: int, b?: str, c: int = 1, d: any, e, g: str | nil) {}\nf(1)\nf(1, nil, nil)\nf(1, \"\", 2, 3, 4, \"\", 6, 7)",
        // a name that is assigned, a parameter, a method: not the fn of the file
        "fn f(a: int) {}\nf = fn(a) {}\nf(\"x\")",
        "fn f(a: int) {}\nfn g(f) { f(\"x\") }\nlet o: map = {f}\no.f(\"x\")",
        "fn f(a: int) {}\n{\n  let f = print\n  f(\"x\")\n}",
        // functions that do not fall off their end for sure
        "fn f(a): int { if a { return 1 } }",
        "fn f(): int { throw \"noch nicht\" }",
        "fn f(): int { while true { print(1) } }",
        "fn f(a): int { try { return 1 } catch e { } }",
        "fn f(): int | nil { print(1) }\nfn g(): nil { }\nfn h(): any { return }\nfn k(): mesh { }",
        "fn f(): int { return fn() { return \"a\" } ? 1 : 2 }",
        "fn f(): int {\n  let g = fn() { return \"a\" }\n  return 1\n}",
        // ?? takes nil away
        "fn f(h?: float, r: float): float { return h ?? r }\nfn g(a?: int) { let b: int = a ?? 1 }",
        // promises
        "fn f(p: promise, q: promise<int>): int { let r: promise<str> = p\n  let s: int = await q\n  return s }",
        // the patterns' names
        "let [a, b]: list<int> = [1, 2]\nlet c: int = a\nlet {x, y}: map = {x: \"a\"}\nlet z: int = x",
        "fn norm({x, y}: vec): float { return math.hypot(x, y) }",
        // a variable called like a type is no type
        "let int = \"a\"\nlet x: int = 5",
        // any callback
        "fn each(l: list, f: fn) { for x in l { f(x) } }\neach([1], fn(x: str) { print(x) })\neach([], print)",
        "fn f(): fn { return f }\nlet g: fn = f\nlet h: fn = print",
        "let f: any = fn() {}\nlet x: int = f",
        "fn f(): float { return 1 }\nfn g(): list<float> { return [1, 2.5] }",
        "let x: float = 1\nx += 1\nx = x * 2 - 1",
        "let s: str = \"a\" + \"b\"\nlet b: bool = 1 < 2\nlet c: bool = !s",
    ];
    for src in cases {
        t.eq(&format!("quiet {:?}", src), warns(src), Vec::new());
    }
    // code that is half typed: the missing expression is no nil, a statement that did not parse
    // may be an assignment, an unfinished function has no return yet
    for src in [
        "let x: int = ",
        "let x: int = (",
        "fn f(a: int) {}\nf(",
        "fn f(a: int, b: int) {}\nf(1, ",
        "fn f(): int {\n  retu",
        "fn f(): int {\n  return (\n}",
        "let v = 5\nv = \"a\" +\nlet x: str = v",
    ] {
        t.eq(&format!("half typed {:?}", src), script::check(src).iter().filter(|d| !d.error && !d.msg.starts_with("Unbekannter Name")).map(|d| d.to_string()).collect::<Vec<_>>(), Vec::new());
    }
    // .. and what is declared elsewhere is told all the same
    t.eq("with an error elsewhere", warns("let x: int = \"a\"\nlet y = ("), strs(&["1:14: x muss int sein, nicht str", "2:10: Fehler: Hier fehlt ein Ausdruck"]));
    // an int annotation is no proof at run time: the int-division warning stays never wrong
    t.eq("int division", warns("fn half(n: int): int { return n / 2 }\nlet a: int = f()\nprint(a / 2)\nfn f() { return 1.5 }"), Vec::new());
    t.check("int division as before", warns("let n: float = 7\nprint(n / 2)").iter().any(|w| w.contains("Ganzzahlige Division")));
    // await in a callback with types is found as before
    t.check("await in a callback", warns("[1].map(fn(x: int): int { return await x })").iter().any(|w| w.contains("await")));
}

// ---------------------------------------------------------------- with a description

fn described(t: &mut T) {
    let cases: &[(&str, &[&str])] = &[
        ("let p: mesh = cube(1)\nprint(p.faces)\nlet v: vec = p", &["3:14: v muss vec sein, nicht mesh"]),
        ("let s: shape = find(\"a\")\nlet t: str = find(\"a\")", &["2:14: t muss str sein, nicht shape | nil"]),
        ("let m: mesh = load(\"a\")", &["1:15: m muss mesh sein, nicht promise<mesh>"]),
        ("let m: mesh = await load(\"a\")\nlet n: int = m.faces\nlet s: str = m.faces", &["3:14: s muss str sein, nicht int"]),
        ("let n: int = area(cube())\nlet s: str = area(cube())", &["2:14: s muss str sein, nicht number"]),
        ("fn f(p: mesh, v?: vec): vec { return p }\nf(1)\nf(cube(), doc)", &["1:38: f soll vec zurückgeben, nicht mesh", "2:3: f: p muss mesh sein, nicht int", "3:11: f: v muss vec sein, nicht shape"]),
        // the annotation is the declaration: members are checked through it
        ("fn f(p: mesh) { print(p.facs) }", &["1:25: mesh hat keine Eigenschaft facs – meinst du faces?"]),
        ("let p: mesh = any()\np = find(\"b\")\np.bevl(1)\nfn any() {}", &["2:5: p muss mesh sein, nicht shape | nil", "3:3: mesh hat keine Methode bevl – meinst du bevel?"]),
        ("fn mk(): mesh { return cube() }\nmk().faces\nmk().facs", &["3:6: mesh hat keine Eigenschaft facs – meinst du faces?"]),
        ("fn f({x, y}: vec): float { return x }\nfn g({x}: vec): str { return x }", &["2:30: g soll str zurückgeben, nicht float"]),
        ("doc.on(\"click\", fn(e: click_event) { e.targt })", &["1:40: click_event hat keine Eigenschaft targt – meinst du target?"]),
        // unknown names of types
        ("let p: mehs = cube()", &["1:8: Unbekannter Typ mehs – meinst du mesh?"]),
        ("let s: string = \"a\"\nlet b: boolean = true\nlet x: list<Vec> = []", &["1:8: Unbekannter Typ string – meinst du str?", "2:8: Unbekannter Typ boolean – meinst du bool?", "3:13: Unbekannter Typ Vec – meinst du vec?"]),
        ("fn f(a: gibtsnicht | nil): quatsch { }", &["1:9: Unbekannter Typ gibtsnicht", "1:28: Unbekannter Typ quatsch"]),
    ];
    for (src, want) in cases {
        t.eq(&format!("described {:?}", src), api_warns(src), strs(want));
        let c = script::compile_api("t.jfs", src, &model());
        t.eq(&format!("compile_api {:?}", src), c.map(|c| c.warnings.iter().map(|d| d.to_string()).collect::<Vec<_>>()).ok(), Some(text(&ls::check(src, &model()))));
    }
    for src in [
        "let s: shape = find(\"a\")\nlet k: shape | nil = s.kids[0]\nlet v: vec = vec(1, 2) * 2 + vec(0, 1)",
        "let n: float = vec(1, 2).x\nlet i: int = area(cube())\nfn f(m: mesh | vec, l: list<shape>) { for s in l { let t: str = s.text } }\nf(cube(), doc.kids)\nf(vec(1, 2), [])",
        "let x: any = cube()\nprint(x.gibtsnicht)\nlet p: promise<mesh> = load(\"a\")\nlet m: mesh = await p",
    ] {
        t.eq(&format!("described, quiet {:?}", src), api_warns(src), Vec::new());
    }
    // HostItems describe no types: an unknown one is a host's
    let items = [HostItem { name: "cube", params: Some("size"), doc: "" }];
    t.eq("no types in HostItems", text(&ls::check("let m: mesh = cube(1)", &CompleteCx { host: &items, load: None })), Vec::new());
}

/// a host whose module has types
struct Files;

impl Host for Files {
    fn call(&mut self, _: &mut Cx, _: &str, _: &[Value]) -> Result<Value, Fail> {
        Err(Fail::Unknown)
    }
    fn load(&mut self, _: &mut Cx, path: &str) -> Result<String, String> {
        if path == "geo.jfs" { Ok(String::from(GEO)) } else { Err(String::from("fehlt")) }
    }
}

const GEO: &str = "/// die Fläche\nfn area(r: float, h?: float): float { return r * (h ?? r) }\nlet name: str = 5\nfn old(a, b = 2) { return a }";

fn modules(t: &mut T) {
    // an imported module's warnings come with its file
    let c = script::compile_api("main.jfs", "let g = import(\"geo.jfs\")\nprint(g.area(2))", &model()).expect("compiles");
    let mut vm = Vm::new(&c.program, Limits::default());
    while let Status::Yielded = vm.run(&mut Files, 1000) {}
    t.eq("module runs", vm.take_output(), String::from("4\n"));
    t.eq("module warnings", vm.take_warnings().iter().map(|w| format!("{}:{}:{}: {}", w.file, w.line, w.col, w.msg)).collect::<Vec<_>>(), strs(&["geo.jfs:3:17: name muss str sein, nicht int"]));
    // its functions are shown with their types
    let load = |p: &str| (p == "geo.jfs").then(|| String::from(GEO));
    let cx = CompleteCx { host: &[], load: Some(&load) };
    let src = "let g = import(\"geo.jfs\")\ng.area(1)\ng.";
    let items: Vec<String> = ls::complete(src, src.len() as u32, &cx).items.into_iter().map(|i| i.detail).collect();
    t.eq("module completion", items, strs(&["fn area(r: float, h?: float): float", "let name: str", "fn old(a, b = 2)"]));
    t.eq("module hover", ls::hover(src, at(src, "area", 0, 0), &cx).map(|h| h.text()), Some(String::from("fn area(r: float, h?: float): float\nFunktion aus geo.jfs\ndie Fläche")));
    t.eq("module signature", ls::signature(src, at(src, "1)", 0, 0), &cx).map(|s| (s.label, s.active)), Some((String::from("fn area(r: float, h?: float): float"), 0)));
}

// ---------------------------------------------------------------- the language services

/// the labels complete() offers at the end of src (or at the byte)
fn offers(src: &str, pos: Option<u32>, cx: &Context) -> Vec<String> {
    ls::complete(src, pos.unwrap_or(src.len() as u32), *cx).items.into_iter().map(|i| i.label).collect()
}

fn completion(t: &mut T) {
    let api = model();
    let acx = Context::new(&api);
    let plain = Context::default();
    let builtin = ["any", "bool", "bytes", "float", "fn", "int", "list", "map", "nil", "number", "promise", "str"];
    let host = ["click_event", "mesh", "shape", "vec"];
    let all: Vec<&str> = host.iter().chain(&builtin).copied().collect();
    for src in ["fn f(a: ", "let x: ", "let x: list<", "let x: int | ", "fn f(a, b?: ", "fn f(a): ", "let [a, b]: ", "fn f() {\n  let x: ", "let f = fn(a: "] {
        t.eq(&format!("types at {:?}", src), offers(src, None, &plain), strs(&builtin));
        t.eq(&format!("types with a description at {:?}", src), offers(src, None, &acx), strs(&all));
    }
    t.eq("let x: li", offers("let x: li", None, &plain), strs(&["list"]));
    t.eq("fn f(p: me", offers("fn f(p: me", None, &acx), strs(&["mesh"]));
    let src = "fn f(a: s, b) { return b }\nprint(1)";
    t.eq("in the middle", offers(src, Some(at(src, "s,", 0, 1)), &acx), strs(&["shape", "str"]));
    let it = ls::complete("let x: me", 9, acx).items;
    t.eq("a type's item", it.first().map(|i| (i.detail.clone(), i.doc.clone())), Some((String::from("Typ"), String::from("Ein Netz."))));
    // no types where none stands
    for src in ["let x = {a: ", "f(a: ", "let x = c ? 1 : ", "let {a: ", "let x: list<int>= ", "let x: list<int> = ", "fn f(a = c ? 1 : "] {
        t.check(&format!("no types at {:?}", src), !offers(src, None, &plain).contains(&String::from("promise")));
    }
    // members through annotated names
    t.eq("p.", offers("fn f(p: mesh) {\n  p.\n}", Some(20), &acx), strs(&["bevel", "faces"]));
    t.eq("p?.", offers("fn f(p?: mesh) { p.", None, &acx), strs(&["bevel", "faces"]));
    t.eq("a union with nil", offers("let p: mesh | nil = any()\np.f", None, &acx), strs(&["faces"]));
    t.eq("after assignments", offers("let p: mesh = any()\np = 5\np = \"a\"\np.", None, &acx), strs(&["bevel", "faces"]));
    t.eq("a list's item", offers("fn f(l: list<shape>) {\n  for s in l { s.t", None, &acx), strs(&["text"]));
    t.eq("an index", offers("let l: list<mesh> = any()\nl[0].", None, &acx), strs(&["bevel", "faces"]));
    t.eq("a result", offers("fn mk(a): mesh { return any() }\nmk(1).", None, &acx), strs(&["bevel", "faces"]));
    t.eq("a let of a result", offers("fn mk(a): mesh { return any() }\nlet m = mk(1)\nm.", None, &acx), strs(&["bevel", "faces"]));
    t.eq("a fn literal", offers("let mk = fn(): list<vec> { return [] }\nmk()[0].l", None, &acx), strs(&["length"]));
    t.eq("a pattern's name", offers("fn f({target}: click_event) { target.t", None, &acx), strs(&["text"]));
    t.eq("a broken let", offers("let m: mesh = ]\nm.", None, &acx), strs(&["bevel", "faces"]));
    // the library's methods, with and without a description
    for cx in [&plain, &acx] {
        t.eq("s: str", offers("fn f(s: str) { s.up", None, cx), strs(&["upper"]));
        t.check("s: str has no push", !offers("fn f(s: str) { s.", None, cx).contains(&String::from("push")));
        t.eq("l: list<int>", offers("fn f(l: list<int>) { l.pu", None, cx), strs(&["push"]));
        t.eq("m: map", offers("let m: map = any()\nm.ke", None, cx), strs(&["keys"]));
        t.eq("b: bytes", offers("fn f(b?: bytes) { b.he", None, cx), strs(&["hex"]));
        t.eq("a str result", offers("fn f(): str { return \"\" }\nf().spl", None, cx), strs(&["split"]));
        t.eq("a list's item", offers("let l: list<str> = []\nfor x in l { x.spl", None, cx), strs(&["split"]));
    }
    // any and no type: every method, as before
    t.check("any", offers("fn f(a: any) { a.", None, &plain).contains(&String::from("push")) && offers("fn f(a: any) { a.", None, &plain).contains(&String::from("upper")));
    // the details show the types
    let src = "let total: float = 0\nfn area(r: float, h?: float, scale: float = 1): float { return r }\n";
    let d = |label: &str| ls::complete(src, src.len() as u32, plain).items.into_iter().find(|i| i.label == label).map(|i| i.detail);
    t.eq("detail of a let", d("total"), Some(String::from("let total: float")));
    t.eq("detail of a fn", d("area"), Some(String::from("fn area(r: float, h?: float, scale: float = 1): float")));
    // named arguments with their types
    let src = "fn area(r: float, h?: float) {}\narea(1, ";
    let it = ls::complete(src, src.len() as u32, plain).items;
    let src = "fn f(h?: float = 1) { return h }\nf(";
    t.eq("a default and ?", ls::signature(src, src.len() as u32, plain).map(|s| s.label), Some(String::from("f(h?: float = 1)")));
    t.eq("a parameter to name", it.first().map(|i| (i.label.clone(), i.detail.clone())), Some((String::from("h:"), String::from("h?: float"))));
}

fn hovers(t: &mut T) {
    let api = model();
    let acx = Context::new(&api);
    let plain = Context::default();
    let hover = |src: &str, needle: &str, k: usize, cx: &Context| ls::hover(src, at(src, needle, k, 0), *cx).map(|h| h.text());
    let src = "/// Fläche\nfn area(r: float, {a, b}: map, h?: float, scale: float = 1): float { return r + h }\nlet f: fn = area\nlet g = fn(x: int): str { return \"\" }\narea(1, {}, 2)\ng(1)\nlet n: int | nil = 1";
    for cx in [&plain, &acx] {
        t.eq("hover fn", hover(src, "area", 0, cx), Some(String::from("fn area(r: float, {a, b}: map, h?: float, scale: float = 1): float\nFunktion\nFläche")));
        t.eq("hover param", hover(src, "r + h", 0, cx), Some(String::from("r: float\nParameter von area")));
        t.eq("hover optional", hover(src, "h }", 0, cx), Some(String::from("h?: float\nParameter von area")));
        t.eq("hover let fn", hover(src, "g(1)", 0, cx), Some(String::from("let g = fn(x: int): str\nglobale Variable")));
        t.eq("hover let", hover(src, "n: int", 0, cx), Some(String::from("let n: int | nil\nglobale Variable")));
        t.eq("hover fn type", hover(src, "f: fn", 0, cx), Some(String::from("let f: fn\nglobale Variable")));
        t.eq("hover a type", hover(src, "float", 0, cx), Some(String::from("float\nTyp")));
        t.eq("hover nil", hover(src, "nil", 0, cx), Some(String::from("nil\nTyp")));
        t.eq("signature", ls::signature(src, at(src, "1, {}", 0, 0), *cx).map(|s| (s.label, s.active)), Some((String::from("area(r: float, {a, b}: map, h?: float, scale: float = 1): float"), 0)));
        t.eq("signature, third", ls::signature(src, at(src, "2)", 0, 0), *cx).map(|s| s.label[s.params[s.active].0 as usize..s.params[s.active].1 as usize].to_string()), Some(String::from("h?: float")));
        t.eq("signature let fn", ls::signature(src, at(src, "g(1)", 0, 2), *cx).map(|s| s.label), Some(String::from("g(x: int): str")));
    }
    let src = "fn f(p: mesh, v: vec, q: quatsch) { return p }\nlet m = f(1)\nfn g({x}: vec) { return x }";
    t.eq("hover a host's type", hover(src, "mesh", 0, &acx), Some(String::from("mesh\nTyp\nEin Netz.")));
    t.eq("hover a value type", hover(src, "vec", 0, &acx), Some(String::from("vec\nWerttyp\nEin Vektor.")));
    t.eq("hover an unknown type", hover(src, "quatsch", 0, &acx), None);
    t.eq("hover a type nobody described", hover(src, "quatsch", 0, &plain), Some(String::from("quatsch\nTyp")));
    t.eq("hover a pattern's name", hover(src, "x }", 0, &acx), Some(String::from("x: float\nParameter von g")));
    // the members of an annotated name
    let src = "fn f(s: str, p: mesh) { s.split(\",\")\n  p.bevel(1) }";
    t.eq("hover a method", hover(src, "split", 0, &plain).is_some_and(|h| h.starts_with("s.split(sep, n)\n")), true);
    t.eq("signature of a method", ls::signature(src, at(src, "1)", 0, 0), acx).map(|s| s.label), Some(String::from("mesh.bevel(width: float, segments: int = 1): mesh")));
}

/// type words are no names of variables
fn names(t: &mut T) {
    let src = "let mesh: mesh = nil\nfn int(a: int, b: mesh): int { return mesh }\nprint(mesh, int(1, 2))";
    let cx = CompleteCx::default();
    let lines = |v: Vec<script::Span>| v.iter().map(|s| (s.line, s.col)).collect::<Vec<_>>();
    t.eq("references", lines(ls::references(src, at(src, "mesh", 0, 0))), vec![(1, 5), (2, 39), (3, 7)]);
    t.eq("references of a type", ls::references(src, at(src, "mesh", 1, 1)).len(), 0);
    t.eq("definition of a type", ls::definition(src, at(src, "b: mesh", 0, 4), &cx), None);
    let e = ls::rename(src, at(src, "mesh", 0, 0), "m").map(|e| ls::apply(src, &e));
    t.eq("rename", e.as_deref(), Ok("let m: mesh = nil\nfn int(a: int, b: mesh): int { return m }\nprint(m, int(1, 2))"));
    t.check("rename of a type", ls::rename(src, at(src, "mesh", 1, 1), "m").is_err());
    let e = ls::rename(src, at(src, "a: int", 0, 0), "wert").map(|e| ls::apply(src, &e));
    t.eq("rename a parameter", e.as_deref(), Ok("let mesh: mesh = nil\nfn int(wert: int, b: mesh): int { return mesh }\nprint(mesh, int(1, 2))"));
    // the symbols, the outline, the folds are those of the script without its types
    let src = "/// doc\nfn area(r: float,\n  h?: float): float {\n  fn inner(a: int): int {\n    return a\n  }\n  return inner(r)\n}\nlet [a, b]: list<int> = [\n  1,\n  2\n]\nlet x: int = 5";
    let plain = blank(src);
    let shape = |s: &str| {
        let i = ls::index(s);
        let sy: Vec<String> = i.symbols.iter().map(|x| format!("{} {:?} {}:{} {:?}", x.name, x.kind, x.span.line, x.span.col, x.parent)).collect();
        let us: Vec<String> = i.uses.iter().map(|u| format!("{:?} {}:{}", u.sym, u.span.line, u.span.col)).collect();
        fn outline(v: &[ls::DocSymbol]) -> String {
            v.iter().map(|d| format!("{} {:?} {} [{}]", d.name, d.kind, d.range.line, outline(&d.children))).collect::<Vec<_>>().join(", ")
        }
        (sy, us, outline(&ls::symbols(s)), ls::folding(s), script::outline(s))
    };
    t.eq("symbols, outline and folds", shape(src), shape(&plain));
    t.eq("the outline's details", ls::symbols(src).into_iter().map(|d| d.detail).collect::<Vec<_>>(), strs(&["fn area(r: float, h?: float): float", "let a", "let b", "let x: int"]));
}

fn tokens(t: &mut T) {
    let kinds = |src: &str| script::tokens(src).into_iter().filter(|x| x.2 != TokKind::Space).map(|(s, l, k)| format!("{}{}", &src[s as usize..(s + l) as usize], match k { TokKind::Type => ":T", TokKind::Error => ":E", _ => "" })).collect::<Vec<_>>().join(" ");
    t.eq("type words", kinds("let int: int = int"), String::from("let int : int:T = int"));
    t.eq("nil, fn, |", kinds("fn f(a?: fn | nil): list<str> {}"), String::from("fn f ( a ? : fn:T | nil:T ) : list:T < str:T > { }"));
    t.eq(">=", kinds("let x: list<int>= []"), String::from("let x : list:T < int:T > = [ ]"));
    t.eq("a | elsewhere", kinds("let x: int = a | b"), String::from("let x : int:T = a |:E b"));
    t.eq("without types", kinds("x = a | b\nf(a: int)\nlet {a: int} = {b: int}"), String::from("x = a |:E b \n f ( a : int ) \n let { a : int } = { b : int }"));
    t.eq("half typed", kinds("fn f(a: li, b: \nlet y: st = )"), String::from("fn f ( a : li:T , b : \n let y : st:T = )"));
    t.eq("classes", (TokKind::Type.class(), TokKind::Pipe.class()), (script::TokClass::Type, script::TokClass::Op));
    // every byte is in one token
    let src = "fn f(a: list<list<int>>= [], b?: Größe | nil): nil { return \"${a}\" }";
    let mut at = 0;
    t.check("every byte", script::tokens(src).iter().all(|x| { let ok = x.0 == at; at += x.1; ok }) && at as usize == src.len());
}

fn formatter(t: &mut T) {
    let cases: &[(&str, &str)] = &[
        ("let x:int=5", "let x: int = 5"),
        ("let x :list < int >= []", "let x: list<int> = []"),
        ("let x:list<list<int>>=[ ]", "let x: list<list<int>> = []"),
        ("let x:int|nil=nil", "let x: int | nil = nil"),
        ("let x :int", "let x: int"),
        ("let [a,b]:list<int>=p", "let [a, b]: list<int> = p"),
        ("fn f( a:int , b ? :str,c:int=1 ) :float{return a}", "fn f(a: int, b?: str, c: int = 1): float {\n  return a\n}"),
        ("fn f(a?:int=1,b?=2,c = d?1:2){}", "fn f(a?: int = 1, b? = 2, c = d ? 1 : 2) {}"),
        ("fn f({x,y}:vec , q?):list<A|B>|nil{}", "fn f({x, y}: vec, q?): list<A | B> | nil {}"),
        ("let f=fn(a:fn,b:nil):fn{return a}", "let f = fn(a: fn, b: nil): fn {\n  return a\n}"),
        ("x=c?fn(a:int):int{return c?a:1}:b", "x = c ? fn(a: int): int {\n  return c ? a : 1\n} : b"),
        ("fn f(a = c?1:2,b:int=c?1:2){}", "fn f(a = c ? 1 : 2, b: int = c ? 1 : 2) {}"),
        ("let m={f:fn(a?:int){},b:2}", "let m = {f: fn(a?: int) {}, b: 2}"),
        // line breaks and comments stay
        ("let x // was\n:int// das\n=5", "let x // was\n  : int // das\n  = 5"),
        ("fn f(\na:int, // eins\nb?:str /* zwei */\n):int{\nreturn a\n}", "fn f(\n  a: int, // eins\n  b?: str /* zwei */\n): int {\n  return a\n}"),
        ("let x:/* t */int=5", "let x: /* t */ int = 5"),
        ("let x:\n    int = 5", "let x:\n  int = 5"),
        ("let s = \"${fn(a:int):int{return a}}\"", "let s = \"${fn(a: int): int { return a }}\""),
    ];
    for (src, want) in cases {
        let f = script::fmt::format(src);
        t.eq(&format!("format {:?}", src), f.as_deref(), Ok(*want));
        if let Ok(f) = f {
            t.eq(&format!("format twice {:?}", src), script::fmt::format(&f).as_deref(), Ok(f.as_str()));
            t.check(&format!("format keeps {:?}", src), sx(&f) == sx(src));
        }
    }
}

// ---------------------------------------------------------------- (S7b) what conditions tell

/// where a condition makes a clash certain
fn conditions(t: &mut T) {
    let cases: &[(&str, &[&str])] = &[
        // nil, on either side
        ("fn g(n: int) {}\nfn f(x?: int) {\n  if x == nil { g(x) }\n}", &["3:19: g: n muss int sein, nicht nil"]),
        ("fn f(x: int | nil) { if nil == x { let n: int = x } }", &["1:49: n muss int sein, nicht nil"]),
        ("fn f(x?: int) { if x != nil { let s: str = x } else { let n: int = x } }", &["1:44: s muss str sein, nicht int", "1:68: n muss int sein, nicht nil"]),
        // a variable alone: nil and false are falsy
        ("fn f(x?: int) { if x { let s: str = x } else { let n: int = x } }", &["1:37: s muss str sein, nicht int", "1:61: n muss int sein, nicht nil"]),
        ("fn f(x: int | bool | nil) { if !x { let n: int = x } }", &["1:50: n muss int sein, nicht bool | nil"]),
        // type(x), also of a variable without a type, number, float, list<T>
        ("fn f(x: int | str) { if type(x) == \"int\" { let s: str = x } else { let n: int = x } }", &["1:57: s muss str sein, nicht int", "1:81: n muss int sein, nicht str"]),
        ("fn f(x: int | str) { if \"int\" != type(x) { let n: int = x } }", &["1:57: n muss int sein, nicht str"]),
        ("fn f(x) { if type(x) == \"str\" { let n: int = x } }", &["1:46: n muss int sein, nicht str"]),
        ("fn f(x) { if x == nil { let n: int = x }\n  if !x { let m: int = x } }", &["1:38: n muss int sein, nicht nil", "2:24: m muss int sein, nicht nil | bool"]),
        ("fn f(x: number) { if type(x) == \"int\" { } else { let n: int = x } }", &["1:63: n muss int sein, nicht float"]),
        ("fn f(x: float | str) { if type(x) == \"int\" { let s: str = x } }", &["1:59: s muss str sein, nicht int"]),
        ("fn f(x: list<int> | str) { if type(x) == \"list\" { let l: list<str> = x } }", &["1:70: l muss list<str> sein, nicht list<int>"]),
        // && || ! and parentheses
        ("fn f(x?: int, y?: int) { if x != nil && y != nil { let a: str = x\n  let b: str = y } }", &["1:65: a muss str sein, nicht int", "2:16: b muss str sein, nicht int"]),
        ("fn f(x?: int, y?: int) { if !(x == nil || (y) == nil) { let a: str = x\n  let b: str = y } }", &["1:70: a muss str sein, nicht int", "2:16: b muss str sein, nicht int"]),
        ("fn g(n: int) {}\nfn f(x?: int) { return x == nil && g(x) }", &["2:38: g: n muss int sein, nicht nil"]),
        ("fn g(n: int) {}\nfn f(x?: int) { return x || g(x) }", &["2:31: g: n muss int sein, nicht nil"]),
        // a conditional, while, else if, what a comprehension guards
        ("fn f(x?: int): int { return x == nil ? x : 1 }", &["1:40: f soll int zurückgeben, nicht nil"]),
        ("fn f(x?: list<int>) { while x != nil {\n  let s: str = x\n  x = nil } }", &["2:16: s muss str sein, nicht list<int>"]),
        ("fn f(x: int | str | bool) { if type(x) == \"int\" { } else if type(x) == \"str\" { let n: int = x } else { let s: str = x } }", &["1:93: n muss int sein, nicht str", "1:117: s muss str sein, nicht bool"]),
        ("fn f(l: list<int | str>): list<str> { return [x for x in l if type(x) == \"int\"] }", &["1:47: f(..)[0] muss str sein, nicht int"]),
        // after an if whose branch leaves
        ("fn f(x: int | str) {\n  if type(x) == \"int\" { return }\n  let n: int = x\n}", &["3:16: n muss int sein, nicht str"]),
        ("fn f(x?: int) {\n  if x { return 1 }\n  let n: int = x\n}", &["3:16: n muss int sein, nicht nil"]),
        ("fn f(x?: int) {\n  if x == nil { } else { throw 1 }\n  let n: int = x\n}", &["3:16: n muss int sein, nicht nil"]),
        ("fn f(x: int | str, y: int | str) {\n  if type(x) == \"int\" { throw 1 } else if type(y) == \"int\" { return }\n  let n: int = x\n  let m: int = y\n}", &["3:16: n muss int sein, nicht str", "4:16: m muss int sein, nicht str"]),
        ("fn f(l: list<int | str>) {\n  for x in l {\n    if type(x) == \"int\" { continue }\n    let n: int = x\n  }\n  for x in l { if type(x) == \"str\" { break }\n    let s: str = x }\n}", &["4:18: n muss int sein, nicht str", "7:18: s muss str sein, nicht int"]),
        // up to the next assignment, in a loop that assigns it after it
        ("fn f(x?: int) {\n  if x == nil {\n    let a: int = x\n    x = 1\n    let b: int = x\n  }\n}", &["3:18: a muss int sein, nicht nil"]),
        ("fn f(x?: int) {\n  for i in 0..3 {\n    if x == nil {\n      let a: int = x\n      x = i\n    }\n  }\n}", &["4:20: a muss int sein, nicht nil"]),
        // a function inside when nothing assigns it, a top-level let, a try
        ("fn f(x: int | str) { if type(x) == \"int\" { return fn() { let s: str = x } } }", &["1:71: s muss str sein, nicht int"]),
        ("let x: int | str = \"a\"\nif type(x) == \"str\" { let n: int = x }\nfn f() { if type(x) == \"str\" { let m: int = x } }", &["2:36: n muss int sein, nicht str", "3:45: m muss int sein, nicht str"]),
        ("fn f(x?: int) {\n  if x == nil {\n    try { let a: int = x } catch e { let b: int = x }\n  }\n}", &["3:24: a muss int sein, nicht nil", "3:51: b muss int sein, nicht nil"]),
        // what the names get that come from it, a member of what is left
        ("fn f(x: int | str) {\n  if type(x) == \"int\" {\n    let y = x + 1\n    let s: str = y\n  }\n}", &["4:18: s muss str sein, nicht int"]),
        ("fn f(x?: str) { if x != nil { let n: int = x.upper() } }", &["1:44: n muss int sein, nicht str"]),
        // .. and the results of the library go through conditions too
        ("let i: int = 0\nlet k = \"abc\".find(\"b\")\nif k != nil { let s: str = k }", &["3:28: s muss str sein, nicht int"]),
    ];
    for (src, want) in cases {
        t.eq(&format!("condition {:?}", src), warns(src), strs(want));
        t.eq(&format!("ls::check {:?}", src), text(&ls::check(src, &CompleteCx::default())), text(&script::check(src)));
    }
    // a host's type, and a member it does not have
    let cases: &[(&str, &[&str])] = &[
        ("fn f(x: mesh | vec) { if type(x) == \"mesh\" { let v: vec = x } else { let m: mesh = x } }", &["1:59: v muss vec sein, nicht mesh", "1:84: m muss mesh sein, nicht vec"]),
        ("let s: shape | nil = find(\"a\")\nif s == nil { let k: shape = s } else { s.txt }", &["2:30: k muss shape sein, nicht nil", "2:43: shape hat keine Eigenschaft txt – meinst du text?"]),
        ("fn f(x) { if type(x) == \"mesh\" { x.facs } }\nlet i: int = 1", &["1:36: mesh hat keine Eigenschaft facs – meinst du faces?"]),
    ];
    for (src, want) in cases {
        t.eq(&format!("described condition {:?}", src), api_warns(src), strs(want));
        let c = script::compile_api("t.jfs", src, &model());
        t.eq(&format!("compile_api {:?}", src), c.map(|c| c.warnings.iter().map(|d| d.to_string()).collect::<Vec<_>>()).ok(), Some(text(&ls::check(src, &model()))));
    }
}

/// what conditions must not make a warning of
fn conditions_quiet(t: &mut T) {
    let cases: &[&str] = &[
        // a T | nil for a T, with a condition and without
        "fn g(n: int) {}\nfn f(x?: int) { g(x)\n  if x != nil { g(x) }\n  g(x) }",
        "fn f(s: str | nil): int { return s.len() }",
        // nothing can pass: not known
        "fn f(x: int) { if x == nil { let s: str = x }\n  if !x { let s: str = x }\n  if type(x) == \"str\" { let l: list<int> = x } }",
        "fn f(x?: int) { if x != nil && x == nil { let s: str = x } }",
        "fn f(x?: int) { if x == nil { if x != nil { let s: str = x } } }",
        "fn f(x: str) { if type(x) == \"integer\" { let n: int = x } }\nfn g(x) { if type(x) == \"integer\" { let n: int = x } }",
        // a float may be an int at run time
        "fn f(x: float) { if type(x) == \"int\" { let n: int = x } else { let y: float = x }\n  if type(x) != \"float\" { let n: int = x } }",
        // a type nobody described may be anything
        "fn f(x: ding | nil) { if type(x) == \"int\" { let n: int = x }\n  if x { let s: str = x } }",
        // type is the script's own
        "fn type(x) { return \"int\" }\nfn f(x: int | str) { if type(x) == \"int\" { let s: str = x } }",
        "fn f(x: int | str, type: fn) { if type(x) == \"int\" { let s: str = x } }",
        "fn f(x: int | str, y: int | str) { let t = \"int\"\n  if type(x) == t { let s: str = x }\n  if type(x) == type(y) { let s: str = x } }",
        // what a false && or a true || tells: nothing
        "fn f(x?: int, y?: int) { if x == nil && y == nil { return }\n  let a: str | nil = x\n  if x != nil || y != nil { let b: str | nil = x } }",
        // after an assignment, also an operator's and a pattern's
        "fn f(x?: int) { if x == nil { x = 5\n  let n: int = x } }",
        "fn f(x: int | str) { if type(x) == \"int\" { x += \"a\"\n  let s: str = x } }",
        "fn f(x?: int, y?: int) { if x == nil { [y, x] = [x, 5]\n  let n: int = x } }",
        "fn f(x?: int, m: map) { if x == nil { [x, m[x]] = [5, 6] } }",
        // a loop that assigns it, before it and after it
        "fn f(x?: int) { if x == nil {\n  while x != 3 { let n: int = x ?? 0\n    g(x)\n    x = 3 }\n  g(x) } }\nfn g(n: int) {}",
        "fn f(x?: int) { if x == nil {\n  for i in 0..3 { for j in 0..3 { g(x) }\n    x = i } } }\nfn g(n: int) {}",
        // a branch that assigns it, one that does not leave
        "fn f(x?: int) { if x == nil { x = 1 }\n  let n: int = x }",
        "fn f(x?: int) { if x != nil { return } else { x = 1 }\n  let n: int = x }",
        "fn f(x?: int) { if x != nil { g(x) }\n  let n: int = x }\nfn g(n: int) {}",
        "fn f(x?: int, c: bool) { if x == nil { if c { return } }\n  let s: str | nil = x }",
        // another function writes it, or another call of the same one
        "let x: int | nil = nil\nfn set() { x = 5 }\nif x == nil { set()\n  let n: int = x }",
        "fn f() { let x: int | nil = nil\n  let set = fn() { x = 5 }\n  if x == nil { set()\n    let n: int = x } }",
        "let x: int | nil = nil\nfn f(a: bool) { if x == nil { if a { f(false) }\n  let n: int = x\n  x = 5 } }",
        "fn f() { let x: int | nil = nil\n  let g = fn() { if x == nil { later()\n    let n: int = x } }\n  x = 5 }\nfn later() {}",
        // a function inside a branch runs later
        "fn f(x?: int) { let g = nil\n  if x == nil { g = fn() { let n: int = x } }\n  x = 5\n  g() }",
        // a fn declared around it may have run before
        "fn f(x: int | str) { g()\n  if type(x) == \"int\" { return }\n  fn g() { let n: int = x } }",
        // a top-level let before it ran
        "if x == nil { late(fn() { let n: int = x }) }\nlet x: int | nil = 5\nfn late(f: fn) {}",
        "fn f() { if x == nil { await 1\n  let n: int = x } }\nlet x: int | nil = 5",
        // the rest of a try block is not its catch
        "fn f(x?: int) { try { if x == nil { throw 1 }\n  x.foo } catch e { let s: str | nil = x } }",
        // the names of an inner declaration
        "fn f(x?: int) { if x == nil { let x = 5\n  let n: int = x } }",
        // an operand may be anything
        "fn f(x?: int) { let n: int = x ?? 1\n  let b: bool = x == nil\n  let m: int = x == nil ? 1 : x }",
    ];
    for src in cases {
        let w: Vec<String> = warns(src).into_iter().filter(|w| !w.contains("wird benutzt, bevor")).collect();
        t.eq(&format!("condition, quiet {:?}", src), w, Vec::new());
    }
    // a statement that did not parse may be an assignment
    let src = "fn f(x?: int) { if x == nil {\n  x = 5 +\n  ]\n  let n: int = x } }";
    t.eq("condition with a syntax error", script::check(src).iter().filter(|d| !d.error).count(), 0);
    // without any annotation nothing of this
    t.eq("condition without annotations", text(&ls::check("fn f(x) { if type(x) == \"mesh\" { x.facs } }", &model())), Vec::new());
}

/// scripts that run through with the values named: no warning may say a value cannot be one
fn run_through(t: &mut T) {
    // each want_T throws when its value is no T, and a T | nil that is one of them is no clash
    let pre = "fn want_int(n: int) { assert_eq(type(n), \"int\") }\nfn want_str(s: str) { assert_eq(type(s), \"str\") }\nfn want_nil(v: nil) { assert_eq(v, nil) }\n";
    let cases: &[&str] = &[
        // the value changes in the loop the condition is around
        "fn f(x?: int) {\n  if x == nil {\n    for i in 0..2 {\n      if i == 1 { want_int(x) }\n      x = 7\n    }\n    want_int(x)\n  }\n}\nf()",
        "fn f(x: int | str) {\n  while type(x) == \"int\" {\n    want_int(x)\n    x = \"a\"\n    want_str(x)\n  }\n  want_str(x)\n}\nf(1)",
        "fn f(x?: int) {\n  let n = 0\n  while n < 2 {\n    n += 1\n    if x != nil { want_int(x)\n      x = nil\n      want_nil(x)\n      continue }\n    want_nil(x)\n  }\n}\nf(3)",
        // closures: one that writes, one that runs later, one that runs earlier
        "fn f() {\n  let x: int | nil = nil\n  let set = fn() { x = 5 }\n  if x == nil {\n    set()\n    want_int(x)\n  }\n}\nf()",
        "let later = []\nfn f(x?: int) {\n  if x == nil { later.push(fn() { want_int(x) }) }\n  x = 5\n}\nf()\nlater[0]()",
        "fn f(x: int | str) {\n  g()\n  if type(x) == \"int\" { return }\n  fn g() { want_int(x) }\n}\nf(1)",
        "let x: int | nil = nil\nfn f(deep: bool) {\n  if x == nil {\n    if deep { f(false) }\n    if deep { want_int(x) }\n    x = 1\n  }\n}\nf(true)",
        // try and catch
        "fn f(x?: int) {\n  if x == nil {\n    try { x = 5\n      throw 1 } catch e { want_int(x)\n      want_int(e) }\n    want_int(x)\n  }\n}\nf()",
        "fn f(x: int | str) {\n  try { if type(x) == \"int\" { throw 1 }\n    want_str(x) } catch e { want_int(x) }\n}\nf(1)\nf(\"a\")",
        // a fn called before the let of what it reads
        "early()\nfn early() { if x == nil { want_nil(x) } }\nlet x: int | nil = 5\nif x != nil { want_int(x) }",
        // lists that others change: what is in them now counts
        "let xs = list.range(0)\nxs.push(\"a\")\nfor x in xs { want_str(x) }\nwant_str(xs[0])",
        "let xs = \"a,b\".split(\",\")\nlet ys = xs\nys[0] = 5\nwant_int(xs[0])\nwant_int(ys[0])",
        "fn fill(l: list) { l.push(1) }\nlet xs = \"a\".split(\",\")\nfill(xs)\nwant_int(xs.pop())",
        "let xs = [i for i in 0..2]\nlet all = [xs]\nall[0].push(\"a\")\nwant_str(xs[2])",
        "let xs = [[i] for i in 0..2]\nxs[0].push(\"a\")\nwant_str(xs[0][1])\nfor l in xs.slice(0, 1) { want_str(l.pop()) }",
        "let xs = [3, 1].slice(0).sort()\nxs.reverse().push(\"a\")\nwant_str(xs[2])",
        "let xs = list.range(2)\nxs.sort()[0] = \"a\"\nwant_str(xs[0])",
        "let xs = list.range(2)\nlet ys = xs.sort()\nys.push(\"a\")\nwant_str(xs[2])",
        "let xs = list.range(2)\nfn change() { xs.insert(0, \"a\") }\nchange()\nwant_str(xs[0])",
        // an item that is not there, its default
        "let [a, b] = \"x\".split(\",\")\nwant_str(a)\nwant_nil(b)",
        "let [a, b = 5] = \"x\".split(\",\")\nwant_int(b)\nfor [c, d = 5] in [l for l in [[1]]] { want_int(d) }",
        // a map's own fn comes before the method of that name
        "let m: map = {keys: fn() { return 5 }, len: fn() { return \"a\" }}\nwant_int(m.keys())\nwant_str(m.len())",
        // an int stays an int
        "fn f(x: float) { want_int(math.floor(x))\n  want_int(math.abs(x))\n  want_int(math.max(x, x))\n  want_int(math.clamp(x, 0, 9)) }\nf(5)",
        // a fn under the name of a module of the library
        "let math: map = {sqrt: fn(x) { return \"a\" }}\nwant_str(math.sqrt(4))",
        "fn len(x) { return \"a\" }\nwant_str(len(1))",
    ];
    for src in cases {
        let full = format!("{}{}", pre, src);
        let w: Vec<String> = warns(&full).into_iter().filter(|w| !w.contains("wird benutzt, bevor")).collect();
        t.eq(&format!("runs through {:?}", src), w, Vec::new());
        t.eq(&format!("result of {:?}", src), run_of(&full), String::new());
    }
}

/// "" when the script ends normally, else its error
fn run_of(src: &str) -> String {
    let p = match script::compile(src) {
        Ok(p) => p,
        Err(d) => return text(&d).join("; "),
    };
    let mut vm = Vm::new(&p, Limits::default());
    loop {
        match vm.run(&mut Quiet, 1 << 20) {
            Status::Yielded | Status::Paused(_) => {}
            Status::Done(_) => return String::new(),
            Status::Error(e) => return e.to_string(),
        }
    }
}

fn conditions_in_the_services(t: &mut T) {
    let api = model();
    let acx = Context::new(&api);
    let plain = Context::default();
    for cx in [&plain, &acx] {
        let src = "fn f(x: str | list<int>) {\n  if type(x) == \"str\" {\n    x.\n  } else {\n    x.\n  }\n  x.\n}";
        let o = |k: usize| offers(src, Some(at(src, "x.", k, 2)), cx);
        t.check("x. of a str", o(0).contains(&String::from("upper")) && !o(0).contains(&String::from("push")));
        t.check("x. of a list", o(1).contains(&String::from("push")) && !o(1).contains(&String::from("upper")));
        t.eq("x. of both", o(2), Vec::new());
        let src = "fn f(x?: int, y) {\n  if x != nil && type(y) == \"str\" { x + y }\n  if x == nil { x }\n  return x + y\n}\nlet i = [1].index(5)\nif i != nil { i }";
        let h = |needle: &str, k: usize, off: usize| ls::hover(src, at(src, needle, k, off), *cx).map(|h| h.text());
        t.eq("hover after != nil", h("x + y", 0, 0), Some(String::from("x: int\nParameter von f")));
        t.eq("hover of a name without a type", h("x + y", 0, 4), Some(String::from("y: str\nParameter von f")));
        t.eq("hover after == nil", h("{ x }", 0, 2), Some(String::from("x: nil\nParameter von f")));
        t.eq("hover elsewhere", h("x + y", 1, 0), Some(String::from("x?: int\nParameter von f")));
        t.eq("hover on the declaration", h("x?: int", 0, 0), Some(String::from("x?: int\nParameter von f")));
        t.eq("hover of a let", h("{ i }", 0, 2), Some(String::from("let i: int\nglobale Variable")));
        t.eq("hover of a let elsewhere", h("i = [1]", 0, 0), Some(String::from("let i: int | nil\nglobale Variable")));
    }
    // signature help picks the form by what the arguments are here
    let api = Api::new("m").func("put(s: str, w: int): str", "").func("put(n: int, h: float): int", "");
    let src = "fn f(x: int | str) {\n  if type(x) == \"int\" { put(x, 1) } else { put(x, 1) }\n}";
    let form = |k: usize| ls::signature(src, at(src, "x, 1", k, 3), &api).map(|s| s.form);
    t.eq("forms after a condition", (form(0), form(1)), (Some(1), Some(0)));
    // a number or an int | nil may go to either form at run time: the result is not known
    let quiet = "fn g(x: int | nil, y: number) {\n  let a: bool = put(x, 1)\n  let b: bool = put(math.abs(y), 1)\n  let c: bool = put(\"a\".find(\"a\"), 1)\n}";
    let two = Api::new("m").func("put(n: int, h: float): int", "").func("put(n: number | nil, h: float): str", "");
    t.eq("forms of a union", text(&ls::check(quiet, &two)), Vec::new());
    t.eq("the form's result", text(&ls::check(&src.replace("put(x, 1) }", "let r: bool = put(x, 1) }"), &api)), strs(&["2:39: Warnung: r muss bool sein, nicht int", "2:72: Warnung: r muss bool sein, nicht str"]));
}

// ---------------------------------------------------------------- (S7b) the results of the library

/// every entry of lsdoc.rs with arguments of several kinds: the object of a method ("" a function)
/// and the arguments
const CALLS: &[(&str, &[(&str, &str)])] = &[
    ("print", &[("", ""), ("", "1, \"a\"")]),
    ("len", &[("", "\"ab\""), ("", "[]"), ("", "{a: 1}"), ("", "bytes(\"ab\")")]),
    ("type", &[("", "1"), ("", "nil"), ("", "print")]),
    ("str", &[("", "1"), ("", "nil"), ("", "\"a\""), ("", "[1.5]")]),
    ("int", &[("", "2.9"), ("", "\"42\""), ("", "true"), ("", "7")]),
    ("float", &[("", "1"), ("", "\"1.5\""), ("", "2.5")]),
    ("bytes", &[("", ""), ("", "\"ä\""), ("", "[1, 2]"), ("", "1, 2"), ("", "bytes(1)")]),
    ("import", &[("", "\"m.jfs\"")]),
    ("assert", &[("", "true"), ("", "1, \"x\"")]),
    ("assert_eq", &[("", "1, 1"), ("", "[1], [1], \"m\"")]),
    ("str.len", &[("\"ab\"", ""), ("\"\"", "")]),
    ("str.slice", &[("\"abc\"", "1"), ("\"abc\"", "0, 3"), ("\"abc\"", "5")]),
    ("str.split", &[("\"a,b\"", "\",\""), ("\"a b\"", ""), ("\"\"", "\",\""), ("\"a,b,c\"", "\",\", 2")]),
    ("str.join", &[("\",\"", "[1, \"a\"]"), ("\",\"", "[]")]),
    ("str.trim", &[("\" a \"", ""), ("\"a\"", "\"a\"")]),
    ("str.trim_start", &[("\" a \"", ""), ("\"a\"", "\"a\"")]),
    ("str.trim_end", &[("\" a \"", ""), ("\"a\"", "\"a\"")]),
    ("str.find", &[("\"abc\"", "\"b\""), ("\"abc\"", "\"x\""), ("\"abcb\"", "\"b\", 2")]),
    ("str.find_last", &[("\"abcb\"", "\"b\""), ("\"abc\"", "\"x\"")]),
    ("str.contains", &[("\"abc\"", "\"b\""), ("\"abc\"", "\"x\"")]),
    ("str.starts_with", &[("\"abc\"", "\"a\""), ("\"abc\"", "\"x\"")]),
    ("str.ends_with", &[("\"abc\"", "\"c\""), ("\"abc\"", "\"x\"")]),
    ("str.count", &[("\"aba\"", "\"a\""), ("\"abc\"", "\"x\"")]),
    ("str.replace", &[("\"aba\"", "\"a\", \"c\""), ("\"aba\"", "\"x\", \"c\""), ("\"aba\"", "\"a\", \"c\", 1")]),
    ("str.upper", &[("\"aß\"", ""), ("\"\"", "")]),
    ("str.lower", &[("\"AB\"", ""), ("\"\"", "")]),
    ("str.repeat", &[("\"ab\"", "3"), ("\"ab\"", "0")]),
    ("str.chars", &[("\"ab\"", ""), ("\"\"", "")]),
    ("str.bytes", &[("\"ä\"", ""), ("\"\"", "")]),
    ("str.code", &[("\"ab\"", ""), ("\"ab\"", "1")]),
    ("str.from_code", &[("", ""), ("", "65, 66")]),
    ("str.format", &[("\"{} {}\"", "1, 2.5"), ("\"a\"", "")]),
    ("str.hash", &[("\"ab\"", ""), ("\"\"", "")]),
    ("list.len", &[("[1, 2]", ""), ("li()", ""), ("[]", "")]),
    ("list.push", &[("[1]", "2, \"a\""), ("li()", "1")]),
    ("list.pop", &[("li()", ""), ("lf()", ""), ("le()", ""), ("ln()", ""), ("lu()", ""), ("ll()", ""), ("[\"a\"]", ""), ("[]", "")]),
    ("list.insert", &[("[1]", "0, 2"), ("li()", "1, 2")]),
    ("list.remove", &[("li()", "0"), ("ls()", "1"), ("ln()", "0"), ("ln()", "1"), ("[\"a\"]", "0")]),
    ("list.slice", &[("li()", "1"), ("ls()", "0, 1"), ("le()", ""), ("ln()", ""), ("[1, \"a\"]", "1")]),
    ("list.reverse", &[("li()", ""), ("ls()", ""), ("le()", ""), ("[1, \"a\"]", "")]),
    ("list.sort", &[("li()", ""), ("ls()", ""), ("lf()", "fn(a, b) { return b - a }"), ("le()", ""), ("[1, 2.5]", "")]),
    ("list.map", &[("li()", "str"), ("ls()", "len"), ("le()", "str"), ("[1]", "fn(x) { return nil }")]),
    ("list.filter", &[("li()", "fn(x) { return x > 1 }"), ("ls()", "str.len"), ("ln()", "fn(x) { return true }"), ("le()", "str"), ("[1, \"a\"]", "fn(x) { return true }")]),
    ("list.reduce", &[("li()", "fn(a, b) { return a + b }"), ("li()", "fn(a, b) { return a + str(b) }, \"\""), ("le()", "fn(a, b) { return a }, nil")]),
    ("list.contains", &[("li()", "1"), ("[]", "1")]),
    ("list.index", &[("li()", "2"), ("li()", "9"), ("[]", "1")]),
    ("list.join", &[("li()", ""), ("ls()", "\", \""), ("[]", "")]),
    ("list.range", &[("", "3"), ("", "0"), ("", "1, 4"), ("", "0, 1, 0.25"), ("", "2.5"), ("", "0.5, 3"), ("", "5, 0, -2"), ("", "wi(), we()"), ("", "0, wf()"), ("", "0, 5, nil")]),
    ("list.linspace", &[("", "0, 1, 3"), ("", "0, 1, 1"), ("", "0.5, 2.5, 5"), ("", "0, 1, 0")]),
    ("map.len", &[("{a: 1}", ""), ("{}", "")]),
    ("map.keys", &[("{a: 1, \"b\": 2}", ""), ("{1: 2, true: 3}", ""), ("{}", "")]),
    ("map.values", &[("{a: 1, b: \"x\"}", ""), ("{}", "")]),
    ("map.entries", &[("{a: 1, b: \"x\"}", ""), ("{}", "")]),
    ("map.has", &[("{a: 1}", "\"a\""), ("{a: 1}", "\"b\"")]),
    ("map.get", &[("{a: 1}", "\"a\""), ("{a: 1}", "\"b\""), ("{a: 1}", "\"b\", \"x\"")]),
    ("map.delete", &[("{a: 1}", "\"a\""), ("{a: 1}", "\"b\"")]),
    ("map.merge", &[("{a: 1}", "{b: 2}, {a: 3}"), ("{a: 1}", "")]),
    ("bytes.len", &[("bytes(1, 2)", ""), ("bytes()", "")]),
    ("bytes.slice", &[("bytes(1, 2)", "1"), ("bytes(1, 2)", "0")]),
    ("bytes.hex", &[("bytes(1, 255)", ""), ("bytes()", "")]),
    ("bytes.from_hex", &[("", "\"01ff\""), ("", "\"\"")]),
    ("bytes.text", &[("bytes(\"ä\")", ""), ("bytes(255)", "true")]),
    ("bytes.hash", &[("bytes(1, 2)", ""), ("bytes()", "")]),
    ("math.abs", &[("", "-2"), ("", "-2.5"), ("", "wi()"), ("", "wf()"), ("", "wx()")]),
    ("math.min", &[("", "1, 2"), ("", "1, 2.5"), ("", "3.5, 2.5"), ("", "wi()"), ("", "li()"), ("", "lf()"), ("", "[2.5, 1]"), ("", "1, math.nan")]),
    ("math.max", &[("", "1, 2"), ("", "1, 2.5"), ("", "3.5, 2.5"), ("", "wf(), 2"), ("", "li()"), ("", "lf()"), ("", "[2.5, 1]"), ("", "1, math.nan")]),
    ("math.clamp", &[("", "5, 0, 3"), ("", "2, 0, 3"), ("", "2.5, 0, 3"), ("", "5, 0, 2.5"), ("", "math.nan, 0, 1")]),
    ("math.floor", &[("", "2"), ("", "2.5"), ("", "wi()"), ("", "wf()"), ("", "wx()")]),
    ("math.ceil", &[("", "2"), ("", "2.5"), ("", "wf()")]),
    ("math.round", &[("", "2"), ("", "2.5"), ("", "wf()")]),
    ("math.trunc", &[("", "2"), ("", "-2.5"), ("", "wf()")]),
    ("math.sqrt", &[("", "4"), ("", "2.5"), ("", "-1")]),
    ("math.pow", &[("", "2, 3"), ("", "2.5, 0")]),
    ("math.exp", &[("", "0"), ("", "1.5")]),
    ("math.log", &[("", "1"), ("", "0"), ("", "2.5")]),
    ("math.log2", &[("", "8"), ("", "2.5")]),
    ("math.log10", &[("", "100"), ("", "2.5")]),
    ("math.sin", &[("", "0"), ("", "1.5")]),
    ("math.cos", &[("", "0"), ("", "1.5")]),
    ("math.tan", &[("", "0"), ("", "1.5")]),
    ("math.asin", &[("", "0"), ("", "5")]),
    ("math.acos", &[("", "1"), ("", "0.5")]),
    ("math.atan", &[("", "0"), ("", "1.5")]),
    ("math.atan2", &[("", "0, 1"), ("", "1.5, 2.5")]),
    ("math.hypot", &[("", "3, 4"), ("", "1.5"), ("", "li()"), ("", "")]),
    ("math.sin_deg", &[("", "90"), ("", "1.5")]),
    ("math.cos_deg", &[("", "90"), ("", "1.5")]),
    ("math.tan_deg", &[("", "90"), ("", "1.5")]),
    ("math.is_nan", &[("", "1"), ("", "math.nan")]),
    ("math.is_finite", &[("", "1"), ("", "math.inf")]),
    ("json.encode", &[("", "{a: [1, nil]}"), ("", "1, 2")]),
    ("json.decode", &[("", "\"[1]\""), ("", "\"1.5\""), ("", "\"null\""), ("", "\"{}\"")]),
    ("int.parse", &[("", "\"42\""), ("", "\"x\""), ("", "\"ff\", 16")]),
    ("float.parse", &[("", "\"1.5\""), ("", "\"x\""), ("", "\"2\"")]),
];

/// what the calls use: lists and numbers of declared types, also with the values a declaration of
/// float leaves open
const PRE: &str = "fn li(): list<int> { return [3, 1, 2] }\nfn lf(): list<float> { return [1.5, 2] }\nfn ls(): list<str> { return [\"b\", \"a\"] }\nfn le(): list<int> { return [] }\nfn ln(): list<int | nil> { return [nil, 1] }\nfn lu(): list<int | str> { return [1, \"a\"] }\nfn ll(): list<list<str>> { return [[\"a\"]] }\nfn wi(): int { return -2 }\nfn we(): int { return 2 }\nfn wf(): float { return 5 }\nfn wx(): float { return 2.5 }\n";

/// the value has the type, its items too
fn is(vm: &Vm, v: Value, ty: &str) -> bool {
    script::api::alternatives(ty).into_iter().any(|t| match t.strip_prefix("list<").and_then(|t| t.strip_suffix('>')) {
        Some(item) => vm.list(v).is_some_and(|l| l.iter().all(|x| is(vm, *x, item))),
        None => {
            let got = vm.type_of(v);
            got == t || (got == "int" && matches!(t, "float" | "number")) || (got == "float" && t == "number")
        }
    })
}

/// the host of the library's calls: a module
struct One;

impl Host for One {
    fn call(&mut self, _: &mut Cx, _: &str, _: &[Value]) -> Result<Value, Fail> {
        Err(Fail::Unknown)
    }
    fn load(&mut self, _: &mut Cx, _: &str) -> Result<String, String> {
        Ok(String::from("let a = 1"))
    }
}

fn library_results(t: &mut T) {
    // every entry has calls (the constants their values), and every call is of an entry
    for n in script::library() {
        let runs = CALLS.iter().filter(|c| c.0 == n).count();
        t.eq(&format!("calls of {}", n), runs, usize::from(!script::ls::library_doc(n).is_some_and(|d| d.0.is_none())));
    }
    t.eq("no calls of others", CALLS.iter().filter(|c| !script::library().contains(&c.0)).count(), 0);
    // the type of expression e as typechk.rs takes it ("" not known): none of these fits a bool ..
    let certain = |e: &str| -> String {
        let src = format!("{}fn want(v: fn) {{}}\nwant({})", PRE, e);
        let w = script::check(&src).into_iter().find(|d| d.msg.starts_with("want: v"));
        w.and_then(|d| d.msg.rsplit_once(", nicht ").map(|x| String::from(x.1))).unwrap_or_default()
    };
    // .. and as the services show it
    let shown = |e: &str| -> String {
        let src = format!("{}let r = {}", PRE, e);
        let h = ls::hover(&src, at(&src, "let r", 0, 4), &CompleteCx::default()).map_or(String::new(), |h| h.sig);
        h.strip_prefix("let r: ").map_or(String::new(), String::from)
    };
    for n in script::library().into_iter().filter(|n| script::ls::library_doc(n).is_some_and(|d| d.0.is_none())) {
        let p = script::compile(&format!("let r = {}", n)).expect("compiles");
        let mut vm = Vm::new(&p, Limits::default());
        while let Status::Yielded = vm.run(&mut One, 1000) {}
        let ty = script::ls::library_result(n).unwrap_or_default();
        t.check(&format!("{} is a {}", n, ty), vm.global("r").is_some_and(|v| vm.type_of(v) == ty));
        t.eq(&format!("{} in the services", n), (shown(n), certain(n)), (String::from(ty), String::from(ty)));
    }
    for (name, calls) in CALLS {
        let ret = script::ls::library_result(name).unwrap_or_default();
        // what came out of them all, for the entries that say less or more
        let mut seen: Vec<String> = Vec::new();
        for (obj, args) in *calls {
            let (_, short) = name.split_once('.').unwrap_or(("", name));
            let mut forms = vec![(format!("{}({}{}{})", name, obj, if obj.is_empty() || args.is_empty() { "" } else { ", " }, args), false)];
            if !obj.is_empty() {
                forms.push((format!("{}.{}({})", obj, short, args), true));
            }
            for (e, method) in forms {
                let src = format!("{}let r = {}", PRE, e);
                let p = match script::compile(&src) {
                    Ok(p) => p,
                    Err(d) => {
                        t.check(&format!("{} compiles: {:?}", e, text(&d)), false);
                        continue;
                    }
                };
                let mut vm = Vm::new(&p, Limits::default());
                let end = loop {
                    match vm.run(&mut One, 1 << 20) {
                        Status::Yielded | Status::Paused(_) => {}
                        Status::Done(_) => break String::new(),
                        Status::Error(e) => break e.to_string(),
                    }
                };
                t.eq(&format!("{} runs", e), end, String::new());
                let Some(v) = vm.global("r") else { continue };
                let got = String::from(vm.type_of(v));
                // the types said of this very call hold for what came out
                let (c, s) = (certain(&e), shown(&e));
                t.check(&format!("{} gives {} ({}), certain is {:?}", e, vm.display(v), got, c), c.is_empty() || is(&vm, v, &c));
                t.check(&format!("{} gives {} ({}), shown is {:?}", e, vm.display(v), got, s), s.is_empty() || is(&vm, v, &s));
                // .. and they are the column's, whose letters stand for what this call is of
                let map_method = method && name.starts_with("map.");
                let fits = |ty: &str| match ret {
                    "N" => ty == "int" || ty == "number",
                    "list<N>" => ty == "list<int>" || ty == "list<number>",
                    "T" | "T | nil" | "list<T>" if obj.starts_with('[') => ty == if ret == "list<T>" { "list" } else { "" },
                    "T | nil" => ty.ends_with(" | nil") || ty == "int | nil",
                    "T" => !ty.is_empty(),
                    "list<T>" => ty.starts_with("list<"),
                    r => ty == r,
                };
                t.check(&format!("{}: {:?} is the column's {:?}", e, s, ret), fits(&s));
                t.check(&format!("{}: {:?} is certain", e, c), if map_method { c.is_empty() } else { c == s });
                if !seen.contains(&got) {
                    seen.push(got);
                }
            }
        }
        // the column says no more than it must: each type of a union came out, N was an int and a
        // float, and where it says nothing there were several
        let want: Vec<&str> = match ret {
            "N" => vec!["int", "float"],
            "" | "T" | "T | nil" => vec![],
            r => script::api::alternatives(r).into_iter().map(|t| t.split('<').next().unwrap_or(t)).collect(),
        };
        if !want.is_empty() {
            let mut s = seen.clone();
            s.sort();
            let mut w = strs(&want);
            w.sort();
            t.eq(&format!("the types {} gave", name), s, w);
        } else if *name != "import" {
            t.check(&format!("{} gave several types: {:?}", name, seen), seen.len() > 1);
        }
    }
}

fn results_in_the_services(t: &mut T) {
    let cases: &[(&str, &[&str])] = &[
        ("let n: int = \"a,b\".split(\",\")", &["1:14: n muss int sein, nicht list<str>"]),
        ("let z: int = \"a,b\".split(\",\")[0]", &["1:14: z muss int sein, nicht str"]),
        ("let s: str = \"a\".upper().len()\nlet b: bool = \"a\".find(\"a\")", &["1:14: s muss str sein, nicht int", "2:15: b muss bool sein, nicht int | nil"]),
        ("let i: int = math.sqrt(4)\nlet s: str = math.pi\nlet t: str = int.max", &["1:14: i muss int sein, nicht float", "2:14: s muss str sein, nicht float", "3:14: t muss str sein, nicht int"]),
        ("let s: str = math.abs(1)\nlet t: str = math.abs(1.5)\nlet i: int = math.floor(1.5)", &["1:14: s muss str sein, nicht int", "2:14: t muss str sein, nicht number"]),
        ("fn f(l: list<int>) { for x in l.filter(print) { let s: str = x }\n  let t: str = l.sort()[0]\n  let u: str = list.pop(l)\n  let v: str = list.pop(l: l) }", &["1:62: s muss str sein, nicht int", "2:16: t muss str sein, nicht int", "3:16: u muss str sein, nicht int | nil", "4:16: v muss str sein, nicht int | nil"]),
        // a variable that keeps its list to itself
        ("let parts = \"a,b\".split(\",\")\nprint(parts, parts.len())\nfor p in parts { let n: int = p }\nlet m: int = parts[0]", &["3:31: n muss int sein, nicht str", "4:14: m muss int sein, nicht str"]),
        ("let l = list.range(3)\nlet s: str = l[0]\nif l != nil && len(l) > 2 { let [a, b] = l\n  let t: str = a }", &["2:14: s muss str sein, nicht int", "4:16: t muss str sein, nicht int | nil"]),
        ("let x: int = print(1)\nlet y: int = [1].push(2)", &["1:14: x muss int sein, nicht nil", "2:14: y muss int sein, nicht nil"]),
    ];
    for (src, want) in cases {
        t.eq(&format!("result {:?}", src), warns(src), strs(want));
    }
    // a name the host describes is the host's
    let api = Api::new("m").func("len(x): str", "").namespace("math", "").func("math.sqrt(x: float): str", "");
    t.eq("the host's names", text(&ls::check("let s: str = len(1)\nlet r: str = math.sqrt(4)\nlet p: str = math.abs(1)", &api)), strs(&["3:19: Warnung: Unbekannter Name math.abs"]));
    // completion after a result, with and without a description; a script without annotations as before
    let api = model();
    for cx in [&Context::default(), &Context::new(&api)] {
        for (src, yes, no) in [
            ("let t: int = 0\n\"a,b\".split(\",\").", "push", "upper"),
            ("let t: int = 0\n\"a,b\".split(\",\")[0].", "upper", "push"),
            ("let t: int = 0\nlet parts = \"a,b\".split(\",\")\nchange(parts)\nparts[0].", "upper", "push"),
            ("let t: int = 0\nlet m = {a: 1}\nm.keys().", "push", "upper"),
            ("let t: int = 0\nfor w in \"a b\".split() { w.", "upper", "push"),
            ("let t: int = 0\njson.encode(t).", "upper", "push"),
            ("let t: list<str> = []\nlist.pop(l: t).", "upper", "push"),
        ] {
            let o = offers(src, None, cx);
            t.check(&format!("offers at {:?}", src), o.iter().any(|x| x == yes) && !o.iter().any(|x| x == no));
        }
        let o = offers("let t: int = 0\nmath.", None, cx);
        t.check("math. lists its names", o.contains(&String::from("sqrt")) && o.contains(&String::from("pi")));
    }
    t.check("without annotations as before", offers("let p = f().upper().", None, &Context::default()).contains(&String::from("push")));
}

// ---------------------------------------------------------------- (S7b) imported modules

/// the files of the imports
const FILES: &[(&str, &str)] = &[
    ("geo.jfs", "/// die Fläche\nfn area(r: float, h?: float): float { return r * (h ?? r) }\nlet name: str = \"geo\"\nlet unit: str\nfn _own(a: int) {}\nlet _size: int = 1\nlet f = fn(a: list<int>): list<str> { return [] }\nlet plain = 5\nfn old(a, b = 2) { return a }\nfn re(a: int): int { return a }\nfn set() { re = fn(a) { return \"a\" }\n  unit = \"cm\" }\nset()"),
    ("plain.jfs", "fn area(r) { return r }\nlet name = 1"),
    ("broken.jfs", "fn area(r: float): float { return (\n}"),
    ("sub/a.jfs", "let b = import(\"b.jfs\")\nfn one(): int { return b.two(1) }"),
    ("sub/b.jfs", "let a = nil\nfn two(n: int): int { return n }\nfn three() { return import(\"a.jfs\").one() }"),
    // what makes every module unknown
    ("patch.jfs", "let g = import(\"geo.jfs\")\ng.area = fn(a) { return \"a\" }"),
    ("drop.jfs", "let g = import(\"geo.jfs\")\ng.delete(\"area\")"),
    ("give.jfs", "let g = import(\"geo.jfs\")\nfn all() { return g }"),
    ("any.jfs", "fn load(p) { return import(p) }"),
    ("lost.jfs", "import(\"gone.jfs\")"),
    ("del.jfs", "fn delete(k: int): int { return k }"),
    ("usedel.jfs", "let d = import(\"del.jfs\")\nd.delete(1)"),
];

fn load_file(p: &str) -> Option<String> {
    FILES.iter().find(|f| f.0 == p).map(|f| String::from(f.1))
}

/// ls::check with the files
fn file_warns(src: &str) -> Vec<String> {
    let load = load_file;
    ls::check(src, &CompleteCx { host: &[], load: Some(&load) }).iter().map(|d| if d.error { d.to_string() } else { format!("{}:{}: {}", d.line, d.col, d.msg) }).collect()
}

fn imports(t: &mut T) {
    let cases: &[(&str, &[&str])] = &[
        (
            "let g = import(\"geo.jfs\")\nlet n: int = g.area(1)\ng.area(\"3\")\ng.area()\ng.area(h: \"a\", r: 1)\nlet s: int = g.name\ng.f([\"a\"])\nlet l: list<int> = g.f([1])",
            &["2:14: n muss int sein, nicht float", "3:8: g.area: r muss float sein, nicht str", "4:3: g.area: der Parameter r fehlt", "5:11: g.area: h muss float sein, nicht str", "6:14: s muss int sein, nicht str", "7:6: a[0] muss int sein, nicht str", "8:20: l muss list<int> sein, nicht list<str>"],
        ),
        // through a file that imports another one, also in a circle
        ("let a = import(\"./sub/a.jfs\")\nlet b = import(\"sub/b.jfs\")\nlet s: str = a.one()\nlet r: str = b.two(1)\nb.two(\"x\")", &["3:14: s muss str sein, nicht int", "4:14: r muss str sein, nicht int", "5:7: b.two: n muss int sein, nicht str"]),
        // the module's own fn comes before the map's method
        ("let d = import(\"del.jfs\")\nd.delete(\"a\")\nlet t: int = 1", &["2:10: d.delete: k muss int sein, nicht str"]),
        ("let u = import(\"usedel.jfs\")\nlet g = import(\"geo.jfs\")\nlet t: int = g.name", &["3:14: t muss int sein, nicht str"]),
        // reading, looking at and taking apart change nothing
        ("let g = import(\"geo.jfs\")\nlet {area, name} = import(\"geo.jfs\")\nprint(g, g[\"name\"], len(g), g.keys(), \"${g}\", import(\"geo.jfs\").name)\nfor k, v in g { print(k) }\ng.f([1]).push(1)\nlet t: int = g.name", &["6:14: t muss int sein, nicht str"]),
    ];
    for (src, want) in cases {
        t.eq(&format!("import {:?}", src), file_warns(src), strs(want));
        // without a reader of files, and in the run, as before
        t.eq(&format!("import without a loader {:?}", src), warns(src), Vec::new());
        t.eq(&format!("ls::check without a loader {:?}", src), text(&ls::check(src, &CompleteCx::default())), Vec::new());
        t.eq(&format!("compile_api {:?}", src), script::compile_api("t.jfs", src, &model()).map(|c| c.warnings.len()).ok(), Some(0));
    }
    // with the host's description too
    let load = load_file;
    let api = model();
    let cx = Context::new(&api).with_loader(&load);
    t.eq("import with a description", text(&ls::check("let g = import(\"geo.jfs\")\nlet m: mesh = g.area(cube())", &cx)), strs(&["2:15: Warnung: m muss mesh sein, nicht float", "2:22: Warnung: g.area: r muss float sein, nicht mesh"]));
    // completion and hover follow the results; the module's own names are listed as before
    let src = "let g = import(\"geo.jfs\")\nlet t: int = 0\nlet w = g.f([1])[0]\nw.up\ng.name.up\ng.f([1])[0].up\ng.";
    let o = |k: usize| offers(src, Some(at(src, ".up", k, 3)), &Context::from(CompleteCx { host: &[], load: Some(&load) }));
    t.eq("completion after module results", (o(0), o(1), o(2)), (strs(&["upper"]), strs(&["upper"]), strs(&["upper"])));
    let items = ls::complete(src, src.len() as u32, &CompleteCx { host: &[], load: Some(&load) }).items;
    t.check("g. lists the module", items.iter().any(|i| i.detail == "fn area(r: float, h?: float): float"));
    t.eq("hover of a module result", ls::hover(src, at(src, "w = ", 0, 0), &CompleteCx { host: &[], load: Some(&load) }).map(|h| h.sig), Some(String::from("let w: str")));
}

fn imports_quiet(t: &mut T) {
    for src in [
        // what the module does not declare, or only declares: a name with _, a let without a value
        // (nil in the map), a fn it assigns, one without types
        "let g = import(\"geo.jfs\")\ng.old(\"a\")\nlet a: int = g.old(1)\nlet b: str = g.plain\nlet c: int = g.unit\nlet d: str = g._size\ng._own(\"a\")\nlet e: str = g.re(\"a\")\nlet f: int = g.nothing",
        "let p = import(\"plain.jfs\")\np.area()\nlet a: int = p.area(\"a\")\nlet b: str = p.name",
        // a module that does not parse
        "let p = import(\"broken.jfs\")\np.area(\"a\")\nlet a: str = p.area(1)",
        // a variable that something assigns, one in a function, an import of the script's own
        "let g = import(\"geo.jfs\")\nlet t: int = 1\nfn f() { g = {area: print} }\ng.area(\"a\")",
        "fn f() { let g = import(\"geo.jfs\")\n  g.area(\"a\")\n  let t: str = g.area(1) }",
        "fn import(p) { return {area: print} }\nlet g = import(\"geo.jfs\")\ng.area(\"a\")\nlet t: int = 1",
        // a map that is changed or handed on, here or in a file the imports lead to
        "let g = import(\"geo.jfs\")\ng.area = fn(x) { return \"a\" }\nlet s: str = g.area(\"a\")",
        "let g = import(\"geo.jfs\")\ng[\"area\"] = print\nlet s: str = g.area(\"a\")",
        "let g = import(\"geo.jfs\")\ng.delete(\"name\")\nlet s: nil = g.name",
        "let g = import(\"geo.jfs\")\nlet h = g\nh.area = print\nlet s: str = g.area(\"a\")",
        "let g = import(\"geo.jfs\")\nlet t: int = 1\nchange(g)\ng.area(\"a\")\nfn change(m) { m.area = print }",
        "import(\"geo.jfs\").name = 5\nlet g = import(\"geo.jfs\")\nlet t: int = g.name",
        "let g = import(\"geo.jfs\")\nlet t: int = g.name\nlet p = import(\"patch.jfs\")",
        "import(\"drop.jfs\")\nlet g = import(\"geo.jfs\")\nlet t: int = g.name",
        "let p = import(\"give.jfs\")\nlet g = import(\"geo.jfs\")\nlet t: int = g.name",
        // a file that is not known
        "let p = import(\"any.jfs\")\nlet g = import(\"geo.jfs\")\nlet t: int = g.name",
        "let p = import(\"lost.jfs\")\nlet g = import(\"geo.jfs\")\nlet t: int = g.name",
        "let i = import\nlet g = import(\"geo.jfs\")\nlet t: int = g.name",
        // the caller has no annotations
        "let g = import(\"geo.jfs\")\ng.area(\"a\")\ng.area()",
    ] {
        t.eq(&format!("import, quiet {:?}", src), file_warns(src), Vec::new());
    }
    // a syntax error in the script
    let src = "let g = import(\"geo.jfs\")\ng.area = (\nlet t: int = g.name";
    t.eq("import with a syntax error", file_warns(src).iter().filter(|w| !w.contains("Fehler")).count(), 0);
    // each file once, not more than 32 of them, and a circle ends
    let read = AtomicU32::new(0);
    let many = |p: &str| {
        read.fetch_add(1, Ordering::SeqCst);
        let n: u32 = p.strip_prefix('m')?.strip_suffix(".jfs")?.parse().ok()?;
        Some(format!("let a = import(\"m{}.jfs\")\nlet b = import(\"m{}.jfs\")\nlet x: str = \"\"", (n + 1) % 20, (n * 7 + 3) % 20))
    };
    let src = "let a = import(\"m0.jfs\")\nlet b = import(\"m5.jfs\")\nlet t: int = a.x";
    t.eq("20 files in circles", ls::check(src, &CompleteCx { host: &[], load: Some(&many) }).len(), 1);
    t.eq("each is read once", read.load(Ordering::SeqCst), 20);
    let read = AtomicU32::new(0);
    let chain = |p: &str| {
        read.fetch_add(1, Ordering::SeqCst);
        let n: u32 = p.strip_prefix('m')?.strip_suffix(".jfs")?.parse().ok()?;
        Some(format!("let a = import(\"m{}.jfs\")\nlet x: str = \"\"", n + 1))
    };
    t.eq("an endless chain of files: nothing is known", ls::check(src, &CompleteCx { host: &[], load: Some(&chain) }).len(), 0);
    t.check("and it ends", read.load(Ordering::SeqCst) <= 33);
    let big = |_: &str| Some(format!("let x: str = \"\"\n//{}", "x".repeat(600 << 10)));
    t.eq("a file too large: nothing is known", ls::check(src, &CompleteCx { host: &[], load: Some(&big) }).len(), 0);
    // a script without annotations reads no file for a check
    let read = AtomicU32::new(0);
    let count = |_: &str| {
        read.fetch_add(1, Ordering::SeqCst);
        Some(String::from("let x: str = \"\""))
    };
    ls::check("let a = import(\"m0.jfs\")\na.x", &CompleteCx { host: &[], load: Some(&count) });
    t.eq("no annotations, no files", read.load(Ordering::SeqCst), 0);
}

/// how the names of a module behave, which lsmod.rs relies on
fn module_maps(t: &mut T) {
    struct All;
    impl Host for All {
        fn call(&mut self, _: &mut Cx, _: &str, _: &[Value]) -> Result<Value, Fail> {
            Err(Fail::Unknown)
        }
        fn load(&mut self, _: &mut Cx, path: &str) -> Result<String, String> {
            load_file(path).ok_or_else(|| String::from("fehlt"))
        }
    }
    let out = |src: &str| -> String {
        let p = script::compile(src).expect("compiles");
        let mut vm = Vm::new(&p, Limits::default());
        loop {
            match vm.run(&mut All, 1 << 20) {
                Status::Yielded | Status::Paused(_) => {}
                Status::Done(_) => return vm.take_output(),
                Status::Error(e) => return e.to_string(),
            }
        }
    };
    t.eq("a snapshot without _ names", out("let g = import(\"geo.jfs\")\nprint(g.keys().join(\" \"), g.unit, type(g.re(1)), g._size)"), String::from("area name unit f plain old re set str str nil\n").replace("set str str", "set cm str"));
    t.eq("another file changes the map", out("let g = import(\"geo.jfs\")\nprint(g.area(2))\nimport(\"patch.jfs\")\nprint(g.area(2))"), String::from("4\na\n"));
    t.eq("another file deletes a name", out("let g = import(\"geo.jfs\")\nimport(\"drop.jfs\")\nprint(g.has(\"area\"))"), String::from("false\n"));
    t.eq("the module's own fn comes first", out("let d = import(\"del.jfs\")\nprint(d.delete(5), d.len())"), String::from("5 1\n"));
    t.eq("a circle through a function", out("print(import(\"sub/b.jfs\").three())"), String::from("1\n"));
}

// ---------------------------------------------------------------- (S7b) promises, fns that only throw

/// a promise object goes where the description says promise<T>: the host binds with the types
/// type(x) gives, and that is promise
fn promise_for_promise_of(t: &mut T) {
    struct Jobs(Api, Vec<String>);
    impl Host for Jobs {
        fn call(&mut self, cx: &mut Cx, name: &str, args: &[Value]) -> Result<Value, Fail> {
            if name == "job" {
                return Ok(cx.promise()?.value);
            }
            let tys: Vec<&str> = args.iter().map(|v| cx.type_of(*v)).collect();
            let a: Vec<script::api::Arg> = tys.iter().map(|t| script::api::Arg::pos(t)).collect();
            let got = script::api::bind(&self.0.sigs(name), &a).map(|b| b.form).map_err(|m| m.len());
            self.1.push(format!("{} {} {:?}", name, tys.join(","), got));
            Ok(Value::Nil)
        }
    }
    let api = Api::new("jobs")
        .func("job(): promise<int>", "")
        .func("wait(ms: int): nil", "")
        .func("wait(p: promise<int>, ms: int = 0): nil", "")
        .func("pair(a: str, b: int): nil", "")
        .func("pair(b: int, a: promise<int>): nil", "");
    let c = script::compile_api("t.jfs", "wait(5)\nwait(job())\nwait(job(), 5)\npair(a: job(), b: 1)\npair(b: 1, a: \"s\")", &api).expect("compiles");
    let mut h = Jobs(api, Vec::new());
    let mut vm = Vm::new(&c.program, Limits::default());
    while let Status::Yielded = vm.run(&mut h, 1000) {}
    t.eq("which form a promise binds to", h.1, strs(&["wait int Ok(0)", "wait promise Ok(1)", "wait promise,int Ok(1)", "pair int,promise Ok(1)", "pair str,int Ok(0)"]));
}

/// the warning about a missing return where a function cannot end normally
fn only_throws(t: &mut T) {
    for src in [
        "fn fail(m) { throw m }\nfn todo(): int { fail(\"x\") }",
        "fn fail(m) { print(m)\n  throw m }\nfn more(m) { fail(m) }\nfn todo(): int { print(1)\n  more(\"x\") }",
        "let fail = fn(m) { throw m }\nfn todo(): int { fail(\"x\") }",
        "fn todo(): int {\n  fn fail() { throw 1 }\n  fail()\n}",
    ] {
        t.eq(&format!("only throws {:?}", src), warns(src), Vec::new());
    }
    for (src, line) in [
        // it may end normally: a return, a throw that is not its last statement, an assignment
        ("fn fail(m) { if m { return }\n  throw m }\nfn todo(): int { fail(\"x\") }", 3),
        ("fn fail(m) { if m { throw m } }\nfn todo(): int { fail(\"x\") }", 2),
        ("fn fail(m) { throw m }\nfail = print\nfn todo(): int { fail(\"x\") }", 3),
        ("fn fail(m) { throw m }\nfn todo(): int { try { fail(\"x\") } catch e { } }", 2),
        ("fn fail(m) { throw m }\nfn todo(): int { fail(\"x\")\n  print(1) }", 2),
        // in a circle: nothing is certain
        ("fn a() { b() }\nfn b() { a() }\nfn todo(): int { a() }", 3),
        ("fn todo(): int { print(\"x\") }", 1),
    ] {
        let w = warns(src);
        t.check(&format!("may end {:?}: {:?}", src, w), w.len() == 1 && w[0].starts_with(&format!("{}:", line)) && w[0].contains("hat aber kein return"));
    }
}

// ---------------------------------------------------------------- the messages

fn languages(t: &mut T) {
    // a script per message
    let cases: &[&str] = &[
        "let x: int str = 1",
        "let x?: int = 1",
        "fn f([a]?: list) {}",
        "let x: {a: int} = {}",
        "let x: = 5",
        "let x: int || str = 1",
        "let x: map<str, int> = {}",
        "let f: fn(int): int = g",
        "let x: int[] = []",
        "let x: int? = nil",
        "let x: list<int = 1",
        "let [a: int, b] = l",
        "for x: int in l {}",
        "try {} catch e: str {}",
        "let x: list<list<list<list<list<list<list<list<list<int>>>>>>>>> = 1",
        "let x: a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a|a = 1",
        "let x: int = \"a\"",
        "fn f(a: int) {}\nf(\"a\")",
        "fn f(a: int) {}\nf()",
        "fn f(): int { return \"a\" }",
        "fn f(): int {}",
        "let x: mehs = 1",
    ];
    let mut seen: Vec<Vec<String>> = Vec::new();
    for lang in ["de", "en", "es", "it", "fr"] {
        script::set_language(lang);
        let api = model();
        let v: Vec<String> = cases.iter().map(|s| ls::check(s, &api).first().map_or(String::new(), |d| d.msg.clone())).collect();
        t.check(&format!("{}: every case has a message", lang), v.iter().all(|m| !m.is_empty() && !m.contains("{}")));
        for (i, w) in seen.iter().enumerate() {
            let same: Vec<&String> = v.iter().zip(w).filter(|(a, b)| a == b).map(|x| x.0).collect();
            t.eq(&format!("{} has its own texts (against {})", lang, i), same, Vec::new());
        }
        seen.push(v);
    }
    let pick = |l: usize, i: usize| seen[l].get(i).cloned().unwrap_or_default();
    t.eq("en value", pick(1, 16), String::from("x must be int, not str"));
    t.eq("es argument", pick(2, 17), String::from("f: a debe ser int, no str"));
    t.eq("it result", pick(3, 19), String::from("f dovrebbe restituire int, non str"));
    t.eq("fr no return", pick(4, 20), String::from("f devrait renvoyer int, mais n'a aucun return avec une valeur"));
    t.eq("en unknown type", pick(1, 21), String::from("Unknown type mehs – did you mean mesh?"));
    script::set_language("en");
    t.eq("en hover", ls::hover("let x: int = 1", 8, &CompleteCx::default()).map(|h| h.text()), Some(String::from("int\nType")));
    script::set_language("");
}
