// scripttest -- self-checks of JFScript (the crate jfscript, `script::`): known answers, round
// trips and edge cases of the lexer, parser and diagnostics (scriptt.rs), the compiler and VM with
// fuel, the heap and its collector (scriptvmt.rs), the standard library and its math
// (scriptlibt.rs), the language services and the formatter (scriptlst.rs), modules, the debug
// interface and the test functions (scriptmodt.rs), (S2) the host interface's second version:
// host objects, properties, operators, events, descriptions and the catalogue (scripthostt.rs),
// (S3) await with promises of the host and waiting invocations (scriptawaitt.rs), the syntax pass
// (scriptsynt.rs), (S4) the origin of a host's calls: whose script set (scriptorigint.rs), (S5)
// hardware float and its guard (scriptfloatt.rs; it sets flush to zero on its thread for a
// moment, the only unsafe code here), (S7) type annotations (scripttypet.rs), the messages in the host's language: the table against
// the sources, English (scriptmsgt.rs; last, it switches the language and back).
// They came from JFLib's coretest.  Console program; exit code 1 when a check fails.
//
//   cargo run -p scripttest -- [--only NAME]   a group alone: script, scriptvm, scriptlib, scriptls, scriptmod, scripthost, scriptawait, scriptsyn, scriptorigin, scriptfloat, scripttype, scriptmsg
//   cargo run -p scripttest -- --bench vm      the VM's benchmark (scriptmodt.rs), what host objects cost (scripthostt.rs)
//   cargo run -p scripttest -- --math FILE     answers for tools/script_math_check.py
//   cargo run -p scripttest -- --float-corpus [SCALE]   (S5) the proof of hardware float:
//                                              num against fpu over the corpus (script::fpu::
//                                              corpus, docs/FLOAT.md); exit code 1 when a bit
//                                              differs
//   (cargo jflib test -p scripttest runs it through tests/all.uis; --script is ignored)
#![no_std]
#![no_main]
#![deny(unsafe_code)]

extern crate alloc;

use alloc::format;
use alloc::string::String;

mod scriptawaitt;
mod scriptfloatt;
mod scripthostt;
mod scriptlibt;
mod scriptlst;
mod scriptmsgt;
mod scriptmodt;
mod scriptorigint;
mod scriptsynt;
mod scriptt;
mod scripttypet;
mod scriptvmt;

/// the result collector of a check group
pub struct T {
    pub group: &'static str,
    pub ok: u32,
    pub failed: u32,
}

impl T {
    pub fn check(&mut self, name: &str, cond: bool) {
        if cond {
            self.ok += 1;
        } else {
            self.failed += 1;
            plat::write_stdout(format!("FAIL {}: {}\n", self.group, name).as_bytes());
        }
    }
    pub fn eq<A: PartialEq + core::fmt::Debug>(&mut self, name: &str, got: A, want: A) {
        if got == want {
            self.ok += 1;
        } else {
            self.failed += 1;
            plat::write_stdout(format!("FAIL {}: {}: got {:?}, want {:?}\n", self.group, name, got, want).as_bytes());
        }
    }
}

fn run() -> i32 {
    let only = plat::arg_value("--only").map(String::from);
    if let Some(f) = plat::arg_value("--math") {
        return scriptlibt::math_file(&f);
    }
    if plat::args().iter().any(|a| a == "--float-corpus") {
        // the number after the flag, if any (1 by default)
        let scale = plat::arg_value("--float-corpus").and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
        let t0 = plat::time_us();
        let r = script::fpu::corpus(scale);
        let ms = plat::time_us().saturating_sub(t0) / 1000;
        plat::write_stdout(format!("{}  ({} ms)\n", r.text(), ms).as_bytes());
        return if r.mismatches == 0 && r.probe { 0 } else { 1 };
    }
    if plat::arg_value("--bench").as_deref() == Some("vm") || plat::args().iter().any(|a| a == "--bench") {
        scriptmodt::bench();
        scripthostt::bench();
        return 0;
    }
    let groups: [(&'static str, fn(&mut T)); 12] = [
        ("script", scriptt::run),
        ("scriptvm", scriptvmt::run),
        ("scriptlib", scriptlibt::run),
        ("scriptls", scriptlst::run),
        ("scriptmod", scriptmodt::run),
        ("scripthost", scripthostt::run),
        ("scriptawait", scriptawaitt::run),
        ("scriptsyn", scriptsynt::run),
        ("scriptorigin", scriptorigint::run),
        ("scriptfloat", scriptfloatt::run),
        ("scripttype", scripttypet::run),
        ("scriptmsg", scriptmsgt::run),
    ];
    let mut failed = 0;
    let mut total = 0;
    for (name, f) in groups {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let mut t = T { group: name, ok: 0, failed: 0 };
        f(&mut t);
        plat::write_stdout(format!("{:<10} {} ok, {} failed\n", name, t.ok, t.failed).as_bytes());
        failed += t.failed;
        total += t.ok + t.failed;
    }
    plat::write_stdout(format!("scripttest: {} of {} checks passed\n", total - failed, total).as_bytes());
    if failed == 0 { 0 } else { 1 }
}

rt::main!(run());
