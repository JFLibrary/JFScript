// console -- the output of the scripts (print, warnings, errors, the runner's notes) and an input
// line that runs a statement or an expression in a script set's context, as a REPL does
//
//   Console::new()                 empty, the prompt "> "
//   console.set                    the set the input line runs in (Ide sets it to the user's)
//   console.write(&line, prefix)   a line of Runner::take_lines: errors red, warnings yellow,
//                                  results bold, notes grey; prefix: "[Zeichnung.board] " for
//                                  another set's lines
//   console.note(text)             a line of the IDE itself
//   console.view(ui, id, runner)   the terminal widget (ui.terminal: ids id .. id + 7, the input
//                                  line id + 1): Enter runs the line (Runner::console_line), Tab
//                                  completes with the language services and the app's
//                                  description, Up / Down the history, Ctrl+F finds
//   console.text()                 what it shows, as plain text (tests)
//
// An expression ("1 + 2", "board.shapes[0].text") shows its value ("= 3", strings quoted); nil
// shows nothing.  A statement ("let a = 5", "fn f(x) { .. }", "board.clear()") runs as a further
// script of the set: what it declares stays for the next lines and for the set's own scripts.
// The lines run as invocations of the set, in its frame of rights and its fuel, after what is
// queued before them; an await in a line waits as any invocation does.  A set that is off (a
// document's scripts not allowed yet) takes no lines.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ui::{TermEv, TermState, Ui};

use crate::runner::{Line, LineKind, Runner, SetId};

/// lines of scrollback
pub const SCROLLBACK: usize = 2000;

/// the console (see the module comment)
pub struct Console {
    pub term: TermState,
    /// the set the input line runs in
    pub set: Option<SetId>,
}

impl Default for Console {
    fn default() -> Console {
        Console::new()
    }
}

impl Console {
    pub fn new() -> Console {
        let mut term = TermState::new(SCROLLBACK);
        term.set_prompt("> ");
        Console { term, set: None }
    }

    /// a line of the runner (see the module comment)
    pub fn write(&mut self, l: &Line, prefix: &str) {
        let color = match l.kind {
            LineKind::Out => "",
            LineKind::Warn => "\x1b[33m",
            LineKind::Error => "\x1b[31m",
            LineKind::Result => "\x1b[1m",
            LineKind::Info => "\x1b[90m",
        };
        let reset = if color.is_empty() { "" } else { "\x1b[0m" };
        for part in l.text.split('\n') {
            self.term.write_str(&format!("{}{}{}{}\r\n", color, prefix, part, reset));
        }
    }

    /// a line of the IDE itself (grey)
    pub fn note(&mut self, text: &str) {
        self.term.write_str(&format!("\x1b[90m{}\x1b[0m\r\n", text));
    }

    /// drop what it shows
    pub fn clear(&mut self) {
        self.term.clear();
    }

    /// what it shows as plain text
    pub fn text(&self) -> String {
        self.term.text()
    }

    /// the terminal widget (see the module comment)
    pub fn view(&mut self, ui: &mut Ui, id: u32, runner: &mut Runner) {
        let evs = ui.terminal(id, &mut self.term, 0);
        for e in evs {
            match e {
                TermEv::Submit(line) => {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let Some(set) = self.set else {
                        self.note(t!("Es gibt keine Skripte, in denen die Zeile laufen könnte"));
                        continue;
                    };
                    if let Err(m) = runner.console_line(set, &line) {
                        self.term.write_str(&format!("\x1b[31m{}\x1b[0m\r\n", m));
                    }
                    ui.repass();
                }
                TermEv::Complete { line, caret } => {
                    let c = script::ls::complete(&line, caret as u32, script::ls::Context::new(runner.api()));
                    let (start, end) = (c.start as usize, (c.end as usize).max(caret).min(line.len()));
                    let typed = line.get(start..caret.min(line.len())).unwrap_or("");
                    let items: Vec<&str> = c.items.iter().map(|i| i.label.as_str()).filter(|l| l.starts_with(typed)).collect();
                    match items.as_slice() {
                        [] => self.term.complete_reply(&line, &[] as &[&str]),
                        [one] => {
                            let new = format!("{}{}{}", &line[..start], one, &line[end..]);
                            self.term.complete_reply(&new, &[] as &[&str]);
                        }
                        many => {
                            // the part all of them share
                            let mut common = String::from(many[0]);
                            for m in &many[1..] {
                                while !m.starts_with(common.as_str()) {
                                    common.pop();
                                }
                            }
                            let new = format!("{}{}{}", &line[..start], common, &line[end..]);
                            self.term.complete_reply(&new, many);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}
