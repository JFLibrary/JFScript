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
//                              frame, "refuse" keeps it out, both until the set goes (the
//                              document is closed)
//   frame.run(f) -> (r, refusals)   f inside on_behalf, and the refusals plat recorded for this
//                              frame meanwhile (plat::policy::denials, by the frame's name)
//   frame.grant(rule) / refuse(rule) / decided(rule)   a question's answer
//   rule_for(kind, target)     the one rule that allows a refusal and nothing more: "fs.write
//                              C:/x/a.txt", "net.connect 10.0.0.2:80", "url https", "print" ..;
//                              None when no rule of plat is that narrow (why_not says why)
//   grants(rule)               what allowing a rule grants, in words, for the question's bar:
//                              "every address with https:, not only this one", "exactly the file
//                              C:/x/a.txt (read and write)" -- the bar never grants more than it
//                              says
//   protect(path)              a folder no question may open to a document's script (the user's
//                              scripts folder; the app's own folders are always so)
//
// The rule a question adds must not reach more than the question shows.  plat's patterns have no
// escape: blanks split a line into patterns, # and " start a comment or a reason, * and ? match
// other characters, $ starts a variable -- a path or a program's name with any of them (or a
// control character) gets no rule.  plat's url rules are per scheme: "url https" opens every
// https address, so the bar says so (grants).  A name to resolve (net.connect without a port)
// gets none: a name rule would also open port 53 to every address.  print, secrets, fs.user,
// input.global .. are rights without a target in plat: the bar says what all of it is.  The
// app's own folders (its settings, data, cache and logs; the IDE's trust store and bindings
// live there) and the user's scripts folder (scripts that run with the app's rights) are never
// offered to a document's script: it could change what runs with more rights later.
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
use rt::sync::SpinLock;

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

/// the one rule that allows a refused access (a Denial's kind and target) and nothing more, None
/// when no rule is that narrow (see the module comment; why_not says why)
pub fn rule_for(kind: &str, target: &str) -> Option<String> {
    single(kind, target).ok()
}

/// why a refused access gets no rule (rule_for is None), in the UI language; "" when it gets one
pub fn why_not(kind: &str, target: &str) -> &'static str {
    single(kind, target).err().unwrap_or("")
}

// what plat's manifest lines read as more than the character itself: blanks split a line into
// patterns, # and " start a comment or a reason, * and ? match other characters, $ a variable
fn special(s: &str) -> bool {
    s.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '*' | '?' | '$' | '#' | '"'))
}

// "1.2.3.4:80" or "[::1]:80" (an address and a port, as plat writes a SocketAddr): a net rule of
// exactly that address and port
fn exact_addr(t: &str) -> bool {
    let Some((host, port)) = t.rsplit_once(':') else { return false };
    if port.is_empty() || port.len() > 5 || !port.bytes().all(|c| c.is_ascii_digit()) || port.parse::<u32>().map_or(true, |p| p > 65535) {
        return false;
    }
    match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        Some(v6) => v6.contains(':') && v6.bytes().all(|c| c.is_ascii_hexdigit() || c == b':' || c == b'.'),
        None => {
            let parts: Vec<&str> = host.split('.').collect();
            parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|c| c.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| n <= 255))
        }
    }
}

// the rule or why there is none
fn single(kind: &str, target: &str) -> Result<String, &'static str> {
    // a path as a pattern of exactly that path
    let path = |p: &str| -> Result<String, &'static str> {
        let n = policy::normalize(p).ok_or(t!("lässt sich nicht einzeln erlauben: kein gültiger Pfad"))?;
        if special(&n) {
            return Err(t!("lässt sich nicht einzeln erlauben: der Pfad enthält ein Zeichen, das in den Regeln mehr als sich selbst bedeutet (Leerzeichen, * ? $ # \")"));
        }
        Ok(n)
    };
    match kind {
        "fs.read" | "fs.write" => {
            let n = path(target)?;
            if protected(&n) {
                return Err(t!("lässt sich nicht erlauben: der Ordner gehört der App (ihre Einstellungen, Daten und die Skripte des Anwenders)"));
            }
            Ok(format!("{} {}", kind, n))
        }
        "url" => {
            let scheme = target.split(':').next().unwrap_or("").to_ascii_lowercase();
            let b = scheme.as_bytes();
            if target.contains(':') && b.len() >= 2 && b[0].is_ascii_alphabetic() && b.iter().all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c)) {
                Ok(format!("url {}", scheme))
            } else {
                Err(t!("lässt sich nicht einzeln erlauben: keine Adresse mit einem Schema"))
            }
        }
        "process" if !target.contains(['/', '\\']) => {
            if target.is_empty() || special(target) {
                Err(t!("lässt sich nicht einzeln erlauben: der Name enthält ein Zeichen, das in den Regeln mehr als sich selbst bedeutet (Leerzeichen, * ? $ # \")"))
            } else {
                Ok(format!("process {}", target))
            }
        }
        "process" | "plugins" => path(target).map(|p| format!("{} {}", kind, p)),
        "net.connect" | "net.listen" if exact_addr(target) => Ok(format!("{} {}", kind, target)),
        "net.connect" if !target.contains(':') => Err(t!("lässt sich nicht einzeln erlauben: eine Regel für einen Namen öffnete auch Port 53 zu jeder Adresse")),
        "net.connect" | "net.listen" => Err(t!("lässt sich nicht einzeln erlauben: keine einzelne Adresse mit Port")),
        "print" | "secrets" | "autostart" | "audio.output" | "input.global" | "screen.capture" | "location" | "sensors" | "fs.user" => Ok(String::from(kind)),
        _ => Err(t!("lässt sich nicht einzeln erlauben")),
    }
}

/// what allowing a rule (of rule_for) grants, in the UI language, for the question's bar
pub fn grants(rule: &str) -> String {
    let (kind, arg) = rule.split_once(' ').unwrap_or((rule, ""));
    match kind {
        "fs.read" => tf!("genau die Datei {} (lesen)", arg),
        "fs.write" => tf!("genau die Datei {} (lesen und schreiben)", arg),
        "url" => tf!("jede Adresse mit {}:, nicht nur diese", arg),
        "process" if !arg.contains('/') => tf!("jedes Programm namens {}, wo das System es findet", arg),
        "process" => tf!("genau das Programm {}", arg),
        "plugins" => tf!("genau die Bibliothek {}", arg),
        "net.connect" => tf!("Verbindungen zu genau {}", arg),
        "net.listen" => tf!("Verbindungen annehmen auf genau {}", arg),
        "print" => String::from(t!("das Drucken, so oft das Skript will")),
        "secrets" => String::from(t!("alle Passwörter und Schlüssel der App im System, nicht nur diesen")),
        "autostart" => String::from(t!("den Start der App mit der Anmeldung")),
        "audio.output" => String::from(t!("die Ausgabe von Tönen")),
        "input.global" => String::from(t!("alle globalen Tastenkürzel, nicht nur dieses")),
        "screen.capture" => String::from(t!("Bilder des ganzen Bildschirms")),
        "location" => String::from(t!("den Standort des Geräts")),
        "sensors" => String::from(t!("die Bewegungssensoren des Geräts")),
        "fs.user" => String::from(t!("alle Dateien, die du der App gegeben hast, nicht nur diese")),
        _ => String::from(rule),
    }
}

// ---- the folders no question opens

// folders added by protect(): normalised, in plat's form (Windows without case)
static PROTECTED: SpinLock<Vec<String>> = SpinLock::new(Vec::new());

// plat's form of a normalised path for comparing: Windows compares without case
fn fold(s: &str) -> String {
    if cfg!(windows) { s.chars().flat_map(char::to_lowercase).collect() } else { String::from(s) }
}

/// a folder (with everything below it) no question opens to a document's script: the user's
/// scripts folder (a name with a scheme counts by its OS path; one without, mem://, has none
/// that plat's rules could reach).  The app's own folders are always protected
pub fn protect(path: &str) {
    let os = if path.contains("://") { plat::vfs::os_path(path) } else { Some(String::from(path)) };
    let Some(n) = os.as_deref().and_then(policy::normalize) else { return };
    let f = fold(&n);
    let mut p = PROTECTED.lock();
    if !p.contains(&f) {
        p.push(f);
    }
}

/// whether a normalised path is inside a protected folder (protect, the app's own folders)
pub fn protected(path: &str) -> bool {
    let p = fold(path);
    let under = |dir: &str| {
        let d = dir.trim_end_matches('/');
        p == d || p.strip_prefix(d).is_some_and(|r| r.starts_with('/'))
    };
    let app = [plat::vfs::APP_CONFIG, plat::vfs::APP_DATA, plat::vfs::APP_CACHE, plat::vfs::APP_LOG];
    app.iter().filter_map(|k| plat::vfs::app_dir(*k)).filter_map(|d| policy::normalize(&d)).any(|d| under(&fold(&d))) || PROTECTED.lock().iter().any(|d| under(d))
}
