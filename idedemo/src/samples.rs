// samples -- the demo's scripts: the user's script at the first start, the scripts the commands
// put into the editor (tests and the menu "Beispiele"), the document with a script of its own

/// the user's script at the first start (when the scripts folder has no main.jfs)
pub const FIRST: &str = r##"// Dein Skript: Ausführen (F5) führt es aus, die Konsole unten nimmt einzelne Zeilen.
board.clear()
let a = board.add("rect", 40, 40, 140, 60, "Hallo")
let b = board.add("ellipse", 220, 120, 110, 110, "Welt")
b.color = "#d94a4a"
print("Formen: ${board.count}")
board.on("selection_changed", fn(s) {
    let name = s == nil ? "nichts" : s.text
    print("Auswahl: ${name}")
})
"##;

/// the scripts of `cmd 800 + n` (and the menu "Beispiele"): (name, text)
pub const SAMPLES: [(&str, &str); 7] = [
    ("Erste Schritte", FIRST),
    (
        "Endlosschleife",
        r##"// läuft, bis der Brennstoff des Aufrufs aufgebraucht ist: die App bleibt bedienbar
print("los")
let n = 0
while true {
    n += 1
}
"##,
    ),
    (
        "Lange Rechnung",
        r##"// rechnet über mehrere Bilder: höchstens das Budget eines Bildes je Bild
let sum = 0
for i in 0..200000 {
    sum += i
}
print("fertig: ${sum}")
"##,
    ),
    (
        "Dateien",
        r##"// schreibt in drei Ordner: erlaubt, mit Frage, nicht erlaubt (PERMISSIONS der App)
let t = files.temp()
fn try_write(dir) {
    try {
        files.mkdir("${t}/${dir}")
        files.write("${t}/${dir}/user.txt", "vom Anwender")
        print("${dir}: geschrieben")
    } catch e {
        print("${dir}: verweigert")
    }
}
try_write("idedemo-ok")
try_write("idedemo-ask")
try_write("idedemo-no")
"##,
    ),
    (
        "Zeitgeber und await",
        r##"// Zeitgeber und await: die Zeit ist die der App
let a = board.add("rect", 20, 20, 80, 40, "tick")
let n = 0
let id = nil
id = timer.every(100, fn() {
    n += 1
    a.text = "tick ${n}"
    if n == 3 {
        timer.cancel(id)
        print("drei Ticks")
    }
})
print("warte")
await timer.sleep(250)
print("250 ms später")
"##,
    ),
    (
        "Ereignisse",
        r##"// jede Änderung der Auswahl ist ein Aufruf des Handlers
board.clear()
let r = board.add("rect", 30, 30, 100, 50, "eins")
board.add("rect", 30, 100, 100, 50, "zwei")
let count = 0
board.on("selection_changed", fn(s) {
    count += 1
    let name = s == nil ? "nichts" : s.text
    print("Auswahl ${count}: ${name}")
})
r.select()
"##,
    ),
    (
        "Werkzeuge",
        r##"// Funktionen ohne Parameter führt das Fenster „Skripte“ aus, es hängt sie auch an
// Schaltflächen und Tastenkürzel
print("Werkzeuge geladen")
let n = 0
fn hallo() {
    n += 1
    print("Hallo ${n}")
}
fn zaehlen() {
    print("Formen gezählt: ${board.count}")
}
fn mit_parameter(x) {
    print(x)
}
"##,
    ),
];

/// the document of `cmd 810`: two shapes and a script of its own that wants to write a file
pub const DOCUMENT: &str = "idedemo-board 1
shape rect 40 40 140 60 #4a90d9 Dokument
shape ellipse 220 120 110 110 #d94a4a Kreis
script start.jfs 13
// das Skript des Dokuments: es läuft erst, wenn du es erlaubst, und darf nur das Dokument
print(\"Dokument-Skript: ${board.count} Formen\")
board.on(\"selection_changed\", fn(s) {
    let name = s == nil ? \"nichts\" : s.text
    print(\"Auswahl im Dokument: ${name}\")
})
fn save_note() {
    let p = files.temp() + \"/idedemo-ok/doc.txt\"
    files.write(p, \"vom Dokument\")
    print(\"geschrieben: doc.txt\")
}
save_note()

";
