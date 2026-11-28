// idedemo -- the demo of jfscript-ide (docs/IDE.md, stage S4 of docs/RICHTUNG.md): a drawing board
// whose shapes scripts automate, as JFLib's apps/editortest shows the editor
//
//   idedemo                          a window: the board (a canvas, the list of its shapes, a
//                                    status), the tool bar (Ausführen, Stopp, the script's state,
//                                    the last frame's fuel), the editor with the user's script
//                                    over the console
//   idedemo --scripts DIR            the user's scripts folder (default: data://scripts, the app's
//                                    data folder); its main.jfs is the editor's script
//   idedemo --ide-config DIR         where jfscript-ide keeps the trust store and the bindings of
//                                    the window "Skripte" (default: config://)
//   idedemo --check                  the self-checks of jfscript-ide and the demo (checks.rs) before
//                                    the window: exit code = failures
//   idedemo --script tests/x.uis     a test script (cargo jflib test -p idedemo); a test run never
//                                    reaches the real folders: without --scripts / --ide-config
//                                    they are mem://scripts and mem://ide (in memory, empty)
//
// The object model (board.rs): `board` with its shapes (x, y, w, h, text, color), add / remove /
// select / find / clear, the event selection_changed; files.* for the rights.  The user's script
// runs in the user's set (the app's PERMISSIONS as its bound); a document (.board, the format in
// board.rs) carries scripts of its own, off when it is opened (G5.2): the trust bar of
// jfscript-ide asks ("Einmal ausführen", "Diesem Dokument vertrauen"), the window "Skripte" lists
// them; `cmd 811` turns them on without the bar (tests).
//
// Commands for test scripts (App::command; the menu has the samples too):
//   cmd 800 + N    sample N (samples.rs: 0 first steps, 1 endless loop, 2 long computation,
//                  3 files, 4 timers and await, 5 events, 6 tools: functions for the window
//                  "Skripte") into the editor
//   cmd 810 [1]    the sample document (two shapes, a script that writes a file); 1: the same
//                  with one line of its script changed (another hash: the trust bar asks again)
//   cmd 811        the document's scripts on without the trust bar (what "Einmal ausführen" does)
//   cmd 812        call the document's save_note() again (after an answer to its question)
//   cmd 813 L      the UI language: 1 English, 0 German
//   cmd 814 N      select shape N (0: none), as a click on the board does
//   cmd 815        add a shape from the app ("Form hinzufügen")
//   cmd 816 [1]    save the editor's script as main.jfs in the scripts folder (1: as tools.jfs)
#![no_std]
#![no_main]
#![deny(unsafe_code)]

extern crate alloc;

mod board;
mod checks;
mod samples;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ide::{Config, Ide, Script};
use rt::sync::SpinLock;
use ui::i18n::Catalog;
use ui::*;

use board::Board;

pub const DESC: AppDesc = AppDesc { title: "JFScript-Werkzeuge", flags: AF_RESIZABLE, w: 1200, h: 760, min_w: 640, min_h: 420, ..AppDesc::NONE }; // i18n

/// the app's PERMISSIONS, for the frame of the user's scripts (jflib-build gives ui::main! the
/// same file)
pub const PERMISSIONS: &str = include_str!("../PERMISSIONS");

/// the Ide's ids: ID_IDE .. + ide::IDS
const ID_IDE: u32 = 0x0010_0000;
/// the ui timer the runner ticks with
const ID_TIMER: u32 = 0x4A53_0001;
const ID_CANVAS: u32 = wid("board");
const ID_LIST: u32 = wid("shapes");
const ID_ADD: u32 = wid("add");
const ID_SAVE: u32 = wid("save");
const ID_SPLIT: u32 = wid("split");
const ID_SAMPLE: u32 = wid("sample");

const CMD_SAMPLE: u32 = 800;
const CMD_DOC: u32 = 810;
const CMD_DOC_ON: u32 = 811;
const CMD_DOC_CALL: u32 = 812;
const CMD_LANG: u32 = 813;
const CMD_SELECT: u32 = 814;
const CMD_ADD: u32 = 815;
const CMD_SAVE: u32 = 816;

static CATALOG: SpinLock<Option<&'static Catalog>> = SpinLock::new(None);

/// a text of the app (its source text: German) in the UI language; texts that are not 'static
/// (the descriptions of the object model) too
pub fn tr(s: &str) -> String {
    let c = *CATALOG.lock();
    match c {
        Some(c) => String::from(c.tr(s)),
        None => String::from(s),
    }
}

fn catalog() -> Catalog {
    Catalog::from_tsv(include_str!("../locales/ui.tsv")).with_library_languages()
}

/// a test script's run (--script): it never reaches the real folders
fn testing() -> bool {
    plat::arg_value("--script").is_some()
}

/// the user's scripts folder: --scripts DIR, else the app's data folder (a test run: in memory)
fn scripts_dir() -> String {
    match plat::arg_value("--scripts") {
        Some(d) => d.replace('\\', "/"),
        None if testing() => String::from("mem://scripts"),
        None => format!("{}/scripts", plat::vfs::app_dir(plat::vfs::APP_DATA).unwrap_or_default().replace('\\', "/")),
    }
}

/// where jfscript-ide keeps its trust store and bindings: --ide-config DIR, else config:// (a
/// test run: in memory)
fn ide_config_dir() -> String {
    match plat::arg_value("--ide-config") {
        Some(d) => d.replace('\\', "/"),
        None if testing() => String::from("mem://ide"),
        None => String::from("config://"),
    }
}

struct Demo {
    board: Board,
    ide: Ide,
    split: i32,
    split_v: i32,
    sel: i32,
    sample: i32,
    /// the board's version the list was made for
    note: String,
}

impl Demo {
    fn new() -> Demo {
        let dir = scripts_dir();
        let main = plat::read_file(&format!("{}/main.jfs", dir)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_else(|| String::from(samples::FIRST));
        let cfg = Config { id: ID_IDE, timer: ID_TIMER, budget: ide::Budget::default(), manifest: Some(String::from(PERMISSIONS)), user_dir: dir };
        let mut ide = Ide::new(board::api(), cfg, Script::new("main.jfs", &main));
        ide.runner.set_global("board", ide::Arg::Object("board", 0));
        Demo { board: Board::new(), ide, split: 470, split_v: 400, sel: -1, sample: 0, note: String::new() }
    }

    /// the events the board raised to the scripts
    fn events(&mut self) {
        for (ty, id, ev, args) in self.board.take_events() {
            self.ide.emit(ty, id, ev, &args);
        }
    }

    fn open_document(&mut self, name: &str, text: &str) {
        match Board::load(name, text) {
            Ok(mut b) => {
                b.doc = self.board.doc + 1;
                let old = self.board.doc;
                self.board = b;
                self.ide.close_document(old);
                self.ide.open_document(self.board.doc, name, self.board.scripts.clone());
                // (that its scripts are off, the trust bar of jfscript-ide says)
                self.note.clear();
            }
            Err(e) => self.note = e,
        }
    }

    // the board: a canvas with the shapes, a click selects
    fn board_view(&mut self, ui: &mut Ui) {
        ui.next_size(-1, -1);
        let inp = ui.canvas(ID_CANVAS, None, 0, self.board.version);
        let (r, pressed, x, y) = (inp.rect, inp.pressed, inp.x, inp.y);
        if pressed != 0 {
            let (dx, dy) = (ui.px2dip(x), ui.px2dip(y));
            let hit = self.board.hit(script::num::from_i64(dx as i64), script::num::from_i64(dy as i64));
            self.board.last_origin = 0;
            self.board.select(hit);
            ui.repass();
        }
        ui.draw_clip(r[0], r[1], r[2], r[3]);
        ui.draw_color(ui.color(T_CARD));
        ui.draw_rect(r[0], r[1], r[2], r[3]);
        ui.ts_font(TS_BODY);
        let text_c = ui.color(T_TEXT);
        for s in &self.board.shapes {
            let px = |v: f64| script::num::to_i64(v).unwrap_or(0).clamp(-100_000, 100_000) as i32;
            let (sx, sy, sw, sh) = (r[0] + ui.dp(px(s.x)), r[1] + ui.dp(px(s.y)), ui.dp(px(s.w)).max(1), ui.dp(px(s.h)).max(1));
            let round = if s.kind == "ellipse" { sw.min(sh) / 2 } else { ui.dp(6) };
            ui.draw_color(0xFF00_0000 | s.color);
            ui.draw_rrect(sx, sy, sw, sh, round);
            if self.board.selected == Some(s.id) {
                ui.draw_color(ui.color(T_ACCENT));
                ui.draw_frame(sx - ui.dp(3), sy - ui.dp(3), sw + ui.dp(6), sh + ui.dp(6), round + ui.dp(3), ui.dp(2));
            }
            ui.emit_text(sx + ui.dp(8), sy + sh / 2 + ui.dp(5), &s.text, 0xFFFF_FFFF);
        }
        let _ = text_c;
        ui.draw_unclip();
    }

    // the list of shapes, the selection, the document
    fn board_side(&mut self, ui: &mut Ui) {
        let n = self.board.shapes.len() as i32;
        self.sel = self.board.selected.and_then(|id| self.board.shapes.iter().position(|s| s.id == id)).map_or(-1, |i| i as i32);
        ui.next_size(-1, 150);
        let (first, end) = ui.list_begin(ID_LIST, &mut self.sel, n, 26);
        for i in first..end {
            let label = board::shape_line(&self.board.shapes[i as usize]);
            ui.list_item(i, &label);
        }
        let (ev, _) = ui.list_end(&mut self.sel);
        if ev & EV_ACT != 0 {
            let id = self.board.shapes.get(self.sel.max(0) as usize).filter(|_| self.sel >= 0).map(|s| s.id);
            self.board.last_origin = 0;
            self.board.select(id);
            ui.repass();
        }
        let sel = self.board.selected.and_then(|i| self.board.shape(i)).map_or(tr("nichts"), |s| s.text.clone());
        ui.text(TS_BODY, &format!("{} {}", tr("Formen:"), n));
        ui.text(TS_BODY, &format!("{} {}", tr("Auswahl:"), sel));
        let who = match self.board.last_origin {
            0 => tr("die App"),
            o => self.ide.runner.set(o).map_or(String::from("?"), |s| String::from(s.name())),
        };
        ui.text(TS_CAPTION | TX_SECONDARY, &format!("{} {}", tr("Zuletzt geändert von:"), who));
        if let Some(set) = self.ide.document_set(self.board.doc) {
            let st = self.ide.runner.state(set).map_or("-", Ide::state_text);
            ui.text(TS_CAPTION | TX_SECONDARY, &format!("{} {} ({})", tr("Dokument:"), self.board.name, st));
        }
        if !self.note.is_empty() {
            ui.text(TS_CAPTION | TX_SECONDARY | TX_WRAP, &self.note);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.box_begin(0, BOX_H | BOX_XCENTER, 8);
        self.ide.toolbar(ui);
        ui.spacer(-1);
        ui.next_flags(ST_NOFOCUS);
        if ui.button(ID_ADD, &tr("Form hinzufügen")) & EV_ACT != 0 {
            self.add_shape();
            ui.repass();
        }
        let names: Vec<String> = samples::SAMPLES.iter().map(|s| tr(s.0)).collect();
        let list: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let old = self.sample;
        ui.text(TS_BODY, &tr("Beispiel:"));
        ui.next_size(200, 0);
        ui.combobox(ID_SAMPLE, &mut self.sample, &list);
        if self.sample != old {
            self.load_sample(self.sample as usize);
            ui.repass();
        }
        ui.next_flags(ST_NOFOCUS);
        if ui.button(ID_SAVE, &tr("Speichern")) & EV_ACT != 0 {
            self.save_script("main.jfs");
        }
        ui.box_end();
    }

    fn add_shape(&mut self) {
        let k = self.board.shapes.len() as i64;
        self.board.last_origin = 0;
        self.board.add("rect", script::num::from_i64(20 + 16 * (k % 10)), script::num::from_i64(260 + 8 * (k % 10)), script::num::from_i64(90), script::num::from_i64(40), &format!("{} {}", tr("Form"), k + 1));
    }

    fn load_sample(&mut self, n: usize) {
        if let Some((_, text)) = samples::SAMPLES.get(n) {
            self.ide.editor.set_text(text);
        }
    }

    fn save_script(&mut self, name: &str) {
        let dir = self.ide.config().user_dir.clone();
        plat::mkdir(&dir);
        let ok = plat::write_file(&format!("{}/{}", dir, name), self.ide.editor.text().as_bytes());
        self.ide.console.note(&if ok { format!("{} {}/{}", tr("Gespeichert:"), dir, name) } else { format!("{} {}/{}", tr("Nicht gespeichert:"), dir, name) });
    }
}

impl App for Demo {
    fn init(&mut self, ui: &mut Ui) -> bool {
        let _ = ui;
        true
    }

    fn frame(&mut self, ui: &mut Ui) {
        if ide::texts::sync() {
            // the description's texts follow the UI language too
            self.ide.runner.set_api(board::api());
        }
        self.ide.frame_begin(ui);
        ui.next_size(-1, -1);
        ui.box_begin(0, BOX_V | pad(10), 8);
        self.ide.questions_bar(ui);
        self.ide.bars(ui);
        self.toolbar(ui);
        ui.next_size(-1, -1);
        ui.split_begin(ID_SPLIT, self.split, false);
        ui.next_size(-1, -1);
        ui.box_begin(0, BOX_V, 8);
        self.board_view(ui);
        self.board_side(ui);
        ui.box_end();
        ui.split_next();
        ui.next_size(-1, -1);
        ui.split_begin(ID_SPLIT + 1, self.split_v, true);
        ui.next_size(-1, -1);
        ui.box_begin(0, BOX_H, 8);
        ui.next_size(-1, -1);
        ui.box_begin(0, BOX_V, 0);
        self.ide.editor_pane(ui);
        ui.box_end();
        if self.ide.panel_count() > 0 {
            ui.next_size(320, -1);
            ui.box_begin(0, BOX_V, 4);
            self.ide.panels_pane(ui);
            ui.box_end();
        }
        ui.box_end();
        ui.split_next();
        self.ide.console_pane(ui);
        ui.split_end(&mut self.split_v);
        ui.split_end(&mut self.split);
        ui.box_end();
        // what the user's clicks raised
        self.events();
    }

    fn command(&mut self, ui: &mut Ui, id: u32, arg: u32) -> bool {
        if self.ide.command(ui, id, arg, &mut self.board) {
            self.events();
            return true;
        }
        match id {
            _ if (CMD_SAMPLE..CMD_SAMPLE + samples::SAMPLES.len() as u32).contains(&id) => {
                self.sample = (id - CMD_SAMPLE) as i32;
                self.load_sample(self.sample as usize);
            }
            CMD_DOC if arg == 1 => self.open_document("Zeichnung.board", &samples::DOCUMENT.replace("Dokument-Skript:", "Dokument-Skript, geändert:")),
            CMD_DOC => self.open_document("Zeichnung.board", samples::DOCUMENT),
            CMD_DOC_ON => {
                if let Some(set) = self.ide.document_set(self.board.doc) {
                    self.ide.runner.enable(set, true);
                    self.note = tr("Die Skripte des Dokuments laufen (einmal erlaubt).");
                }
            }
            CMD_DOC_CALL => {
                if let Some(set) = self.ide.document_set(self.board.doc) {
                    if let Err(e) = self.ide.runner.call(set, "save_note", &[]) {
                        self.ide.console.note(&e);
                    }
                }
            }
            CMD_LANG => {
                i18n::set_language_code(if arg == 1 { "en" } else { "de" });
            }
            CMD_SELECT => {
                self.board.last_origin = 0;
                self.board.select(if arg == 0 { None } else { Some(arg as u64) });
                self.events();
            }
            CMD_ADD => self.add_shape(),
            CMD_SAVE => self.save_script(if arg == 1 { "tools.jfs" } else { "main.jfs" }),
            _ => return false,
        }
        ui.repass();
        true
    }
}

fn idedemo() -> i32 {
    i18n::set_catalog(catalog());
    *CATALOG.lock() = Some(Box::leak(Box::new(catalog())));
    ide::trust::set_config_dir(&ide_config_dir());
    if plat::args().iter().any(|a| a == "--check") {
        return checks::run();
    }
    ui::launch(&DESC.translated(), Demo::new(), &style::STYLE)
}

ui::main!(idedemo());
