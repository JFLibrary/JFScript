// editor -- a script in JFLib's code editor with JFScript's language services through the
// editor's CodeAssist interface (as JFLib's apps/editortest wires it), with the app's description
// (script::Api), so completion, hover and signature help know the object model
//
//   Editor::new(name, text)        a script: its file name (diagnostics name it) and its text
//   editor.view(ui, id, api, flags)   ui.code_editor_with (ids id .. id + 15) with the services;
//                                  after each change the diagnostics of ls::check with the
//                                  description; the folding ranges of ls::folding; F12 / Ctrl+click
//                                  go to the definition, Shift+Alt+F formats (script::fmt)
//   editor.text() / set_text(t)    the script
//   editor.show_error(line, col, msg)   a run-time error as an error diagnostic at its place
//   editor.gutter                  (wave 2, the debugger) CE_BREAKPOINTS on: the column for
//                                  breakpoints; its clicks land in breakpoint_clicks (lines from
//                                  0) for the debugger to take, set_breakpoints / set_exec_line on
//                                  doc show them
//   editor.last                    what the last event did ("def 5:4", "format"), for tests
//
// F2 (rename) needs a name from the user: the debugger's wave brings a small flyout for it (it
// is in CodeEv; the editor ignores it until then).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use script::Api;
use ui::*;

/// the services of JFScript with the app's description
pub struct Assist<'a> {
    pub api: &'a Api,
}

fn item_kind(k: script::ls::ItemKind) -> u8 {
    use script::ls::ItemKind as K;
    match k {
        K::Variable => CI_VARIABLE,
        K::Param => CI_PARAM,
        K::Function => CI_FUNCTION,
        K::Method => CI_METHOD,
        K::Module => CI_MODULE,
        K::Constant => CI_CONSTANT,
        K::Value => CI_VALUE,
        K::Keyword => CI_KEYWORD,
    }
}

impl CodeAssist for Assist<'_> {
    fn complete(&mut self, doc: &CodeDoc, at: TextPos, _: bool) -> Option<CompList> {
        let src = doc.text();
        let c = script::ls::complete(&src, doc.flat(at) as u32, script::ls::Context::new(self.api));
        let items = c.items.into_iter().map(|i| CompItem { label: i.label, detail: i.detail, doc: i.doc, kind: item_kind(i.kind), insert: String::new() }).collect();
        Some(CompList { start: doc.unflat(c.start as usize), items })
    }
    fn hover(&mut self, doc: &CodeDoc, at: TextPos) -> Option<String> {
        script::ls::hover(&doc.text(), doc.flat(at) as u32, script::ls::Context::new(self.api)).map(|h| h.text())
    }
    fn signature(&mut self, doc: &CodeDoc, at: TextPos) -> Option<SigHelp> {
        let s = script::ls::signature(&doc.text(), doc.flat(at) as u32, script::ls::Context::new(self.api))?;
        Some(SigHelp { label: s.label, params: s.params.iter().map(|&(a, b)| (a as usize, b as usize)).collect(), active: s.active, doc: s.doc })
    }
}

/// a script in the code editor (see the module comment)
pub struct Editor {
    pub doc: CodeDoc,
    pub name: String,
    /// the column for breakpoints (the debugger turns it on)
    pub gutter: bool,
    /// lines (from 0) clicked in that column, for the debugger to take
    pub breakpoint_clicks: Vec<usize>,
    /// what the last event did
    pub last: String,
    /// the revision the diagnostics and folds belong to (and the language they were made in)
    checked: Option<(u64, usize, &'static str)>,
    /// a run-time error shown until the next change: (line, col, msg)
    error: Option<(usize, usize, String)>,
}

impl Editor {
    pub fn new(name: &str, text: &str) -> Editor {
        Editor { doc: CodeDoc::from_text(text), name: String::from(name), gutter: false, breakpoint_clicks: Vec::new(), last: String::from("-"), checked: None, error: None }
    }

    pub fn text(&self) -> String {
        self.doc.text()
    }

    /// a new text (one undo step)
    pub fn set_text(&mut self, text: &str) {
        self.doc.replace_text(text, t!("Skript ersetzen"));
        self.checked = None;
        self.error = None;
    }

    /// a run-time error at line, col (from 1) until the next change
    pub fn show_error(&mut self, line: usize, col: usize, msg: &str) {
        self.error = Some((line, col, String::from(msg)));
        self.checked = None;
    }

    // the diagnostics and folds when the text (or the language) changed
    fn check(&mut self, api: &Api) {
        let key = (self.doc.revision(), self.doc.line_count(), crate::texts::language());
        if self.checked == Some(key) {
            return;
        }
        if self.checked.is_some_and(|c| c.0 != key.0) {
            self.error = None;
        }
        self.checked = Some(key);
        let src = self.doc.text();
        let mut d: Vec<Diag> = script::ls::check(&src, script::ls::Context::new(api))
            .into_iter()
            .map(|x| Diag::new(x.line as usize, x.col as usize, x.end_col as usize, if x.error { DIAG_ERROR } else { DIAG_WARNING }, &x.msg))
            .collect();
        if let Some((l, c, m)) = &self.error {
            d.push(Diag::new(*l, *c, c + 1, DIAG_ERROR, m));
        }
        self.doc.set_diagnostics(&d);
        let f: Vec<(usize, usize)> = script::ls::folding(&src).iter().map(|x| (x.line as usize - 1, x.end as usize - 1)).collect();
        self.doc.set_fold_ranges(&f);
    }

    /// the editor (see the module comment) -> the code editor's EV_* bits
    pub fn view(&mut self, ui: &mut Ui, id: u32, api: &Api, flags: u32) -> u32 {
        self.check(api);
        let hl = Highlighter::jfs();
        let flags = flags | CE_FOLDS | if self.gutter { CE_BREAKPOINTS } else { 0 };
        let ev = {
            let mut a = Assist { api };
            ui.code_editor_with(id, &mut self.doc, &hl, Some(&mut a), flags)
        };
        for e in ui.code_events(id) {
            let src = self.doc.text();
            match e {
                CodeEv::Definition(p) => match script::ls::definition(&src, self.doc.flat(p) as u32, script::ls::Context::new(api)) {
                    Some(l) => {
                        let at = self.doc.unflat(l.span.start as usize);
                        self.doc.set_selection(TextSel::at(at));
                        self.last = format!("def {}:{}", l.span.line, l.span.col);
                    }
                    None => self.last = String::from("def -"),
                },
                CodeEv::Format => {
                    let unit = self.doc.indent_unit();
                    match script::fmt::format_with(&src, &unit) {
                        Ok(f) => {
                            let did = self.doc.replace_text(&f, t!("Formatieren"));
                            self.last = String::from(if did { "format" } else { "format same" });
                        }
                        Err(_) => self.last = String::from("format refused"),
                    }
                }
                CodeEv::Breakpoint(l) => {
                    self.breakpoint_clicks.push(l);
                    self.last = format!("bp {}", l + 1);
                }
                _ => {}
            }
            ui.repass();
        }
        ev
    }
}
