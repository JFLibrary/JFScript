// ask -- the questions about refused accesses of a document's scripts (rights.rs, Runner::
// questions): a bar with what the scripts want, what allowing it grants and how long, and two
// answers
//
//   bar(ui, id, runner) -> bool    the oldest open question as an info bar (ids id .. id + 8; the
//                                  bar's own close button is id + 1), under it what allowing grants
//                                  (rights::grants: "exactly the file C:/x.txt (read and write)",
//                                  "every address with https: -- not only this one") and that it
//                                  holds until the document is closed:
//                                  "Erlauben, solange das Dokument offen ist" adds the one rule to
//                                  the set's frame until the set goes, "Ablehnen" (or the bar's
//                                  close button) keeps it out as long; true when a question was
//                                  shown
//   what(kind) -> text             "eine Datei schreiben" for fs.write ..
//
// The user's own scripts never come here: their accesses are decided by the app's manifest and
// asked by JFLib's own dialog (plat::policy, an ask line), as the app's own are (G5.1).  A
// refusal no rule of plat allows on its own (rights::rule_for is None: a path with a blank or a
// pattern character, a name to resolve ..) is no question either: the console says why
// (rights::why_not).

use ui::*;

use crate::rights;
use crate::runner::Runner;

/// what an access of a kind does, for the question
pub fn what(kind: &str) -> &'static str {
    match kind {
        "fs.read" => t!("eine Datei lesen"),
        "fs.write" => t!("eine Datei schreiben"),
        "url" => t!("eine Adresse öffnen"),
        "process" => t!("ein Programm starten"),
        "net.connect" => t!("eine Verbindung aufbauen"),
        "net.listen" => t!("auf Verbindungen warten"),
        "print" => t!("drucken"),
        "secrets" => t!("Passwörter lesen"),
        "plugins" => t!("eine Bibliothek laden"),
        "autostart" => t!("mit der Anmeldung starten"),
        "audio.output" => t!("Töne ausgeben"),
        "input.global" => t!("ein globales Tastenkürzel belegen"),
        "screen.capture" => t!("den Bildschirm aufnehmen"),
        "location" => t!("den Standort lesen"),
        "sensors" => t!("die Bewegungssensoren lesen"),
        "fs.user" => t!("eine Datei lesen, die du der App gegeben hast"),
        _ => t!("etwas außerhalb des Dokuments tun"),
    }
}

/// the oldest open question (see the module comment)
pub fn bar(ui: &mut Ui, id: u32, runner: &mut Runner) -> bool {
    let Some(q) = runner.questions().first().cloned() else { return false };
    let msg = if q.target.is_empty() { tf!("Ein Skript von „{}“ möchte {}.", q.set_name, what(q.kind)) } else { tf!("Ein Skript von „{}“ möchte {}: {}", q.set_name, what(q.kind), q.target) };
    let scope = tf!("Erlauben gilt für {} – bis „{}“ geschlossen wird.", rights::grants(&q.rule), q.set_name);
    ui.box_begin(id + 8, BOX_V, 4);
    let closed = ui.infobar(id, IB_WARNING, t!("Ein Skript möchte mehr, als es darf"), &msg) & EV_ACT != 0;
    ui.next_size(-1, 0);
    ui.text(TS_BODY | TX_WRAP, &scope);
    ui.box_begin(0, BOX_H, 8);
    let allow = ui.button(id + 5, t!("Erlauben, solange das Dokument offen ist")) & EV_ACT != 0;
    let refuse = ui.button(id + 6, t!("Ablehnen")) & EV_ACT != 0;
    ui.box_end();
    ui.box_end();
    if allow || refuse || closed {
        runner.answer(q.id, allow);
        ui.repass();
    }
    true
}
