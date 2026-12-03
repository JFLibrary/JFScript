// kept -- (S7b) which variables keep what they hold to themselves: no use of the variable in the
// file changes the list or map it holds or hands it on.  typechk.rs takes the items of a list in a
// variable without a type annotation as certain only then (let xs = list.range(3); xs.push("a")
// makes them something else, and so may whoever gets xs), lsmod.rs an imported module's names
//
//   Kept::new(&prog, &idx)     kept.syms[i] for symbol i; its value came from somewhere, and that
//                              is the caller's matter (let ys = xs hands xs on, so neither counts)
//   kept.at(pos)               the same for the expression that starts at byte pos
//   kept.deletes               the variables of an import with m.delete(..): the map's method,
//                              when the module has no fn of that name
//
// What leaves a value alone: reading an item or a field, the methods and functions that make a new
// value or look (xs.slice(1), len(xs), for x in xs, "${xs}", xs == ys, if xs, let [a, b] = xs).
// Everything else does not.  The table is by the byte an expression starts at, so what is said of
// xs.sort()[0] is said of xs too, which is what is meant: sort gives xs itself.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use crate::ast::*;
use crate::ls::Index;
use crate::lsdoc;

pub(crate) struct Kept {
    pub syms: Vec<bool>,
    pub deletes: BTreeSet<usize>,
    /// the expressions something looks at, and those something changes
    looks: BTreeSet<u32>,
    changes: BTreeSet<u32>,
}

impl Kept {
    /// see the module comment
    pub(crate) fn new(prog: &Program, idx: &Index) -> Kept {
        let mut k = Kept { syms: alloc::vec![true; idx.symbols.len()], deletes: BTreeSet::new(), looks: BTreeSet::new(), changes: BTreeSet::new() };
        visit(&prog.body, &mut |n| k.node(idx, n));
        for u in idx.uses.iter().filter(|u| !u.write) {
            if let Some(i) = u.sym
                && !k.at(u.span.start)
            {
                k.syms[i] = false;
            }
        }
        k
    }

    /// see the module comment
    pub(crate) fn at(&self, pos: u32) -> bool {
        self.looks.contains(&pos) && !self.changes.contains(&pos)
    }

    fn look(&mut self, e: &Expr) {
        let e = if let ExprKind::Named(_, v) = &e.kind { v } else { e };
        self.looks.insert(e.span.start);
    }

    fn all(&mut self, v: &[Expr]) {
        v.iter().for_each(|e| self.look(e));
    }

    fn node(&mut self, idx: &Index, n: Node) {
        match n {
            Node::Stmt(s) => match &s.kind {
                StmtKind::Expr(e) | StmtKind::While { cond: e, .. } | StmtKind::For { src: ForSrc::Each(e), .. } => self.look(e),
                StmtKind::If { arms, .. } => arms.iter().for_each(|(c, _)| self.look(c)),
                // (the names get the items, a rest a list of its own)
                StmtKind::Let { pat: Pattern { kind: PatKind::List(..) | PatKind::Map(_), .. }, init: Some(e) } | StmtKind::AssignPat { value: e, .. } => self.look(e),
                StmtKind::Assign { target, .. } => self.target(target),
                _ => {}
            },
            Node::Pattern(Pattern { kind: PatKind::Target(t), .. }) => self.target(t),
            Node::Pattern(_) => {}
            Node::Expr(e) => self.expr(idx, e),
        }
    }

    /// xs[i] = v, m.k = v
    fn target(&mut self, t: &Expr) {
        if let ExprKind::Index(o, _) | ExprKind::Field(o, _) = &t.kind {
            self.change(o);
        }
    }

    /// the value of e changes: a variable's or a call's (of m.items.push(1) that is not m's)
    fn change(&mut self, e: &Expr) {
        let mut x = e;
        while let ExprKind::Method(o, Name { text, .. }, _) = &x.kind
            && matches!(text.as_str(), "sort" | "reverse")
        {
            x = o;
        }
        if matches!(x.kind, ExprKind::Var(_) | ExprKind::Call(..)) {
            self.changes.insert(x.span.start);
        }
    }

    fn expr(&mut self, idx: &Index, e: &Expr) {
        // a name of the library, not of the script
        let free = |x: &Expr| idx.use_from(x.span.start).is_some_and(|u| u.sym.is_none());
        match &e.kind {
            ExprKind::Index(o, _) | ExprKind::Field(o, _) | ExprKind::Unary(UnOp::Not, o) | ExprKind::Cond(o, _, _) => self.look(o),
            ExprKind::Binary(BinOp::Eq | BinOp::Ne, a, b) => {
                self.look(a);
                self.look(b);
            }
            ExprKind::Interp(v) => self.all(v),
            ExprKind::Comp(_, clauses) => {
                for c in clauses {
                    if let Clause::For { src: ForSrc::Each(e), .. } | Clause::If(e) = c {
                        self.look(e);
                    }
                }
            }
            ExprKind::Call(f, args) if matches!(&f.kind, ExprKind::Var(n) if matches!(n.as_str(), "print" | "len" | "str" | "type" | "assert" | "assert_eq")) && free(f) => self.all(args),
            ExprKind::Method(o, name, args) => {
                let name = name.text.as_str();
                match &o.kind {
                    ExprKind::Var(m) if lsdoc::MODULES.contains(&m.as_str()) && free(o) => {
                        if matches!(m.as_str(), "math" | "json") || (m == "list" && matches!(name, "len" | "slice" | "map" | "filter" | "contains" | "index" | "join")) || (m == "str" && name == "join") {
                            self.all(args);
                        }
                        return;
                    }
                    // an imported module: its own fns have the say
                    ExprKind::Var(_) => {
                        if let Some(i) = idx.use_from(o.span.start).and_then(|u| u.sym).filter(|&i| idx.symbols[i].import.is_some()) {
                            if name == "delete" {
                                self.deletes.insert(i);
                            }
                            self.look(o);
                            return;
                        }
                    }
                    ExprKind::Str(_) if name == "join" => self.all(args),
                    _ => {}
                }
                match name {
                    "push" | "insert" | "delete" => self.change(o),
                    // (they give the list itself: what it comes to is said of the whole expression)
                    "sort" | "reverse" => {}
                    // (a method a host gives to lists may do anything)
                    _ if matches!(o.kind, ExprKind::Var(_)) && lsdoc::methods("list").all(|d| d.name.strip_prefix("list.") != Some(name)) => {}
                    _ => self.look(o),
                }
            }
            _ => {}
        }
    }
}
