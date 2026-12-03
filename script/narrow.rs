// narrow -- (S7b) what conditions tell about a variable: the branch of `if x != nil` knows that x
// is not nil (flow typing).  Only for scripts with type annotations; lsapi.rs asks it for the type
// of every name it reads, so inference, completion, hover, signature help and the warnings of
// typechk.rs follow it
//
//   Narrow::new(&prog, &idx, api)    the facts of a script, from its tree and its index
//   n.ty(idx, api, sym, pos, ty)     the type of symbol sym where it is read at byte pos, ty being
//                                    the one it has everywhere ("" not known)
//
// Facts come from conditions, each about one variable:
//   x != nil, nil != x, x == nil     x is not nil, x is nil
//   x, !x                            x is truthy: not nil; x is falsy: nil or a bool
//   type(x) == "int", != (either side a literal; also a host type's name)   x has that type or not
//   a && b true, a || b false        both; !a turns around; another condition tells nothing.  type
//                                    is the built-in: neither the script nor the host has that name
//
// This is no flow graph.  A fact holds in a range of the source, and every range is one that only
// runs after its condition, in the same function:
//   * the blocks of if / else if / else (an else also knows that the conditions before it failed),
//     the body of while, the branches of c ? a : b, the right side of && and ||, what a
//     comprehension's `if c` guards
//   * the rest of the block after an if: what the branches tell that do not leave (return, throw,
//     break or continue as their last statement), when no branch of it assigns x
// and it ends
//   * at the next assignment to x in the source (after x = e, before [x, y] = e: its targets are
//     written one after the other)
//   * before a while or for that assigns x anywhere, so nothing is taken into its second round or
//     past it
// A try block needs no rule of its own: its catch comes after its assignments in the source, and
// a fact of an if inside it ends with its block.
//
// Who may write x (else a call or an await in between could):
//   * a variable that something assigns is narrowed only in the function that declares it, and only
//     when every assignment is in that function too: another function's, or another call's of the
//     same function (a captured variable), may run in between
//   * a nested function inherits a fact only when nothing in the file assigns x, and then only a fn
//     literal or a fn declared inside the range (a fn declared around it may have run before)
//   * a top-level let has a value only once it ran: top-level code before it learns nothing, and a
//     function learns only what a nil cannot pass (it may have started before the let)
//
// The type: of a union the types that can pass (number is int and float, a float may be an int at
// run time, list<T> stays list<T>); without a known type what the fact says alone (x == nil: nil,
// type(x) == "str": str).  When nothing can pass, the branch never runs or an annotation is wrong:
// not known, so nothing is warned about.
//
// Bounds: each condition about a variable gives at most four ranges (a chain of && or || one for all
// that is right of it), and a name looks at no more than LOOK of the ranges before it (one further
// away is forgotten: less is known, never something wrong).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use crate::api::{self, Api};
use crate::ast::*;
use crate::ls::{Index, SymKind};

/// how many ranges before it a name looks at
const LOOK: usize = 256;

/// the function that is none: the top level
const TOP: u32 = u32::MAX;

/// what a condition tells about a variable
#[derive(Clone, Debug)]
enum Fact {
    NotNil,
    Nil,
    /// not nil and not false
    Truthy,
    /// nil or false
    Falsy,
    /// type(x) is that
    Is(String),
    Not(String),
}

impl Fact {
    /// a variable that is still nil cannot pass it
    fn set(&self) -> bool {
        match self {
            Fact::NotNil | Fact::Truthy => true,
            Fact::Is(t) => t != "nil",
            _ => false,
        }
    }
}

/// a fact and where it holds: bytes start..end inside the function `func` (the byte it starts at)
struct Range {
    start: u32,
    end: u32,
    /// the largest end of the ranges of this symbol up to this one
    reach: u32,
    func: u32,
    fact: Fact,
}

/// nested spans sorted by their start, each with the one around it
#[derive(Default)]
struct Nest {
    /// start, end, the index of the one around, a fn declaration's block (its start)
    at: Vec<(u32, u32, Option<usize>, Option<u32>)>,
}

impl Nest {
    fn new(mut spans: Vec<(u32, u32, Option<u32>)>) -> Nest {
        // (an outer one first when two start at the same byte)
        spans.sort_by_key(|s| (s.0, u32::MAX - s.1));
        let mut at: Vec<(u32, u32, Option<usize>, Option<u32>)> = Vec::with_capacity(spans.len());
        let mut open: Vec<usize> = Vec::new();
        for (a, z, block) in spans {
            while open.last().is_some_and(|&o| at[o].1 <= a) {
                open.pop();
            }
            at.push((a, z, open.last().copied(), block));
            open.push(at.len() - 1);
        }
        Nest { at }
    }

    /// the innermost span that holds byte pos
    fn inner(&self, pos: u32) -> Option<usize> {
        let mut k = self.at.partition_point(|s| s.0 <= pos).checked_sub(1);
        while let Some(i) = k {
            if pos < self.at[i].1 {
                return k;
            }
            k = self.at[i].2;
        }
        None
    }

    /// the function around byte pos
    fn func(&self, pos: u32) -> u32 {
        self.inner(pos).map_or(TOP, |i| self.at[i].0)
    }
}

/// an assignment to a variable: the name's byte, where what was known ends
type Write = (u32, u32);

/// the facts of a script (see the module comment)
#[derive(Default)]
pub(crate) struct Narrow {
    /// by symbol, sorted by their start
    ranges: BTreeMap<usize, Vec<Range>>,
    fns: Nest,
    /// the assignments of each symbol that has some, by position
    writes: BTreeMap<usize, Vec<Write>>,
}

impl Narrow {
    /// see the module comment
    pub(crate) fn new(prog: &Program, idx: &Index, api: &Api) -> Narrow {
        let (mut fns, mut loops) = (Vec::new(), Vec::new());
        // a fn declaration is visible in its whole block: the block's start by the name's byte
        let blocks: BTreeMap<u32, u32> = idx.symbols.iter().filter(|s| s.kind == SymKind::Fn).map(|s| (s.span.start, s.scope.0)).collect();
        let mut writes: BTreeMap<usize, Vec<Write>> = BTreeMap::new();
        visit(&prog.body, &mut |n| match n {
            Node::Stmt(s) => match &s.kind {
                StmtKind::Fn(f) => {
                    let block = f.name.as_ref().and_then(|n| blocks.get(&n.span.start));
                    fns.push((f.span.start, f.span.end, Some(block.copied().unwrap_or(0))));
                }
                StmtKind::While { .. } | StmtKind::For { .. } => loops.push((s.span.start, s.span.end, None)),
                StmtKind::Assign { target, .. } => {
                    if let (ExprKind::Var(_), Some((i, at))) = (&target.kind, var(idx, target)) {
                        writes.entry(i).or_default().push((at, s.span.end));
                    }
                }
                StmtKind::AssignPat { pat, .. } => {
                    for u in uses_in(idx, pat.span).filter(|u| u.write) {
                        if let Some(i) = u.sym {
                            writes.entry(i).or_default().push((u.span.start, s.span.start));
                        }
                    }
                }
                _ => {}
            },
            Node::Expr(Expr { kind: ExprKind::Fn(f), .. }) => fns.push((f.span.start, f.span.end, None)),
            _ => {}
        });
        // (visit comes to the expression in front of a comprehension last)
        writes.values_mut().for_each(|w| w.sort_unstable());
        let fns = Nest::new(fns);
        // what another function than its own assigns
        let home = |i: usize| if idx.symbols[i].kind == SymKind::Global { TOP } else { fns.func(idx.symbols[i].span.start) };
        let shared = writes.iter().filter(|(i, w)| w.iter().any(|w| fns.func(w.0) != home(**i))).map(|(i, _)| *i).collect();
        let mut c = Conds { idx, api, loops: Nest::new(loops), shared, inner: Vec::new(), n: Narrow { ranges: BTreeMap::new(), fns, writes } };
        c.stmts(&prog.body, u32::MAX);
        visit(&prog.body, &mut |n| c.node(n));
        let mut n = c.n;
        for r in n.ranges.values_mut() {
            r.sort_by_key(|r| r.start);
            let mut reach = 0;
            for x in r.iter_mut() {
                reach = reach.max(x.end);
                x.reach = reach;
            }
        }
        n
    }

    /// see the module comment
    pub(crate) fn ty(&self, api: &Api, sym: usize, pos: u32, ty: &str) -> String {
        let mut ty = String::from(ty);
        let Some(all) = self.ranges.get(&sym) else { return ty };
        let k = all.partition_point(|r| r.start <= pos);
        let mut facts: Vec<&Fact> = Vec::new();
        for r in all[..k].iter().rev().take(LOOK).take_while(|r| r.reach > pos) {
            if pos < r.end && self.holds(r, sym, pos) {
                facts.push(&r.fact);
            }
        }
        for f in facts.into_iter().rev() {
            match narrowed(api, &ty, f) {
                Some(t) => ty = t,
                // nothing can pass: not known
                None => return String::new(),
            }
        }
        ty
    }

    /// a fact of range r holds for a name at pos: in its function, or in one inside it that can
    /// only run after the condition
    fn holds(&self, r: &Range, sym: usize, pos: u32) -> bool {
        let mut k = self.fns.inner(pos);
        if k.map_or(TOP, |i| self.fns.at[i].0) == r.func {
            return true;
        }
        if self.writes.contains_key(&sym) {
            return false;
        }
        // the function right inside the range's
        while let Some(i) = k {
            let (_, _, around, block) = self.fns.at[i];
            if around.map_or(TOP, |o| self.fns.at[o].0) == r.func {
                return block.is_none_or(|b| b >= r.start);
            }
            k = around;
        }
        false
    }
}

/// the uses whose names are inside a span
fn uses_in(idx: &Index, sp: Span) -> impl Iterator<Item = &crate::ls::Use> {
    let k = idx.uses.partition_point(|u| u.span.start < sp.start);
    idx.uses[k..].iter().take_while(move |u| u.span.start < sp.end)
}

/// the symbol and the byte of a variable's name (also in parentheses)
fn var(idx: &Index, e: &Expr) -> Option<(usize, u32)> {
    let ExprKind::Var(_) = &e.kind else { return None };
    let u = uses_in(idx, e.span).next()?;
    u.sym.map(|i| (i, u.span.start))
}

/// ranges of the source: what runs only when a condition is true (or false)
type Where = [(u32, u32)];

struct Conds<'a> {
    idx: &'a Index,
    api: &'a Api,
    loops: Nest,
    /// the variables that another function than their own assigns
    shared: BTreeSet<usize>,
    /// the links of the chain of && or || that was looked at last (visit comes to them after it)
    inner: Vec<*const Expr>,
    n: Narrow,
}

impl Conds<'_> {
    /// a && b && c: a holds in b and c, b in c; of a || b || c each failed in those after it
    fn chain(&mut self, e: &Expr, op: BinOp) {
        self.inner.clear();
        let mut x = e;
        let mut after = e.span.start;
        while let ExprKind::Binary(o, a, b) = &x.kind
            && *o == op
        {
            // (what is right of it, to the chain's end)
            if x as *const Expr != e as *const Expr {
                self.inner.push(x);
                self.sides(b, after, e.span.end, op);
            }
            after = b.span.start;
            x = a;
        }
        self.sides(x, after, e.span.end, op);
    }

    /// a link of a chain: what runs after it, bytes a..z
    fn sides(&mut self, c: &Expr, a: u32, z: u32, op: BinOp) {
        let r = [(a, z)];
        if op == BinOp::And { self.cond(c, &r, &[]) } else { self.cond(c, &[], &r) }
    }

    /// the conditions of a statement or expression, the statements of its blocks
    fn node(&mut self, n: Node) {
        let at = |s: Span| (s.start, s.end);
        match n {
            Node::Stmt(s) => match &s.kind {
                StmtKind::If { arms, els } => {
                    for (i, (c, b)) in arms.iter().enumerate() {
                        // the conditions and blocks after it run when it failed
                        let no = arms.get(i + 1).map(|a| a.0.span.start).or_else(|| els.as_ref().map(|b| b.span.start));
                        let no = no.map(|a| (a, s.span.end));
                        self.cond(c, &[at(b.span)], no.as_slice());
                        self.stmts(&b.stmts, b.span.end);
                    }
                    if let Some(b) = els {
                        self.stmts(&b.stmts, b.span.end);
                    }
                }
                StmtKind::While { cond, body } => {
                    self.cond(cond, &[at(body.span)], &[]);
                    self.stmts(&body.stmts, body.span.end);
                }
                StmtKind::For { body: b, .. } | StmtKind::Block(b) | StmtKind::Fn(FnDef { body: b, .. }) => self.stmts(&b.stmts, b.span.end),
                StmtKind::Try { body, catch, .. } => {
                    self.stmts(&body.stmts, body.span.end);
                    self.stmts(&catch.stmts, catch.span.end);
                }
                _ => {}
            },
            Node::Expr(e) => match &e.kind {
                ExprKind::Fn(f) => self.stmts(&f.body.stmts, f.body.span.end),
                ExprKind::Cond(c, a, b) => self.cond(c, &[at(a.span)], &[at(b.span)]),
                ExprKind::Binary(op @ (BinOp::And | BinOp::Or), _, _) if !self.inner.contains(&(e as *const Expr)) => self.chain(e, *op),
                ExprKind::Comp(x, clauses) => {
                    // (the expression in front of them, then the clauses up to the end)
                    for c in clauses {
                        if let Clause::If(c) = c {
                            self.cond(c, &[at(x.span), (c.span.end, e.span.end)], &[]);
                        }
                    }
                }
                _ => {}
            },
            Node::Pattern(_) => {}
        }
    }

    /// the ifs among the statements of a block that ends at `end`: what holds after them
    fn stmts(&mut self, stmts: &[Stmt], end: u32) {
        for s in stmts {
            let StmtKind::If { arms, els } = &s.kind else { continue };
            let rest = [(s.span.end, end)];
            let leaves = |b: &Block| matches!(b.stmts.last(), Some(Stmt { kind: StmtKind::Return(_) | StmtKind::Throw(_) | StmtKind::Break | StmtKind::Continue, .. }));
            // the branches before a condition and its own leave: whoever gets past saw it fail
            let first = arms.iter().take_while(|(_, b)| leaves(b)).count();
            for (c, _) in &arms[..first] {
                self.after(c, &[], &rest, s.span);
            }
            // every other branch leaves: whoever gets past saw this one hold
            if let Some((c, _)) = arms.get(first)
                && els.as_ref().is_some_and(leaves)
                && arms[first + 1..].iter().all(|(_, b)| leaves(b))
            {
                self.after(c, &rest, &[], s.span);
            }
        }
    }

    /// cond() for what comes after the if statement `over`
    fn after(&mut self, c: &Expr, yes: &Where, no: &Where, over: Span) {
        self.walk(c, yes, no, Some(over));
    }

    /// condition c: `yes` runs only when it is true, `no` only when it is false
    fn cond(&mut self, c: &Expr, yes: &Where, no: &Where) {
        self.walk(c, yes, no, None);
    }

    /// over: the statement that must not assign the variable
    fn walk(&mut self, c: &Expr, yes: &Where, no: &Where, over: Option<Span>) {
        if yes.is_empty() && no.is_empty() {
            return;
        }
        match &c.kind {
            ExprKind::Unary(UnOp::Not, a) => self.walk(a, no, yes, over),
            ExprKind::Binary(BinOp::And, a, b) => {
                self.walk(a, yes, &[], over);
                self.walk(b, yes, &[], over);
            }
            ExprKind::Binary(BinOp::Or, a, b) => {
                self.walk(a, &[], no, over);
                self.walk(b, &[], no, over);
            }
            ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne), a, b) => {
                let (yes, no) = if *op == BinOp::Eq { (yes, no) } else { (no, yes) };
                for (x, v) in [(a, b), (b, a)] {
                    match (&x.kind, &v.kind) {
                        // (not the parser's place holder for a missing expression)
                        (ExprKind::Var(_), ExprKind::Nil) if v.span.start < v.span.end => {
                            self.add(x, yes, &Fact::Nil, over);
                            self.add(x, no, &Fact::NotNil, over);
                        }
                        (ExprKind::Call(f, args), ExprKind::Str(t)) if self.is_type(f) => {
                            if let [x] = args.as_slice() {
                                self.add(x, yes, &Fact::Is(t.clone()), over);
                                self.add(x, no, &Fact::Not(t.clone()), over);
                            }
                        }
                        _ => {}
                    }
                }
            }
            ExprKind::Var(_) => {
                self.add(c, yes, &Fact::Truthy, over);
                self.add(c, no, &Fact::Falsy, over);
            }
            _ => {}
        }
    }

    /// the built-in type
    fn is_type(&self, f: &Expr) -> bool {
        matches!(&f.kind, ExprKind::Var(n) if n == "type") && uses_in(self.idx, f.span).next().is_some_and(|u| u.sym.is_none()) && self.api.global("type").is_none()
    }

    /// fact about the variable x in these ranges, where it may hold (see the module comment)
    fn add(&mut self, x: &Expr, ranges: &Where, fact: &Fact, over: Option<Span>) {
        let Some((i, at)) = var(self.idx, x) else { return };
        let s = &self.idx.symbols[i];
        let func = self.n.fns.func(at);
        if s.kind == SymKind::Fn {
            return;
        }
        if s.kind == SymKind::Global && if func == TOP { at < s.from } else { !fact.set() } {
            return;
        }
        let writes = self.n.writes.get(&i).map_or(&[][..], |w| &w[..]);
        if let Some(w) = writes.first()
            && (self.shared.contains(&i) || func != self.n.fns.func(w.0))
        {
            return;
        }
        let first = |a: u32| writes.get(writes.partition_point(|w| w.0 < a));
        if over.is_some_and(|o| first(o.start).is_some_and(|w| w.0 < o.end)) {
            return;
        }
        for &(start, end) in ranges {
            let mut end = end;
            if let Some(&(at, kill)) = first(start).filter(|w| w.0 < end) {
                end = end.min(kill);
                // the outermost loop around the assignment that the range does not begin in
                let mut l = self.loops.inner(at);
                while let Some(k) = l.filter(|&k| self.loops.at[k].0 >= start) {
                    end = end.min(self.loops.at[k].0);
                    l = self.loops.at[k].2;
                }
            }
            if start < end {
                self.n.ranges.entry(i).or_default().push(Range { start, end, reach: 0, func, fact: fact.clone() });
            }
        }
    }
}

/// type ty ("" not known) after the fact; None: no value can pass; Some(""): not known
fn narrowed(api: &Api, ty: &str, fact: &Fact) -> Option<String> {
    // (a type nobody described: what it is at run time is not known)
    let known = |t: &str| api::BUILTIN_TYPES.contains(&base(t)) || api.get_type(t).is_some();
    let alts = api::alternatives(ty);
    if ty.is_empty() || alts.contains(&"any") {
        return Some(String::from(match fact {
            Fact::Nil => "nil",
            Fact::Falsy => "nil | bool",
            // (type() never gives any and number)
            Fact::Is(t) if known(t) && t != "any" && t != "number" => t,
            _ => "",
        }));
    }
    let mut out: Vec<&str> = Vec::new();
    for t in alts {
        let keep = match fact {
            Fact::NotNil | Fact::Truthy => (t != "nil").then_some(t),
            Fact::Nil => (t == "nil").then_some(t),
            Fact::Falsy => (t == "nil" || t == "bool").then_some(t),
            Fact::Is(w) => match (w.as_str(), t) {
                ("int", "float" | "number") => Some("int"),
                ("float", "number") => Some("float"),
                _ if base(t) == w => Some(t),
                _ if !known(t) => return Some(String::new()),
                _ => None,
            },
            Fact::Not(w) => match (w.as_str(), t) {
                ("int", "number") => Some("float"),
                ("float", "number") => Some("int"),
                // (an int where a float is declared)
                ("float", "float") => return Some(String::new()),
                _ => (base(t) != w).then_some(t),
            },
        };
        out.extend(keep.filter(|k| !out.contains(k)));
    }
    if out.is_empty() { None } else { Some(out.join(" | ")) }
}

/// list of list<T>, promise of promise<T>: what type() gives
fn base(t: &str) -> &str {
    t.split('<').next().unwrap_or(t)
}
