// checks -- idedemo --check: the self-checks of jfscript-ide and the demo, without a window (the
// app's PERMISSIONS are installed: ui::main! did it before)
//
//   runner   the frame budget (no tick uses more than its fuel, a long computation goes over
//            several ticks and uses the fuel of one run in one go, two sets share a tick), a
//            runaway call (it ends with a message after its fuel, the set and the others go on),
//            events (a listener of selection_changed an invocation, cx.origin() names the set),
//            timers (after, every, cancel on the app's clock), await (timer.sleep, a console
//            line while an invocation waits), the console (expressions with their value,
//            statements whose names stay, errors with the line's columns, a set that is off),
//            stop, replace, a document's set off until enable
//   rights   the frame of the user's scripts from the app's PERMISSIONS, rule_for, a document's
//            frame (refused, allowed after a question, refused again), the user's frame inside
//            the app's bound (allowed, refused, an ask line nobody answers), the questions
//            through the runner and their answers, two documents apart
//   texts    jfscript-ide's table against its sources (every key of t! / tf! a row with a cell
//            in every language and the same placeholders, every row a key; the columns those
//            of JFScript's messages), the demo's catalogue against its texts, the English texts,
//            (S6) Spanish, Italian and French, a language without a column, German again
//   board    the document format (load, save, again), the description (Api::validate)
//   built    Panel::set_built for every new VM before it runs: one a panel's hook built by
//            runner.replace (as the window "Skripte" does) is told at the next tick
//   debugger, catalogue, console   wave 2 (a): checks/wave2a.rs
//   trust, bindings, questions   wave 2 (b): checks/trust_scripts.rs

mod trust_scripts;

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use ide::rights::{rule_for, user_manifest, Frame};
use ide::{Arg, Budget, Line, LineKind, Loader, Runner, Script, SetKind, SetState};

use crate::board::{self, Board};

// (wave 2 a) the debugger, the catalogue, the console past its old limit: checks/wave2a.rs
mod wave2a;

/// the result collector of a group
struct T {
    group: &'static str,
    ok: u32,
    failed: u32,
}

impl T {
    fn check(&mut self, name: &str, cond: bool) {
        if cond {
            self.ok += 1;
        } else {
            self.failed += 1;
            plat::write_stdout(format!("FAIL {}: {}\n", self.group, name).as_bytes());
        }
    }
    fn eq<A: PartialEq + core::fmt::Debug>(&mut self, name: &str, got: A, want: A) {
        if got == want {
            self.ok += 1;
        } else {
            self.failed += 1;
            plat::write_stdout(format!("FAIL {}: {}: got {:?}, want {:?}\n", self.group, name, got, want).as_bytes());
        }
    }
}

pub fn run() -> i32 {
    let groups: [(&'static str, fn(&mut T)); 5] = [("runner", runner), ("rights", rights), ("texts", texts), ("board", board_doc), ("built", built)];
    let only = plat::arg_value("--only");
    let (mut failed, mut total) = (0, 0);
    for (name, f) in groups.into_iter().chain(wave2a::GROUPS.iter().copied()).chain(trust_scripts::GROUPS) {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let mut t = T { group: name, ok: 0, failed: 0 };
        f(&mut t);
        plat::write_stdout(format!("{:<8} {} ok, {} failed\n", name, t.ok, t.failed).as_bytes());
        failed += t.failed;
        total += t.ok + t.failed;
    }
    plat::write_stdout(format!("idedemo --check: {} of {} checks passed\n", total - failed, total).as_bytes());
    failed.min(100) as i32
}

// ---------------------------------------------------------------- the panels told of new VMs

fn built(t: &mut T) {
    use alloc::boxed::Box;
    use alloc::rc::Rc;
    use core::cell::RefCell;
    use ide::{Config, Ide, Panel, SetId};

    // a panel that writes down each set_built with whether the set's script printed already
    struct Probe(Rc<RefCell<Vec<(SetId, bool)>>>);
    impl Panel for Probe {
        fn title(&self) -> String {
            String::from("probe")
        }
        fn view(&mut self, _ui: &mut ui::Ui, _id: u32, _ide: &mut Ide) {}
        fn set_built(&mut self, ide: &mut Ide, set: SetId) {
            let ran = ide.console.text().contains("lief");
            self.0.borrow_mut().push((set, ran));
        }
    }

    let cfg = Config { id: 0x0010_0000, timer: 0x4A53_0001, budget: Budget::default(), manifest: Some(String::from(crate::PERMISSIONS)), user_dir: String::from("data://scripts-check") };
    let mut ide = Ide::new(board::api(), cfg, Script::new("main.jfs", "print(\"lief\")\n"));
    ide.runner.set_global("board", Arg::Object("board", 0));
    let log = Rc::new(RefCell::new(Vec::new()));
    ide.add_panel(Box::new(Probe(log.clone())));
    let mut h = Board::new();
    let user = ide.user;
    // the user's first VM (Ide::new; it waits for Ausführen): told at the first tick
    ide.tick(0, &mut h);
    t.eq("first VM: told at the first tick", log.borrow().clone(), vec![(user, false)]);
    // a VM a panel built by hand (the window "Skripte": runner.replace): told before it runs
    ide.console.clear();
    log.borrow_mut().clear();
    ide.runner.replace(user, vec![Script::new("tools.jfs", "print(\"lief\")\n")]);
    ide.tick(16, &mut h);
    t.eq("replaced: told before it ran", log.borrow().clone(), vec![(user, false)]);
    t.check("replaced: then it ran", ide.console.text().contains("lief"));
    // Ausführen and a document: each told once
    log.borrow_mut().clear();
    ide.run_user();
    let doc = ide.open_document(7, "Zeichnung.board", vec![Script::new("start.jfs", "print(1)\n")]);
    ide.tick(32, &mut h);
    t.eq("Ausführen and a document: each once", log.borrow().iter().map(|x| x.0).collect::<Vec<SetId>>(), vec![user, doc]);
    t.check("nothing left to tell", ide.runner.take_built().is_empty());
}

// ---------------------------------------------------------------- the runner

fn runner_of(frame_fuel: u64, call_fuel: u64) -> Runner {
    let mut b = Budget { frame_fuel, ..Budget::default() };
    b.limits.fuel = call_fuel;
    let mut r = Runner::new(board::api(), b, Some(crate::PERMISSIONS));
    r.set_global("board", Arg::Object("board", 0));
    r
}

fn user(r: &mut Runner, src: &str) -> u64 {
    r.add_set(SetKind::User, "Anwender", vec![Script::new("main.jfs", src)], Loader::None)
}

/// the texts of the lines (of one kind, or all)
fn lines_of(lines: &[Line], kind: Option<LineKind>) -> Vec<String> {
    lines.iter().filter(|l| kind.is_none_or(|k| l.kind == k)).map(|l| l.text.clone()).collect()
}

/// tick until nothing is left to run now (at most n ticks) -> the ticks it took
fn settle(r: &mut Runner, h: &mut Board, now: u64, n: u32) -> u32 {
    let mut k = 0;
    while r.has_work() && k < n {
        r.tick(now, h);
        k += 1;
    }
    k
}

fn runner(t: &mut T) {
    let mut h = Board::new();
    // ---- the frame budget: a long computation over several ticks
    let src = "let s = 0\nfor i in 0..100000 { s += i }\nprint(\"fertig ${s}\")\n";
    let mut r = runner_of(50_000, 10_000_000);
    let a = user(&mut r, src);
    let st = r.tick(0, &mut h);
    t.check("budget: the first tick uses at most the frame's fuel", st.counted <= 50_000 && st.fuel <= 50_000 + 64 && st.fuel >= 49_000);
    t.check("budget: work is left for the next tick", st.busy && r.state(a) == Some(SetState::Running));
    let mut ticks = 1;
    let mut over = false;
    while r.has_work() && ticks < 1000 {
        let st = r.tick(16 * ticks as u64, &mut h);
        over |= st.counted > 50_000;
        ticks += 1;
    }
    t.check("budget: no tick counts more than the frame's fuel", !over);
    t.check("budget: it took several ticks", ticks > 5);
    t.eq("budget: its output", lines_of(&r.take_lines(), Some(LineKind::Out)), vec![String::from("fertig 4999950000")]);
    // the same in one run: the same fuel (slicing changes when, not what)
    let c = script::compile_api("main.jfs", src, r.api()).expect("compiles");
    let mut vm = script::Vm::new(&c.program, r.budget().limits);
    let bo = vm.new_object("board", 0).expect("board");
    vm.set_global("board", bo);
    let one = vm.run(&mut h, u64::MAX);
    t.check("budget: the run in one go ends", matches!(one, script::Status::Done(_)));
    t.eq("budget: the same fuel in slices and in one go", r.set(a).map(|s| s.fuel), Some(vm.call_fuel()));

    // ---- two sets share a tick
    let mut r = runner_of(40_000, 10_000_000);
    let a = user(&mut r, "while true {}");
    let d = r.add_set(SetKind::Document(1), "Dok", vec![Script::new("d.jfs", "while true {}")], Loader::None);
    t.eq("sets: a document's set is off", r.state(d), Some(SetState::Off));
    r.tick(0, &mut h);
    t.eq("sets: the off set ran nothing", r.set(d).map(|s| s.fuel), Some(0));
    r.enable(d, true);
    let before = (r.set(a).map_or(0, |s| s.fuel), r.set(d).map_or(0, |s| s.fuel));
    let st = r.tick(16, &mut h);
    let used = (r.set(a).map_or(0, |s| s.fuel) - before.0, r.set(d).map_or(0, |s| s.fuel) - before.1);
    t.check("sets: both ran in the tick", used.0 > 0 && used.1 > 0);
    t.check("sets: each about half of the frame", used.0.abs_diff(20_000) < 200 && used.1.abs_diff(20_000) < 200);
    t.check("sets: together at most the frame", st.counted <= 40_000);
    r.stop(a);
    r.stop(d);
    t.check("stop: nothing left", !r.has_work());
    t.eq("stop: off", (r.state(a), r.state(d)), (Some(SetState::Off), Some(SetState::Off)));
    t.check("stop: a line says so", lines_of(&r.take_lines(), Some(LineKind::Info)).iter().any(|l| l.ends_with("angehalten")));
    t.check("stop: the user's set still takes console lines", r.console_line(a, "20 + 1").is_ok());
    t.check("stop: a document's set that is off takes none", r.console_line(d, "1").is_err());
    settle(&mut r, &mut h, 32, 10);
    t.eq("stop: the line ran", lines_of(&r.take_lines(), Some(LineKind::Result)), vec![String::from("= 21")]);
    t.eq("stop: the user's set is still off", r.state(a), Some(SetState::Off));

    // ---- a runaway call ends with a message; the set and the others go on
    let mut r = runner_of(50_000, 200_000);
    let a = user(&mut r, "print(\"los\")\nwhile true {}\n");
    let b = r.add_set(SetKind::User, "Zweiter", vec![Script::new("b.jfs", "let k = 0\n")], Loader::None);
    let mut k = 0;
    while r.has_work() && k < 100 {
        r.tick(16 * k, &mut h);
        k += 1;
    }
    let lines = r.take_lines();
    let errs = lines_of(&lines, Some(LineKind::Error));
    t.check("runaway: it ended after its fuel (some ticks)", (4..=10).contains(&k));
    t.check("runaway: the message says it ran too long", errs.iter().any(|e| e.contains("rechnete zu lange")) && errs.iter().any(|e| e.contains("Rechenzeit aufgebraucht")));
    t.eq("runaway: its print came", lines_of(&lines, Some(LineKind::Out)), vec![String::from("los")]);
    t.eq("runaway: the set is ready again", r.state(a), Some(SetState::Idle));
    t.eq("runaway: the other set ran meanwhile", r.state(b), Some(SetState::Idle));
    r.console_line(a, "1 + 1").expect("console");
    settle(&mut r, &mut h, 2000, 10);
    t.eq("runaway: a console line runs afterwards", lines_of(&r.take_lines(), Some(LineKind::Result)), vec![String::from("= 2")]);

    // ---- events: a listener an invocation, the origin names the set
    let mut r = runner_of(400_000, 10_000_000);
    let mut h = Board::new();
    let a = user(&mut r, "let s = board.add(\"rect\", 1, 2, 3, 4, \"Hallo\")\nboard.on(\"selection_changed\", fn(x) { print(\"sel ${x == nil ? \"-\" : x.text}\") })\n");
    settle(&mut r, &mut h, 0, 10);
    t.eq("events: the script made a shape", h.shapes.len(), 1);
    t.eq("events: cx.origin() of its calls is the set", h.last_origin, a);
    let id = h.shapes[0].id;
    h.select(Some(id));
    let evs = h.take_events();
    t.eq("events: the board raised one", evs.len(), 1);
    let mut queued = 0;
    for (ty, oid, ev, args) in evs {
        queued += r.emit(ty, oid, ev, &args);
    }
    t.eq("events: one listener queued", queued, 1);
    settle(&mut r, &mut h, 0, 10);
    h.select(None);
    for (ty, oid, ev, args) in h.take_events() {
        r.emit(ty, oid, ev, &args);
    }
    settle(&mut r, &mut h, 0, 10);
    t.eq("events: the handler ran for each", lines_of(&r.take_lines(), Some(LineKind::Out)), vec![String::from("sel Hallo"), String::from("sel -")]);
    r.stop(a);
    h.select(Some(id));
    let n: usize = h.take_events().into_iter().map(|(ty, oid, ev, args)| r.emit(ty, oid, ev, &args)).sum();
    t.eq("events: a stopped set hears none", n, 0);

    // ---- timers on the app's clock
    let mut r = runner_of(400_000, 10_000_000);
    let src = "let n = 0\nlet id = nil\nid = timer.every(30, fn() { n += 1\n print(\"every ${n}\")\n if n == 3 { timer.cancel(id) } })\ntimer.after(100, fn() { print(\"after\") })\n";
    let a = user(&mut r, src);
    r.tick(0, &mut h);
    t.eq("timers: none at once", lines_of(&r.take_lines(), None), Vec::<String>::new());
    t.eq("timers: the next is due at 30", r.next_due(), Some(30));
    t.eq("timers: waiting", r.state(a), Some(SetState::Waiting));
    let mut got = Vec::new();
    for now in [29, 30, 60, 90, 99, 100, 200] {
        r.tick(now, &mut h);
        got.extend(lines_of(&r.take_lines(), None).into_iter().map(|l| format!("{} {}", now, l)));
    }
    t.eq("timers: when they ran", got, vec![String::from("30 every 1"), String::from("60 every 2"), String::from("90 every 3"), String::from("100 after")]);
    t.eq("timers: none left", (r.next_due(), r.state(a)), (None, Some(SetState::Idle)));
    t.check("timers: a bad one throws", {
        r.console_line(a, "timer.after(-1, fn() {})").expect("console");
        settle(&mut r, &mut h, 300, 10);
        lines_of(&r.take_lines(), Some(LineKind::Error)).iter().any(|e| e.contains("timer.after"))
    });

    // ---- await: timer.sleep, a console line meanwhile
    let mut r = runner_of(400_000, 10_000_000);
    let a = user(&mut r, "print(\"a\")\nawait timer.sleep(50)\nprint(\"b\")\n");
    r.tick(0, &mut h);
    t.eq("await: before the wait", lines_of(&r.take_lines(), None), vec![String::from("a")]);
    t.eq("await: it waits", (r.state(a), r.set(a).map(|s| s.waiting())), (Some(SetState::Waiting), Some(1)));
    r.console_line(a, "40 + 2").expect("console");
    r.tick(10, &mut h);
    t.eq("await: a console line runs while it waits", lines_of(&r.take_lines(), None), vec![String::from("= 42")]);
    r.tick(49, &mut h);
    t.eq("await: not yet", lines_of(&r.take_lines(), None), Vec::<String>::new());
    r.tick(50, &mut h);
    t.eq("await: after the sleep", lines_of(&r.take_lines(), None), vec![String::from("b")]);
    t.eq("await: done", r.state(a), Some(SetState::Idle));

    // ---- the console
    let mut r = runner_of(400_000, 10_000_000);
    let mut h = Board::new();
    let a = user(&mut r, "let base = 10\n");
    settle(&mut r, &mut h, 0, 10);
    for l in ["1 + 2", "let x = base * 2", "x + 1", "\"a\" + \"b\"", "fn twice(v) { return v * 2 }", "twice(x)", "board.add(\"rect\", 0, 0)", "board.count", "nil", "prnt(1)", "1 +", "[1, 2].nope()"] {
        r.console_line(a, l).expect("console");
    }
    settle(&mut r, &mut h, 0, 50);
    let lines = r.take_lines();
    t.eq("console: the values", lines_of(&lines, Some(LineKind::Result)), vec![String::from("= 3"), String::from("= 21"), String::from("= \"ab\""), String::from("= 40"), String::from("= rect(1, \"\")"), String::from("= 1")]);
    let errs = lines_of(&lines, Some(LineKind::Error));
    t.eq("console: three errors", errs.len(), 3);
    t.check("console: an unknown name", errs.first().is_some_and(|e| e.starts_with("Fehler: ") && e.contains("prnt")));
    t.check("console: a syntax error at the line's column", errs.get(1).is_some_and(|e| e.contains(":1:4:") || e.starts_with("Fehler: ")));
    t.check("console: a run-time error in one line", errs.get(2).is_some_and(|e| e.starts_with("Fehler: ") && !e.contains('\n')));
    t.eq("console: the shape came", h.shapes.len(), 1);
    let d = r.add_set(SetKind::Document(2), "Dok", vec![Script::new("d.jfs", "let q = 1\n")], Loader::None);
    t.check("console: a set that is off takes no line", r.console_line(d, "1").is_err());

    // ---- replace: the set anew
    r.replace(a, vec![Script::new("main.jfs", "print(\"neu\")\n")]);
    settle(&mut r, &mut h, 0, 10);
    t.eq("replace: the new script ran", lines_of(&r.take_lines(), Some(LineKind::Out)), vec![String::from("neu")]);
    r.console_line(a, "x").expect("console");
    settle(&mut r, &mut h, 0, 10);
    t.check("replace: the old names are gone", lines_of(&r.take_lines(), Some(LineKind::Error)).iter().any(|e| e.contains('x')));
    // a script that does not compile: no VM, its errors
    let b = user(&mut r, "let = 3\n");
    t.eq("broken: its state", r.state(b), Some(SetState::Broken));
    t.check("broken: its errors", r.set(b).is_some_and(|s| !s.errors().is_empty()) && lines_of(&r.take_lines(), Some(LineKind::Error)).iter().any(|e| e.starts_with("main.jfs:1:")));
}

// ---------------------------------------------------------------- rights

fn rights(t: &mut T) {
    let tmp = plat::temp_dir().unwrap_or_default().replace('\\', "/");
    t.check("rights: the app's manifest is active", plat::policy::active());
    // the user's frame from the app's manifest
    let m = user_manifest(crate::PERMISSIONS);
    t.eq(
        "user_manifest",
        m.as_str(),
        "fs.user\nfs.write $TEMP/idedemo-ok/**\nfs.write $TEMP/idedemo-ask/**\nfs.write $APPCONFIG/** $APPDATA/** $APPCACHE/** $APPLOG/**\nfs.read $FONTS/** $EXE/**\n",
    );
    t.eq("user_manifest: agent and sandbox lines go", user_manifest("agent.deny x\nsandbox\nrecent\nprint # c\nask url https \"why\"\n").lines().take(2).collect::<Vec<_>>(), vec!["print", "url https"]);
    // rule_for
    let n = plat::policy::normalize(&format!("{}/abc.txt", tmp)).unwrap_or_default();
    t.eq("rule_for: a path", rule_for("fs.write", &format!("{}/abc.txt", tmp)), Some(format!("fs.write {}", n)));
    t.eq("rule_for: no rule for a blank or # (they would match more)", rule_for("fs.write", &format!("{}/a b#c.txt", tmp)), None);
    t.eq("rule_for: a URL", rule_for("url", "HTTPS://example.org/x"), Some(String::from("url https")));
    t.eq("rule_for: print", rule_for("print", ""), Some(String::from("print")));
    t.eq("rule_for: a program by name", rule_for("process", "notepad"), Some(String::from("process notepad")));
    t.eq("rule_for: none for agents", rule_for("agent", "doc.save"), None);
    // a document's frame: nothing, then the one rule
    let ok_file = format!("{}/idedemo-ok/check-doc.txt", tmp);
    plat::mkdir(&format!("{}/idedemo-ok", tmp));
    let mut f = Frame::document("Dok #check");
    let (w, refused) = f.run(|| plat::write_file(&ok_file, b"x"));
    t.check("document: refused", !w);
    t.eq("document: one refusal of its own", refused.iter().map(|d| (d.kind, d.plugin.as_str())).collect::<Vec<_>>(), vec![("fs.write", "Dok #check")]);
    let rule = rule_for("fs.write", &ok_file).expect("rule");
    t.check("document: grant", f.grant(&rule).is_ok());
    t.eq("document: decided", f.decided(&rule), Some(true));
    let (w, refused) = f.run(|| plat::write_file(&ok_file, b"x"));
    t.check("document: allowed after the grant", w && refused.is_empty());
    let (w, _) = f.run(|| plat::write_file(&format!("{}/idedemo-ok/other.txt", tmp), b"x"));
    t.check("document: only that file", !w);
    let mut g = Frame::document("Dok #check2");
    let (w, _) = g.run(|| plat::read_file(&ok_file).is_some());
    t.check("document: another document's frame has nothing", !w);
    g.refuse(&rule);
    t.eq("document: refused stays refused", g.decided(&rule), Some(false));
    // beyond the app's bound even with a grant
    let no_file = format!("{}/idedemo-no/check.txt", tmp);
    let rule_no = rule_for("fs.write", &no_file).expect("rule");
    t.check("document: grant beyond the app", f.grant(&rule_no).is_ok());
    let (w, refused) = f.run(|| plat::write_file(&no_file, b"x"));
    t.check("document: the app's bound holds", !w && refused.len() == 1);
    // the user's frame: the app's rules
    let u = Frame::user("Anwender #check", Some(crate::PERMISSIONS), "");
    t.check("user: restricted", u.restricted());
    let (w, refused) = u.run(|| plat::write_file(&ok_file, b"y"));
    t.check("user: what the app may", w && refused.is_empty());
    let (w, refused) = u.run(|| plat::write_file(&no_file, b"y"));
    t.check("user: not what the app may not", !w && refused.iter().any(|d| d.plugin == "Anwender #check"));
    let (w, _) = u.run(|| plat::write_file(&format!("{}/idedemo-ask/check.txt", tmp), b"y"));
    t.check("user: an ask line nobody answers is refused (headless)", !w);
    let free = Frame::user("frei", None, "");
    t.check("user: no app manifest, no scope", !free.restricted());
    // through the runner: a question, its answers
    let mut r = runner_of(400_000, 10_000_000);
    let mut h = Board::new();
    let src = format!("fn save() {{ files.write(\"{}\", \"vom Dokument\")\n print(\"geschrieben\") }}\nsave()\n", ok_file);
    let d = r.add_set(SetKind::Document(5), "Zeichnung.board", vec![Script::new("start.jfs", &src)], Loader::None);
    r.enable(d, true);
    settle(&mut r, &mut h, 0, 10);
    let lines = r.take_lines();
    t.eq("runner: one question", r.questions().len(), 1);
    let q = r.questions()[0].clone();
    t.eq("runner: the question", (q.set, q.kind, q.rule.clone(), q.set_name.clone()), (d, "fs.write", rule.clone(), String::from("Zeichnung.board")));
    t.check("runner: the script got an error", lines_of(&lines, Some(LineKind::Error)).iter().any(|e| e.contains("lässt sich nicht schreiben")));
    t.check("runner: a note says it waits for the user", lines_of(&lines, Some(LineKind::Info)).iter().any(|e| e.contains("bis du ihn erlaubst")));
    t.check("runner: answer", r.answer(q.id, true));
    t.check("runner: no question left", r.questions().is_empty());
    r.call(d, "save", &[]).expect("call");
    settle(&mut r, &mut h, 0, 10);
    t.eq("runner: allowed now", lines_of(&r.take_lines(), Some(LineKind::Out)), vec![String::from("geschrieben")]);
    // refused: asked no more
    let d2 = r.add_set(SetKind::Document(6), "Zweites.board", vec![Script::new("s.jfs", &src)], Loader::None);
    r.enable(d2, true);
    settle(&mut r, &mut h, 0, 10);
    let q2 = r.questions().iter().find(|q| q.set == d2).cloned().expect("question");
    r.take_lines();
    t.check("runner: refuse", r.answer(q2.id, false));
    r.call(d2, "save", &[]).expect("call");
    settle(&mut r, &mut h, 0, 10);
    t.check("runner: refused again without a question", r.questions().is_empty() && lines_of(&r.take_lines(), Some(LineKind::Error)).iter().any(|e| e.contains("lässt sich nicht schreiben")));
    // the user's set through the runner: what the app may
    let a = user(&mut r, &format!("files.write(\"{}\", \"u\")\nprint(\"ok\")\ntry {{ files.write(\"{}\", \"u\") }} catch e {{ print(\"nein\") }}\n", ok_file, no_file));
    settle(&mut r, &mut h, 0, 10);
    let lines = r.take_lines();
    t.eq("runner: the user's script", lines_of(&lines, Some(LineKind::Out)), vec![String::from("ok"), String::from("nein")]);
    t.check("runner: no question for the user's set", r.questions().iter().all(|q| q.set != a));
    t.check("runner: a note of the refusal", lines_of(&lines, Some(LineKind::Info)).iter().any(|l| l.contains("Zugriff verweigert: fs.write")));
    plat::delete(&ok_file);
}

// ---------------------------------------------------------------- texts

const IDE_SOURCES: &[(&str, &str)] = &[
    ("lib.rs", include_str!("../../ide/lib.rs")),
    ("ask.rs", include_str!("../../ide/ask.rs")),
    ("console.rs", include_str!("../../ide/console.rs")),
    ("editor.rs", include_str!("../../ide/editor.rs")),
    ("host.rs", include_str!("../../ide/host.rs")),
    ("rights.rs", include_str!("../../ide/rights.rs")),
    ("runner.rs", include_str!("../../ide/runner.rs")),
    ("texts.rs", include_str!("../../ide/texts.rs")),
    // ---- wave 2 (a): its sources here
    ("debugger.rs", include_str!("../../ide/debugger.rs")),
    ("catalogue.rs", include_str!("../../ide/catalogue.rs")),

    // ---- wave 2 (b): its sources here
    ("scripts.rs", include_str!("../../ide/scripts.rs")),
    ("trust.rs", include_str!("../../ide/trust.rs")),

];

const DEMO_SOURCES: &[(&str, &str)] = &[("main.rs", include_str!("main.rs")), ("board.rs", include_str!("board.rs"))];

/// the string literals after `mark` in a source (t!(" / tr(" ..): their text with \" and \\
/// undone
fn literals(src: &str, mark: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(p) = rest.find(mark) {
        let after = &rest[p + mark.len()..];
        // a whole word: format!(" is no t!("
        if rest[..p].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            rest = after;
            continue;
        }
        let mut s = String::new();
        let mut chars = after.chars();
        let mut done = false;
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('n') => s.push('\n'),
                    Some(x) => s.push(x),
                    None => break,
                },
                '"' => {
                    done = true;
                    break;
                }
                c => s.push(c),
            }
        }
        if done {
            out.push(s);
        }
        rest = after;
    }
    out
}

/// the {} placeholders of a text
fn holes(s: &str) -> usize {
    s.replace("{{", "").replace("}}", "").matches("{}").count()
}

fn texts(t: &mut T) {
    // jfscript-ide's table against its sources
    let rows: Vec<(&str, &str)> = ide::texts::rows().collect();
    let mut keys: Vec<String> = Vec::new();
    for (file, src) in IDE_SOURCES {
        // (the macros' own definitions are no keys)
        let body = if *file == "texts.rs" { "" } else { src };
        for k in literals(body, "t!(\"").into_iter().chain(literals(body, "tf!(\"")) {
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
    }
    t.check("ide table: keys found", keys.len() > 40);
    // (S6) the columns: JFDiagrammer's five languages, those of JFScript's messages
    let langs: Vec<&str> = ide::texts::languages().collect();
    t.eq("ide table: the languages", langs.clone(), vec!["de", "en", "es", "it", "fr"]);
    t.eq("ide table: the languages of JFScript's messages", langs.clone(), script::languages());
    for k in &keys {
        match rows.iter().find(|r| r.0 == k) {
            None => t.check(&format!("ide table: a row for {:?}", k), false),
            Some((_, row)) => {
                let cells: Vec<&str> = row.split('\t').collect();
                t.eq(&format!("ide table: the cells of {:?}", k), cells.len(), langs.len());
                for (i, lang) in langs.iter().enumerate().skip(1) {
                    let c = cells.get(i).copied().unwrap_or("");
                    t.check(&format!("ide table: {} for {:?}", lang, k), !c.is_empty() && c.trim() == c);
                    t.eq(&format!("ide table: placeholders of {:?} in {}", k, lang), holes(c), holes(k));
                    if i >= 2 {
                        t.check(&format!("ide table: {} of {:?} quotes with « »", lang, k), !c.contains(['„', '“', '”']));
                    }
                }
            }
        }
    }
    for (k, _) in &rows {
        t.check(&format!("ide table: the row {:?} is used", k), keys.iter().any(|x| x == k));
    }
    let mut seen: Vec<&str> = Vec::new();
    for (k, _) in &rows {
        t.check(&format!("ide table: {:?} once", k), !seen.contains(k));
        seen.push(k);
    }
    // the demo's catalogue against its texts: tr("..") of the sources, the samples' names, the
    // description's texts
    let cat = include_str!("../locales/ui.tsv");
    let crow = |k: &str| cat.lines().skip(1).find(|l| l.split('\t').next() == Some(k)).map(String::from);
    let mut dk: Vec<String> = Vec::new();
    for (_, src) in DEMO_SOURCES {
        dk.extend(literals(src, "tr(\""));
    }
    dk.extend(crate::samples::SAMPLES.iter().map(|s| String::from(s.0)));
    dk.push(String::from(crate::DESC.title));
    ui::i18n::set_language_code("de");
    for e in flatten(&board::api().catalogue()) {
        if !e.is_empty() {
            dk.push(e);
        }
    }
    for k in &dk {
        let row = crow(k);
        t.check(&format!("demo catalogue: English for {:?}", k), row.as_deref().and_then(|r| r.split('\t').nth(1)).is_some_and(|e| !e.is_empty()));
    }
    // English, then German again
    ui::i18n::set_language_code("en");
    t.check("texts: sync sees the switch", ide::texts::sync());
    t.eq("texts: English", (ide::texts::tr("Ausführen"), ide::texts::tr("Stopp"), ide::texts::language()), ("Run", "Stop", "en"));
    t.eq("texts: JFScript's messages follow", script::language(), "en");
    t.eq("texts: tf in English", ide::texts::fill("Bild {}: {} von {} Brennstoff", &[&1, &2, &3]), String::from("Frame 1: 2 of 3 fuel"));
    t.eq("texts: the demo's catalogue", crate::tr("Form hinzufügen"), String::from("Add shape"));
    let mut r = runner_of(400_000, 10_000_000);
    let mut h = Board::new();
    let a = user(&mut r, "print(1)\n");
    settle(&mut r, &mut h, 0, 10);
    r.take_lines();
    r.console_line(a, "nope(1)").expect("console");
    settle(&mut r, &mut h, 0, 10);
    let errs = lines_of(&r.take_lines(), Some(LineKind::Error));
    t.check("texts: an error in English", errs.iter().any(|e| e.starts_with("Error: ") && e.contains("Unknown name")));
    // (S6) Spanish, Italian, French: the demo's catalogue offers the library's languages, so
    // ui::i18n::language_code() names them; jfscript-ide's texts and JFScript's messages follow
    let shown: [(&str, &str, &str, &str, &str, &str); 3] = [
        ("es-ES", "es", "Ejecutar", "Fotograma 1: 2 de 3 de combustible", "Un script de «Zeichnung.board» quiere imprimir.", "Error: Nombre desconocido nope"),
        ("it", "it", "Esegui", "Fotogramma 1: 2 di 3 di carburante", "Uno script di «Zeichnung.board» vuole stampare.", "Errore: Nome sconosciuto nope"),
        ("fr-CH", "fr", "Exécuter", "Image 1\u{a0}: 2 sur 3 de carburant", "Un script de «\u{a0}Zeichnung.board\u{a0}» veut imprimer.", "Erreur: Nom inconnu nope"),
    ];
    for (tag, code, run, frame, asks, err) in shown {
        ui::i18n::set_language_code(tag);
        t.check(&format!("texts {}: sync sees the switch", code), ide::texts::sync());
        t.eq(&format!("texts {}: the column of both tables", code), (ui::i18n::language_code().as_str(), ide::texts::language(), script::language()), (code, code, code));
        t.eq(&format!("texts {}: a button", code), ide::texts::tr("Ausführen"), run);
        t.eq(&format!("texts {}: tf", code), ide::texts::fill("Bild {}: {} von {} Brennstoff", &[&1, &2, &3]), String::from(frame));
        t.eq(&format!("texts {}: a question", code), ide::texts::fill("Ein Skript von „{}“ möchte {}.", &[&"Zeichnung.board", &ide::texts::tr("drucken")]), String::from(asks));
        let mut r = runner_of(400_000, 10_000_000);
        let a = user(&mut r, "print(1)\n");
        settle(&mut r, &mut h, 0, 10);
        r.take_lines();
        r.console_line(a, "nope(1)").expect("console");
        settle(&mut r, &mut h, 0, 10);
        let errs = lines_of(&r.take_lines(), Some(LineKind::Error));
        t.check(&format!("texts {}: an error in the console ({:?})", code, errs), errs.iter().any(|e| e.starts_with(err)));
    }
    // a UI language JFScript has no column for (Dutch, one of the library's): English
    ui::i18n::set_language_code("nl");
    t.check("texts nl: sync sees the switch", ide::texts::sync());
    t.eq("texts nl: English", (ui::i18n::language_code().as_str(), ide::texts::tr("Ausführen"), script::language()), ("nl", "Run", "en"));
    ui::i18n::set_language_code("de");
    t.check("texts: back to German", ide::texts::sync());
    t.eq("texts: German", (ide::texts::tr("Ausführen"), script::language()), ("Ausführen", "de"));
}

/// the descriptions of a catalogue tree
fn flatten(es: &[script::api::Entry]) -> Vec<String> {
    let mut out = Vec::new();
    for e in es {
        out.push(e.doc.clone());
        out.extend(flatten(&e.children));
    }
    out
}

// ---------------------------------------------------------------- the board's document

fn board_doc(t: &mut T) {
    t.eq("api: valid", board::api().validate(), Vec::<String>::new());
    let b = Board::load("Zeichnung.board", crate::samples::DOCUMENT).expect("the sample document loads");
    t.eq("doc: shapes", b.shapes.iter().map(|s| (s.kind.as_str(), s.text.as_str(), s.color)).collect::<Vec<_>>(), vec![("rect", "Dokument", 0x4a90d9), ("ellipse", "Kreis", 0xd94a4a)]);
    t.eq("doc: one script", b.scripts.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["start.jfs"]);
    t.check("doc: the script's text", b.scripts[0].text.contains("fn save_note()") && b.scripts[0].text.lines().count() == 13);
    let again = Board::load("x", &b.save()).expect("again");
    t.eq("doc: save and load again", (again.shapes.clone(), again.scripts.clone()), (b.shapes.clone(), b.scripts.clone()));
    t.eq("doc: the same text", again.save(), b.save());
    // the hash a document's scripts are trusted by (G5.2)
    let h = ide::runner::scripts_hash(&b.scripts);
    t.eq("hash: the same scripts, the same hash", ide::runner::scripts_hash(&again.scripts), h);
    let mut changed = b.scripts.clone();
    changed[0].text.push(' ');
    t.check("hash: a changed script, another hash", ide::runner::scripts_hash(&changed) != h);
    let split = [Script::new("ab", "c"), Script::new("a", "bc")];
    t.check("hash: names and texts apart", ide::runner::scripts_hash(&split[..1]) != ide::runner::scripts_hash(&split[1..]));
    t.check("doc: not a document", Board::load("x", "hello").is_err());
    t.check("doc: a bad line", Board::load("x", "idedemo-board 1\nshape rect a b\n").is_err());
    t.check("doc: a script cut short", Board::load("x", "idedemo-board 1\nscript a.jfs 5\nx\n").is_err());
}
