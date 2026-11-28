// board -- the demo's object model: a drawing board with shapes, as scripts see it (script::Host
// with host objects, properties, methods and an event) and as the description says
// (script::Api, for the editor, the console and the catalogue), and the document that holds it
// and its scripts
//
//   api() -> Api                 board (a value of type board), the types board and shape, the
//                                namespace files; the texts through the app's catalogue
//   Board                        the shapes, the selection, the document's name and scripts; the
//                                events it raised (take_events) for the app to hand to the scripts
//                                (Ide::emit); whose call changed it last (cx.origin())
//   Board::load(text) / save()   the document format (below)
//   impl Host for Board          board.add / remove / select / find / clear, board.shapes /
//                                selection / count, shape.x .. text color (read and set),
//                                shape.remove / select / move, board.on("selection_changed", f);
//                                files.temp / read / write / mkdir / remove through plat (the set's frame
//                                of rights decides)
//
// The document (.board, UTF-8 text):
//
//   idedemo-board 1
//   shape rect 40 40 120 60 #4a90d9 Hallo
//   shape ellipse 200 80 100 100 #d94a4a Welt
//   script start.jfs 3
//   (3 lines: the script's text)
//
// A shape's text runs to the end of its line; a script names its lines, so any text fits.  The
// scripts of a document are its own (G5.2): off when it is opened, run in the narrowest frame
// when the user allows them; the first is the program, the others follow (and import finds them
// by name).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ide::{Arg, Script};
use script::api::Type;
use script::{Api, Cx, Fail, Host, Object, Value, Vm};

use crate::tr;

/// a shape on the board
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub id: u64,
    /// "rect" or "ellipse"
    pub kind: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub text: String,
    /// 0xRRGGBB
    pub color: u32,
}

/// the board and its document (see the module comment)
#[derive(Default)]
pub struct Board {
    pub shapes: Vec<Shape>,
    pub selected: Option<u64>,
    next: u64,
    /// the document's number: a new one with every load (its scripts' set is tied to it)
    pub doc: u64,
    /// the document's name ("" for a new one)
    pub name: String,
    /// the document's scripts
    pub scripts: Vec<Script>,
    /// events raised and not yet handed to the scripts: (type, id, event, args)
    events: Vec<(&'static str, u64, &'static str, Vec<Arg>)>,
    /// the origin of the call that changed the board last (0: the app itself)
    pub last_origin: u64,
    /// changes since the last look (the canvas draws again)
    pub version: u32,
}

/// the description of the object model, its texts in the UI language
pub fn api() -> Api {
    Api::new("idedemo")
        .doc("Eine Zeichenfläche mit Formen, die Skripte bewegen.")
        .value("board: board", "Die Zeichenfläche des offenen Dokuments.")
        .namespace("files", "Dateien lesen und schreiben, soweit die Rechte des Skripts reichen.")
        .func("files.temp(): str", "Der Ordner für vorläufige Dateien.")
        .func("files.read(path: str): str", "Der Text einer Datei.")
        .func("files.write(path: str, text: str): nil", "Schreibt eine Datei.")
        .func("files.mkdir(path: str): bool", "Legt einen Ordner an.")
        .func("files.remove(path: str): bool", "Löscht eine Datei.")
        .typ(Type::new("board", "Die Zeichenfläche.")
            .prop("readonly shapes: list<shape>", "Die Formen, die unterste zuerst.")
            .prop("readonly selection: shape | nil", "Die gewählte Form.")
            .prop("readonly count: int", "Die Zahl der Formen.")
            .method("add(kind: str, x: number, y: number, w: number = 80, h: number = 50, text: str = \"\"): shape", "Eine neue Form: kind ist \"rect\" oder \"ellipse\".")
            .method("remove(s: shape): bool", "Nimmt eine Form weg.")
            .method("select(s: shape | nil): nil", "Wählt eine Form (nil: keine).")
            .method("find(text: str): shape | nil", "Die erste Form mit diesem Text.")
            .method("clear(): nil", "Nimmt alle Formen weg.")
            .event("selection_changed: shape | nil", "Die Auswahl hat sich geändert; der Handler bekommt die gewählte Form."))
        .typ(Type::new("shape", "Eine Form auf der Fläche.")
            .prop("readonly id: int", "Die Nummer der Form.")
            .prop("readonly kind: str", "\"rect\" oder \"ellipse\".")
            .prop("x: number", "Links, in Punkten.")
            .prop("y: number", "Oben, in Punkten.")
            .prop("w: number", "Die Breite.")
            .prop("h: number", "Die Höhe.")
            .prop("text: str", "Der Text in der Form.")
            .prop("color: str", "Die Farbe als \"#rrggbb\".")
            .method("remove(): bool", "Nimmt die Form weg.")
            .method("select(): nil", "Wählt die Form.")
            .method("move(dx: number, dy: number): shape", "Verschiebt die Form."))
        .map_docs(tr)
}

/// a number of the script as f64 (int or float)
fn num(v: Value) -> Option<f64> {
    match v {
        Value::Int(i) => Some(script::num::from_i64(i)),
        Value::Float(f) if !script::num::is_nan(f) => Some(f),
        _ => None,
    }
}

/// "#rrggbb" -> 0xRRGGBB
pub fn parse_color(s: &str) -> Option<u32> {
    let h = s.strip_prefix('#')?;
    (h.len() == 6).then(|| u32::from_str_radix(h, 16).ok()).flatten()
}

/// a number as the document writes it: an int when it is one
fn num_text(x: f64) -> String {
    let mut s = String::new();
    script::num::fmt(x, &mut s);
    s.strip_suffix(".0").map(String::from).unwrap_or(s)
}

impl Board {
    pub fn new() -> Board {
        Board { next: 1, doc: 1, ..Board::default() }
    }

    /// the shape of an id
    pub fn shape(&self, id: u64) -> Option<&Shape> {
        self.shapes.iter().find(|s| s.id == id)
    }

    fn shape_mut(&mut self, id: u64) -> Option<&mut Shape> {
        self.version = self.version.wrapping_add(1);
        self.shapes.iter_mut().find(|s| s.id == id)
    }

    /// a new shape -> its id
    pub fn add(&mut self, kind: &str, x: f64, y: f64, w: f64, h: f64, text: &str) -> u64 {
        let id = self.next.max(1);
        self.next = id + 1;
        let color = if kind == "ellipse" { 0xd94a4a } else { 0x4a90d9 };
        self.shapes.push(Shape { id, kind: String::from(kind), x, y, w, h, text: String::from(text), color });
        self.version = self.version.wrapping_add(1);
        id
    }

    /// take a shape away (the selection with it)
    pub fn remove(&mut self, id: u64) -> bool {
        let Some(i) = self.shapes.iter().position(|s| s.id == id) else { return false };
        self.shapes.remove(i);
        self.version = self.version.wrapping_add(1);
        if self.selected == Some(id) {
            self.select(None);
        }
        true
    }

    /// choose a shape (None: none); a change raises selection_changed
    pub fn select(&mut self, id: Option<u64>) {
        let id = id.filter(|i| self.shape(*i).is_some());
        if self.selected == id {
            return;
        }
        self.selected = id;
        self.version = self.version.wrapping_add(1);
        let arg = match id {
            Some(i) => Arg::Object("shape", i),
            None => Arg::Nil,
        };
        self.events.push(("board", 0, "selection_changed", alloc::vec![arg]));
    }

    /// the events raised since the last call
    pub fn take_events(&mut self) -> Vec<(&'static str, u64, &'static str, Vec<Arg>)> {
        core::mem::take(&mut self.events)
    }

    /// the topmost shape at a point
    pub fn hit(&self, x: f64, y: f64) -> Option<u64> {
        self.shapes.iter().rev().find(|s| x >= s.x && y >= s.y && x < s.x + s.w && y < s.y + s.h).map(|s| s.id)
    }

    // ---- the document

    /// a document from its text (see the module comment) -> Err: the line that is wrong
    pub fn load(name: &str, text: &str) -> Result<Board, String> {
        let mut b = Board::new();
        b.name = String::from(name);
        let mut lines = text.lines();
        match lines.next() {
            Some(h) if h.trim() == "idedemo-board 1" => {}
            _ => return Err(tr("Das ist kein Dokument dieser App")),
        }
        let mut n = 1;
        while let Some(line) = lines.next() {
            n += 1;
            let at = n;
            let bad = move || format!("{} {}", tr("Fehler in Zeile"), at);
            let mut w = line.splitn(8, ' ');
            match w.next() {
                Some("shape") => {
                    let kind = w.next().ok_or_else(bad)?;
                    let mut f = || w.next().and_then(|x| x.parse::<i64>().ok()).map(script::num::from_i64).ok_or_else(bad);
                    let (x, y, ww, h) = (f()?, f()?, f()?, f()?);
                    let color = w.next().and_then(parse_color).ok_or_else(bad)?;
                    let text = w.next().unwrap_or("");
                    let id = b.add(kind, x, y, ww, h, text);
                    if let Some(s) = b.shapes.iter_mut().find(|s| s.id == id) {
                        s.color = color;
                    }
                }
                Some("script") => {
                    let sname = w.next().ok_or_else(bad)?;
                    let count = w.next().and_then(|x| x.parse::<usize>().ok()).ok_or_else(bad)?;
                    let mut body = String::new();
                    for _ in 0..count {
                        let l = lines.next().ok_or_else(bad)?;
                        n += 1;
                        body.push_str(l);
                        body.push('\n');
                    }
                    b.scripts.push(Script::new(sname, &body));
                }
                Some("") | None => {}
                Some(_) => return Err(bad()),
            }
        }
        b.events.clear();
        Ok(b)
    }

    /// the document's text
    pub fn save(&self) -> String {
        let mut s = String::from("idedemo-board 1\n");
        for x in &self.shapes {
            let text: String = x.text.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
            let r = |v: f64| num_text(script::num::trunc(v));
            s.push_str(&format!("shape {} {} {} {} {} #{:06x} {}\n", x.kind, r(x.x), r(x.y), r(x.w), r(x.h), x.color, text));
        }
        for sc in &self.scripts {
            let lines: Vec<&str> = sc.text.lines().collect();
            s.push_str(&format!("script {} {}\n", sc.name, lines.len()));
            for l in lines {
                s.push_str(l);
                s.push('\n');
            }
        }
        s
    }

    // ---- for the scripts

    fn shape_arg(&self, cx: &Cx, v: Value) -> Option<u64> {
        cx.object(v).filter(|o| o.ty == "shape").map(|o| o.id).filter(|id| self.shape(*id).is_some())
    }

    fn gone(cx: &mut Cx, id: u64) -> Fail {
        cx.error(&format!("{} {}", tr("Diese Form gibt es nicht mehr:"), id))
    }

    fn str_arg<'a>(cx: &'a Cx, args: &[Value], i: usize, name: &str) -> Result<&'a str, String> {
        args.get(i).and_then(|v| cx.str(*v)).ok_or_else(|| format!("{}: {}", name, tr("ein Text fehlt")))
    }
}

impl Host for Board {
    fn call(&mut self, cx: &mut Cx, name: &str, args: &[Value]) -> Result<Value, Fail> {
        match name {
            "files.temp" => {
                let t = plat::temp_dir().unwrap_or_default().replace('\\', "/");
                cx.new_str(&t)
            }
            "files.read" => {
                let p = match Board::str_arg(cx, args, 0, name) {
                    Ok(p) => String::from(p),
                    Err(m) => return Err(cx.error(&m)),
                };
                match plat::read_file(&p) {
                    Some(b) => cx.new_str(&String::from_utf8_lossy(&b)),
                    None => Err(cx.error(&format!("{} {}", tr("Die Datei lässt sich nicht lesen (sie fehlt, oder das Skript darf es nicht):"), p))),
                }
            }
            "files.write" => {
                let (p, text) = match (Board::str_arg(cx, args, 0, name), Board::str_arg(cx, args, 1, name)) {
                    (Ok(p), Ok(t)) => (String::from(p), String::from(t)),
                    (Err(m), _) | (_, Err(m)) => return Err(cx.error(&m)),
                };
                cx.charge(text.len() as u64 / 64);
                if plat::write_file(&p, text.as_bytes()) {
                    Ok(Value::Nil)
                } else {
                    Err(cx.error(&format!("{} {}", tr("Die Datei lässt sich nicht schreiben (das Skript darf es nicht):"), p)))
                }
            }
            "files.mkdir" => {
                let p = match Board::str_arg(cx, args, 0, name) {
                    Ok(p) => String::from(p),
                    Err(m) => return Err(cx.error(&m)),
                };
                Ok(Value::Bool(plat::mkdir(&p)))
            }
            "files.remove" => {
                let p = match Board::str_arg(cx, args, 0, name) {
                    Ok(p) => String::from(p),
                    Err(m) => return Err(cx.error(&m)),
                };
                Ok(Value::Bool(plat::delete(&p)))
            }
            _ => Err(Fail::Unknown),
        }
    }

    fn get(&mut self, cx: &mut Cx, obj: Object, name: &str) -> Result<Value, Fail> {
        match obj.ty {
            "board" => match name {
                "shapes" => {
                    let ids: Vec<u64> = self.shapes.iter().map(|s| s.id).collect();
                    let mut items = Vec::with_capacity(ids.len());
                    for id in ids {
                        items.push(cx.new_object("shape", id)?);
                    }
                    cx.charge(items.len() as u64);
                    cx.new_list(items)
                }
                "selection" => match self.selected {
                    Some(id) => cx.new_object("shape", id),
                    None => Ok(Value::Nil),
                },
                "count" => Ok(Value::Int(self.shapes.len() as i64)),
                _ => Err(Fail::Unknown),
            },
            "shape" => {
                let Some(s) = self.shape(obj.id) else { return Err(Board::gone(cx, obj.id)) };
                match name {
                    "id" => Ok(Value::Int(s.id as i64)),
                    "kind" => {
                        let k = s.kind.clone();
                        cx.new_str(&k)
                    }
                    "x" => Ok(Value::Float(s.x)),
                    "y" => Ok(Value::Float(s.y)),
                    "w" => Ok(Value::Float(s.w)),
                    "h" => Ok(Value::Float(s.h)),
                    "text" => {
                        let t = s.text.clone();
                        cx.new_str(&t)
                    }
                    "color" => {
                        let c = format!("#{:06x}", s.color);
                        cx.new_str(&c)
                    }
                    _ => Err(Fail::Unknown),
                }
            }
            _ => Err(Fail::Unknown),
        }
    }

    fn set(&mut self, cx: &mut Cx, obj: Object, name: &str, value: Value) -> Result<(), Fail> {
        if obj.ty != "shape" {
            return match name {
                "shapes" | "selection" | "count" => Err(cx.error(&format!("board.{} {}", name, tr("ist nur lesbar")))),
                _ => Err(Fail::Unknown),
            };
        }
        if self.shape(obj.id).is_none() {
            return Err(Board::gone(cx, obj.id));
        }
        self.last_origin = cx.origin();
        match name {
            "x" | "y" | "w" | "h" => {
                let Some(v) = num(value) else { return Err(cx.error(&format!("shape.{}: {}", name, tr("eine Zahl erwartet")))) };
                let s = self.shape_mut(obj.id).expect("shape");
                match name {
                    "x" => s.x = v,
                    "y" => s.y = v,
                    "w" => s.w = v,
                    _ => s.h = v,
                }
                Ok(())
            }
            "text" => {
                let Some(t) = cx.str(value).map(String::from) else { return Err(cx.error(&format!("shape.text: {}", tr("ein Text erwartet")))) };
                self.shape_mut(obj.id).expect("shape").text = t;
                Ok(())
            }
            "color" => {
                let Some(c) = cx.str(value).and_then(parse_color) else { return Err(cx.error(&format!("shape.color: {}", tr("eine Farbe wie \"#4a90d9\" erwartet")))) };
                self.shape_mut(obj.id).expect("shape").color = c;
                Ok(())
            }
            "id" | "kind" => Err(cx.error(&format!("shape.{} {}", name, tr("ist nur lesbar")))),
            _ => Err(Fail::Unknown),
        }
    }

    fn method(&mut self, cx: &mut Cx, obj: Object, name: &str, args: &[Value]) -> Result<Value, Fail> {
        let a = |i: usize| args.get(i).copied().unwrap_or(Value::Nil);
        match (obj.ty, name) {
            ("board", "add") => {
                let kind = cx.str(a(0)).map(String::from).unwrap_or_default();
                if kind != "rect" && kind != "ellipse" {
                    return Err(cx.error(&format!("board.add: {}", tr("kind ist \"rect\" oder \"ellipse\""))));
                }
                let (Some(x), Some(y)) = (num(a(1)), num(a(2))) else { return Err(cx.error(&format!("board.add: {}", tr("x und y sind Zahlen")))) };
                let w = num(a(3)).unwrap_or(script::num::from_i64(80));
                let h = num(a(4)).unwrap_or(script::num::from_i64(50));
                let text = cx.str(a(5)).map(String::from).unwrap_or_default();
                self.last_origin = cx.origin();
                let id = self.add(&kind, x, y, w, h, &text);
                cx.new_object("shape", id)
            }
            ("board", "remove") | ("shape", "remove") => {
                let id = if obj.ty == "shape" { Some(obj.id) } else { self.shape_arg(cx, a(0)) };
                self.last_origin = cx.origin();
                Ok(Value::Bool(id.is_some_and(|i| self.remove(i))))
            }
            ("board", "select") => {
                let id = if a(0) == Value::Nil {
                    None
                } else {
                    match self.shape_arg(cx, a(0)) {
                        Some(i) => Some(i),
                        None => return Err(cx.error(&format!("board.select: {}", tr("eine Form oder nil erwartet")))),
                    }
                };
                self.last_origin = cx.origin();
                self.select(id);
                Ok(Value::Nil)
            }
            ("shape", "select") => {
                if self.shape(obj.id).is_none() {
                    return Err(Board::gone(cx, obj.id));
                }
                self.last_origin = cx.origin();
                self.select(Some(obj.id));
                Ok(Value::Nil)
            }
            ("shape", "move") => {
                let (Some(dx), Some(dy)) = (num(a(0)), num(a(1))) else { return Err(cx.error(&format!("shape.move: {}", tr("dx und dy sind Zahlen")))) };
                let Some(s) = self.shape_mut(obj.id) else { return Err(Board::gone(cx, obj.id)) };
                s.x = script::num::add(s.x, dx);
                s.y = script::num::add(s.y, dy);
                self.last_origin = cx.origin();
                Ok(obj.value)
            }
            ("board", "find") => {
                let t = cx.str(a(0)).map(String::from).unwrap_or_default();
                cx.charge(self.shapes.len() as u64);
                match self.shapes.iter().find(|s| s.text == t).map(|s| s.id) {
                    Some(id) => cx.new_object("shape", id),
                    None => Ok(Value::Nil),
                }
            }
            ("board", "clear") => {
                self.last_origin = cx.origin();
                self.shapes.clear();
                self.version = self.version.wrapping_add(1);
                if self.selected.is_some() {
                    self.select(None);
                }
                Ok(Value::Nil)
            }
            _ => Err(Fail::Unknown),
        }
    }

    fn listen(&mut self, _: &mut Cx, obj: Object, event: &str, _: bool) -> Result<(), Fail> {
        if obj.ty == "board" && event == "selection_changed" { Ok(()) } else { Err(Fail::Unknown) }
    }

    fn to_str(&self, _: &Vm, obj: Object) -> Option<String> {
        match obj.ty {
            "board" => Some(format!("board({})", self.shapes.len())),
            "shape" => Some(match self.shape(obj.id) {
                Some(s) => format!("{}({}, \"{}\")", s.kind, s.id, s.text),
                None => format!("shape({}, {})", obj.id, tr("weg")),
            }),
            _ => None,
        }
    }
}

/// a short line per shape for the list beside the board
pub fn shape_line(s: &Shape) -> String {
    format!("{} {} „{}“ ({}, {})", s.id, s.kind, s.text, num_text(script::num::trunc(s.x)), num_text(script::num::trunc(s.y)))
}
