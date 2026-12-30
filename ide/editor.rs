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
//   editor.modules                 (S7b) the folder its imports are read from ("" none; Ide::new sets
//                                  the user's): completion, hover and signature help know the
//                                  modules' names, and in a script with type annotations the
//                                  diagnostics check the calls into them.  Read when the script is
//                                  checked or asked about, so a change of a module shows with the
//                                  script's next change
//   editor.show_error(line, col, msg)   a run-time error as an error diagnostic at its place
//   editor.gutter                  (wave 2, the debugger) CE_BREAKPOINTS on: the column for
//                                  breakpoints; its clicks land in breakpoint_clicks (lines from
//                                  0) for the debugger to take, set_breakpoints / set_exec_line on
//                                  doc show them
//   editor.last                    what the last event did ("def 5:4", "format", "rename 3"), for
//                                  tests
//   editor.rename(at, to) -> Result   (wave 2 a) the name at `at` renamed to `to` at every place
//                                  of the script (ls::rename), one undo step -> the places
//
// F2 (CodeEv::Rename) opens a small flyout over the editor (ids id + 0x10 .. + 0x13, between the
// code editor's and the console's): the name at the caret, "Umbenennen" (or Enter) renames it
// everywhere in the script, a name that does not fit says why, Esc or "Abbrechen" closes it.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use script::Api;
use script::ls::{Context, Loader};
use ui::*;

/// the services of JFScript with the app's description
pub struct Assist<'a> {
    pub api: &'a Api,
    /// (S7b) the reader of imported files
    pub load: Option<Loader<'a>>,
}

impl Assist<'_> {
    fn cx(&self) -> Context<'_> {
        Context { api: Some(self.api), host: &[], load: self.load }
    }
}

/// (S7b) the text of a module of a folder, as a run reads it (host.rs: Loader::Folder), but nothing
/// outside the folder: here the app reads, not the script in its frame
fn module_text(dir: &str, path: &str) -> Option<String> {
    let path = path.trim().replace('\\', "/");
    if dir.is_empty() || path.starts_with('/') || path.contains(':') || path.split('/').any(|p| p == "..") {
        return None;
    }
    let parts: Vec<&str> = path.split('/').filter(|p| !matches!(*p, "" | ".")).collect();
    String::from_utf8(plat::read_file(&format!("{}/{}", dir.trim_end_matches(['/', '\\']), parts.join("/")))?).ok()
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
        let c = script::ls::complete(&src, doc.flat(at) as u32, self.cx());
        let items = c.items.into_iter().map(|i| CompItem { label: i.label, detail: i.detail, doc: i.doc, kind: item_kind(i.kind), insert: String::new(), ..CompItem::default() }).collect();
        Some(CompList { start: doc.unflat(c.start as usize), items })
    }
    fn hover(&mut self, doc: &CodeDoc, at: TextPos) -> Option<String> {
        script::ls::hover(&doc.text(), doc.flat(at) as u32, self.cx()).map(|h| h.text())
    }
    fn signature(&mut self, doc: &CodeDoc, at: TextPos) -> Option<SigHelp> {
        let s = script::ls::signature(&doc.text(), doc.flat(at) as u32, self.cx())?;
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
    /// (S7b) the folder its imports are read from ("" none)
    pub modules: String,
    /// what the last event did
    pub last: String,
    /// the revision the diagnostics and folds belong to (and the language they were made in)
    checked: Option<(u64, usize, &'static str)>,
    /// a run-time error shown until the next change: (line, col, msg)
    error: Option<(usize, usize, String)>,
    /// (wave 2 a) the rename flyout: where, the new name, why it was refused; its passes
    ren: Option<(TextPos, String, Option<String>)>,
    ren_n: u32,
    /// the new name's box selects the old name once it has the focus
    ren_sel: bool,
}

/// the rename flyout's ids from the editor's id (between the code editor's and the console's)
const REN: u32 = 0x10;

impl Editor {
    pub fn new(name: &str, text: &str) -> Editor {
        Editor { doc: CodeDoc::from_text(text), name: String::from(name), gutter: false, breakpoint_clicks: Vec::new(), modules: String::new(), last: String::from("-"), checked: None, error: None, ren: None, ren_n: 0, ren_sel: false }
    }

    /// the word at a place ("" when there is none)
    fn name_at(&self, at: TextPos) -> String {
        if at.line >= self.doc.line_count() {
            return String::new();
        }
        let t = self.doc.line(at.line);
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let b = at.byte.min(t.len());
        let a = t[..b].char_indices().rev().take_while(|(_, c)| word(*c)).last().map_or(b, |(i, _)| i);
        let e = t[b..].char_indices().find(|(_, c)| !word(*c)).map_or(t.len(), |(i, _)| b + i);
        String::from(&t[a..e])
    }

    /// (wave 2 a) the name at `at` renamed to `to` everywhere in the script (one undo step) ->
    /// the places changed; Err: why not (not a name, a keyword, a syntax error, nothing declared
    /// there)
    pub fn rename(&mut self, at: TextPos, to: &str) -> Result<usize, String> {
        let edits = script::ls::rename(&self.doc.text(), self.doc.flat(at) as u32, to.trim())?;
        let te: Vec<TextEdit> = edits.iter().map(|e| TextEdit::new(self.doc.unflat(e.start as usize), self.doc.unflat(e.end as usize), &e.text)).collect();
        if !te.is_empty() {
            self.doc.apply_edits(&te, t!("Umbenennen"));
        }
        self.last = format!("rename {}", te.len());
        Ok(te.len())
    }

    // the rename flyout over the editor (see the module comment)
    fn rename_flyout(&mut self, ui: &mut Ui, id: u32) {
        let fid = id + REN;
        if !ui.popup_is_open(fid) {
            self.ren = None;
            self.ren_n = 0;
        }
        let mut done = 0; // 1 Umbenennen, 2 Abbrechen
        if ui.flyout_begin(fid, FL_OVER)
            && let Some((_, text, refusal)) = self.ren.as_mut()
        {
            ui.box_begin(0, BOX_V | pad(8), 6);
            ui.text(TS_BODY_STRONG, t!("Neuer Name (an jeder Stelle im Skript)"));
            ui.next_size(240, 0);
            let tev = ui.textbox(fid + 1, None, text, 64);
            if self.ren_sel && ui.textbox_select(fid + 1, text, 0, text.len()) {
                self.ren_sel = false;
            }
            self.ren_n += 1;
            if tev & EV_COMMIT != 0 && ui.focused() == fid + 1 && self.ren_n > 1 {
                done = 1;
            }
            if let Some(m) = refusal.as_ref() {
                ui.next_size(240, 0);
                ui.text(TS_CAPTION | TX_WRAP, m);
            }
            ui.box_begin(0, BOX_H | BOX_END, 8);
            if ui.accent_button(fid + 2, t!("Umbenennen")) & EV_ACT != 0 {
                done = 1;
            }
            if ui.button(fid + 3, t!("Abbrechen")) & EV_ACT != 0 {
                done = 2;
            }
            ui.box_end();
            ui.box_end();
        }
        ui.flyout_end();
        match done {
            1 => {
                if let Some((at, to)) = self.ren.as_ref().map(|r| (r.0, r.1.clone())) {
                    match self.rename(at, &to) {
                        Ok(_) => {
                            self.ren = None;
                            ui.popup_close();
                            ui.focus(id);
                        }
                        Err(m) => {
                            if let Some(r) = self.ren.as_mut() {
                                r.2 = Some(m);
                            }
                        }
                    }
                }
                ui.repass();
            }
            2 => {
                self.ren = None;
                ui.popup_close();
            }
            _ => {}
        }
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

    /// the diagnostics and folds when the text (or the language) changed (view does it)
    pub fn check(&mut self, api: &Api) {
        let key = (self.doc.revision(), self.doc.line_count(), crate::texts::language());
        if self.checked == Some(key) {
            return;
        }
        if self.checked.is_some_and(|c| c.0 != key.0) {
            self.error = None;
        }
        self.checked = Some(key);
        let src = self.doc.text();
        let load = |path: &str| module_text(&self.modules, path);
        let mut d: Vec<Diag> = script::ls::check(&src, Context::new(api).with_loader(&load))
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
            let load = |path: &str| module_text(&self.modules, path);
            let mut a = Assist { api, load: Some(&load) };
            ui.code_editor_with(id, &mut self.doc, &hl, Some(&mut a), flags)
        };
        for e in ui.code_events(id) {
            let src = self.doc.text();
            match e {
                // (without the modules: the editor shows one file)
                CodeEv::Definition(p) => match script::ls::definition(&src, self.doc.flat(p) as u32, Context::new(api)) {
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
                CodeEv::Rename(p) => {
                    let name = self.name_at(p);
                    self.ren = Some((p, name, None));
                    self.ren_n = 0;
                    self.ren_sel = true;
                    ui.popup_open(id + REN);
                    ui.focus(id + REN + 1);
                    self.last = String::from("rename open");
                }
                _ => {}
            }
            ui.repass();
        }
        self.rename_flyout(ui, id);
        ev
    }
}
