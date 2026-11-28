// checks/trust_scripts -- idedemo --check, the groups of wave 2 (b) (docs/IDE.md "The window
// Skripte and the trust bar"); the IDE's files and the user's scripts in fresh folders below
// $TEMP/idedemo-ok (the app may write there), never in the real config folder
//
//   trust      the trust store: the hash as text, write and read, damaged files (a foreign
//              header, bad lines, bytes that are no text, too big, saved again), remove; the
//              trust bar through Ide::open_document (the window "Skripte" carries it): an
//              untrusted document stays off, a trusted one runs at once, a changed script asks
//              again, the same scripts under another name are trusted (the hash counts), a
//              document without scripts asks nothing; TrustBar alone: trust and untrust
//   bindings   shortcuts (parse, text), the functions a binding can run, the file of bindings
//              (write, read, damaged lines, a shortcut twice), kept across a restart (a new
//              panel reads the file), a document's binding never in the file and gone with its
//              document, a shortcut moves, running a bound function (the user's set made from its
//              script first, once; a document's only while it is on), unbinding
//   questions  the rights fixes: no rule for a path or a name with a blank, #, ", *, ?, $ or a
//              control character (plat's pattern would match more), the exact rule matches only
//              its path, URL rules per scheme and the bar saying so, exact network addresses, no
//              rule for a name to resolve, the app's folders and the scripts folder never offered,
//              what allowing grants, the runner's note saying why, the answer's label

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use ide::rights::{grants, protect, protected, rule_for, why_not, Frame};
use ide::runner::scripts_hash;
use ide::scripts::{bindings_text, chords, functions, parse_bindings, Binding, Chord, Owner, ScriptsPanel};
use ide::trust::{self, hex, unhex, Trust, TrustBar, TrustStore};
use ide::{Arg, Budget, Config, Ide, LineKind, Loader, Runner, Script, SetKind, SetState};
use ui::{MOD_CTRL, MOD_SHIFT, VK_1, VK_2, VK_F7};

use super::T;
use crate::board::{self, Board};

/// the groups (checks.rs runs them after its own)
pub(super) const GROUPS: [(&str, fn(&mut T)); 3] = [("trust", trust_group), ("bindings", bindings), ("questions", questions)];

/// $TEMP (normalised, '/')
fn tmp() -> String {
    plat::temp_dir().unwrap_or_default().replace('\\', "/")
}

/// a fresh folder for the IDE's files with a scripts folder in it: $TEMP/idedemo-ok/NAME
fn scratch(name: &str) -> String {
    let dir = format!("{}/idedemo-ok/{}", tmp(), name);
    for f in [trust::FILE, ide::scripts::BINDINGS_FILE, "scripts/tools.jfs", "scripts/main.jfs"] {
        plat::delete(&format!("{}/{}", dir, f));
    }
    plat::mkdir(&format!("{}/scripts", dir));
    dir
}

/// an Ide whose user's scripts folder is DIR/scripts (its panels: the window "Skripte")
fn ide_in(dir: &str) -> Ide {
    let cfg = Config { id: 0x0010_0000, timer: 0x4A53_0001, budget: Budget::default(), manifest: Some(String::from(crate::PERMISSIONS)), user_dir: format!("{}/scripts", dir) };
    let mut ide = Ide::new(board::api(), cfg, Script::new("main.jfs", "print(\"main\")\n"));
    ide.runner.set_global("board", Arg::Object("board", 0));
    ide
}

/// ticks until nothing is left to run (at most 50)
fn settle(ide: &mut Ide, h: &mut Board) {
    let mut k = 0;
    while ide.runner.has_work() && k < 50 {
        ide.tick(16 * k, h);
        k += 1;
    }
    ide.flush();
}

fn enabled(ide: &Ide, set: u64) -> bool {
    ide.runner.set(set).is_some_and(|s| s.enabled())
}

fn file(path: &str) -> String {
    plat::read_file(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

// ---------------------------------------------------------------- the trust store and the bar

fn trust_group(t: &mut T) {
    let old = trust::config_dir();
    let dir = scratch("ide-check-trust");
    trust::set_config_dir(&dir);
    let path = trust::config_file(trust::FILE);
    t.eq("store: the file in the IDE's folder", path.clone(), format!("{}/ide-trust.txt", dir));
    // the hash as text
    let h = scripts_hash(&[Script::new("a.jfs", "print(1)\n")]);
    let h2 = scripts_hash(&[Script::new("b.jfs", "")]);
    t.eq("hex: 64 digits and back", (hex(&h).len(), unhex(&hex(&h))), (64, Some(h)));
    t.eq("hex: upper case too", unhex(&hex(&h).to_uppercase()), Some(h));
    t.check("hex: not 63 digits, nothing beyond f", unhex(&hex(&h)[1..]).is_none() && unhex(&format!("g{}", &hex(&h)[1..])).is_none());
    // write, read
    let mut s = TrustStore::load(&path);
    t.check("store: a missing file is empty, not damaged", s.entries().is_empty() && !s.damaged());
    s.add(h, "Zeichnung.board");
    s.add(h2, "Zwei\tZeilen\nName");
    s.add(h, "Zeichnung.board");
    t.check("store: save", s.save());
    let r = TrustStore::load(&path);
    t.check("store: read back", r.trusted(&h) && r.trusted(&h2) && !r.damaged() && r.entries().len() == 2);
    t.eq("store: a name stays one line", r.entries().iter().map(|e| e.1.clone()).collect::<Vec<_>>(), vec![String::from("Zwei Zeilen Name"), String::from("Zeichnung.board")]);
    t.eq("store: the file", file(&path).lines().filter(|l| !l.starts_with('#')).map(String::from).collect::<Vec<_>>(), vec![String::from("jfscript-ide trust 1"), format!("{}\tZwei Zeilen Name", hex(&h2)), format!("{}\tZeichnung.board", hex(&h))]);
    t.check("store: another hash of that name", r.other_hash("Zeichnung.board", &h2) && !r.other_hash("Zeichnung.board", &h) && !r.other_hash("Anderes.board", &h2));
    // damaged files: never more trust than the file holds intact
    let good = format!("{}\tx", hex(&h));
    let d = TrustStore::parse(&format!("something else\n{}\n", good));
    t.check("damaged: a foreign header trusts nothing", d.entries().is_empty() && d.damaged());
    let d = TrustStore::parse(&format!("jfscript-ide trust 1\n{}\nnot a hash\tname\n{}0\ttoo long\n{}\t\n\n# a comment\n", good, hex(&h2), &hex(&h2)[..63]));
    t.check("damaged: the good line is read, the bad ones skipped", d.trusted(&h) && !d.trusted(&h2) && d.entries().len() == 1 && d.damaged());
    t.check("damaged: a BOM and CR LF are fine", TrustStore::parse(&format!("\u{feff}jfscript-ide trust 1\r\n{}\r\n", good)).trusted(&h));
    let e = TrustStore::parse("");
    t.check("damaged: an empty file is an empty store", e.entries().is_empty() && !e.damaged());
    plat::write_file(&path, b"\xff\xfe\x00 garbage \x01\x02");
    let e = TrustStore::load(&path);
    t.check("damaged: bytes that are no text", e.entries().is_empty() && e.damaged());
    plat::write_file(&path, &vec![b'#'; trust::FILE_MAX + 1]);
    let e = TrustStore::load(&path);
    t.check("damaged: a file too big", e.entries().is_empty() && e.damaged());
    plat::write_file(&path, format!("jfscript-ide trust 1\n{}\nbad line\n", good).as_bytes());
    let mut e = TrustStore::load(&path);
    t.check("damaged: read what is readable", e.damaged() && e.trusted(&h));
    t.check("damaged: saved again", e.save() && !e.damaged());
    let e = TrustStore::load(&path);
    t.check("damaged: the bad line is gone", !e.damaged() && e.entries().len() == 1 && !file(&path).contains("bad line"));
    let mut e = TrustStore::load(&path);
    t.check("store: remove", e.remove(&h) && !e.remove(&h) && e.entries().is_empty());
    t.check("store: a store without a file does not save", !TrustStore::default().save());

    // ---- documents through Ide::open_document (the window "Skripte" carries the bar)
    plat::delete(&path);
    let mut ide = ide_in(&dir);
    let mut b = Board::new();
    let scripts = vec![Script::new("start.jfs", "print(\"doc läuft\")\nfn hi() { print(\"hi\") }\n")];
    let d1 = ide.open_document(1, "Zeichnung.board", scripts.clone());
    settle(&mut ide, &mut b);
    t.eq("untrusted: off when it opens", ide.runner.state(d1), Some(SetState::Off));
    t.check("untrusted: nothing ran", !ide.console.text().contains("doc läuft"));
    let mut s = TrustStore::load(&path);
    s.add(scripts_hash(&scripts), "Zeichnung.board");
    s.save();
    let d2 = ide.open_document(1, "Zeichnung.board", scripts.clone());
    t.check("trusted: on at once", enabled(&ide, d2));
    settle(&mut ide, &mut b);
    t.check("trusted: it ran", ide.console.text().contains("[Zeichnung.board] doc läuft"));
    t.check("trusted: a note says so", ide.console.text().contains("„Zeichnung.board“ ist vertraut: seine Skripte laufen"));
    t.check("trusted: still its own frame (no rights)", ide.runner.set(d2).is_some_and(|s| s.frame().asks() && s.frame().granted().is_empty()));
    let mut changed = scripts.clone();
    changed[0].text.push_str("// geändert\n");
    let d3 = ide.open_document(1, "Zeichnung.board", changed.clone());
    settle(&mut ide, &mut b);
    t.eq("changed: off again", ide.runner.state(d3), Some(SetState::Off));
    let renamed = vec![Script::new("anders.jfs", &scripts[0].text)];
    let d4 = ide.open_document(2, "Kopie.board", renamed);
    t.check("changed: a script's name counts too", !enabled(&ide, d4));
    let d5 = ide.open_document(3, "Kopie.board", scripts.clone());
    t.check("trusted: by the hash, whatever the document's name", enabled(&ide, d5));
    let d6 = ide.open_document(4, "Leer.board", Vec::new());
    let mut bar = TrustBar::new();
    bar.opened(&mut ide, d6);
    t.eq("no scripts: nothing to ask", bar.trust_of(d6), None);
    // the bar's state without the UI: asking, trust, untrust
    bar.opened(&mut ide, d3);
    t.eq("bar: a changed document asks", bar.trust_of(d3), Some(Trust::Asking));
    bar.opened(&mut ide, d5);
    t.eq("bar: a trusted one runs", bar.trust_of(d5), Some(Trust::Trusted));
    t.check("bar: trust (Diesem Dokument vertrauen)", bar.trust(&mut ide, d3) && TrustStore::load(&path).trusted(&scripts_hash(&changed)));
    t.check("bar: both versions trusted now", bar.trusted(&ide, d3) && bar.trusted(&ide, d5));
    t.check("bar: untrust", bar.untrust(&mut ide, d3) && !TrustStore::load(&path).trusted(&scripts_hash(&changed)) && !bar.trusted(&ide, d3));
    t.check("bar: untrust leaves the others", TrustStore::load(&path).trusted(&scripts_hash(&scripts)));
    t.check("bar: untrust says the bar asks again", ide.console.text().contains("ist nicht mehr vertraut"));
    // a store that cannot be written: the trust is not kept, and a note says so
    trust::set_config_dir(&format!("{}/x\0y", dir));
    t.check("bar: a store that cannot be written", !bar.trust(&mut ide, d3) && ide.console.text().contains("Das Vertrauen ließ sich nicht speichern"));
    trust::set_config_dir(&old);
}

// ---------------------------------------------------------------- bindings

fn bindings(t: &mut T) {
    // shortcuts
    let c1 = Chord { vk: VK_1, mods: MOD_CTRL | MOD_SHIFT };
    let c2 = Chord { vk: VK_2, mods: MOD_CTRL | MOD_SHIFT };
    t.eq("chord: parse", Chord::parse("ctrl+shift+1"), Some(c1));
    t.eq("chord: case and order", Chord::parse(" Shift+CTRL+1 ").map(|c| c.text()), Some(String::from("ctrl+shift+1")));
    t.eq("chord: an F key alone", Chord::parse("f7"), Some(Chord { vk: VK_F7, mods: 0 }));
    t.check("chord: a plain letter is typing; unknown words; f13", Chord::parse("x").is_none() && Chord::parse("shift+1").is_none() && Chord::parse("hyper+x").is_none() && Chord::parse("ctrl+").is_none() && Chord::parse("f13").is_none() && Chord::parse("ctrl+ä").is_none());
    t.eq("chord: the window's offer", chords().iter().map(|c| c.text()).collect::<Vec<_>>(), (1..=9).map(|k| format!("ctrl+shift+{}", k)).collect::<Vec<_>>());
    // the functions a binding can run
    t.eq("functions: top level, no parameters", functions("fn a() {}\nfn b(x) {}\nfn c() { fn inner() {} }\nlet d = fn() {}\nif true { fn e() {} }\nfn a() {}\n"), vec![String::from("a"), String::from("c")]);
    t.check("functions: code that does not parse (what parsed)", functions("fn ok() {}\nfn broken( {\n").first().is_some_and(|f| f == "ok"));
    // the file
    let text = "jfscript-ide bindings 1\n# a comment\n\ntools.jfs\thello\tbutton\tctrl+shift+1\nmain.jfs\tbye\t-\tctrl+shift+2\nmain.jfs\tonly_button\tbutton\t-\n";
    let (list, damaged) = parse_bindings(text);
    t.eq("file: read", (list.len(), damaged), (3, false));
    t.eq("file: the first", list.first().cloned(), Some(Binding { owner: Owner::User, script: String::from("tools.jfs"), func: String::from("hello"), button: true, key: Some(c1) }));
    t.eq("file: written as read", parse_bindings(&bindings_text(&list)), (list.clone(), false));
    let (l, d) = parse_bindings("something else\ntools.jfs\thello\tbutton\tctrl+shift+1\n");
    t.check("damaged: a foreign header reads nothing", l.is_empty() && d);
    let bad = "jfscript-ide bindings 1\n../x.jfs\tf\tbutton\t-\na/b.jfs\tf\tbutton\t-\nx.jfs\t1f\tbutton\t-\nx.jfs\tf\tyes\t-\nx.jfs\tf\t-\tctrl+hyper\nx.jfs\tf\t-\t-\nx.jfs\tf\tbutton\nok.jfs\tf\tbutton\tctrl+shift+3\nok.jfs\tf\t-\tctrl+shift+4\nok.jfs\tg\t-\tctrl+shift+3\nok.jfs\th\tbutton\tctrl+shift+3\n";
    let (l, d) = parse_bindings(bad);
    t.check("damaged: bad lines are skipped", d);
    t.eq("damaged: what is left", l.iter().map(|b| (b.script.as_str(), b.func.as_str(), b.button, b.key.map(|k| k.text()))).collect::<Vec<_>>(), vec![("ok.jfs", "f", true, Some(String::from("ctrl+shift+3"))), ("ok.jfs", "h", true, None)]);
    let many: String = (0..100).map(|k| format!("s.jfs\tf{}\tbutton\t-\n", k)).collect();
    let (l, d) = parse_bindings(&format!("jfscript-ide bindings 1\n{}", many));
    t.check("damaged: at most BINDINGS_MAX", l.len() == ide::scripts::BINDINGS_MAX && d);

    // kept across a restart; a document's never in the file
    let old = trust::config_dir();
    let dir = scratch("ide-check-bind");
    trust::set_config_dir(&dir);
    let path = trust::config_file(ide::scripts::BINDINGS_FILE);
    plat::write_file(&format!("{}/scripts/tools.jfs", dir), b"print(\"tools geladen\")\nfn hello() { print(\"hallo von tools\") }\n");
    let mut ide = ide_in(&dir);
    let mut b = Board::new();
    let mut p = ScriptsPanel::new();
    t.check("bind: a user's function", p.bind(&mut ide, Owner::User, "tools.jfs", "hello", true, Some(c1)));
    t.check("bind: in the file", file(&path).contains("tools.jfs\thello\tbutton\tctrl+shift+1"));
    let mut q = ScriptsPanel::new();
    q.reload();
    t.eq("restart: a new panel reads it", q.bindings().to_vec(), p.bindings().to_vec());
    let ds = ide.open_document(7, "Dok.board", vec![Script::new("d.jfs", "fn ping() { print(\"pong\") }\n")]);
    t.check("bind: a document's function", p.bind(&mut ide, Owner::Document(ds), "d.jfs", "ping", true, Some(c2)));
    t.check("bind: the document's is not in the file", p.bindings().len() == 2 && !file(&path).contains("ping"));
    t.check("bind: a shortcut moves", p.bind(&mut ide, Owner::Document(ds), "d.jfs", "ping", true, Some(c1)) && p.binding(Owner::User, "tools.jfs", "hello").is_some_and(|b| b.key.is_none() && b.button));
    t.check("bind: the file follows", file(&path).contains("tools.jfs\thello\tbutton\t-"));
    // running
    t.check("call: a document's function while it is off does nothing", !p.call(&mut ide, Owner::Document(ds), "d.jfs", "ping"));
    t.check("call: and says so", ide.console.text().contains("ping: die Skripte von „Dok.board“ sind aus"));
    ide.runner.enable(ds, true);
    settle(&mut ide, &mut b);
    t.check("call: on, it runs", p.call(&mut ide, Owner::Document(ds), "d.jfs", "ping"));
    settle(&mut ide, &mut b);
    t.check("call: the document's output", ide.console.text().contains("[Dok.board] pong"));
    t.check("call: a user's function", p.call(&mut ide, Owner::User, "tools.jfs", "hello"));
    settle(&mut ide, &mut b);
    t.eq("call: the user's set is made from its script", ide.runner.set(ide.user).and_then(|s| s.scripts().first()).map(|s| s.name.clone()), Some(String::from("tools.jfs")));
    t.check("call: its top-level code, then the function", { let c = ide.console.text(); c.find("tools geladen").zip(c.find("hallo von tools")).is_some_and(|(a, b)| a < b) });
    ide.runner.stop(ide.user);
    t.check("call: again (the set was stopped: on again)", p.call(&mut ide, Owner::User, "tools.jfs", "hello"));
    settle(&mut ide, &mut b);
    let c = ide.console.text();
    t.eq("call: the set is not made again", (c.matches("tools geladen").count(), c.matches("hallo von tools").count()), (1, 2));
    t.check("call: a script that is not there", !p.call(&mut ide, Owner::User, "fehlt.jfs", "x") && ide.console.text().contains("fehlt.jfs: das Skript gibt es nicht"));
    // the document closes: its binding goes
    ide.close_document(7);
    p.prune(&ide);
    t.check("closed: the document's binding is gone", p.bindings().iter().all(|b| b.owner == Owner::User) && p.bindings().len() == 1);
    // unbind
    t.check("unbind", p.bind(&mut ide, Owner::User, "tools.jfs", "hello", false, None) && p.bindings().is_empty());
    let (l, d) = parse_bindings(&file(&path));
    t.check("unbind: the file is empty", l.is_empty() && !d);
    trust::set_config_dir(&old);
}

// ---------------------------------------------------------------- the rights questions

fn questions(t: &mut T) {
    let base = format!("{}/idedemo-ok", tmp());
    let norm = |p: &str| plat::policy::normalize(p).unwrap_or_default();
    // no rule that matches more than the path
    for (what, name) in [("a blank", "a b.txt"), ("a blank in a folder", "x y/a.txt"), ("#", "a#b.txt"), ("\"", "a\"b.txt"), ("*", "a*b.txt"), ("?", "a?b.txt"), ("$", "$HOME"), ("$ inside", "a$b.txt"), ("a tab", "a\tb.txt"), ("a line break", "a\nfs.write /**")] {
        let p = format!("{}/{}", base, name);
        t.eq(&format!("rule_for: none for {}", what), (rule_for("fs.write", &p), rule_for("fs.read", &p), rule_for("plugins", &p)), (None, None, None));
        t.check(&format!("why_not: says why ({})", what), why_not("fs.write", &p).starts_with("lässt sich nicht einzeln erlauben"));
    }
    t.check("why_not: the characters named", why_not("fs.write", &format!("{}/a b.txt", base)).contains("Leerzeichen, * ? $ # \""));
    let plain = format!("{}/plain.txt", base);
    let rule = rule_for("fs.read", &plain);
    t.eq("rule_for: an exact path", rule.clone(), Some(format!("fs.read {}", norm(&plain))));
    t.eq("why_not: nothing when there is a rule", why_not("fs.read", &plain), "");
    let pat = rule.as_deref().and_then(|r| r.split_once(' ')).map_or(String::new(), |r| String::from(r.1));
    t.check("pattern: it matches the path", plat::policy::pattern_matches(&pat, &plain));
    t.check("pattern: and nothing beside it", !plat::policy::pattern_matches(&pat, &format!("{}/plainXtxt", base)) && !plat::policy::pattern_matches(&pat, &format!("{}/plain.txt2", base)) && !plat::policy::pattern_matches(&pat, &format!("{}/plain.txt/x", base)));
    t.check("pattern: what '?' for a blank granted before (a neighbour too)", plat::policy::pattern_matches(&format!("{}/a?b.txt", norm(&base)), &format!("{}/aXb.txt", base)));
    // programs
    t.eq("process: a name", rule_for("process", "notepad"), Some(String::from("process notepad")));
    t.eq("process: a name with #, $, a blank, *", (rule_for("process", "a#b"), rule_for("process", "$TEMP"), rule_for("process", "a b"), rule_for("process", "a*")), (None, None, None, None));
    t.eq("process: a path", rule_for("process", &format!("{}/tool.exe", base)), Some(format!("process {}", norm(&format!("{}/tool.exe", base)))));
    // URLs: per scheme, and the bar says so
    t.eq("url: the scheme", rule_for("url", "HTTPS://example.org/x"), Some(String::from("url https")));
    t.eq("url: no scheme", (rule_for("url", "x"), rule_for("url", "1a:b")), (None, None));
    t.check("url: the bar says every address", grants("url https").contains("jede Adresse mit https:") && grants("url https").contains("nicht nur diese"));
    // the network: an address and a port exactly
    t.eq("net: an address and a port", rule_for("net.connect", "10.0.0.2:80"), Some(String::from("net.connect 10.0.0.2:80")));
    t.eq("net: IPv6", rule_for("net.listen", "[::1]:8080"), Some(String::from("net.listen [::1]:8080")));
    t.eq("net: a name to resolve", rule_for("net.connect", "example.org"), None);
    t.check("net: why (port 53)", why_not("net.connect", "example.org").contains("Port 53"));
    t.eq("net: wider forms", (rule_for("net.connect", "*:*"), rule_for("net.connect", "10.0.0.0/8:22"), rule_for("net.connect", "10.0.0.2:*"), rule_for("net.listen", "0.0.0.0:99999"), rule_for("net.connect", "example.org:443"), rule_for("net.connect", "[fe80::1%3]:80")), (None, None, None, None, None, None));
    let mut f = Frame::document("Dok #net-check");
    t.check("net: plat takes the rule", f.grant("net.connect 10.0.0.2:80").is_ok() && f.grant("net.listen [::1]:8080").is_ok());
    // what allowing grants
    let fw = format!("fs.write {}", norm(&plain));
    t.check("grants: a file, read and write", grants(&fw).contains(&norm(&plain)) && grants(&fw).contains("lesen und schreiben"));
    t.check("grants: a file, read", grants(&format!("fs.read {}", norm(&plain))).contains("(lesen)"));
    t.check("grants: rights without a target say all of it", grants("secrets").starts_with("alle") && grants("fs.user").starts_with("alle") && grants("input.global").starts_with("alle"));
    t.check("grants: an address", grants("net.connect 10.0.0.2:80").contains("genau 10.0.0.2:80"));
    // the app's folders and the scripts folder: never offered
    for (what, k) in [("config", plat::vfs::APP_CONFIG), ("data", plat::vfs::APP_DATA), ("cache", plat::vfs::APP_CACHE)] {
        let Some(d) = plat::vfs::app_dir(k) else { continue };
        let p = format!("{}/ide-trust.txt", d);
        t.eq(&format!("protected: the app's {} folder", what), (rule_for("fs.write", &p), rule_for("fs.read", &p)), (None, None));
        t.check(&format!("protected: why ({})", what), why_not("fs.write", &p).contains("gehört der App"));
    }
    let sd = format!("{}/ide-check-protect", base);
    protect(&sd);
    t.eq("protected: below the scripts folder", rule_for("fs.write", &format!("{}/main.jfs", sd)), None);
    t.check("protected: the folder itself", protected(&norm(&sd)));
    t.check("protected: a longer name is not below it", rule_for("fs.write", &format!("{}2/x.txt", sd)).is_some());
    t.check("protected: a sibling is not", rule_for("fs.write", &format!("{}/ide-check-other/x.txt", base)).is_some());
    protect("mem://scripts");
    t.check("protected: a folder in memory has no OS path (nothing to add)", rule_for("fs.write", &plain).is_some());
    // the runner says why there is no question
    let mut r = Runner::new(board::api(), Budget::default(), Some(crate::PERMISSIONS));
    r.set_global("board", Arg::Object("board", 0));
    let mut h = Board::new();
    let src = format!("try {{ files.write(\"{}/a b.txt\", \"x\") }} catch e {{ print(\"nein\") }}\n", base);
    let d = r.add_set(SetKind::Document(9), "Leer.board", vec![Script::new("s.jfs", &src)], Loader::None);
    r.enable(d, true);
    let mut k = 0;
    while r.has_work() && k < 20 {
        r.tick(0, &mut h);
        k += 1;
    }
    let lines = r.take_lines();
    t.check("runner: refused", lines.iter().any(|l| l.kind == LineKind::Out && l.text == "nein"));
    t.check("runner: no question for a path no rule allows on its own", r.questions().is_empty());
    t.check("runner: the note says why", lines.iter().any(|l| l.kind == LineKind::Info && l.text.contains("lässt sich nicht einzeln erlauben: der Pfad enthält")));
    // the answer's label: it holds while the document is open, not once
    let rows: Vec<&str> = ide::texts::rows().map(|r| r.0).collect();
    t.check("label: no \"Einmal erlauben\"", !rows.contains(&"Einmal erlauben"));
    t.check("label: the button and the bar say how long", rows.contains(&"Erlauben, solange das Dokument offen ist") && rows.contains(&"Erlauben gilt für {} – bis „{}“ geschlossen wird."));
}
