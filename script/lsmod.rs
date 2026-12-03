// lsmod -- (S7b) the declared types of the modules a script imports, for a script with type
// annotations and a reader of files (ls::Context::load): m.area(1) is checked against area's
// annotations and has its declared result, m.name is what the module's let declares
//
//   modules(&prog, &idx, api, load) -> by symbol: Module { fns, vals }
//
// How a module's names behave (module.rs): import(path) runs the file once per VM and gives a map
// of its top-level names without those that start with _, with the values they had when its code
// had run.  A name the module assigns later does not change the map; but the map is an ordinary
// one that every importer gets, so m.f = g or m.delete("f") in any file changes it for all.
// So something is known of a module only when
//   * the variable is a top-level let m = import("x.jfs") (import the built-in, the path a
//     literal) that nothing assigns
//   * no file that the imports lead to changes a module's map or hands one on (kept.rs): each is
//     read once, at most MAX_FILES of them with MAX_BYTES in all.  One that cannot be read, a path
//     that is no literal, or more than that: nothing is known of any module
//   * the module parses (else import throws; what it imports is not looked at)
// and then it is
//   * of a fn (or a let with a fn literal) that nothing in its file assigns: its parameters and its
//     result as declared
//   * of a let with an annotation and a value its declared type (one without a value is nil in the
//     map, whatever gets assigned later)
// The map a file gets belongs to the VM: what a host does with the files it loads, and scripts of
// the same VM that this one does not import, are not seen, as for the fns of a file (typechk.rs).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use crate::api::{Api, Sig};
use crate::ast::*;
use crate::kept::Kept;
use crate::ls::{Index, Loader, SymKind};
use crate::lsapi;
use crate::module::norm_path;

const MAX_FILES: usize = 32;
const MAX_BYTES: usize = 512 << 10;

/// the names of a module whose types are declared
#[derive(Default)]
pub(crate) struct Module {
    pub fns: BTreeMap<String, Sig>,
    pub vals: BTreeMap<String, String>,
}

/// an import of a file: the variable that holds it, the path as written
type Import = (Option<usize>, String);

/// see the module comment
pub(crate) fn modules(prog: &Program, idx: &Index, api: &Api, load: Loader) -> BTreeMap<usize, Module> {
    all(prog, idx, api, load).unwrap_or_default()
}

/// None: nothing is known
fn all(prog: &Program, idx: &Index, api: &Api, load: Loader) -> Option<BTreeMap<usize, Module>> {
    let mut out = BTreeMap::new();
    let (own, kept) = imports(prog, idx, api)?;
    if own.is_empty() {
        return Some(out);
    }
    // the files by their normalised paths, with what they export
    let mut mods: BTreeMap<String, Option<File>> = BTreeMap::new();
    let mut todo: Vec<(String, String)> = own.iter().map(|(_, p)| (norm_path("", p), p.clone())).collect();
    let mut deletes = deleted(&kept, &own, "");
    let mut bytes = 0;
    while let Some((path, written)) = todo.pop() {
        if mods.contains_key(&path) {
            continue;
        }
        if mods.len() >= MAX_FILES {
            return None;
        }
        let text = load(&written)?;
        bytes += text.len();
        if bytes > MAX_BYTES {
            return None;
        }
        let (p, errors) = crate::parse_partial("", &text);
        if !errors.is_empty() {
            mods.insert(path, None);
            continue;
        }
        let ix = crate::ls::index_of(&p, &text);
        let (next, k) = imports(&p, &ix, api)?;
        deletes.extend(deleted(&k, &next, &path));
        todo.extend(next.into_iter().map(|(_, w)| norm_path(&path, &w)).map(|w| (w.clone(), w)));
        let f = file(&p, &ix, api);
        mods.insert(path, Some(f));
    }
    // m.delete(..) is the map's unless the module has a fn of that name
    if deletes.iter().any(|d| matches!(mods.get(d), Some(Some(f)) if !f.names.contains("delete"))) {
        return None;
    }
    let written: BTreeSet<usize> = idx.uses.iter().filter(|u| u.write).filter_map(|u| u.sym).collect();
    for (i, p) in own {
        let Some(i) = i.filter(|i| !written.contains(i) && idx.symbols[*i].kind == SymKind::Global) else { continue };
        if let Some(Some(f)) = mods.get(&norm_path("", &p)) {
            out.insert(i, Module { fns: f.types.fns.clone(), vals: f.types.vals.clone() });
        }
    }
    Some(out)
}

/// what a file exports: every name, and those with declared types
struct File {
    names: BTreeSet<String>,
    types: Module,
}

/// the files whose maps get a .delete(..)
fn deleted(kept: &Kept, own: &[Import], from: &str) -> Vec<String> {
    own.iter().filter(|(i, _)| i.is_some_and(|i| kept.deletes.contains(&i))).map(|(_, p)| norm_path(from, p)).collect()
}

/// the imports of a file; None: one may be changed, handed on or is not known
fn imports(prog: &Program, idx: &Index, api: &Api) -> Option<(Vec<Import>, Kept)> {
    let free = |e: &Expr| matches!(&e.kind, ExprKind::Var(n) if n == "import") && idx.use_from(e.span.start).is_none_or(|u| u.sym.is_none());
    // let m = import("path"): the call's byte, the name's
    let mut lets: BTreeMap<u32, u32> = BTreeMap::new();
    let (mut names, mut calls) = (0, Vec::new());
    visit(&prog.body, &mut |n| match n {
        Node::Stmt(Stmt { kind: StmtKind::Let { pat: Pattern { kind: PatKind::Name(n), .. }, init: Some(e) }, .. }) => {
            if matches!(&e.kind, ExprKind::Call(f, _) if free(f)) {
                lets.insert(e.span.start, n.span.start);
            }
        }
        Node::Expr(e) => match &e.kind {
            ExprKind::Var(_) if free(e) => names += 1,
            ExprKind::Call(f, args) if free(f) => calls.push((e.span, args)),
            _ => {}
        },
        _ => {}
    });
    let kept = Kept::new(prog, idx);
    let mut out = Vec::new();
    if names == 0 {
        return Some((out, kept));
    }
    if names != calls.len() || api.global("import").is_some() {
        return None;
    }
    for (sp, args) in calls {
        let [Expr { kind: ExprKind::Str(path), .. }] = args.as_slice() else { return None };
        let sym = match lets.get(&sp.start) {
            Some(n) => Some(idx.symbols.iter().position(|s| s.span.start == *n)?),
            None => None,
        };
        if !sym.map_or_else(|| kept.at(sp.start), |i| kept.syms[i]) {
            return None;
        }
        out.push((sym, path.clone()));
    }
    Some((out, kept))
}

/// the exports of a module
fn file(prog: &Program, idx: &Index, api: &Api) -> File {
    let mut f = File { names: BTreeSet::new(), types: Module::default() };
    let types = lsapi::declared(prog, idx, api);
    let mut add = |n: &Name, value: bool| {
        if n.text.starts_with('_') {
            return;
        }
        f.names.insert(n.text.clone());
        let Some(i) = types.decl(n.span.start) else { return };
        if let Some(s) = types.fns.get(&i) {
            f.types.fns.insert(n.text.clone(), s.clone());
        } else if value && types.declared[i] {
            f.types.vals.insert(n.text.clone(), types.sym[i].clone());
        }
    };
    for s in &prog.body {
        match &s.kind {
            StmtKind::Let { pat, init } => {
                let mut names = Vec::new();
                pat.names(&mut names);
                names.into_iter().for_each(|n| add(n, init.is_some()));
            }
            StmtKind::Fn(FnDef { name: Some(n), .. }) => add(n, false),
            _ => {}
        }
    }
    f
}
