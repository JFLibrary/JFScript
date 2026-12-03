// lsapi -- (S2) the host's description (api.rs) in the language services: which type an
// expression has, the members after a dot, hover and signatures of host members, and the
// diagnostics for unknown members of a known host type.  Simple and honest (G3): a type is
// known only where the description says it, never guessed; where it is not known, the services
// say what they said before S2.
//
//   infer(&prog, &idx, &ask) -> Types   the type of each symbol of the Index: a let's initializer
//                    (when every assignment to it in the file has the same type), a for
//                    variable over a list<T> (T), the parameter of a function given to
//                    obj.on("event", fn(e) { .. }) (the event's type); parameters, catch
//                    variables and the rest are not known
//   Types::expr(e)   the type of an expression: literals, names (the symbol's, a host value's),
//                    obj.prop, obj.m(..), f(..) of a host function, l[i] of a list<T>, operators
//                    of host types (the description's), int and float arithmetic
//   Types::chain(src, toks, idx, r)   the same for the code before a dot as tokens (it may not
//                    parse while it is typed): name(.member | .call(..) | [..])* back from token r
//   diagnostics(..)  warnings: a property, method or event a known host type does not have (with
//                    the closest name: check::suggest_member), a method called as a property or
//                    the other way round, a read-only property assigned, a member of a host
//                    namespace that is not there; (S3) a removed member or name with what to take
//                    instead; with Api::check_calls a call of a host function or method whose
//                    number of arguments fits none of its forms
//
// (S3) Forms (overloads): the result of a call is the one all forms its arguments may bind to
// share (Sig::bind with the types known here, also of the arguments of a call in a chain: an
// argument whose type is not known fits every form; a named argument by its name), when none
// fits the one all forms share; else not known.  A union type has members only as "T | nil"
// (T's).  The syntax pass: the names of a pattern get the types of what they take where the
// value's type tells them (the items of a list<T>, the properties of a host type: let {x, y} =
// v of a vec), c ? a : b the type both branches share, [e for x in xs] list<T> when e's type T
// is known; diagnostics warn about named arguments of a method of a known host type that fit
// none of its forms (a host function's are errors: check.rs).
//
// (S7) Type annotations: an annotated name has its declared type, whatever is assigned to it
// (`name?: T` is T | nil, with a default T, `any` is not known), the names of an annotated pattern the types it
// tells; a call of a fn of the script that nothing assigns to has the type after its ), in a chain
// too.  Only in a script with annotations (Program::types) are also known: the results of len,
// int, float, str, type and bytes, `a ?? b` of a T | nil and a T, and a fn's name as a fn; so a
// script without them gets what it got before.  Without a description the services take an empty
// one for such a script (ls.rs).  typechk.rs warns with these types.
//
// (S7b) More in a script with annotations, and nothing in one without:
//   * what conditions tell (narrow.rs): a name has the type it has where it is read (Types::at);
//     Types::sym stays the one it has everywhere, what an assignment is checked against
//   * the results of the built-ins and of the library's functions and methods, its constants
//     (lsdoc.rs: s.split(",") is a list<str>, math.pi a float)
//   * the declared results and values of imported modules (lsmod.rs) with Ask::load
//   * Ask::certain, for the warnings (diagnostics, typechk.rs): what the services may show but a
//     value need not have at run time is left out.  The items of a list in a variable without an
//     annotation count only when no use of it can change them (kept.rs; of a list in a list never),
//     let [a, b] = xs gives a T | nil (an item that is not there), and a method of a map is not
//     known (a fn under that key comes first).  An annotation is the declaration either way
//   * the form of a host function that a union or a number goes to is not known

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::api::{self, Api, Arg, GlobalKind, Param, Sig};
use crate::ast::*;
use crate::kept::Kept;
use crate::lex::{Tok, TokKind};
use crate::ls::{Index, Loader};
use crate::lsdoc::{self, Doc};
use crate::lsmod::Module;
use crate::narrow::Narrow;
use crate::vm::Operator;
use crate::Diagnostic;

/// (S3) an argument of a call as the services see it: the name of a named one, its type ("" not
/// known)
pub(crate) type ArgTy = (Option<String>, String);

/// (S3) the targets of an assignment's pattern ([a, m.k] = ..)
fn targets<'a>(p: &'a Pattern, out: &mut Vec<&'a Expr>) {
    match &p.kind {
        PatKind::Target(e) => out.push(e),
        PatKind::List(items, rest) => {
            items.iter().for_each(|x| targets(x, out));
            if let Some(r) = rest {
                targets(r, out);
            }
        }
        PatKind::Map(entries) => entries.iter().for_each(|(_, x)| targets(x, out)),
        PatKind::Default(x, _) => targets(x, out),
        PatKind::Name(_) => {}
    }
}

/// what the code before a dot is: a value of a type, or a namespace of the host
pub(crate) enum Known {
    Ty(String),
    Ns(String),
}

/// the types of a script's symbols (see the module comment)
pub(crate) struct Types<'a> {
    pub api: &'a Api,
    /// by the symbol's index in the Index: its type ("" not known)
    pub sym: Vec<String>,
    /// the assignments to the symbol disagree: not known, for good
    mixed: Vec<bool>,
    /// (S7) an annotation declares the symbol's type
    pub declared: Vec<bool>,
    /// (S7) the fns of the script that nothing assigns to, by their symbol, with the declared types
    /// of their parameters ("" none; a pattern's name is its label) and of their result
    pub fns: BTreeMap<usize, Sig>,
    /// (S7) the script has annotations (see the module comment)
    typed: bool,
    /// (S7b) what conditions tell
    narrow: Narrow,
    /// (S7b) the imported modules whose names are known, by their variables
    pub mods: BTreeMap<usize, Module>,
    /// (S7b) Ask::certain: which variables keep their lists to themselves
    kept: Option<Vec<bool>>,
    /// the symbols by the byte of their name, to find them
    starts: Vec<(u32, usize)>,
    idx: &'a Index,
}

/// (S7b) what infer() is asked; all but api is only for a script with annotations
#[derive(Clone, Copy)]
pub(crate) struct Ask<'a> {
    pub api: &'a Api,
    /// the reader of imported files
    pub load: Option<Loader<'a>>,
    /// only what a value certainly has (see the module comment)
    pub certain: bool,
    /// what conditions and other files tell (not for warnings about a script with syntax errors: a
    /// statement that did not parse may be an assignment)
    pub flow: bool,
}

/// (S7b) the types that annotations declare, and no others
pub(crate) fn declared<'a>(prog: &Program, idx: &'a Index, api: &'a Api) -> Types<'a> {
    let n = idx.symbols.len();
    let mut starts: Vec<(u32, usize)> = idx.symbols.iter().enumerate().map(|(i, s)| (s.span.start, i)).collect();
    starts.sort_unstable();
    let typed = !prog.types.is_empty();
    let mut t = Types {
        api,
        sym: vec![String::new(); n],
        mixed: vec![false; n],
        declared: vec![false; n],
        fns: BTreeMap::new(),
        typed,
        narrow: Narrow::default(),
        mods: BTreeMap::new(),
        kept: None,
        starts,
        idx,
    };
    if typed {
        t.declare(prog);
    }
    t
}

/// see the module comment
pub(crate) fn infer<'a>(prog: &Program, idx: &'a Index, ask: &Ask<'a>) -> Types<'a> {
    let mut t = declared(prog, idx, ask.api);
    let typed = t.typed;
    if typed && ask.flow {
        t.narrow = Narrow::new(prog, idx, ask.api);
        if let Some(load) = ask.load {
            t.mods = crate::lsmod::modules(prog, idx, ask.api, load);
        }
    }
    if typed && ask.certain {
        t.kept = Some(Kept::new(prog, idx).syms);
    }
    // a function may use a top-level let declared after it: a few passes until nothing changes
    let mut stable = false;
    for _ in 0..if typed { 32 } else { 4 } {
        let before = t.sym.clone();
        for s in &prog.body {
            t.stmt(s);
        }
        if t.sym == before {
            stable = true;
            break;
        }
    }
    if typed && !stable {
        // (S7) warnings come from these types: only the declared ones are certain
        t.declared_only();
    }
    t
}

/// (S7) a declared type as the services know it: "" for any, also in a union, list for list<any>
fn known_type(ty: &str) -> &str {
    match ty {
        "list<any>" => "list",
        "promise<any>" => "promise",
        _ if api::alternatives(ty).contains(&"any") => "",
        _ => ty,
    }
}

/// (S7b) a type without what its lists hold: list<int> is a list
fn loose(ty: &str) -> String {
    let one = |t: &str| match api::promise_of(t) {
        Some(x) => format!("promise<{}>", loose(x)),
        None => String::from(api::list_of(t).map_or(t, |_| "list")),
    };
    api::alternatives(ty).into_iter().map(one).collect::<Vec<_>>().join(" | ")
}

impl Types<'_> {
    /// the symbol declared by the name at byte start
    pub(crate) fn decl(&self, start: u32) -> Option<usize> {
        let k = self.starts.partition_point(|s| s.0 < start);
        self.starts.get(k).filter(|s| s.0 == start).map(|s| s.1)
    }

    /// (S7) the types of the annotations: the names' and the functions'
    fn declare(&mut self, prog: &Program) {
        let written: BTreeSet<usize> = self.idx.uses.iter().filter(|u| u.write).filter_map(|u| u.sym).collect();
        let mut pats: Vec<(&Pattern, String)> = Vec::new();
        let mut fns: Vec<(u32, &FnDef)> = Vec::new();
        /// the annotated parameters (a left-out one of `name?: T` is nil, with a default it is that)
        fn params<'p>(f: &'p FnDef, pats: &mut Vec<(&'p Pattern, String)>) {
            for p in &f.params {
                if let Some(t) = p.declared() {
                    let ty = known_type(&t.text);
                    let nil = p.inner().optional && p.default().is_none() && !ty.is_empty() && !api::alternatives(ty).contains(&"nil");
                    pats.push((p.inner(), if nil { format!("{} | nil", ty) } else { String::from(ty) }));
                }
            }
        }
        visit(&prog.body, &mut |n| match n {
            Node::Stmt(s) => match &s.kind {
                StmtKind::Let { pat, init } => {
                    if let Some(t) = &pat.ty {
                        pats.push((pat, String::from(known_type(&t.text))));
                    }
                    if let (PatKind::Name(n), Some(Expr { kind: ExprKind::Fn(f), .. })) = (&pat.kind, init) {
                        fns.push((n.span.start, f));
                    }
                }
                StmtKind::Fn(f) => {
                    params(f, &mut pats);
                    if let Some(n) = &f.name {
                        fns.push((n.span.start, f));
                    }
                }
                _ => {}
            },
            Node::Expr(Expr { kind: ExprKind::Fn(f), .. }) => params(f, &mut pats),
            _ => {}
        });
        for (p, ty) in pats {
            self.bind(p, &ty);
            let mut names = Vec::new();
            p.names(&mut names);
            for n in names {
                if let Some(i) = self.decl(n.span.start) {
                    // (a name in a pattern whose type the annotation does not tell is as before)
                    self.declared[i] = matches!(p.kind, PatKind::Name(_)) || !self.sym[i].is_empty();
                }
            }
        }
        for (at, f) in fns {
            let Some(i) = self.decl(at).filter(|i| !written.contains(i)) else { continue };
            let params = f
                .params
                .iter()
                .map(|p| Param {
                    name: p.inner().label(),
                    ty: p.declared().map_or(String::new(), |t| String::from(known_type(&t.text))),
                    default: None,
                    rest: false,
                    optional: p.inner().optional || p.default().is_some(),
                })
                .collect();
            let ret = f.ret.as_ref().map_or(String::new(), |t| String::from(known_type(&t.text)));
            self.fns.insert(i, Sig { params, ret });
        }
    }

    /// (S7) forget the types that no annotation declares
    pub(crate) fn declared_only(&mut self) {
        for (i, t) in self.sym.iter_mut().enumerate() {
            if !self.declared[i] {
                t.clear();
            }
        }
    }

    /// (S7) the symbol the name at byte start means (a use)
    pub(crate) fn sym_at(&self, start: u32) -> Option<usize> {
        self.idx.use_from(start).and_then(|u| u.sym)
    }

    fn set(&mut self, sym: Option<usize>, ty: String) {
        if let Some(i) = sym
            && !self.mixed[i]
            && !self.declared[i]
        {
            self.sym[i] = self.sure(i, ty);
        }
    }

    /// (S7b) with Ask::certain the type of a value in the variable i without an annotation: what its
    /// lists hold only as far as nothing else gets at them (kept.rs)
    fn sure(&self, i: usize, ty: String) -> String {
        match &self.kept {
            Some(k) if ty.contains("list<") => match api::list_of(&ty) {
                Some(item) if k[i] && api::alternatives(&ty).len() == 1 => format!("list<{}>", loose(item)),
                _ => loose(&ty),
            },
            _ => ty,
        }
    }

    /// (S7b) the type of symbol i where its name is read at byte pos (narrow.rs)
    pub(crate) fn at(&self, i: usize, pos: u32) -> String {
        self.narrow.ty(self.api, i, pos, &self.sym[i])
    }

    /// an assignment of a value of type ty to the symbol: a different one makes it unknown
    fn assigned(&mut self, sym: Option<usize>, ty: &str) {
        if let Some(i) = sym
            && !self.declared[i]
            && self.sym[i] != self.sure(i, String::from(ty))
        {
            self.mixed[i] = true;
            self.sym[i] = String::new();
        }
    }

    fn block(&mut self, b: &Block) {
        for s in &b.stmts {
            self.stmt(s);
        }
    }

    fn func(&mut self, f: &FnDef) {
        for p in &f.params {
            self.pattern_walk(p);
        }
        self.block(&f.body);
    }

    /// (S3) the expressions in a pattern (defaults, targets)
    fn pattern_walk(&mut self, p: &Pattern) {
        match &p.kind {
            PatKind::Name(_) => {}
            PatKind::List(items, rest) => {
                for x in items {
                    self.pattern_walk(x);
                }
                if let Some(r) = rest {
                    self.pattern_walk(r);
                }
            }
            PatKind::Map(entries) => entries.iter().for_each(|(_, x)| self.pattern_walk(x)),
            PatKind::Default(x, e) => {
                self.expr_walk(e);
                self.pattern_walk(x);
            }
            PatKind::Target(e) => self.expr_walk(e),
        }
    }

    /// (S3) the names of a pattern that takes a value of type ty: a name the type, the items of a
    /// list<T> T (the rest a list<T>), the entries of a host type its properties' types
    fn bind(&mut self, p: &Pattern, ty: &str) {
        match &p.kind {
            PatKind::Name(n) => {
                let sym = self.decl(n.span.start);
                self.set(sym, String::from(ty));
            }
            // (S7b) certain: the default when it is nil, so of one type only when both are
            PatKind::Default(x, e) if self.kept.is_some() => {
                let t: Vec<&str> = api::alternatives(ty).into_iter().filter(|t| *t != "nil").collect();
                let t = t.join(" | ");
                let same = !t.is_empty() && self.expr(e) == t;
                self.bind(x, if same { &t } else { "" });
            }
            PatKind::Default(x, _) => self.bind(x, ty),
            PatKind::List(items, rest) => {
                let item = api::list_of(api::member_type(ty)).unwrap_or("");
                // (S7b) certain: an item that is not there is nil
                let open = self.kept.is_some() && !item.is_empty() && !api::alternatives(item).contains(&"nil");
                let got = if open { format!("{} | nil", item) } else { String::from(item) };
                for x in items {
                    self.bind(x, &got);
                }
                if let Some(r) = rest {
                    let l = if item.is_empty() { String::from("list") } else { format!("list<{}>", item) };
                    self.bind(r, &l);
                }
            }
            PatKind::Map(entries) => {
                let t = self.api.get_type(api::member_type(ty));
                for (k, x) in entries {
                    let pt = t.and_then(|t| t.find_prop(&k.text)).map_or(String::new(), |p| p.ty.clone());
                    self.bind(x, &pt);
                }
            }
            PatKind::Target(_) => {}
        }
    }

    /// the variables of a for loop or a comprehension's clause: the item of a list<T> (with an
    /// index: int), a range's int
    fn for_vars(&mut self, a: &Pattern, b: Option<&Pattern>, src: &ForSrc) {
        match src {
            ForSrc::Each(e) => {
                self.expr_walk(e);
                let item = String::from(api::list_of(api::member_type(&self.expr(e))).unwrap_or(""));
                match b {
                    None => self.bind(a, &item),
                    Some(b) => {
                        // (an index of a list; a map's key is not known)
                        self.bind(b, &item);
                        self.bind(a, if item.is_empty() { "" } else { "int" });
                    }
                }
            }
            ForSrc::Range(lo, hi) => {
                self.expr_walk(lo);
                self.expr_walk(hi);
                self.bind(a, "int");
            }
        }
        self.pattern_walk(a);
        if let Some(b) = b {
            self.pattern_walk(b);
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Let { pat, init } => {
                let ty = match init {
                    Some(e) => {
                        self.expr_walk(e);
                        self.expr(e)
                    }
                    None => String::new(),
                };
                self.pattern_walk(pat);
                if pat.ty.is_none() {
                    self.bind(pat, &ty);
                }
            }
            StmtKind::AssignPat { pat, value } => {
                self.expr_walk(value);
                self.pattern_walk(pat);
                // (a variable assigned through a pattern: its type is not known any more)
                let mut leaves: Vec<&Expr> = Vec::new();
                targets(pat, &mut leaves);
                for t in leaves {
                    if let ExprKind::Var(_) = &t.kind {
                        let sym = self.idx.use_from(t.span.start).and_then(|u| u.sym);
                        self.assigned(sym, "");
                    }
                }
            }
            StmtKind::Fn(f) => self.func(f),
            StmtKind::If { arms, els } => {
                for (c, b) in arms {
                    self.expr_walk(c);
                    self.block(b);
                }
                if let Some(b) = els {
                    self.block(b);
                }
            }
            StmtKind::While { cond, body } => {
                self.expr_walk(cond);
                self.block(body);
            }
            StmtKind::For { a, b, src, body } => {
                self.for_vars(a, b.as_ref(), src);
                self.block(body);
            }
            StmtKind::Return(Some(e)) | StmtKind::Throw(e) | StmtKind::Expr(e) => self.expr_walk(e),
            StmtKind::Try { body, catch, .. } => {
                self.block(body);
                self.block(catch);
            }
            StmtKind::Assign { op, target, value } => {
                self.expr_walk(target);
                self.expr_walk(value);
                if let ExprKind::Var(_) = &target.kind {
                    let sym = self.idx.use_from(target.span.start).and_then(|u| u.sym);
                    let v = self.expr(value);
                    let ty = match op {
                        None => v,
                        Some(o) => self.binary(*o, &self.expr(target), &v),
                    };
                    self.assigned(sym, &ty);
                }
            }
            StmtKind::Block(b) => self.block(b),
            _ => {}
        }
    }

    /// the statements inside an expression (fn literals) and the parameters of handlers
    fn expr_walk(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Interp(v) | ExprKind::List(v) => v.iter().for_each(|x| self.expr_walk(x)),
            ExprKind::Map(kv) => kv.iter().for_each(|(k, v)| {
                self.expr_walk(k);
                self.expr_walk(v);
            }),
            ExprKind::Fn(f) => self.func(f),
            ExprKind::Unary(_, a) | ExprKind::Field(a, _) => self.expr_walk(a),
            ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => {
                self.expr_walk(a);
                self.expr_walk(b);
            }
            ExprKind::Call(f, args) => {
                self.expr_walk(f);
                args.iter().for_each(|x| self.expr_walk(x));
            }
            ExprKind::Method(obj, name, args) => {
                self.expr_walk(obj);
                // obj.on("event", fn(e) { .. }): e is the event's object
                if (name.text == "on" || name.text == "off")
                    && let (Some(Expr { kind: ExprKind::Str(ev), .. }), Some(Expr { kind: ExprKind::Fn(f), .. })) = (args.first(), args.get(1))
                {
                    let ty = self.expr(obj);
                    let et = self.api.get_type(api::member_type(&ty)).and_then(|t| t.find_event(ev)).map(|x| x.ty.clone());
                    if let (Some(et), Some(p)) = (et, f.params.first().filter(|p| p.declared().is_none())) {
                        self.bind(p, &et);
                    }
                }
                args.iter().for_each(|x| self.expr_walk(x));
            }
            ExprKind::Cond(c, a, b) => {
                self.expr_walk(c);
                self.expr_walk(a);
                self.expr_walk(b);
            }
            ExprKind::Named(_, a) => self.expr_walk(a),
            ExprKind::Comp(x, clauses) => {
                for c in clauses {
                    match c {
                        Clause::For { a, b, src } => self.for_vars(a, b.as_ref(), src),
                        Clause::If(c) => self.expr_walk(c),
                    }
                }
                self.expr_walk(x);
            }
            ExprKind::Nil | ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Var(_) => {}
        }
    }

    /// the host namespace an expression names (log, a.b), if it is one
    fn namespace(&self, e: &Expr) -> Option<String> {
        match &e.kind {
            ExprKind::Var(n) => {
                let script = self.idx.use_from(e.span.start).and_then(|u| u.sym).is_some();
                (!script && self.api.is_namespace(n)).then(|| n.clone())
            }
            ExprKind::Field(o, name) => {
                let full = format!("{}.{}", self.namespace(o)?, name.text);
                self.api.is_namespace(&full).then_some(full)
            }
            _ => None,
        }
    }

    /// the type of a global name of the host ("" a function, a namespace or nothing known)
    fn global(&self, name: &str) -> String {
        match self.api.global(name).map(|g| &g.kind) {
            Some(GlobalKind::Value(t)) => t.clone(),
            Some(GlobalKind::Func(_)) => String::from("fn"),
            _ => String::new(),
        }
    }

    /// the result of a host function (namespaced or not); args: the types of the call's
    /// arguments when they are there
    fn func_ret(&self, name: &str, args: Option<&[ArgTy]>) -> String {
        self.ret_of(&self.api.sigs(name), args)
    }

    /// (S3) the arguments of a call as (name of a named one, type)
    fn args_of(&self, args: &[Expr]) -> Vec<ArgTy> {
        args.iter()
            .map(|a| match &a.kind {
                ExprKind::Named(n, v) => (Some(n.text.clone()), self.expr(v)),
                _ => (None, self.expr(a)),
            })
            .collect()
    }

    /// (S3) the result of a call of one of these forms: the one all forms the arguments may bind
    /// to share (their types as far as known: an argument of a type not known fits every form,
    /// so that is no guess), else the one all forms share, else not known
    fn ret_of(&self, forms: &[&Sig], args: Option<&[ArgTy]>) -> String {
        if forms.len() == 1 {
            return forms[0].ret.clone();
        }
        let same = |fs: &[&Sig]| match fs.first() {
            Some(f) if fs.iter().all(|x| x.ret == f.ret) => f.ret.clone(),
            _ => String::new(),
        };
        if let Some(tys) = args {
            // (S7b) an int | nil or a number goes to the form of what it is at run time: in a script
            // with annotations it counts as not known
            let one = |t: &str| t != "number" && api::alternatives(t).len() == 1;
            let a: Vec<Arg> = tys.iter().map(|(n, t)| Arg { name: n.as_deref(), ty: if !self.typed || one(t) { t } else { "" } }).collect();
            let fit: Vec<&Sig> = forms.iter().copied().filter(|s| s.bind(&a).is_ok()).collect();
            if !fit.is_empty() {
                return same(&fit);
            }
        }
        same(forms)
    }

    /// (S7) the result of a built-in function, in a script with annotations, (S7b) from lsdoc.rs
    fn builtin_ret(&self, name: &str) -> String {
        let d = lsdoc::doc(name).filter(|_| self.typed && !name.contains('.') && self.api.global(name).is_none());
        d.map_or(String::new(), |d| d.result("", &[]))
    }

    /// (S7b) the name of a library module (math), in a script with annotations: neither the script
    /// (the caller looks) nor the host has it
    fn is_lib(&self, name: &str) -> bool {
        self.typed && lsdoc::MODULES.contains(&name) && self.api.global(name).is_none() && !self.api.is_namespace(name)
    }

    /// (S7b) the library module an expression names
    fn lib(&self, e: &Expr) -> Option<&str> {
        let ExprKind::Var(n) = &e.kind else { return None };
        let script = self.idx.use_from(e.span.start).is_none_or(|u| u.sym.is_some());
        // (the name of MODULES: it outlives the expression)
        lsdoc::MODULES.iter().find(|m| *m == n && !script && self.is_lib(n)).copied()
    }

    /// (S7b) the result of math.sqrt(x), list.range(0, n), list.pop(l)
    fn lib_ret(&self, module: &str, name: &str, args: &[ArgTy]) -> String {
        let Some(d) = lsdoc::doc(&format!("{}.{}", module, name)).filter(|d| d.params.is_some()) else { return String::new() };
        let tys: Vec<&str> = args.iter().map(|a| a.1.as_str()).collect();
        if d.recv.is_empty() {
            return d.result("", &tys);
        }
        // (a method as a function: its object by position or by name)
        let list = args.iter().position(|a| a.0.as_deref().is_none_or(|n| n == d.recv)).map_or("", |i| tys[i]);
        d.result(api::member_type(list), &[])
    }

    /// (S7b) math.pi
    fn lib_const(module: &str, name: &str) -> String {
        let d: Option<&Doc> = lsdoc::doc(&format!("{}.{}", module, name)).filter(|d| d.params.is_none());
        String::from(d.map_or("", |d| d.ret))
    }

    /// (S7b) the result of a method of the library on a value of type ty, in a script with
    /// annotations
    fn method_ret(&self, ty: &str, name: &str) -> String {
        let t = api::member_type(ty);
        let base = api::list_of(t).map_or(t, |_| "list");
        if !self.typed || !matches!(base, "str" | "list" | "bytes" | "map") || (base == "map" && self.kept.is_some()) {
            return String::new();
        }
        let d = lsdoc::doc(&format!("{}.{}", base, name)).filter(|d| !d.recv.is_empty());
        d.map_or(String::new(), |d| d.result(t, &[]))
    }

    /// (S7b) the imported module a variable holds, when its names are known
    pub(crate) fn module(&self, e: &Expr) -> Option<&Module> {
        match &e.kind {
            ExprKind::Var(_) if !self.mods.is_empty() => self.sym_at(e.span.start).and_then(|i| self.mods.get(&i)),
            _ => None,
        }
    }

    /// the type of a member (prop or method's result) of type ty
    fn member(&self, ty: &str, name: &str, call: Option<Option<&[ArgTy]>>) -> String {
        let Some(t) = self.api.get_type(api::member_type(ty)) else {
            return if call.is_some() { self.method_ret(ty, name) } else { String::new() };
        };
        match call {
            Some(args) => self.ret_of(&t.sigs(name), args),
            None => t.find_prop(name).map_or(String::new(), |p| p.ty.clone()),
        }
    }

    /// a op b of these types: numbers as the VM computes them, host types by their operators
    pub(crate) fn binary(&self, op: BinOp, a: &str, b: &str) -> String {
        let num = |t: &str| t == "int" || t == "float";
        let o = match op {
            BinOp::Add => Operator::Add,
            BinOp::Sub => Operator::Sub,
            BinOp::Mul => Operator::Mul,
            BinOp::Div => Operator::Div,
            BinOp::Rem => Operator::Rem,
            BinOp::Lt => Operator::Lt,
            BinOp::Le => Operator::Le,
            BinOp::Gt => Operator::Gt,
            BinOp::Ge => Operator::Ge,
            BinOp::Eq | BinOp::Ne => return String::from("bool"),
            BinOp::Coalesce if a == b => return String::from(a),
            // (S7) a T | nil ?? a T
            BinOp::Coalesce if self.typed && !a.is_empty() && api::member_type(a) == b => return String::from(b),
            BinOp::Coalesce => return String::new(),
            BinOp::And | BinOp::Or => return String::new(),
        };
        if num(a) && num(b) {
            return String::from(match o {
                Operator::Lt | Operator::Le | Operator::Gt | Operator::Ge => "bool",
                _ if a == "int" && b == "int" => "int",
                _ => "float",
            });
        }
        if a == "str" && b == "str" && o == Operator::Add {
            return String::from("str");
        }
        String::from(self.api.op_result(o, a, b).unwrap_or(""))
    }

    /// see the module comment
    pub(crate) fn expr(&self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Nil => String::from("nil"),
            ExprKind::Bool(_) => String::from("bool"),
            ExprKind::Int(_) => String::from("int"),
            ExprKind::Float(_) => String::from("float"),
            ExprKind::Str(_) | ExprKind::Interp(_) => String::from("str"),
            ExprKind::List(_) => String::from("list"),
            ExprKind::Map(_) => String::from("map"),
            ExprKind::Fn(_) => String::from("fn"),
            ExprKind::Var(n) => match self.idx.use_from(e.span.start).and_then(|u| u.sym) {
                Some(i) if self.sym[i].is_empty() && !self.declared[i] && self.fns.contains_key(&i) => String::from("fn"),
                Some(i) => self.at(i, e.span.start),
                None if self.idx.use_from(e.span.start).is_some() => self.global(n),
                None => self.idx.resolve(n, e.span.start).map_or_else(|| self.global(n), |i| self.at(i, e.span.start)),
            },
            ExprKind::Field(obj, name) => match (self.namespace(obj), self.module(obj), self.lib(obj)) {
                (Some(ns), _, _) => self.global(&format!("{}.{}", ns, name.text)),
                (_, Some(m), _) => m.vals.get(&name.text).cloned().unwrap_or_default(),
                (_, _, Some(m)) => Self::lib_const(m, &name.text),
                _ => self.member(&self.expr(obj), &name.text, None),
            },
            ExprKind::Method(obj, name, args) => {
                let tys = self.args_of(args);
                match (self.namespace(obj), self.module(obj), self.lib(obj)) {
                    (Some(ns), _, _) => self.func_ret(&format!("{}.{}", ns, name.text), Some(&tys)),
                    (_, Some(m), _) => m.fns.get(&name.text).map_or(String::new(), |s| s.ret.clone()),
                    (_, _, Some(m)) => self.lib_ret(m, &name.text, &tys),
                    _ => self.member(&self.expr(obj), &name.text, Some(Some(&tys))),
                }
            }
            ExprKind::Call(f, args) => match &f.kind {
                ExprKind::Var(n) => match self.sym_at(f.span.start) {
                    // (S7) a fn of the script: its declared result
                    Some(i) => self.fns.get(&i).map_or(String::new(), |s| s.ret.clone()),
                    None => {
                        let tys = self.args_of(args);
                        let ret = self.func_ret(n, Some(&tys));
                        if ret.is_empty() { self.builtin_ret(n) } else { ret }
                    }
                },
                _ => String::new(),
            },
            ExprKind::Index(obj, _) => String::from(api::list_of(api::member_type(&self.expr(obj))).unwrap_or("")),
            ExprKind::Binary(op, a, b) => self.binary(*op, &self.expr(a), &self.expr(b)),
            ExprKind::Unary(UnOp::Neg, a) => {
                let t = self.expr(a);
                if t == "int" || t == "float" { t } else { String::from(self.api.op_result(Operator::Neg, "", &t).unwrap_or("")) }
            }
            // (S3) await of a promise<T> is a T, of a promise without T not known, of the rest
            // the value itself
            ExprKind::Unary(UnOp::Await, a) => {
                let t = self.expr(a);
                match api::promise_of(&t) {
                    Some(x) => String::from(x),
                    None if t == "promise" => String::new(),
                    None => t,
                }
            }
            ExprKind::Unary(_, _) => String::from("bool"),
            // (S3) the type both branches share; a named argument's value; a list from a loop
            ExprKind::Cond(_, a, b) => {
                let (x, y) = (self.expr(a), self.expr(b));
                if x == y { x } else { String::new() }
            }
            ExprKind::Named(_, v) => self.expr(v),
            ExprKind::Comp(x, _) => {
                let t = self.expr(x);
                if t.is_empty() { String::from("list") } else { format!("list<{}>", t) }
            }
        }
    }

    // ---------------------------------------------------------------- the code before a dot

    /// the type of the code that ends at token r of the full token list (see the module comment)
    pub(crate) fn chain(&self, src: &str, toks: &[Tok], r: usize) -> Option<Known> {
        self.chain_in(src, toks, r, 0)
    }

    /// chain(); depth: how many calls' arguments it is inside (their types are looked at to a
    /// few levels only)
    fn chain_in(&self, src: &str, toks: &[Tok], r: usize, depth: u32) -> Option<Known> {
        enum Step {
            Member(String),
            Call(String, Vec<ArgTy>),
            Index,
        }
        /// what the code up to a step is: (S7b) also a library module or an imported one
        enum Cur<'m> {
            Is(Known),
            Lib(String),
            Mod(&'m Module),
        }
        let text = |t: &Tok| &src[t.start as usize..t.end as usize];
        let prev = |k: usize| (0..k).rev().find(|&j| !matches!(toks[j].kind, TokKind::Space | TokKind::Newline | TokKind::Comment | TokKind::Eof));
        // the matching opener of the closer at k
        let open = |k: usize, close: TokKind, opener: TokKind| -> Option<usize> {
            let mut depth = 0i32;
            for j in (0..=k).rev() {
                if toks[j].kind == close {
                    depth += 1;
                } else if toks[j].kind == opener {
                    depth -= 1;
                    if depth == 0 {
                        return Some(j);
                    }
                }
            }
            None
        };
        let mut steps: Vec<Step> = Vec::new();
        let mut k = r;
        // the start: Ok((name, start, the arguments' types when called)) or a str literal
        let start: Result<(String, u32, Option<Vec<ArgTy>>), ()> = loop {
            let t = toks[k];
            match t.kind {
                TokKind::Ident => {
                    let name = String::from(text(&t));
                    match prev(k) {
                        Some(d) if toks[d].kind == TokKind::Dot => {
                            steps.push(Step::Member(name));
                            k = prev(d)?;
                        }
                        _ => break Ok((name, t.start, None)),
                    }
                }
                TokKind::RParen => {
                    let o = open(k, TokKind::RParen, TokKind::LParen)?;
                    let f = prev(o).filter(|&j| toks[j].kind == TokKind::Ident)?;
                    let name = String::from(text(&toks[f]));
                    let args = self.args_in(src, toks, o, k, true, depth + 1);
                    match prev(f) {
                        Some(d) if toks[d].kind == TokKind::Dot => {
                            steps.push(Step::Call(name, args));
                            k = prev(d)?;
                        }
                        _ => break Ok((name, toks[f].start, Some(args))),
                    }
                }
                TokKind::RBracket => {
                    let o = open(k, TokKind::RBracket, TokKind::LBracket)?;
                    steps.push(Step::Index);
                    k = prev(o)?;
                }
                TokKind::Str | TokKind::StrTail => break Err(()),
                _ => return None,
            }
        };
        let ty = |t: String| Cur::Is(Known::Ty(t));
        let mut cur = match start {
            Err(()) => ty(String::from("str")),
            Ok((name, at, called)) => {
                let sym = self.idx.sym_of(&name, at);
                match (sym, called) {
                    (Some(i), None) => match self.mods.get(&i) {
                        Some(m) => Cur::Mod(m),
                        None => ty(self.at(i, at)),
                    },
                    // (S7) a fn of the script with a declared result
                    (Some(i), Some(_)) => ty(self.fns.get(&i).map(|s| s.ret.clone()).filter(|t| !t.is_empty())?),
                    (None, Some(args)) => {
                        let ret = self.func_ret(&name, Some(&args));
                        ty(if ret.is_empty() { self.builtin_ret(&name) } else { ret })
                    }
                    (None, None) if self.api.is_namespace(&name) => Cur::Is(Known::Ns(name)),
                    (None, None) if self.is_lib(&name) => Cur::Lib(name),
                    (None, None) => ty(self.global(&name)),
                }
            }
        };
        for s in steps.into_iter().rev() {
            cur = match (cur, s) {
                (Cur::Is(Known::Ns(ns)), Step::Member(m)) => {
                    let full = format!("{}.{}", ns, m);
                    if self.api.is_namespace(&full) { Cur::Is(Known::Ns(full)) } else { ty(self.global(&full)) }
                }
                (Cur::Is(Known::Ns(ns)), Step::Call(m, args)) => ty(self.func_ret(&format!("{}.{}", ns, m), Some(&args))),
                (Cur::Is(Known::Ty(t)), Step::Member(m)) => ty(self.member(&t, &m, None)),
                (Cur::Is(Known::Ty(t)), Step::Call(m, args)) => ty(self.member(&t, &m, Some(Some(&args)))),
                (Cur::Is(Known::Ty(t)), Step::Index) => ty(String::from(api::list_of(api::member_type(&t)).unwrap_or(""))),
                (Cur::Lib(l), Step::Member(m)) => ty(Self::lib_const(&l, &m)),
                (Cur::Lib(l), Step::Call(m, args)) => ty(self.lib_ret(&l, &m, &args)),
                (Cur::Mod(x), Step::Member(m)) => ty(x.vals.get(&m).cloned()?),
                (Cur::Mod(x), Step::Call(m, _)) => ty(x.fns.get(&m).map(|s| s.ret.clone())?),
                (Cur::Is(Known::Ns(_)) | Cur::Lib(_) | Cur::Mod(_), Step::Index) => return None,
            };
            if matches!(&cur, Cur::Is(Known::Ty(t)) if t.is_empty()) {
                return None;
            }
        }
        match cur {
            Cur::Is(Known::Ty(t)) if t.is_empty() => None,
            Cur::Is(k) => Some(k),
            // (its names: ls.rs lists them, with a description and without)
            Cur::Lib(_) | Cur::Mod(_) => None,
        }
    }

    /// (S3) the types of the arguments after the ( at token open of the full token list up to
    /// token end: those followed by a comma and, with last (a call that is closed at end), the one
    /// after the last comma; each a literal's ("int", "str", "list" ..), a name's or a chain's
    /// (`m`, `doc.page`, `cube(1)`), else "" (not known)
    pub(crate) fn arg_types(&self, src: &str, toks: &[Tok], open: usize, end: usize, last: bool) -> Vec<ArgTy> {
        self.args_in(src, toks, open, end, last, 0)
    }

    fn args_in(&self, src: &str, toks: &[Tok], open: usize, end: usize, last: bool, depth: u32) -> Vec<ArgTy> {
        let mut out = Vec::new();
        let mut seg: Vec<usize> = Vec::new();
        let (mut level, mut commas) = (0i32, 0usize);
        for j in open + 1..end.min(toks.len()) {
            match toks[j].kind {
                TokKind::Space | TokKind::Newline | TokKind::Comment | TokKind::Eof => continue,
                TokKind::LParen | TokKind::LBracket | TokKind::LBrace | TokKind::StrHead => level += 1,
                TokKind::RParen | TokKind::RBracket | TokKind::RBrace | TokKind::StrTail => level -= 1,
                TokKind::Comma if level == 0 => {
                    out.push(self.arg_type(src, toks, &seg, depth));
                    seg.clear();
                    commas += 1;
                    continue;
                }
                _ => {}
            }
            seg.push(j);
        }
        if last && (!seg.is_empty() || commas > 0) {
            out.push(self.arg_type(src, toks, &seg, depth));
        }
        out
    }

    /// the type of one argument, its tokens' indexes in seg (see arg_types); (S3) a named one
    /// (`width: 2`) with its name
    fn arg_type(&self, src: &str, toks: &[Tok], seg: &[usize], depth: u32) -> ArgTy {
        if seg.len() >= 2 && toks[seg[0]].kind == TokKind::Ident && toks[seg[1]].kind == TokKind::Colon {
            let name = String::from(&src[toks[seg[0]].start as usize..toks[seg[0]].end as usize]);
            return (Some(name), self.value_type(src, toks, &seg[2..], depth));
        }
        (None, self.value_type(src, toks, seg, depth))
    }

    /// the type of an argument's value from its tokens
    fn value_type(&self, src: &str, toks: &[Tok], seg: &[usize], depth: u32) -> String {
        let kind = |i: usize| toks[seg[i]].kind;
        let lit = |k: TokKind| -> &'static str {
            match k {
                TokKind::Int => "int",
                TokKind::Float => "float",
                TokKind::Str => "str",
                TokKind::True | TokKind::False => "bool",
                TokKind::Nil => "nil",
                _ => "",
            }
        };
        // the bracket that opens at the first token closes at the last
        let whole = |open: TokKind, close: TokKind| -> bool {
            let mut level = 0i32;
            for i in 0..seg.len() {
                if kind(i) == open {
                    level += 1;
                } else if kind(i) == close {
                    level -= 1;
                    if level == 0 {
                        return i + 1 == seg.len();
                    }
                }
            }
            false
        };
        let n = seg.len();
        if n == 0 || depth > 8 {
            return String::new();
        }
        let first = kind(0);
        if n == 1 && !lit(first).is_empty() {
            return String::from(lit(first));
        }
        if n == 2 && first == TokKind::Minus && matches!(kind(1), TokKind::Int | TokKind::Float) {
            return String::from(lit(kind(1)));
        }
        for (open, close, ty) in [(TokKind::LBracket, TokKind::RBracket, "list"), (TokKind::LBrace, TokKind::RBrace, "map"), (TokKind::StrHead, TokKind::StrTail, "str")] {
            if first == open && whole(open, close) {
                return String::from(ty);
            }
        }
        if first != TokKind::Ident {
            return String::new();
        }
        // name(.member | .call(..) | [..])*: nothing else outside the brackets
        let mut level = 0i32;
        for i in 0..n {
            match kind(i) {
                TokKind::LParen | TokKind::LBracket => level += 1,
                TokKind::RParen | TokKind::RBracket => level -= 1,
                TokKind::Ident | TokKind::Dot => {}
                _ if level > 0 => {}
                _ => return String::new(),
            }
        }
        match self.chain_in(src, toks, seg[n - 1], depth) {
            Some(Known::Ty(t)) => t,
            _ => String::new(),
        }
    }
}

// ---------------------------------------------------------------- diagnostics

/// the member a misspelt one is really close to (the rule of check.rs)
fn closest<'a>(name: &str, names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    crate::check::suggest_member(name, names)
}

/// (S3) the names of a parsed script against a host's description and `more` names (the roots
/// of HostItems, the names of earlier scripts): unknown ones are errors, removed ones say what
/// to take instead (check::resolve_strict)
pub(crate) fn check_names<'a>(prog: &Program, api: &'a Api, more: &[&'a str]) -> Vec<Diagnostic> {
    let mut names = api.names();
    for m in more {
        if !names.contains(m) {
            names.push(m);
        }
    }
    crate::check::resolve_strict(prog, &crate::known_names(&names), Some(api))
}

/// (S3) the description's warnings on a parsed script: diagnostics() over infer(), (S7) and those
/// about its type annotations; load: the reader of imported files, if any; syntax: the errors of the
/// parser
pub(crate) fn check_members(prog: &Program, src: &str, api: &Api, load: Option<Loader>, syntax: &[Diagnostic]) -> Vec<Diagnostic> {
    let idx = crate::ls::index_of(prog, src);
    // (in a script without annotations certain and flow mean nothing: as before)
    let types = infer(prog, &idx, &Ask { api, load, certain: true, flow: syntax.iter().all(|d| !d.error) });
    let mut out = diagnostics(prog, &types, src);
    if !prog.types.is_empty() {
        out.extend(crate::typechk::warnings(prog, src, types, true, syntax));
    }
    out
}

/// see the module comment
pub(crate) fn diagnostics(prog: &Program, t: &Types, src: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut d = Diags { t, src, out: &mut out };
    for s in &prog.body {
        d.stmt(s);
    }
    out
}

struct Diags<'a, 'b> {
    t: &'a Types<'a>,
    src: &'a str,
    out: &'b mut Vec<Diagnostic>,
}

impl Diags<'_, '_> {
    fn warn(&mut self, n: &Name, msg: String) {
        self.out.push(crate::diag(self.src, n.span, false, msg));
    }

    fn block(&mut self, b: &Block) {
        for s in &b.stmts {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Let { pat, init } => {
                if let Some(e) = init {
                    self.expr(e);
                }
                self.pattern(pat);
            }
            StmtKind::AssignPat { pat, value } => {
                self.expr(value);
                self.pattern(pat);
            }
            StmtKind::Return(Some(e)) | StmtKind::Throw(e) | StmtKind::Expr(e) => self.expr(e),
            StmtKind::Fn(f) => self.func(f),
            StmtKind::If { arms, els } => {
                for (c, b) in arms {
                    self.expr(c);
                    self.block(b);
                }
                if let Some(b) = els {
                    self.block(b);
                }
            }
            StmtKind::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            StmtKind::For { a, b, src, body } => {
                self.src(src);
                self.pattern(a);
                if let Some(b) = b {
                    self.pattern(b);
                }
                self.block(body);
            }
            StmtKind::Try { body, catch, .. } => {
                self.block(body);
                self.block(catch);
            }
            StmtKind::Assign { target, value, .. } => {
                match &target.kind {
                    ExprKind::Field(obj, name) => {
                        self.expr(obj);
                        self.member(obj, name, Use::Set);
                    }
                    _ => self.expr(target),
                }
                self.expr(value);
            }
            StmtKind::Block(b) => self.block(b),
            _ => {}
        }
    }

    fn func(&mut self, f: &FnDef) {
        for p in &f.params {
            self.pattern(p);
        }
        self.block(&f.body);
    }

    /// (S3) the expressions in a pattern
    fn pattern(&mut self, p: &Pattern) {
        match &p.kind {
            PatKind::Name(_) => {}
            PatKind::List(items, rest) => {
                for x in items {
                    self.pattern(x);
                }
                if let Some(r) = rest {
                    self.pattern(r);
                }
            }
            PatKind::Map(entries) => entries.iter().for_each(|(_, x)| self.pattern(x)),
            PatKind::Default(x, e) => {
                self.expr(e);
                self.pattern(x);
            }
            PatKind::Target(e) => self.expr(e),
        }
    }

    fn src(&mut self, src: &ForSrc) {
        match src {
            ForSrc::Each(e) => self.expr(e),
            ForSrc::Range(a, b) => {
                self.expr(a);
                self.expr(b);
            }
        }
    }

    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Interp(v) | ExprKind::List(v) => v.iter().for_each(|x| self.expr(x)),
            ExprKind::Map(kv) => kv.iter().for_each(|(k, v)| {
                self.expr(k);
                self.expr(v);
            }),
            ExprKind::Fn(f) => self.func(f),
            ExprKind::Unary(_, a) | ExprKind::Named(_, a) => self.expr(a),
            ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => {
                self.expr(a);
                self.expr(b);
            }
            ExprKind::Field(obj, name) => {
                self.expr(obj);
                self.member(obj, name, Use::Get);
            }
            ExprKind::Method(obj, name, args) => {
                self.expr(obj);
                self.member(obj, name, Use::Call(args));
                args.iter().for_each(|x| self.expr(x));
            }
            ExprKind::Call(f, args) => {
                self.expr(f);
                self.call(f, args);
                args.iter().for_each(|x| self.expr(x));
            }
            ExprKind::Cond(c, a, b) => {
                self.expr(c);
                self.expr(a);
                self.expr(b);
            }
            ExprKind::Comp(x, clauses) => {
                for c in clauses {
                    match c {
                        Clause::For { a, b, src } => {
                            self.src(src);
                            self.pattern(a);
                            if let Some(b) = b {
                                self.pattern(b);
                            }
                        }
                        Clause::If(c) => self.expr(c),
                    }
                }
                self.expr(x);
            }
            ExprKind::Nil | ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Var(_) => {}
        }
    }

    /// (S3) f(args) of a host function: the number of arguments against its forms (check_calls)
    fn call(&mut self, f: &Expr, args: &[Expr]) {
        let api = self.t.api;
        let ExprKind::Var(n) = &f.kind else { return };
        // (named arguments: check.rs binds them)
        if !api.check_calls || self.t.idx.use_from(f.span.start).and_then(|u| u.sym).is_some() || args.iter().any(|a| matches!(a.kind, ExprKind::Named(..))) {
            return;
        }
        if let Some(m) = api::count_warning(n, &api.sigs(n), args.len()) {
            let at = Name { text: n.clone(), span: f.span };
            self.warn(&at, m);
        }
    }

    /// obj.name read, set or called
    fn member(&mut self, obj: &Expr, name: &Name, how: Use) {
        let api = self.t.api;
        if let Some(ns) = self.t.namespace(obj) {
            let full = format!("{}.{}", ns, name.text);
            if api.global(&full).is_none() && !api.is_namespace(&full) {
                if let Some(r) = api.find_removed(&full) {
                    self.warn(name, r.message(&full));
                    return;
                }
                // (the members of the namespace, compared without it)
                let pre = format!("{}.", ns);
                let mut shorts: Vec<&str> = Vec::new();
                for g in api.globals.iter().filter_map(|g| g.name.strip_prefix(pre.as_str())) {
                    let first = g.split('.').next().unwrap_or(g);
                    if !shorts.contains(&first) {
                        shorts.push(first);
                    }
                }
                let mut m = tf!("Unbekannter Name {}", full);
                if let Some(c) = closest(&name.text, shorts.into_iter()) {
                    m = tf!("{} – meinst du {}?", m, format!("{}{}", pre, c));
                }
                self.warn(name, m);
            } else if let Use::Call(args) = how
                && api.check_calls
                && !args.iter().any(|a| matches!(a.kind, ExprKind::Named(..)))
                && let Some(m) = api::count_warning(&full, &api.sigs(&full), args.len())
            {
                self.warn(name, m);
            }
            return;
        }
        let ty = self.t.expr(obj);
        let Some(t) = api.get_type(api::member_type(&ty)) else { return };
        let n = name.text.as_str();
        let names = || t.props.iter().map(|p| p.name.as_str()).chain(t.methods.iter().map(|m| m.name.as_str()));
        let unknown = |prop: bool| -> String {
            if let Some(r) = t.removed.iter().find(|r| r.name == n) {
                return r.message(&format!("{}.{}", t.name, n));
            }
            let m = if prop { tf!("{} hat keine Eigenschaft {}", t.name, n) } else { tf!("{} hat keine Methode {}", t.name, n) };
            match closest(n, names()) {
                Some(c) => tf!("{} – meinst du {}?", m, c),
                None => m,
            }
        };
        match how {
            Use::Get | Use::Set => {
                if let Some(p) = t.find_prop(n) {
                    if p.readonly && matches!(how, Use::Set) {
                        self.warn(name, tf!("{}.{} ist nur lesbar", t.name, n));
                    }
                } else if t.find_method(n).is_some() {
                    self.warn(name, tf!("{} ist eine Methode von {}, keine Eigenschaft – mit Klammern: {}(..)", n, t.name, n));
                } else {
                    let m = unknown(true);
                    self.warn(name, m);
                }
            }
            Use::Call(args) => {
                if n == "on" || n == "off" {
                    if t.events.is_empty() {
                        self.warn(name, tf!("{} hat keine Ereignisse", t.name));
                    } else if let Some(Expr { kind: ExprKind::Str(ev), span, .. }) = args.first()
                        && t.find_event(ev).is_none()
                    {
                        let mut m = tf!("{} hat kein Ereignis {}", t.name, ev);
                        if let Some(c) = closest(ev, t.events.iter().map(|x| x.name.as_str())) {
                            m = tf!("{} – meinst du {}?", m, c);
                        }
                        let at = Name { text: format!("\"{}\"", ev), span: *span };
                        self.warn(&at, m);
                    }
                } else if t.find_method(n).is_none() {
                    if t.find_prop(n).is_some() {
                        self.warn(name, tf!("{} ist eine Eigenschaft von {}, keine Methode – ohne Klammern: .{}", n, t.name, n));
                    } else {
                        let m = unknown(false);
                        self.warn(name, m);
                    }
                } else if args.iter().any(|a| matches!(a.kind, ExprKind::Named(..))) {
                    // (S3) named arguments: one of the forms must take them
                    let a: Vec<Arg> = args.iter().map(crate::check::arg_of).collect();
                    let forms = t.sigs(n);
                    if let Err(Some((sig, m))) = api::bind_lenient(&forms, &a, true) {
                        let msg = api::named_message(&format!("{}.{}", t.name, n), sig, &a, m);
                        let at = match m {
                            api::Mismatch::NoParam { arg } | api::Mismatch::Twice { arg, .. } => match &args[arg].kind {
                                ExprKind::Named(x, _) => x.clone(),
                                _ => name.clone(),
                            },
                            _ => name.clone(),
                        };
                        self.warn(&at, msg);
                    }
                } else if api.check_calls
                    && let Some(m) = api::count_warning(&format!("{}.{}", t.name, n), &t.sigs(n), args.len())
                {
                    self.warn(name, m);
                }
            }
        }
    }
}

/// how a member is used
#[derive(Clone, Copy)]
enum Use<'a> {
    Get,
    Set,
    Call(&'a [Expr]),
}
