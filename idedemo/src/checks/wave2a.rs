// checks/wave2a -- (S4 wave 2 a) idedemo --check for the debugger, the object catalogue and the
// console past its old limit (docs/IDE.md "The debugger and the catalogue")
//
//   debugger    breakpoints (into each new VM of the user's set, kept across Ausführen, in an
//               event's listener, in a timer, with a condition, a condition that is no
//               expression, the lines moving with the editor's text), every step kind (Into,
//               Over, Out, Continue), Anhalten while a loop runs and another set goes on
//               meanwhile, Stopp, the call stack, the variables as a tree (the groups, a list's
//               and a map's children, a value in a value), the watch expressions (in the
//               chosen call, errors, read only), the execution line, the rename of F2, (S7b) the
//               modules of the user's folder in the editor's diagnostics
//   catalogue   the tree of the demo's description (groups, entries, members with their kinds),
//               the filter, the texts in English after a switch, the rows made again for a new
//               description
//   console     400 lines in one set (twice the VM's old limit of further scripts): statements
//               whose names stay, expressions with their values, no error
//
// The Ide has a debugger of its own (standard_panels); these checks drive a second one by hand
// (its hooks as the Ide calls them): each takes out only the breakpoints it placed.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ide::catalogue::{catalogue_rows, Catalogue};
use ide::debugger::{frame_text, key_of_path, Debugger, Op};
use ide::{Arg, Budget, Config, Ide, LineKind, Panel, Script, SetKind, SetState};
use script::{PauseReason, Step};
use ui::{TextEdit, TextPos, TreeState};

use super::{lines_of, T};
use crate::board::{self, Board};

pub(super) const GROUPS: &[(&str, fn(&mut T))] = &[("debugger", debugger), ("catalogue", catalogue), ("console", console)];

fn ide_of(src: &str) -> Ide {
    let cfg = Config { id: 0x0010_0000, timer: 0x4A53_0001, budget: Budget::default(), manifest: Some(String::from(crate::PERMISSIONS)), user_dir: String::from("data://scripts-check") };
    let mut ide = Ide::new(board::api(), cfg, Script::new("main.jfs", src));
    ide.runner.set_global("board", Arg::Object("board", 0));
    ide
}

/// ticks at now (the debugger told after each, as the Ide tells its panels): at least one
/// (due timers fire in it), then until a set pauses or nothing is left to run now, at most n
fn run(ide: &mut Ide, dbg: &mut Debugger, h: &mut Board, now: u64, n: u32) {
    for _ in 0..n {
        ide.tick(now, h);
        dbg.ticked(ide);
        if dbg.paused(ide).is_some() || !ide.runner.has_work() {
            break;
        }
    }
}

/// what the console shows since the last call (Ide::tick takes the runner's lines there)
fn shown(ide: &mut Ide) -> String {
    let s = ide.console.text();
    ide.console.clear();
    s
}

/// the events the board raised, to the scripts
fn events(ide: &mut Ide, h: &mut Board) {
    for (ty, id, ev, args) in h.take_events() {
        ide.emit(ty, id, ev, &args);
    }
}

/// where the shown pause is: (line, reason, frames)
fn at(ide: &Ide, dbg: &Debugger) -> Option<(u32, PauseReason, usize)> {
    let (_, p) = dbg.paused(ide)?;
    Some((p.line, p.reason, dbg.frames(ide).len()))
}

fn has_row(rows: &[ide::debugger::VarRow], label: &str) -> bool {
    rows.iter().any(|r| r.label == label)
}

const SRC: &str = "let s1 = board.add(\"rect\", 1, 2, 3, 4, \"Hallo\")
let total = 0
fn add(n) {
  let doubled = n * 2
  total += doubled
  return doubled
}
let list = [1, 2, 3]
let m = {\"a\": 1, \"b\": [4, 5]}
for x in list {
  add(x)
}
board.on(\"selection_changed\", fn(s) {
  let picked = s == nil ? \"-\" : s.text
  print(\"Auswahl ${picked}\")
})
timer.after(50, fn() {
  print(\"Zeitgeber\")
})
print(\"fertig ${total}\")
";

fn debugger(t: &mut T) {
    let mut ide = ide_of(SRC);
    let mut dbg = Debugger::new();
    let mut h = Board::new();
    let user = ide.user;
    // ---- a breakpoint, into the VM that Ausführen makes
    dbg.toggle(&mut ide, 4);
    t.eq("bp: on the list", dbg.breakpoints().iter().map(|b| (b.file.as_str(), b.line)).collect::<Vec<_>>(), alloc::vec![("main.jfs", 4)]);
    t.eq("bp: in the editor's gutter", ide.editor.doc.breakpoints().to_vec(), alloc::vec![(3usize, ui::BP_ON)]);
    ide.run_user();
    dbg.set_built(&mut ide, user);
    t.eq("bp: in the new VM", ide.runner.vm(user).map(|vm| vm.breakpoints().iter().map(|b| (b.line, b.at)).collect::<Vec<_>>()), Some(alloc::vec![(4, Some(4))]));
    run(&mut ide, &mut dbg, &mut h, 0, 20);
    t.eq("bp: paused at it", at(&ide, &dbg), Some((4, PauseReason::Breakpoint, 2)));
    t.eq("bp: the set's state", ide.runner.state(user), Some(SetState::Paused));
    t.eq("bp: the execution line", ide.editor.doc.exec_line(), Some(3));
    t.eq("stack: the calls", dbg.frames(&ide).iter().map(frame_text).collect::<Vec<_>>(), alloc::vec![String::from("add (main.jfs:4)"), String::from("Hauptprogramm (main.jfs:11)")]);
    t.eq("bp: hit once", dbg.hits(&ide), alloc::vec![1]);
    // ---- the variables' tree
    let rows = dbg.var_rows(&ide);
    t.check("vars: the locals' group", has_row(&rows, "Lokal (2)") || has_row(&rows, "Lokal (1)"));
    t.check("vars: the parameter", has_row(&rows, "n = 1"));
    t.check("vars: the globals closed", rows.iter().any(|r| r.label.starts_with("Global (")) && !has_row(&rows, "total = 0"));
    dbg.vars.expanded.insert(key_of_path("G"));
    let rows = dbg.var_rows(&ide);
    t.check("vars: the globals open", has_row(&rows, "total = 0") && has_row(&rows, "list = [1, 2, 3]") && has_row(&rows, "m = {a: 1, b: [4, 5]}"));
    t.check("vars: a list has children", rows.iter().any(|r| r.label == "list = [1, 2, 3]" && r.kids && r.detail == "list"));
    t.check("vars: an int has none", rows.iter().any(|r| r.label == "total = 0" && !r.kids && r.detail == "int"));
    dbg.vars.expanded.insert(key_of_path("G/list"));
    dbg.vars.expanded.insert(key_of_path("G/m"));
    let rows = dbg.var_rows(&ide);
    let kids = |rows: &[ide::debugger::VarRow], depth: u16| rows.iter().filter(|r| r.depth == depth).map(|r| r.label.clone()).collect::<Vec<_>>();
    t.check("vars: the list's items", ["0 = 1", "1 = 2", "2 = 3"].iter().all(|l| has_row(&rows, l)));
    t.check("vars: the map's entries", has_row(&rows, "a = 1") && rows.iter().any(|r| r.label == "b = [4, 5]" && r.kids && r.depth == 2));
    dbg.vars.expanded.insert(key_of_path("G/m/1"));
    let rows = dbg.var_rows(&ide);
    t.eq("vars: a value in a value", kids(&rows, 3), alloc::vec![String::from("0 = 4"), String::from("1 = 5")]);
    // the caller's call: its locals
    dbg.select_frame(&mut ide, 1);
    t.eq("stack: the second call chosen", dbg.frame, 1);
    t.check("vars: the caller's loop variable", has_row(&dbg.var_rows(&ide), "x = 1"));
    t.eq("stack: its place in the editor", ide.editor.doc.selection().caret.line, 10);
    // ---- watch expressions, in the chosen call
    for w in ["x * 10", "n", "total + 1", "nope", "add(1)"] {
        dbg.add_watch(w);
    }
    t.check("watch: no expression twice", !dbg.add_watch("n") && !dbg.add_watch("  "));
    let v = dbg.watch_values(&mut ide);
    t.eq("watch: in the caller", (v[0].as_str(), v[2].as_str()), ("x * 10 = 10", "total + 1 = 1"));
    t.check("watch: a name the call does not have", v[1].starts_with("n: "));
    t.check("watch: an unknown name", v[3].starts_with("nope: ") && v[3].contains("nope"));
    t.check("watch: no calls", v[4].starts_with("add(1): "));
    dbg.select_frame(&mut ide, 0);
    let v = dbg.watch_values(&mut ide);
    t.eq("watch: in the innermost call", v[1].as_str(), "n = 1");
    t.eq("watch: read only", ide.runner.vm(user).and_then(|vm| vm.global("total")), Some(script::Value::Int(0)));
    dbg.remove_watch(4);
    dbg.remove_watch(3);
    t.eq("watch: removed", dbg.watches.len(), 3);
    // ---- steps
    let step = |ide: &mut Ide, dbg: &mut Debugger, h: &mut Board, s: Op| {
        dbg.op(ide, s);
        run(ide, dbg, h, 0, 20);
        at(ide, dbg)
    };
    t.eq("step over: the next line", step(&mut ide, &mut dbg, &mut h, Op::Step(Step::Over)), Some((5, PauseReason::Step, 2)));
    t.eq("step: the execution line follows", ide.editor.doc.exec_line(), Some(4));
    t.eq("step into: no call, the next line", step(&mut ide, &mut dbg, &mut h, Op::Step(Step::Into)), Some((6, PauseReason::Step, 2)));
    t.eq("step out: back in the caller", step(&mut ide, &mut dbg, &mut h, Op::Step(Step::Out)).map(|a| (a.1, a.2)), Some((PauseReason::Step, 1)));
    t.eq("watch: the new values", dbg.watch_values(&mut ide)[2].as_str(), "total + 1 = 3");
    let mut into = None;
    for _ in 0..4 {
        into = step(&mut ide, &mut dbg, &mut h, Op::Step(Step::Into));
        if into.is_some_and(|a| a.2 == 2) {
            break;
        }
    }
    t.eq("step into: into the call (its breakpoint)", into, Some((4, PauseReason::Breakpoint, 2)));
    t.eq("step into: the next round", dbg.watch_values(&mut ide)[1].as_str(), "n = 2");
    t.eq("continue: the breakpoint again", step(&mut ide, &mut dbg, &mut h, Op::Continue), Some((4, PauseReason::Breakpoint, 2)));
    t.eq("continue: the third round", dbg.watch_values(&mut ide)[1].as_str(), "n = 3");
    t.eq("bp: hit three times", dbg.hits(&ide), alloc::vec![3]);
    dbg.toggle(&mut ide, 4);
    t.eq("bp: off the VM too", ide.runner.vm(user).map(|vm| vm.breakpoints().len()), Some(0));
    t.eq("continue: to the end", step(&mut ide, &mut dbg, &mut h, Op::Continue), None);
    t.check("continue: the output", shown(&mut ide).contains("fertig 12"));
    t.eq("continue: no execution line", ide.editor.doc.exec_line(), None);
    t.eq("continue: the set waits for its timer", ide.runner.state(user), Some(SetState::Waiting));
    // ---- a breakpoint in an event's listener and in a timer: invocations of their own
    dbg.toggle(&mut ide, 15);
    dbg.toggle(&mut ide, 18);
    let id = h.shapes.first().map_or(0, |s| s.id);
    h.select(Some(id));
    events(&mut ide, &mut h);
    run(&mut ide, &mut dbg, &mut h, 10, 20);
    t.eq("listener: paused in it", at(&ide, &dbg), Some((15, PauseReason::Breakpoint, 1)));
    t.eq("listener: the call", dbg.frames(&ide).first().map(frame_text), Some(String::from("Funktion ohne Namen (main.jfs:15)")));
    dbg.add_watch("picked");
    t.eq("listener: its local", dbg.watch_values(&mut ide).last().cloned(), Some(String::from("picked = \"Hallo\"")));
    t.check("listener: its parameter in the tree", dbg.var_rows(&ide).iter().any(|r| r.label.starts_with("s = ") && r.detail == "shape"));
    t.eq("listener: continue", step(&mut ide, &mut dbg, &mut h, Op::Continue), None);
    t.check("listener: it ran", shown(&mut ide).contains("Auswahl Hallo"));
    run(&mut ide, &mut dbg, &mut h, 49, 20);
    t.eq("timer: not due yet", at(&ide, &dbg), None);
    run(&mut ide, &mut dbg, &mut h, 50, 20);
    t.eq("timer: paused in it", at(&ide, &dbg), Some((18, PauseReason::Breakpoint, 1)));
    t.eq("timer: continue", step(&mut ide, &mut dbg, &mut h, Op::Continue), None);
    t.check("timer: it ran", shown(&mut ide).contains("Zeitgeber"));
    // ---- kept across Ausführen; a condition
    dbg.clear(&mut ide);
    t.check("condition: one that is no expression", dbg.set_condition(&mut ide, 5, "n ==").is_err() && dbg.breakpoints().is_empty());
    t.check("condition: set", dbg.set_condition(&mut ide, 5, "n == 3").is_ok());
    t.eq("condition: in the gutter", ide.editor.doc.breakpoints().to_vec(), alloc::vec![(4usize, ui::BP_COND)]);
    ide.run_user();
    dbg.set_built(&mut ide, user);
    t.eq("rebuild: the breakpoint in the new VM", ide.runner.vm(user).map(|vm| vm.breakpoints().iter().map(|b| (b.line, b.cond.clone())).collect::<Vec<_>>()), Some(alloc::vec![(5, Some(String::from("n == 3")))]));
    run(&mut ide, &mut dbg, &mut h, 100, 20);
    t.eq("condition: stops once it holds", at(&ide, &dbg), Some((5, PauseReason::Breakpoint, 2)));
    t.eq("condition: then", dbg.watch_values(&mut ide)[1].as_str(), "n = 3");
    t.eq("condition: hit once", dbg.hits(&ide), alloc::vec![1]);
    // ---- Stopp
    t.check("stop", dbg.op(&mut ide, Op::Stop));
    t.eq("stop: off", ide.runner.state(user), Some(SetState::Off));
    t.eq("stop: no pause, no execution line", (dbg.paused(&ide).is_some(), ide.editor.doc.exec_line()), (false, None));
    // ---- the breakpoints move with the editor's lines
    dbg.clear(&mut ide);
    dbg.toggle(&mut ide, 5);
    dbg.set_condition(&mut ide, 7, "true").ok();
    ide.editor.doc.apply_edits(&[TextEdit::new(TextPos::new(0, 0), TextPos::new(0, 0), "// neu\n")], "x");
    dbg.follow_editor(&mut ide);
    t.eq("editor: they moved with the text", dbg.breakpoints().iter().map(|b| (b.line, b.cond.clone())).collect::<Vec<_>>(), alloc::vec![(6, None), (8, Some(String::from("true")))]);
    ide.editor.doc.apply_edits(&[TextEdit::new(TextPos::new(5, 0), TextPos::new(6, 0), "")], "x");
    dbg.follow_editor(&mut ide);
    t.check("editor: a line deleted, the condition stays with its breakpoint", dbg.breakpoints().iter().any(|b| b.line == 7 && b.cond.as_deref() == Some("true")) && dbg.breakpoints().len() <= 2);
    t.eq("editor: the gutter as the list", ide.editor.doc.breakpoints().len(), dbg.breakpoints().len());
    dbg.clear(&mut ide);
    // ---- Anhalten while a loop runs; another set goes on meanwhile; the app's events wait
    ide.editor.set_text("let i = 0\nwhile true {\n  i += 1\n}\n");
    ide.run_user();
    dbg.set_built(&mut ide, user);
    let doc = ide.open_document(9, "Zweites.board", alloc::vec![Script::new("d.jfs", "let k = 0\nwhile true { k += 1 }\n")]);
    ide.runner.enable(doc, true);
    run(&mut ide, &mut dbg, &mut h, 200, 2);
    t.eq("pause: running", ide.runner.state(user), Some(SetState::Running));
    t.check("pause: Anhalten", dbg.op(&mut ide, Op::Pause));
    run(&mut ide, &mut dbg, &mut h, 216, 5);
    t.eq("pause: it stopped at a statement", at(&ide, &dbg).map(|a| a.1), Some(PauseReason::Pause));
    t.check("pause: inside the loop", at(&ide, &dbg).is_some_and(|a| (2..=3).contains(&a.0)));
    let fuel = |ide: &Ide, s: u64| ide.runner.set(s).map_or(0, |x| x.fuel);
    let (u0, d0) = (fuel(&ide, user), fuel(&ide, doc));
    for k in 0..3 {
        ide.tick(232 + 16 * k, &mut h);
        dbg.ticked(&mut ide);
    }
    t.eq("pause: the paused set holds", fuel(&ide, user), u0);
    t.check("pause: the other set goes on", fuel(&ide, doc) > d0 + 100_000);
    t.eq("pause: still paused", ide.runner.state(user), Some(SetState::Paused));
    t.check("pause: the variables", has_row(&dbg.var_rows(&ide), "Global (1)"));
    t.check("stop: the paused loop", dbg.op(&mut ide, Op::Stop));
    t.eq("stop: off", ide.runner.state(user), Some(SetState::Off));
    ide.runner.stop(doc);
    // ---- F2: the rename
    ide.editor.set_text("let menge = 1\nfn f() { return menge + 1 }\nprint(menge)\n");
    t.eq("rename: every place", ide.editor.rename(TextPos::new(0, 5), "anzahl"), Ok(3));
    t.eq("rename: the text", ide.editor.text(), String::from("let anzahl = 1\nfn f() { return anzahl + 1 }\nprint(anzahl)\n"));
    t.check("rename: a keyword is no name", ide.editor.rename(TextPos::new(0, 5), "while").is_err());
    t.check("rename: one undo step", ide.editor.doc.undo() && ide.editor.text().contains("menge + 1"));
    // ---- (S7b) the modules of the user's folder: the calls into them are checked
    ide.editor.modules = String::from("mem://modules-check");
    plat::mkdir("mem://modules-check");
    t.check("modules: written", plat::write_file("mem://modules-check/geo.jfs", b"fn area(r: float): float { return r }
"));
    let api = board::api();
    let mut found = |src: &str| {
        ide.editor.set_text(src);
        ide.editor.check(&api);
        ide.editor.doc.diagnostics().iter().map(|d| format!("{}:{}", d.line, d.col)).collect::<Vec<_>>()
    };
    t.eq("modules: a wrong argument", found("let geo = import(\"geo.jfs\")
let a: float = geo.area(\"x\")
"), alloc::vec![String::from("2:25")]);
    t.eq("modules: without annotations as before", found("let geo = import(\"geo.jfs\")
geo.area(\"x\")
"), Vec::new());
    t.eq("modules: not outside the folder", found("let geo = import(\"../modules-check/geo.jfs\")
let a: float = geo.area(\"x\")
"), Vec::new());
}

// ---------------------------------------------------------------- the catalogue

fn catalogue(t: &mut T) {
    ui::i18n::set_language_code("de");
    ide::texts::sync();
    let api = board::api();
    let mut open = TreeState::default();
    open.expanded.insert(key_of_path("g"));
    open.expanded.insert(key_of_path("t"));
    let rows = catalogue_rows(&api, "", &open);
    let labels = |rows: &[ide::catalogue::CatRow]| rows.iter().map(|r| (r.depth, r.label.clone(), r.detail.clone())).collect::<Vec<_>>();
    t.eq(
        "tree: the groups and entries",
        labels(&rows),
        alloc::vec![
            (0, String::from("Globale Namen"), String::from("2")),
            (1, String::from("board: board"), String::from("Wert")),
            (1, String::from("files"), String::from("Namensraum")),
            (0, String::from("Typen"), String::from("2")),
            (1, String::from("board"), String::from("Typ")),
            (1, String::from("shape"), String::from("Typ")),
        ]
    );
    t.check("tree: entries with members have children", rows.iter().filter(|r| r.depth == 1 && r.label != "board: board").all(|r| r.kids));
    t.eq("tree: a description", rows.iter().find(|r| r.label == "shape").map(|r| r.doc.as_str()), Some("Eine Form auf der Fläche."));
    // a type opened: its properties, methods and events in that order, each with its word
    // (the keys: the group, then the entry's number in api.catalogue(): board, files, board, shape)
    open.expanded.insert(key_of_path("t/2"));
    open.expanded.insert(key_of_path("g/1"));
    let rows = catalogue_rows(&api, "", &open);
    let board_kids: Vec<(String, String)> = rows.iter().skip_while(|r| r.label != "board").skip(1).take_while(|r| r.depth == 2).map(|r| (r.label.clone(), r.detail.clone())).collect();
    t.eq("tree: board's members", board_kids.len(), 9);
    t.eq("tree: the first, a property", board_kids.first().cloned(), Some((String::from("readonly count: int"), String::from("Eigenschaft"))));
    t.check("tree: a method", board_kids.iter().any(|k| k.0.starts_with("add(kind: str") && k.1 == "Methode"));
    t.eq("tree: the event", board_kids.last().cloned(), Some((String::from("selection_changed: shape | nil"), String::from("Ereignis"))));
    t.check("tree: the namespace's functions", rows.iter().any(|r| r.depth == 2 && r.label == "files.read(path: str): str" && r.detail == "Funktion"));
    // the filter: what matches, with what it belongs to
    let rows = catalogue_rows(&api, "SELECT", &TreeState::default());
    let found: Vec<String> = rows.iter().map(|r| r.label.clone()).collect();
    t.check("filter: case does not matter", found.iter().any(|l| l == "select(s: shape | nil): nil"));
    t.check("filter: with its type", found.iter().any(|l| l == "board") && found.iter().any(|l| l == "shape") && found.iter().any(|l| l == "select(): nil"));
    t.check("filter: the event", found.iter().any(|l| l == "selection_changed: shape | nil"));
    let rows = catalogue_rows(&api, "breite", &TreeState::default());
    t.eq("filter: in the descriptions too", rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>(), alloc::vec![String::from("Typen"), String::from("shape"), String::from("w: number")]);
    t.check("filter: nothing else", !found.iter().any(|l| l == "readonly count: int" || l == "files" || l == "move(dx: number, dy: number): shape"));
    t.eq("filter: nothing matches", catalogue_rows(&api, "gibtsnicht", &open).len(), 0);
    // English: the description in English (the demo's tr), the kinds' words
    ui::i18n::set_language_code("en");
    ide::texts::sync();
    let rows = catalogue_rows(&board::api(), "", &open);
    t.check("english: the groups", rows.iter().any(|r| r.label == "Global names") && rows.iter().any(|r| r.label == "Types"));
    t.check("english: the words", rows.iter().any(|r| r.detail == "Method") && rows.iter().any(|r| r.detail == "Property"));
    t.eq("english: a description", rows.iter().find(|r| r.label == "board: board").map(|r| r.doc.as_str()), Some("The board of the open document."));
    ui::i18n::set_language_code("de");
    ide::texts::sync();
    // the panel's rows follow the runner's description
    let mut ide = ide_of("");
    let mut cat = Catalogue::new();
    let n = cat.rows(&ide).len();
    t.eq("panel: the rows (with the runner's timer)", n, 7);
    ide.runner.set_api(script::Api::new("leer").func("hallo(): nil", "Sagt hallo."));
    let rows = cat.rows(&ide);
    t.check("panel: a new description, new rows", rows.iter().any(|r| r.label == "hallo(): nil") && rows.iter().any(|r| r.label == "timer"));
    cat.query = String::from("hallo");
    t.eq("panel: the filter", cat.rows(&ide).iter().map(|r| r.label.clone()).collect::<Vec<_>>(), alloc::vec![String::from("Globale Namen"), String::from("hallo(): nil")]);
}

// ---------------------------------------------------------------- the console

fn console(t: &mut T) {
    let mut b = Budget::default();
    b.limits.fuel = 10_000_000;
    let mut r = ide::Runner::new(board::api(), b, Some(crate::PERMISSIONS));
    r.set_global("board", Arg::Object("board", 0));
    let mut h = Board::new();
    let a = r.add_set(SetKind::User, "Anwender", alloc::vec![Script::new("main.jfs", "let basis = 1\n")], ide::Loader::None);
    super::settle(&mut r, &mut h, 0, 10);
    let (mut results, mut errors, mut lines) = (Vec::new(), Vec::new(), 0);
    for i in 0..200 {
        for l in [format!("let v{} = basis + {}", i, i), format!("v{} * 2", i)] {
            lines += 1;
            if r.console_line(a, &l).is_err() {
                errors.push(format!("{}: refused", l));
            }
        }
        super::settle(&mut r, &mut h, 0, 10);
        let got = r.take_lines();
        results.extend(lines_of(&got, Some(LineKind::Result)));
        errors.extend(lines_of(&got, Some(LineKind::Error)));
    }
    t.eq("console: 400 lines", lines, 400);
    t.eq("console: no errors", errors.first().cloned(), None);
    t.eq("console: every value", results.len(), 200);
    t.eq("console: the last values", results.iter().rev().take(2).cloned().collect::<Vec<_>>(), alloc::vec![String::from("= 400"), String::from("= 398")]);
    r.console_line(a, "v0 + v199 + basis").ok();
    r.console_line(a, "nil").ok();
    super::settle(&mut r, &mut h, 0, 10);
    t.eq("console: names of the first lines stay", lines_of(&r.take_lines(), None), alloc::vec![String::from("= 202")]);
    t.eq("console: one variable for the values", r.vm(a).and_then(|vm| vm.global("__konsole")), Some(script::Value::Nil));
    t.eq("console: no further globals", (r.vm(a).and_then(|vm| vm.global("__konsole1")), r.vm(a).and_then(|vm| vm.global("__konsole400"))), (None, None));
}
