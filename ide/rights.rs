// rights -- the frame of rights of a script set (G5.1, G5.2 of docs/RICHTUNG.md): every slice of a
// set runs inside plat::policy::on_behalf with the set's PluginRights
//
//   Frame::user(name, app_manifest, dir)   the user's scripts: the app's PERMISSIONS as the bound
//                              (user_manifest: the app's rules with its ask lines as plain ones,
//                              so the app's own question decides them, plus the app's folders);
//                              dir: the scripts' folder, readable ($PLUGIN); no manifest: the app
//                              has no rules, neither has the frame (no scope at all)
//   Frame::document(name)      a document's scripts: no right at all; what they reach is their
//                              own document through the object model.  A refusal becomes a
//                              question (Question); "allow" adds that one rule (rule_for) to the
//                              frame, "refuse" keeps it out, both until the set goes
//   frame.run(f) -> (r, refusals)   f inside on_behalf, and the refusals plat recorded for this
//                              frame meanwhile (plat::policy::denials, by the frame's name)
//   frame.grant(rule) / refuse(rule) / decided(rule)   a question's answer
//   rule_for(kind, target)     the one rule that allows a refusal: "fs.write C:/x/a.txt",
//                              "url https", "print" ..
//
// What plat::policy (JFLib 0.2.1, policy.rs decide()) does inside on_behalf: a check must pass
// every plugin scope of the thread first, then the app's rules.  A scope that lacks the right
// refuses AT ONCE -- it never asks (a plugin's manifest cannot have ask lines: "a plugin cannot
// ask; the app's manifest asks") -- and records a Denial named by the scope (PERMDENY ... (plugin
// NAME) on stderr).  Only when every scope allows it does the app's manifest decide: a plain rule
// allows, an ask line asks the user with the library's dialog (Question::plugin names the scope;
// on the UI thread the access is refused while the question is open, Verdict::Pending, and may
// be tried again after the answer), no rule refuses.  Without an app manifest everything that
// passes the scopes is allowed; a scope still restricts.  So:
//
//   * the user's scripts get a frame that has every rule of the app, ask lines as plain ones: what
//     the app may do, they may do; what the app asks for, the app asks for (naming the frame), as
//     G5.1 wants.  Narrower than the app only where plat treats scopes differently: the files the
//     system hands over one at a time (Flatpak's documents portal, the browser's /handles/) count
//     only outside scopes, and the app's implicit read folders (fonts, dictionaries) are left out
//     but the font folders and the exe's;
//   * a document's scripts get a frame without rights, and since plat refuses there without asking,
//     this module asks instead: after each slice the runner looks at the refusals of the frame
//     (run's second value) and turns each into a Question for the user (ask.rs shows it); "allow"
//     adds exactly that rule.  The app's bound still holds over it (plat checks the app's rules
//     after the scope, and an ask line of the app asks once more).  The script tries again (it got
//     a refusal the first time, as on plat's own Pending).
//
// The frame's name is unique per set (the runner adds the set's id), so the refusals of two sets
// never mix.  Checks: idedemo --check (group rights) and tests/rights.uis.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use plat::policy::{self, Denial, PluginRights};

use crate::runner::SetId;

/// a question to the user about one refused access of a document's scripts
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// for Runner::answer
    pub id: u32,
    pub set: SetId,
    /// the set's name as the user knows it ("Zeichnung.board")
    pub set_name: String,
    /// "fs.read", "fs.write", "url", "net.connect", "process", ..
    pub kind: &'static str,
    /// the path, URL, address or program ("" for print and the like)
    pub target: String,
    /// the rule "allow" adds to the frame ("fs.write C:/Temp/x.txt")
    pub rule: String,
}

/// the rights of one script set (see the module comment)
pub struct Frame {
    name: String,
    /// the frame's own rules (the user's: derived from the app's manifest; a document's: none)
    base: String,
    /// $PLUGIN: the folder the frame may read ("" none)
    dir: String,
    /// rules the user allowed after a question
    granted: Vec<String>,
    /// rules the user refused after a question (asked no more)
    refused: Vec<String>,
    /// None: unrestricted (no scope: the app has no manifest)
    rights: Option<Arc<PluginRights>>,
    /// a refusal becomes a question (a document's frame)
    asks: bool,
}

impl Frame {
    /// the frame of the user's scripts: the app's PERMISSIONS as the bound (see the module comment)
    pub fn user(name: &str, app_manifest: Option<&str>, dir: &str) -> Frame {
        let base = app_manifest.map(user_manifest);
        let mut f = Frame { name: String::from(name), base: base.clone().unwrap_or_default(), dir: String::from(dir), granted: Vec::new(), refused: Vec::new(), rights: None, asks: false };
        if base.is_some() {
            f.rebuild();
        }
        f
    }

    /// the frame of a document's scripts: nothing but their document through the object model
    pub fn document(name: &str) -> Frame {
        let mut f = Frame { name: String::from(name), base: String::new(), dir: String::new(), granted: Vec::new(), refused: Vec::new(), rights: None, asks: true };
        f.rebuild();
        f
    }

    /// the frame's name in plat's records and questions
    pub fn name(&self) -> &str {
        &self.name
    }

    /// whether refusals become questions (a document's frame)
    pub fn asks(&self) -> bool {
        self.asks
    }

    /// whether the frame restricts at all (false: the app has no manifest, the user's scripts run
    /// as the app)
    pub fn restricted(&self) -> bool {
        self.rights.is_some()
    }

    /// the rules in effect: the frame's own and the granted ones, a line each
    pub fn rules(&self) -> String {
        let mut s = self.base.clone();
        for g in &self.granted {
            s.push_str(g);
            s.push('\n');
        }
        s
    }

    /// the rules the user allowed after a question
    pub fn granted(&self) -> &[String] {
        &self.granted
    }

    /// the user's answer to a rule: Some(true) allowed, Some(false) refused, None not asked
    pub fn decided(&self, rule: &str) -> Option<bool> {
        if self.granted.iter().any(|g| g == rule) {
            Some(true)
        } else if self.refused.iter().any(|g| g == rule) {
            Some(false)
        } else {
            None
        }
    }

    /// allow one more rule (a question's answer) -> Err when plat does not take it as a rule
    pub fn grant(&mut self, rule: &str) -> Result<(), String> {
        if self.decided(rule) == Some(true) {
            return Ok(());
        }
        let mut test = self.rules();
        test.push_str(rule);
        PluginRights::parse(&self.name, &test, &self.dir)?;
        self.refused.retain(|r| r != rule);
        self.granted.push(String::from(rule));
        self.rebuild();
        Ok(())
    }

    /// keep a rule out (a question's answer): not asked again for this set
    pub fn refuse(&mut self, rule: &str) {
        if self.decided(rule).is_none() {
            self.refused.push(String::from(rule));
        }
    }

    /// f inside on_behalf with the frame's rights -> f's value and the refusals plat recorded for
    /// this frame while it ran (oldest first)
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> (R, Vec<Denial>) {
        let Some(rights) = &self.rights else { return (f(), Vec::new()) };
        let before = policy::denials();
        let r = policy::on_behalf(rights, f);
        let after = policy::denials();
        let new = new_denials(&before, &after).into_iter().filter(|d| d.plugin == self.name).collect();
        (r, new)
    }

    fn rebuild(&mut self) {
        let text = self.rules();
        self.rights = Some(match PluginRights::parse(&self.name, &text, &self.dir) {
            Ok(r) => r,
            // (the base came from the app's manifest, which plat took; a granted rule was tried
            // before it was added: this does not happen, and then nothing is the safe frame)
            Err(_) => PluginRights::none(&self.name),
        });
    }
}

/// the entries `after` has beyond `before` (denials() keeps the last DENIALS_MAX: the oldest
/// leave at the front)
fn new_denials(before: &[Denial], after: &[Denial]) -> Vec<Denial> {
    for k in 0..=before.len() {
        let keep = &before[k..];
        if after.len() >= keep.len() && after[..keep.len()] == *keep {
            return after[keep.len()..].to_vec();
        }
    }
    after.to_vec()
}

/// the frame of the user's scripts from the app's manifest: every rule with its ask lines as plain
/// rules (the app's own question decides them), without what belongs to the app's manifest only
/// (agent.confirm, agent.deny, sandbox, recent) and without reasons and comments; then the app's
/// own folders and the font and exe folders, which plat gives the app without a line
pub fn user_manifest(app: &str) -> String {
    let mut out = String::new();
    for line in app.lines() {
        // the rule: up to a comment or the reason of an ask line
        let rule = line.split(['#', '"']).next().unwrap_or("").trim();
        let mut words = rule.split_whitespace();
        let Some(mut key) = words.next() else { continue };
        if key == "ask" {
            let Some(k) = words.next() else { continue };
            key = k;
        }
        if matches!(key, "agent.confirm" | "agent.deny" | "sandbox" | "recent") {
            continue;
        }
        out.push_str(key);
        for w in words {
            out.push(' ');
            out.push_str(w);
        }
        out.push('\n');
    }
    out.push_str("fs.write $APPCONFIG/** $APPDATA/** $APPCACHE/** $APPLOG/**\n");
    out.push_str("fs.read $FONTS/** $EXE/**\n");
    out
}

/// the one rule that allows a refused access (a Denial's kind and target), None when there is
/// none to give one at a time
pub fn rule_for(kind: &str, target: &str) -> Option<String> {
    // a path as a pattern: plat splits a line at blanks and takes # and " as the start of a comment
    // or reason, ? matches one character inside a segment
    let pattern = |p: &str| -> Option<String> {
        let n = policy::normalize(p)?;
        Some(n.chars().map(|c| if c.is_whitespace() || c == '#' || c == '"' { '?' } else { c }).collect())
    };
    match kind {
        "fs.read" | "fs.write" => pattern(target).map(|p| format!("{} {}", kind, p)),
        "url" => {
            let scheme = target.split(':').next().unwrap_or("").to_ascii_lowercase();
            (scheme.len() >= 2 && scheme.bytes().all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(&c))).then(|| format!("url {}", scheme))
        }
        "process" if !target.contains(['/', '\\']) && !target.is_empty() && !target.contains(char::is_whitespace) => Some(format!("process {}", target)),
        "process" | "plugins" => pattern(target).map(|p| format!("{} {}", kind, p)),
        "net.connect" | "net.listen" if !target.is_empty() && !target.contains(char::is_whitespace) => Some(format!("{} {}", kind, target)),
        "print" | "secrets" | "autostart" | "audio.output" | "input.global" | "screen.capture" | "location" | "sensors" | "fs.user" => Some(String::from(kind)),
        _ => None,
    }
}
