// typechk -- (S7, G3 b of docs/RICHTUNG.md) the warnings about type annotations, for script::check,
// script::compile_api and ls::check.  They are warnings, never errors, and the compiler knows
// nothing of them: a script runs the same with its annotations and without
//
//   check(&prog, src, load, syntax)   for a script without a description of the host; (S7b) load: the
//                    reader of imported files (ls::Context::load), if any
//   warnings(&prog, src, types, described, syntax)   the same with the types lsapi.rs inferred
//                    (described: the host's description is there, so an unknown type name is told)
//   syntax: the errors of the parser.  A script without annotations gets none of this
//
// What is warned about, each only where both types are known and no value can have both (clash):
//   * the value of an annotated let, the default of an annotated parameter, a later assignment
//     to an annotated variable (also += .. and [a, b] = [1, "x"])
//   * the argument of a call of a fn of the script that nothing assigns to, by position or by
//     name; a left-out argument of a parameter that has neither ? nor a default and whose type
//     excludes nil (a left-out argument is nil); (S7b) the same for m.f(..) of an imported module
//     whose fn's types are known (lsmod.rs)
//   * return e in a function with a declared result (return without a value is nil); a function
//     with a declared result that excludes nil and without any return e: it can only give nil.
//     One whose body also throws or has a while true { } gets none (it may never end normally),
//     and one with some return e gets none (whether it may fall off its end depends on values);
//     (S7b) nor does one whose last statement calls a fn of the file that only ever throws
//   * a type name that neither the language nor the description has
//
// Certain means:
//   * the type of a value is what lsapi.rs knows: literals, operators, declared names, names whose
//     every assignment in the file has one type, the host's description, declared results; ""
//     or any is not known
//   * a union as the value's type clashes only when each of its types does (x: int | nil may be
//     an int), number only when int and float both do; list without T fits every list<T>,
//     promise every promise<T>
//   * a type name that is neither the language's nor described may be a host type nobody
//     described: it clashes with nothing
//   * of c ? a : b each branch is looked at alone, of a ?? b the b and what a is besides nil, of
//     a list literal for a list<T> each item, of [e for ..] the e
//   * (S7b) what conditions tell counts where they hold (narrow.rs: in if x == nil { f(x) } x is
//     nil); a T | nil for a T is no clash, with a condition before it or without
//   * (S7b) the results of the library (lsdoc.rs); the items of a list in a variable without an
//     annotation only when nothing else can change them (lsapi.rs: Ask::certain)
//   * nil fits a parameter with ? or a default
//   * with syntax errors in the file only declared types count (a statement that did not parse may
//     be an assignment), (S7b) without conditions and modules, and a place with an error in its lines
//     gets no warning

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::api::{self, Api, Sig};
use crate::ast::*;
use crate::ls::{Lines, Loader};
use crate::lsapi::{self, Ask, Types};
use crate::Diagnostic;

/// names that other languages have for a type of this one
const OTHERS: &[(&str, &str)] = &[
    ("string", "str"), ("boolean", "bool"), ("integer", "int"), ("long", "int"), ("double", "float"), ("real", "float"),
    ("array", "list"), ("object", "map"), ("dict", "map"), ("null", "nil"), ("none", "nil"), ("undefined", "nil"),
    ("void", "nil"), ("function", "fn"), ("func", "fn"),
];

/// see the module comment
pub(crate) fn check(prog: &Program, src: &str, load: Option<Loader>, syntax: &[Diagnostic]) -> Vec<Diagnostic> {
    if prog.types.is_empty() {
        return Vec::new();
    }
    let api = Api::default();
    let idx = crate::ls::index_of(prog, src);
    let types = lsapi::infer(prog, &idx, &Ask { api: &api, load, certain: true, flow: syntax.iter().all(|d| !d.error) });
    warnings(prog, src, types, false, syntax)
}

/// see the module comment
pub(crate) fn warnings(prog: &Program, src: &str, mut types: Types, described: bool, syntax: &[Diagnostic]) -> Vec<Diagnostic> {
    let bad: Vec<u32> = syntax.iter().filter(|d| d.error).map(|d| d.line).collect();
    if !bad.is_empty() {
        types.declared_only();
    }
    let mut c = Check { t: &types, prog, src, lines: Lines::new(src), described, bad, defs: None, out: Vec::new() };
    visit(&prog.body, &mut |n| match n {
        Node::Stmt(s) => c.stmt(s),
        Node::Expr(e) => match &e.kind {
            ExprKind::Fn(f) => c.func(f),
            ExprKind::Call(f, args) => {
                if let (ExprKind::Var(n), Some(sig)) = (&f.kind, types.sym_at(f.span.start).and_then(|i| types.fns.get(&i))) {
                    c.call(e.span, f.span, n, sig, args);
                }
            }
            // (S7b) a fn of an imported module
            ExprKind::Method(m, name, args) => {
                if let (ExprKind::Var(n), Some(sig)) = (&m.kind, types.module(m).and_then(|m| m.fns.get(&name.text))) {
                    c.call(e.span, name.span, &format!("{}.{}", n, name.text), sig, args);
                }
            }
            _ => {}
        },
        Node::Pattern(_) => {}
    });
    c.out
}

/// whose type a value must have
#[derive(Clone)]
enum Who {
    /// a variable, a parameter's default, an item ("xs[1]")
    Value(String),
    /// the argument of a parameter (the function, the parameter)
    Arg(String, String),
    /// the result of a function
    Ret(String),
}

impl Who {
    fn item(&self, i: usize) -> Who {
        Who::Value(match self {
            Who::Value(n) | Who::Arg(_, n) => format!("{}[{}]", n, i),
            Who::Ret(f) => format!("{}(..)[{}]", f, i),
        })
    }

    fn text(&self, want: &str, got: &str) -> String {
        match self {
            Who::Value(n) => tf!("{} muss {} sein, nicht {}", n, want, got),
            Who::Arg(f, p) => tf!("{}: {} muss {} sein, nicht {}", f, p, want, got),
            Who::Ret(f) => tf!("{} soll {} zurückgeben, nicht {}", f, want, got),
        }
    }
}

struct Check<'a> {
    t: &'a Types<'a>,
    prog: &'a Program,
    src: &'a str,
    lines: Lines,
    described: bool,
    /// the lines with syntax errors
    bad: Vec<u32>,
    /// (S7b) the fns of the file that nothing assigns to, by their symbols, once they are asked for
    defs: Option<BTreeMap<usize, &'a FnDef>>,
    out: Vec<Diagnostic>,
}

impl<'a> Check<'a> {
    /// a warning at sp, unless a syntax error is in the lines of `over`
    fn warn(&mut self, sp: Span, over: Span, msg: String) {
        let (a, z) = (self.lines.line(over.start), self.lines.line(over.end));
        if !self.bad.iter().any(|l| a <= *l && *l <= z) {
            self.out.push(crate::diag(self.src, sp, false, msg));
        }
    }

    // ---------------------------------------------------------------- types

    /// the language or the description has the type
    fn known(&self, ty: &str) -> bool {
        let base = ty.split('<').next().unwrap_or(ty).trim();
        api::BUILTIN_TYPES.contains(&base) || self.t.api.get_type(base).is_some()
    }

    /// no value of type got has type want (see the module comment)
    fn clash(&self, got: &str, want: &str) -> bool {
        let (g, w) = (api::alternatives(got), api::alternatives(want));
        g.iter().all(|g| w.iter().all(|w| self.apart(g, w)))
    }

    /// clash() of two types that are no unions
    fn apart(&self, got: &str, want: &str) -> bool {
        if api::fits(got, want) {
            return false;
        }
        if got == "number" {
            return self.apart("int", want) && self.apart("float", want);
        }
        let promise = |t: &str| t == "promise" || api::promise_of(t).is_some();
        if promise(got) && promise(want) {
            return match (api::promise_of(got), api::promise_of(want)) {
                (Some(g), Some(w)) => self.clash(g, w),
                _ => false,
            };
        }
        if let (Some(g), Some(w)) = (api::list_of(got), api::list_of(want)) {
            return self.clash(g, w);
        }
        self.known(got) && self.known(want)
    }

    /// the names of an annotation that no type has
    fn names(&mut self, t: &TypeExpr) {
        if !self.described {
            return;
        }
        for n in &t.names {
            if self.known(&n.text) {
                continue;
            }
            let mut m = tf!("Unbekannter Typ {}", n.text);
            let low = n.text.to_lowercase();
            let other = OTHERS.iter().find(|o| o.0 == low).map(|o| o.1);
            let cands = self.t.api.types.iter().map(|t| t.name.as_str()).chain(api::BUILTIN_TYPES.iter().copied());
            if let Some(c) = crate::check::suggest(&n.text, cands).or(other) {
                m = tf!("{} – meinst du {}?", m, c);
            }
            self.warn(n.span, t.span, m);
        }
    }

    // ---------------------------------------------------------------- values

    /// e must have type want; nil_ok: nil does too; over: the statement or call it is in
    fn expect(&mut self, e: &Expr, want: &str, nil_ok: bool, who: &Who, over: Span) {
        if want.is_empty() {
            return;
        }
        match &e.kind {
            // (the parser's place holder for a missing expression)
            ExprKind::Nil if e.span.start == e.span.end => return,
            ExprKind::Cond(_, a, b) => {
                self.expect(a, want, nil_ok, who, over);
                self.expect(b, want, nil_ok, who, over);
                return;
            }
            ExprKind::Binary(BinOp::Coalesce, a, b) => {
                // (a is the value only when it is not nil)
                self.value(a, want, true, who, over);
                self.expect(b, want, nil_ok, who, over);
                return;
            }
            ExprKind::List(items) => {
                if let Some(item) = item_type(want) {
                    for (i, x) in items.iter().enumerate() {
                        self.expect(x, &item, false, &who.item(i), over);
                    }
                    return;
                }
            }
            ExprKind::Comp(x, _) => {
                if let Some(item) = item_type(want) {
                    self.expect(x, &item, false, &who.item(0), over);
                    return;
                }
            }
            _ => {}
        }
        self.value(e, want, nil_ok, who, over);
    }

    /// expect() of a value that is looked at as a whole
    fn value(&mut self, e: &Expr, want: &str, nil_ok: bool, who: &Who, over: Span) {
        let got = self.t.expr(e);
        if got.is_empty() || (nil_ok && api::alternatives(&got).contains(&"nil")) || !self.clash(&got, want) {
            return;
        }
        self.warn(e.span, over, who.text(want, &got));
    }

    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Let { pat, init } => {
                let Some(t) = &pat.ty else { return };
                self.names(t);
                if let Some(e) = init {
                    self.expect(e, &t.text, false, &Who::Value(pat.label()), s.span);
                }
            }
            StmtKind::Fn(f) => self.func(f),
            StmtKind::Assign { op, target, value } => {
                let Some((name, want)) = self.target(target) else { return };
                match op {
                    None => self.expect(value, &want, false, &Who::Value(name), s.span),
                    Some(o) => {
                        let got = self.t.binary(*o, &self.t.expr(target), &self.t.expr(value));
                        if !got.is_empty() && self.clash(&got, &want) {
                            self.warn(value.span, s.span, Who::Value(name).text(&want, &got));
                        }
                    }
                }
            }
            StmtKind::AssignPat { pat, value } => self.assign_pat(pat, value, s.span),
            _ => {}
        }
    }

    /// a variable with a declared type: its name and the type
    fn target(&self, e: &Expr) -> Option<(String, String)> {
        let ExprKind::Var(n) = &e.kind else { return None };
        let i = self.t.sym_at(e.span.start).filter(|i| self.t.declared[*i])?;
        Some((n.clone(), self.t.sym[i].clone()))
    }

    /// [a, b] = [x, y]: each variable with its item, where the value is written out
    fn assign_pat(&mut self, p: &Pattern, e: &Expr, over: Span) {
        match (&p.kind, &e.kind) {
            (PatKind::List(ps, _), ExprKind::List(items)) => {
                for (p, e) in ps.iter().zip(items) {
                    self.assign_pat(p, e, over);
                }
            }
            (PatKind::Target(t), _) => {
                if let Some((name, want)) = self.target(t) {
                    self.expect(e, &want, false, &Who::Value(name), over);
                }
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- functions

    fn func(&mut self, f: &FnDef) {
        for p in &f.params {
            let Some(t) = p.declared() else { continue };
            self.names(t);
            if let Some(d) = p.default() {
                self.expect(d, &t.text, false, &Who::Value(p.inner().label()), p.span);
            }
        }
        let Some(r) = &f.ret else { return };
        self.names(r);
        let name = f.name.as_ref().map_or("fn", |n| n.text.as_str());
        let who = Who::Ret(String::from(name));
        let mut o = Own::default();
        own(&f.body.stmts, &mut o);
        for s in &o.returns {
            match &s.kind {
                StmtKind::Return(Some(e)) => self.expect(e, &r.text, false, &who, s.span),
                _ if self.clash("nil", &r.text) => self.warn(s.span, s.span, who.text(&r.text, "nil")),
                _ => {}
            }
        }
        if o.returns.is_empty() && !o.open && self.clash("nil", &r.text) && !self.throws(f, 0) {
            let at = f.name.as_ref().map_or(Span { end: f.span.start + 2, ..f.span }, |n| n.span);
            self.warn(at, f.span, tf!("{} soll {} zurückgeben, hat aber kein return mit einem Wert", name, r.text));
        }
    }

    /// (S7b) a function that never ends normally: it has no return, and its last statement throws or
    /// calls a fn of the file that is one (depth: how many calls that is)
    fn throws(&mut self, f: &FnDef, depth: u32) -> bool {
        let mut o = Own::default();
        own(&f.body.stmts, &mut o);
        match f.body.stmts.last().map(|s| &s.kind) {
            _ if !o.returns.is_empty() || depth > 8 => false,
            Some(StmtKind::Throw(_)) => true,
            Some(StmtKind::Expr(Expr { kind: ExprKind::Call(g, _), .. })) if matches!(g.kind, ExprKind::Var(_)) => {
                let Some(i) = self.t.sym_at(g.span.start) else { return false };
                let (prog, t) = (self.prog, self.t);
                let defs = self.defs.get_or_insert_with(|| defs(prog, t));
                let g = defs.get(&i).copied();
                g.is_some_and(|g| self.throws(g, depth + 1))
            }
            _ => false,
        }
    }

    /// a call of the fn `name` (written at `at`) with these arguments at sp
    fn call(&mut self, sp: Span, at: Span, name: &str, sig: &Sig, args: &[Expr]) {
        let mut filled = alloc::vec![false; sig.params.len()];
        for (i, a) in args.iter().enumerate() {
            let (j, v) = match &a.kind {
                ExprKind::Named(n, v) => match sig.params.iter().position(|p| p.name == n.text) {
                    Some(j) if !filled[j] => (j, &**v),
                    // (check.rs warns: it throws)
                    _ => return,
                },
                // (extra ones are dropped)
                _ if i >= sig.params.len() => continue,
                _ => (i, a),
            };
            filled[j] = true;
            let p = &sig.params[j];
            self.expect(v, &p.ty, p.optional, &Who::Arg(String::from(name), p.name.clone()), sp);
        }
        let missing = sig.params.iter().zip(&filled).find(|(p, f)| !**f && !p.optional && !p.ty.is_empty() && self.clash("nil", &p.ty));
        if let Some((p, _)) = missing {
            self.warn(at, sp, tf!("{}: der Parameter {} fehlt", name, p.name));
        }
    }
}

/// (S7b) the fns of the file that nothing assigns to, by their symbols
fn defs<'a>(prog: &'a Program, t: &Types) -> BTreeMap<usize, &'a FnDef> {
    let mut out = BTreeMap::new();
    let mut add = |n: &Name, f: &'a FnDef| {
        if let Some(i) = t.decl(n.span.start).filter(|i| t.fns.contains_key(i)) {
            out.insert(i, f);
        }
    };
    visit(&prog.body, &mut |n| match n {
        Node::Stmt(Stmt { kind: StmtKind::Fn(f @ FnDef { name: Some(n), .. }), .. }) => add(n, f),
        Node::Stmt(Stmt { kind: StmtKind::Let { pat: Pattern { kind: PatKind::Name(n), .. }, init: Some(Expr { kind: ExprKind::Fn(f), .. }) }, .. }) => add(n, f),
        _ => {}
    });
    out
}

/// the T of the list<T> a list literal is for: want itself or the one list in a union (None: a list
/// without T, several, or none)
fn item_type(want: &str) -> Option<String> {
    let lists: Vec<&str> = api::alternatives(want).into_iter().filter(|t| *t == "list" || *t == "any" || t.starts_with("list<")).collect();
    match lists.as_slice() {
        [one] => api::list_of(one).map(String::from),
        _ => None,
    }
}

/// the returns of a function's own body, and whether it may never end normally: it throws
/// somewhere or has a while true { }
#[derive(Default)]
struct Own<'a> {
    returns: Vec<&'a Stmt>,
    open: bool,
}

/// the statements of a function without those of the functions inside it
fn own<'a>(stmts: &'a [Stmt], o: &mut Own<'a>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Return(_) => o.returns.push(s),
            StmtKind::Throw(_) => o.open = true,
            StmtKind::If { arms, els } => {
                arms.iter().for_each(|(_, b)| own(&b.stmts, o));
                if let Some(b) = els {
                    own(&b.stmts, o);
                }
            }
            StmtKind::While { cond, body } => {
                o.open |= matches!(cond.kind, ExprKind::Bool(true) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_));
                own(&body.stmts, o);
            }
            StmtKind::For { body, .. } => own(&body.stmts, o),
            StmtKind::Try { body, catch, .. } => {
                own(&body.stmts, o);
                own(&catch.stmts, o);
            }
            StmtKind::Block(b) => own(&b.stmts, o),
            _ => {}
        }
    }
}
