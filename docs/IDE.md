# jfscript-ide: JFScript's tools in an app

Stage S4 of [RICHTUNG.md](RICHTUNG.md) (G5.1, G5.2, G5.5, G8.1): the crate `jfscript-ide` in
[`ide/`](../ide/lib.rs) (code says `ide::`) runs an app's scripts -- the user's own and those that
came in a document -- each set in a frame of rights of its own, with fuel per call and a fuel
budget per UI frame, and gives the app a console and an editor with JFScript's language services.
It is built only from JFLib's general widgets (`ui.code_editor` with its `CodeAssist` interface,
`ui.terminal`, buttons, info bars) and takes JFLib 0.2.1 from crates.io like the rest of this
workspace; JFLib has nothing of it (G8.1). The app that shows it is [`idedemo/`](../idedemo/src/main.rs),
a drawing board whose shapes scripts automate, as JFLib's `apps/editortest` shows the editor.

Wave 1 (this) is the foundation: the runner, the rights, the console, the editor, the texts, the
demo, and the seams for wave 2 -- (a) the debugger view and the object catalogue, (b) the window
"Skripte" and the trust bar ([below](#wave-2-where-it-plugs-in)). JFDiagrammer takes the crate in S6.

## In an app

```rust
use ide::{Arg, Config, Ide, Script};

// the app's object model: a script::Host (cx.origin() names the set) and its description
let cfg = Config {
    id: 0x0010_0000,                 // the Ide takes ide::IDS widget ids from here
    timer: 0x4A53_0001,              // the ui timer its runner ticks with
    budget: ide::Budget::default(),  // 10 000 000 fuel per call, 400 000 per frame
    manifest: Some(String::from(include_str!("../PERMISSIONS"))),   // None: the app has none
    user_dir: String::from("…/scripts"),                           // the user's scripts folder
};
let mut ide = Ide::new(board::api(), cfg, Script::new("main.jfs", &text));
ide.runner.set_global("board", Arg::Object("board", 0));          // every set's VM gets it

// App::frame
ide.frame_begin(ui);                 // the UI language, the runner's timer
ide.questions_bar(ui);               // a document's script asks for more (rights)
ide.bars(ui);                        // the panels' bars (wave 2: the trust bar)
ide.toolbar(ui);                     // Ausführen, Stopp, the state, the last frame's fuel
ide.editor_pane(ui);  ide.console_pane(ui);  ide.panels_pane(ui);   // or ide.view(ui, &mut split)

// App::command
if ide.command(ui, id, arg, &mut self.board) { /* a tick ran */ }

// the app's events, documents
ide.emit("board", 0, "selection_changed", &[Arg::Object("shape", 7)]);
let set = ide.open_document(doc_id, "Zeichnung.board", scripts);   // off until allowed (G5.2)
ide.close_document(doc_id);
```

The app's host is its own `script::Host` (properties, methods, events: [HOST.md](HOST.md)). Every
call it gets carries the set it runs for (`cx.origin()`, [HOST.md "Whose call"](HOST.md#whose-call-the-origin-s4)):
the demo shows "Zuletzt geändert von" with it. Events the app's model raises go through
`Ide::emit` (each listener of each set an invocation); a host that wants async work makes
promises (`cx.promise()`, settled later through `ide.runner.vm_mut(set)` -- the next tick wakes
what waited).

## Architecture

```text
  App::command(UIC_TIMER) ──> Ide::command ──> Runner::tick(now, &mut app_host)
                                                 │  due timers -> queued invocations, sleeps resolved
                                                 │  round robin over the sets with work, each an
                                                 │  equal share of Budget::frame_fuel
                                                 ▼
                     ScriptSet (one per set: the user's, one per document)
                       vm: script::Vm, origin = SetId          queue: main, scripts, calls,
                       frame: rights::Frame                    timers, events, console lines
                                                 │
            Frame::run(|| vm.run(&mut SetHost { app_host, timers, loader }, share))
            = plat::policy::on_behalf(&rights, ..)     timer.* and import here, the rest to
                                                 │       the app's host (cx.origin() = SetId)
                                                 ▼
             Status: Yielded (on next tick) | Done (ended, or waits in await) | Error | Paused
             output, warnings, errors ──> Runner::take_lines ──> Console (and the editor)
             plat's refusals of the frame ──> Question (a document's) ──> ask::bar
```

| Module | What it is |
| --- | --- |
| [`runner.rs`](../ide/runner.rs) | `Runner`, `ScriptSet`: sets, invocations, the frame budget, events, timers, await, console lines, questions; `scripts_hash` |
| [`host.rs`](../ide/host.rs) | `SetHost`: timer.after / every / cancel / sleep, `Loader` for import, everything else to the app's host; `library(api)` adds `timer` to the description |
| [`rights.rs`](../ide/rights.rs) | `Frame`: the frame of rights of a set (`on_behalf`), `user_manifest`, `rule_for`, `Question` |
| [`console.rs`](../ide/console.rs) | `Console`: the terminal widget with the scripts' output and the input line (REPL) |
| [`editor.rs`](../ide/editor.rs) | `Editor`: the code editor with JFScript's services and the app's description |
| [`ask.rs`](../ide/ask.rs) | the bar of a document's questions |
| [`texts.rs`](../ide/texts.rs) | `t!` / `tf!` over [`locales/ide.tsv`](../ide/locales/ide.tsv) (de, en), `sync()` with the UI language |
| [`lib.rs`](../ide/lib.rs) | `Ide` (the parts together, the ui timer, the documents), `Config`, `Panel` (wave 2) |

## The runner (G5.5)

* **One VM per script set.** A set is the user's scripts, or the scripts of one document. The
  first script is the program (`script::compile_api` with the app's description plus `timer`), the
  others follow as further scripts (`Vm::add_script`); a set whose program does not compile has no
  VM, its errors are in `ScriptSet::errors` and the console. The VM is tagged with the set's id
  (`Vm::set_origin`).
* **Invocations** of a set run one after the other: the main code, the further scripts, `call(set,
  name, args)` (a button, a shortcut), the listeners of `emit`, timers, console lines. Each has
  `Limits::fuel` of its own (the default 10 000 000; per stretch between two awaits, the VM's rule)
  and the VM's other limits. One that is too long ends with `ErrorKind::Fuel`; the console says
  "das Skript rechnete zu lange und wurde beendet – die App läuft weiter" with the VM's message,
  and the next invocation runs.
* **The frame budget**: a tick runs the sets with work round robin, each an equal share of
  `Budget::frame_fuel` (400 000, about 2.5 ms in a release build), until it is used; what is left
  waits for the next tick, and a share one set does not use goes to the others. A slice counts at
  least `Budget::slice_min` (1 000), so a flood of tiny invocations cannot hang a frame either.
  `Runner::last_tick()` says what a tick did (the tool bar shows "Bild N: x von 400000
  Brennstoff"). Splitting never changes what a script computes or its total fuel (checked:
  `idedemo --check`, group runner).
* **Ticks**: the Ide arms the ui timer `Config::timer` -- one frame (16 ms) after a tick while
  work is left, at once when work comes between ticks, else for the next script timer -- and runs
  a tick in `App::command(UIC_TIMER)`. The clock is `ui.now()` (virtual in headless runs, so a
  test script runs the same every time).
* **await**: an invocation that waits lets the next one run (`Done(p)` with `vm.is_waiting(p)`);
  when its promise settles (`timer.sleep`, the app's `vm.resolve`), it goes on before the queued
  ones, as JavaScript's microtasks do.
* **Events**: `emit(ty, id, event, args)` queues every listener of every set that is on and holds
  the object (`Vm::find_object`, `Vm::listeners`), each an invocation through `call_value` (not
  `Vm::emit`, which runs to the end and steps over a debugger's pauses). Bubbling is the app's.
  A listener of the user's scripts and one of a document's on the same shape are two listeners in
  two VMs, each in its own frame.
* **Timers**: `timer.after(ms, f)`, `timer.every(ms, f)` (at least 10 ms), `timer.cancel(id)`,
  `await timer.sleep(ms)`; at most 1000 per set. They fire in a tick when due and run as
  invocations.
* **States** (`SetState`): Off, Broken, Idle, Running, Waiting, Paused. `stop(set)` ends the
  pending invocation, the queue, the timers and the waiting invocations and turns the set off
  (no events, no timers) until `enable` or `replace`; the user's set still takes console lines.
  `Status::Paused` (a breakpoint) holds the set until `resume`; the other sets go on.

## Rights (G5.1, G5.2)

Every slice of a set runs inside `plat::policy::on_behalf` with the set's `PluginRights`
([`rights.rs`](../ide/rights.rs)). What plat::policy 0.2.1 does inside a scope (`policy.rs`,
`decide()`): every scope of the thread is checked first, then the app's rules. A scope that lacks
the right **refuses at once and never asks** -- a plugin's manifest cannot have ask lines ("a
plugin cannot ask; the app's manifest asks") -- and records a `Denial` named by the scope
(`PERMDENY … (plugin NAME)` on stderr). Only when every scope allows it does the app's manifest
decide: a plain rule allows, an `ask` line asks with JFLib's dialog (`Question::plugin` names the
scope; on the UI thread the access is refused while the question is open and may be tried again),
no rule refuses. Without an app manifest whatever passes the scopes is allowed; a scope still
restricts. The design follows from that:

* **The user's scripts** (`Frame::user`): a frame with every rule of the app's PERMISSIONS, its
  ask lines turned into plain rules (`user_manifest`), plus the app's own folders and the font and
  exe folders that plat gives the app without a line. So they may what the app may, and what the
  app asks for, JFLib asks for, naming the frame ("Skripte des Anwenders #1") -- the way the app
  asks today. Narrower than the app only where plat treats scopes differently: documents the
  system hands over one at a time (Flatpak's documents portal, the browser's `/handles/`) count
  only outside scopes, and the app's implicit read folders other than fonts and the exe's
  (dictionaries, fontconfig's files) are left out. An app without PERMISSIONS: no scope at all.
* **A document's scripts** (`Frame::document`): a frame without any right. What they reach is
  their own document through the app's object model (the host decides that with `cx.origin()`).
  Since plat refuses in a scope without asking, the runner asks instead: after each slice it takes
  plat's refusals of that frame (`Frame::run` gives them, matched by the frame's unique name in
  `plat::policy::denials()`) and turns each into a `Question` ("Ein Skript von „Zeichnung.board“
  möchte eine Datei schreiben: …"). Under it the bar says what allowing grants and how long
  ("Erlauben gilt für genau die Datei C:/…/doc.txt (lesen und schreiben) – bis
  „Zeichnung.board“ geschlossen wird."); "Erlauben, solange das Dokument offen ist" adds that
  one rule (`rule_for`) to the frame until the set goes (the document is closed or opened anew),
  "Ablehnen" keeps it out as long and it is not asked again. The script got a refusal the first
  time and tries again (as with plat's own Pending). The app's bound still holds above it: plat
  checks the app's rules after the scope, and an ask line of the app asks once more.
* **The host's own work** for the object model runs inside the slice too, so the frame applies to
  it; a host does file work of its own (an autosave, its document's file) outside the slice, or
  after it.

**A question never grants more than it shows** (`rights::rule_for`, `grants`, `why_not`). plat's
rules are lines of a manifest without an escape: blanks split a line into patterns, `#` and `"`
start a comment or a reason, `*` matches any run and `?` one character inside a segment (`**`
crosses folders), `$NAME` is a variable. So:

| A refused access | The rule | What the bar says allowing grants |
| --- | --- | --- |
| a file (`fs.read`, `fs.write`), a program or a library by its path | the normalised path, exactly | "genau die Datei … (lesen)" / "(lesen und schreiben)": `fs.write` reads too |
| the same with a blank, `#`, `"`, `*`, `?`, `$` or a control character | none: plat's pattern would match more (wave 1 turned them into `?`) | -- the console says why ("Zugriff verweigert: … – lässt sich nicht einzeln erlauben: der Pfad enthält ein Zeichen, das in den Regeln mehr als sich selbst bedeutet") |
| a program by its name | `process NAME` (none with those characters) | "jedes Programm namens …, wo das System es findet" |
| a URL | `url SCHEME`: plat 0.2.1 has rules per scheme only (`policy.rs` around line 1746) | "jede Adresse mit https:, nicht nur diese" |
| a connection or a listener to an address and a port (`10.0.0.2:80`, `[::1]:8080`) | exactly that address and port | "Verbindungen zu genau …" |
| a name to resolve (`net.connect example.org`, no port) | none: a name rule would also open port 53 to every address (plat's DNS rule) | -- the console says why |
| print, secrets, fs.user, input.global, autostart, audio, screen, location, sensors | the right without a target (plat has none narrower) | all of it: "alle Passwörter und Schlüssel der App im System, nicht nur diesen", "alle Dateien, die du der App gegeben hast, nicht nur diese" .. |
| anything in the app's own folders (config, data, cache, logs: its settings, the trust store and the bindings of the window "Skripte") or the user's scripts folder (`rights::protect`) | none: a document's script could change what runs with more rights later | -- "lässt sich nicht erlauben: der Ordner gehört der App …" |

The button was "Einmal erlauben" in wave 1, but the rule holds until the set goes, not once; it
says that now, and the line above it says how long. The price of exact rules: a path with a blank
(a Windows user folder such as "C:/Users/Max Mustermann/…") gets no rule at all; plat 0.2.1 would
need an escape or a quoted pattern, or rights made from exact paths, for it. Left as it is: plat
compares paths without case on Windows with Unicode's lower case, NTFS with its own table (a
handful of letters differ); the checks are lexical (a symbolic link inside an allowed path
reaches its target).

The checks: `idedemo --check` (group rights; group questions for the fixes: every special
character, the exact rule against plat's own matcher, the URL and net forms, the protected
folders, the runner's note, the label) and [`tests/rights.uis`](../idedemo/tests/rights.uis)
(the user's script in three folders: allowed, asked -- refused, then allowed --, refused; a
document's script refused, asked, allowed while open, then a new set refused and not asked
again).

## The window Skripte and the trust bar

Wave 2 (b), G5.2 and G8.2: [`scripts.rs`](../ide/scripts.rs) (`ScriptsPanel`, the window as a tab
of `panels_pane`) and [`trust.rs`](../ide/trust.rs) (`TrustBar`, `TrustStore`). `standard_panels`
registers one `ScriptsPanel`; it carries a `TrustBar` and hands it the `bar` and
`document_opened` hooks (`TrustBar` is a `Panel` of its own too, for an app that wants the bar
without the window: its tab lists the trusted documents).

**The trust bar.** A document's scripts are off when it opens (`Ide::open_document`). In
`document_opened` the bar reads the trust store again and looks up `ScriptSet::hash()` (SHA-256
of the scripts' names and texts in order):

* trusted: `runner.enable(set, true)` at once, no bar; the console says „Zeichnung.board“ ist
  vertraut: seine Skripte laufen;
* else the bar shows (`Ide::bars`, above the document): "Dieses Dokument enthält Skripte", "Die
  Skripte von „Zeichnung.board“ sind aus." (or "… haben sich geändert, seit du dem Dokument
  vertraut hast" when a document of that name was trusted with other scripts), "Auch
  eingeschaltet dürfen sie nur mit dem Dokument arbeiten; für alles andere fragen sie.", and
  * **Einmal ausführen**: on for this opening;
  * **Diesem Dokument vertrauen**: the hash into the store, then on; the next opening runs them
    without the bar;
  * its close button: they stay off.

A changed script (or a renamed one) is another hash: the bar asks again. The same scripts in
another document are trusted too (the hash counts, not the name). Trusted or not, they run in the
narrowest frame ([Rights](#rights-g51-g52)): their document through the object model, anything
else a question. There are no trusted folders. Several documents waiting: one bar after the
other, the oldest first; one turned on elsewhere (the window's switch, the demo's `cmd 811`) is no
longer asked.

**The window "Skripte".** One list of the scripts with their state: the user's (every `.jfs` of
`Config::user_dir`, read again at most once a second while the window is drawn, and the
editor's script when it is no file yet): "main.jfs – bereit", "tools.jfs – nicht geladen" (not the
user's set's program); every document's: "Zeichnung.board: start.jfs – aus". For the chosen
script:

* **Eingeschaltet**: `runner.enable(set, on)` of its set (the user's or the document's; off keeps
  the state, on goes on); **Skript ausführen** (the user's): the user's set anew from that script,
  as Ausführen does with the editor's (the editor's own script with the editor's text:
  `Ide::run_user`); **Neu starten** (a document's, while on): its set anew;
* a document's trust: "Vertraut: läuft beim Öffnen ohne Frage", "Nicht vertraut: die Leiste
  fragt", "Nicht vertraut: diesmal eingeschaltet", "Nicht vertraut: aus"; **Vertrauen entfernen**
  takes the hash out of the store (they run on this time; the next opening asks);
* its functions: the top-level `fn`s without parameters (`scripts::functions`, as VBA lists the
  Subs without arguments), "save_note()"; **Funktion ausführen**, **In der Symbolleiste** (a
  button after Ausführen and Stopp, through the `toolbar` hook) and a **Tastenkürzel** (Strg +
  Umschalt + 1 to 9, through the `keys` hook; a shortcut another function had moves here).

"Vertraute Dokumente (N)" opens the store's list ("Zeichnung.board – 3f2a…"); "Aus der Liste
nehmen" takes one out.

**Running a bound function** (a button, a shortcut, the window): a user's script's function runs
in the user's set; when the set holds another program, it is made anew from that script first
(its top-level code runs, then the call), and a set that is off is turned on (the user asked). A
document's function runs only while its set is on: off, its button is disabled and a shortcut
only says so. Turning a document's scripts on is the trust bar's or the window's switch, never a
binding's. The user's bindings are kept across restarts; a document's live as long as its set
(closing or opening the document anew drops them).

**Where the files are.** `trust::set_config_dir(dir)` (default `config://`, the app's settings
folder; the app writes there outside any frame; another folder is protected like the scripts
folder) holds both:

```text
ide-trust.txt                      ide-bindings.txt
jfscript-ide trust 1               jfscript-ide bindings 1
# comments, empty lines skipped    # comments, empty lines skipped
<64 hex digits>\t<name to show>    <script file>\t<function>\t<button|->\t<ctrl+shift+1|->
```

Both read strictly and safely: the first line must be the header (else nothing is read: nothing
trusted, nothing bound), a line that does not parse is skipped and `damaged()` says so (the window
shows a line), more than 1 MiB or more than 4096 trusted / 64 bound entries are not read, a BOM
and CR LF are fine. A trusted hash is 64 hex digits of either case; a document's name is only to
show (one line, at most 200 characters). A binding's script is a file of the scripts folder (no
`/`, `\`, control character, not `.` or `..`), its function a JFScript name, its shortcut Ctrl
and / or Alt with a letter or digit, or F1..F12 alone; a shortcut bound twice stays with the
first. Writing is `plat::write_file` (a sibling renamed over the file): the header, then what was
readable, so a damaged line is gone after the next save. A file that cannot be written leaves a
note in the console (the trust holds for this opening only).

The app's own folders are never offered to a document's script by a question (above), so a
document cannot trust itself or bind itself through these files. The user's scripts can write
them: they have the app's rights, `config://` included (G5.1).

**The demo.** `idedemo --ide-config DIR` moves the files; a test run (`--script`) without
`--scripts` / `--ide-config` keeps both folders in memory (`mem://scripts`, `mem://ide`), so a
test never reads or writes the real ones. `cmd 806` puts the sample "Werkzeuge" (functions
`hallo`, `zaehlen` and one with a parameter) into the editor, `cmd 816 1` saves the editor's
script as `tools.jfs` of the scripts folder, `cmd 810 1` opens the sample document with one line
of its script changed; `cmd 811` still turns a document's scripts on past the bar (rights.uis).

The checks: `idedemo --check`, groups trust (the store: hex, write, read, a foreign header, bad
lines, bytes that are no text, too big, saved again, remove; through `Ide::open_document`:
untrusted off, trusted on at once in its own frame, changed off, the hash not the name, no
scripts; trust and untrust), bindings (shortcuts, `functions`, the file and its damaged lines, a
restart reading it back, a document's binding never in the file and gone with its document, a
shortcut moving, running: a document's only while on, the user's set made from its script once,
on again after Stopp, a missing script; unbinding) and questions (Rights);
[`tests/trust.uis`](../idedemo/tests/trust.uis) (closed: off; once; trusted: no bar next time, its
write still asks; the window shows it; changed: the bar again; the window takes the trust back)
and [`tests/scripts.uis`](../idedemo/tests/scripts.uis) (the list with states, a function run,
on the tool bar, on Strg+Umschalt+1, off and on, the shortcut moving, a script run from the
window, a document's function on the tool bar, disabled while its scripts are off, gone with the
document).

## The console

The terminal widget (`ui.terminal`) with the scripts' output -- print, warnings in yellow, errors
in red, results bold, the runner's notes grey; another set's lines start with `[its name]` -- and
an input line in a set's context (`Console::set`, the user's set by default), as a REPL:

* an expression (`script::debug::check_expr`) runs as `let __konsoleN = (line)` and shows its value
  (`= 3`, strings quoted, host objects by `Host::to_str`, nil nothing); its errors name the line's
  own columns;
* anything else runs as it is, as a further script of the set (`Vm::add_script`): what it declares
  stays for the next lines and for the set's own scripts;
* each line is an invocation of the set with its fuel, in its frame, after what is queued; it may
  `await`. Tab completes with the language services and the app's description, Up / Down the
  history. A VM takes at most 255 scripts and modules, so after about 250 lines a set must run
  anew (`Ausführen`).

## The editor

`ui.code_editor_with` with JFScript's services through `CodeAssist` -- completion, hover and
signature help with `ls::Context::new(runner.api())`, so they know the app's object model and
`timer` -- the diagnostics of `ls::check` after each change, folding, F12 / Ctrl+click (definition),
Shift+Alt+F (`script::fmt`); a run-time error of the user's script is shown at its place until the
next change. `Editor::gutter` turns on the breakpoints' column for wave 2.

## Texts

jfscript-ide's own texts are German and English in [`ide/locales/ide.tsv`](../ide/locales/ide.tsv),
in the form of `script/locales/messages.tsv`; `t!` and `tf!` take the German text as the key.
`texts::sync()` follows the UI language (`ui::i18n::language_code()`) and sets JFScript's
messages with it (`script::set_language`); the Ide calls it every frame. The app's own texts and
the descriptions of its object model are the app's (the demo: its `locales/ui.tsv`, the
description through `Api::map_docs`, rebuilt with `Runner::set_api` when the language changes).
`idedemo --check` (group texts) checks both tables against their sources: every key a row with an
English cell and the same placeholders, every row a key.

## The demo app

`idedemo` ([`main.rs`](../idedemo/src/main.rs)): the board (a canvas, the list of its shapes, the
selection, who changed it last, the document), the tool bar with a choice of sample scripts, the
editor over the console. Its object model ([`board.rs`](../idedemo/src/board.rs)): `board` with
`shapes`, `selection`, `count`, `add`, `remove`, `select`, `find`, `clear` and the event
`selection_changed`; shapes with `x`, `y`, `w`, `h`, `text`, `color`, `remove`, `select`, `move`;
`files.temp / read / write / mkdir / remove` to show the rights. The user's script is `main.jfs`
of the scripts folder (`--scripts DIR`, else `data://scripts`); "Speichern" writes it there.

A document (`.board`) carries scripts:

```text
idedemo-board 1
shape rect 40 40 140 60 #4a90d9 Dokument
script start.jfs 13
(13 lines of the script)
```

They are off when it opens; wave 2's bar turns them on (until then `cmd 811`). The tests
([`idedemo/tests`](../idedemo/tests)), run by `cargo jflib test -p idedemo`, by CI and by
`tools/linux_test.py`: `checks.uis` (`idedemo --check`: runner, rights, texts, the document),
`budget.uis` (fuel per frame), `runaway.uis` (a runaway script ends with a message while the
window answers; Stopp), `console.uis`, `rights.uis`, `events.uis` (a listener, timers, await),
`texts_en.uis` (English, then German at run time).

## The public API

* `Ide`: `new`, `config`, `frame_begin`, `command`, `tick`, `flush`, `run_user`, `stop_user`,
  `open_document`, `close_document`, `document_set`, `emit`, `toolbar`, `questions_bar`, `bars`,
  `editor_pane`, `console_pane`, `panels_pane`, `view`, `add_panel`, `panel_count`, `state_text`;
  the fields `runner`, `editor`, `console`, `user`. `Config`, `Panel`, the id constants (`IDS`,
  `ID_EDITOR`, `ID_CONSOLE`, `ID_TOOLBAR`, `ID_ASK`, `ID_PANELS`, `ID_PANEL0`), `FRAME_MS`.
* `Runner`: `new`, `api`, `set_api`, `set_global`, `budget`, `set_budget`, `last_tick`, `now`,
  `add_set`, `replace`, `remove_set`, `sets`, `set`, `vm`, `vm_mut`, `state`, `paused`,
  `resume`, `enable`, `stop`, `call`, `emit`, `console_line`, `has_work`, `next_due`, `tick`,
  `take_lines`, `questions`, `answer`. `ScriptSet`: `id`, `kind`, `name`, `scripts`, `hash`,
  `errors`, `enabled`, `frame`, `vm`, `running`, `waiting`, `queued`, `timers`, `state`, the
  counters `done`, `failed`, `fuel`. `Budget`, `SetKind`, `Script`, `scripts_hash`, `Line`,
  `LineKind`, `Arg`, `Cause`, `SetState`, `TickStats`, the constants `CALL_FUEL`, `FRAME_FUEL`,
  `SLICE_MIN`, `QUEUE_MAX`, `LINES_MAX`.
* `rights`: `Frame` (`user`, `document`, `name`, `asks`, `restricted`, `rules`, `granted`,
  `decided`, `grant`, `refuse`, `run`), `Question`, `user_manifest`, `rule_for`.
* `host`: `library`, `Loader`, `EVERY_MIN`, `TIMERS_MAX`. `console::Console`, `editor::Editor`
  (with `Assist`), `ask::bar` / `what`, `texts::{sync, set_language, language, languages, rows,
  tr, fill, TABLE}`.

## Wave 2: where it plugs in

Two agents work in parallel; each touches files of its own and one marked place in each shared
file. In [`ide/lib.rs`](../ide/lib.rs), [`ide/locales/ide.tsv`](../ide/locales/ide.tsv) and
[`idedemo/src/checks.rs`](../idedemo/src/checks.rs) (`IDE_SOURCES`) there is a comment `---- wave
2 (a)` and one `---- wave 2 (b)` with an empty line after each: (a) writes only below its own,
(b) only below its own, so the two merge without a conflict. Everything a tool needs comes
through the `Panel` trait (lib.rs) and the `Ide` it gets:

| Hook | When | (a) uses it for | (b) uses it for |
| --- | --- | --- | --- |
| `title`, `view(ui, id, ide)` | a tab of `panels_pane` (ids from the panel's range) | the debugger: call stack, variables as a tree, watch; the catalogue's tree | the window "Skripte" (as a tab, or a `ui` window it opens) |
| `bar(ui, id, ide)` | `Ide::bars`, above the document | -- | the trust bar: "Dieses Dokument enthält Skripte", "Einmal ausführen", "Diesem Dokument vertrauen" |
| `toolbar(ui, id, ide)` | after Ausführen and Stopp | Fortsetzen, Anhalten, the step buttons | buttons bound to scripts |
| `keys(ui, ide)` | every frame | F9, F10, F11 / Shift+F11, Shift+F5 | shortcuts bound to scripts |
| `set_built(ide, set)` | a set got a new VM, before anything ran | put the breakpoints into it (`vm.set_breakpoint`) | -- |
| `document_opened(ide, set)` | `Ide::open_document` (the set is off) | -- | look up `ScriptSet::hash()` in the trust store; trusted: `runner.enable(set, true)` |
| `ticked(ide)` | after every tick | a new pause: show its line (`editor.doc.set_exec_line`, `ui.code_reveal`) | -- |

**(a) the debugger view and the object catalogue** -- new files `ide/debugger.rs`,
`ide/catalogue.rs`, `idedemo/tests/debugger*.uis`, `catalogue*.uis`. What it has: the VM's
debugger through `ide.runner.vm_mut(set)` (`set_breakpoint`, `step`, `request_pause`, `frames`,
`locals`, `upvalues`, `frame_globals`, `eval`, `repr`, `preview`, `children`; [`script/debug.rs`](../script/debug.rs)),
the runner's pause (`Runner::paused(set)`, a set in `SetState::Paused` stays until
`Runner::resume(set)`; set a step on the VM first), the editor's column (`ide.editor.gutter =
true`; clicks land in `ide.editor.breakpoint_clicks`, lines from 0; `ide.editor.doc.set_breakpoints`
/ `set_exec_line`; the editor's widget id is `config().id + ID_EDITOR` for `ui.code_reveal`). The
listeners already run through `call_value`, so breakpoints stop in handlers too. The catalogue:
`ide.runner.api().catalogue()` as a `ui.tree` (its texts follow `Runner::set_api`). F2 (rename,
`CodeEv::Rename`) needs a small flyout for the new name: (a) adds it in `editor.rs` (the editor's
event loop has the place) if it wants it.

**(b) the window "Skripte" and the trust bar** -- new files `ide/scripts.rs`, `ide/trust.rs`,
`idedemo/tests/scripts*.uis`, `trust*.uis`. What it has: the sets (`ide.runner.sets()`, each with
`kind`, `name`, `scripts`, `state`, `enabled`), the user's scripts folder (`ide.config().user_dir`;
read it with `plat::read_dir`), a document's set (`ide.document_set(doc)`), running
(`ide.run_user()`, `runner.call(set, name, &[])`), on and off (`runner.enable`, `runner.stop`),
the hash of a set's scripts (`ScriptSet::hash()`, SHA-256 of the names and texts: a changed
script asks again). "Einmal ausführen" is `runner.enable(set, true)` (what the demo's `cmd 811`
does now); "Diesem Dokument vertrauen" also stores the hash (a file in `config://`, read in
`document_opened`). Bindings to buttons and shortcuts live in (b)'s own state and show through
`toolbar` and `keys`.

Neither needs to change the demo's `main.rs`: it already calls `frame_begin`, `bars`,
`questions_bar`, `toolbar`, `panels_pane` (a column beside the editor once a panel exists) and
`command`. The registration is a line each in `standard_panels()` in lib.rs (below the wave's
own comment), plus the wave's `pub mod` lines (below its comment at the top). New texts go into
`ide/locales/ide.tsv` below the wave's comment; new sources into `IDE_SOURCES` of checks.rs, so
the texts check sees them.

## What would belong in lib/ui

Composed inside jfscript-ide for now (JFLib stays unchanged); general enough for JFLib's `lib/ui`:

* **An info bar with actions**: `ui.infobar` has only its close button; the questions' bar (and
  wave 2's trust bar) put a row of buttons under it. Something like `ui.infobar_actions(id,
  severity, title, msg, &["Einmal erlauben", "Ablehnen"]) -> Option<usize>`, the buttons in the
  bar, as Office's message bar has them. (Its title is a "box" record, not a text, for scripts'
  selectors.)
* **A tick per displayed frame**: the runner re-arms a 16 ms `ui.timer` while it has work. A way
  to ask for "a callback once per frame while I have work" (as `requestAnimationFrame`) would tie
  the budget to real frames and let the loop sleep exactly when nothing is left.
* **A monospace font shipped with the library**: the editor and the console fall back to the
  system's "monospace" (another on every machine); editortest embeds DejaVu Sans Mono from JFLib's
  sources, which a crates.io app cannot reach (`jflib-doc-view` has the files but exports no
  bytes).
* **A text flyout for the code editor's rename** (`CodeEv::Rename` needs a name from the user;
  JFNetworker built its own).
* **`i18n::t` for texts that are not `'static`**: the descriptions of an object model are built at
  run time; the demo keeps a second, leaked `Catalog` for `Catalog::tr`.

And in plat::policy (JFLib), for the rights: a quiet check of a request against a scope or the
app's rules (only `audio_granted` exists) or a hook when a scope refuses would make the document
questions exact; today they rest on the `denials()` ring (the last 64) and the scope's name.

## Open points

* `Host::drop` gets no origin (it is the collector's report); with several VMs a drop means "this
  VM holds the object no longer" ([HOST.md](HOST.md#whose-call-the-origin-s4)).
* A native of the app that calls a script back with `cx.call(self, ..)` hands it the app's host:
  `timer.*` are unknown inside such a callback (the library's callbacks get the runner's host).
* On Android plat's scopes are per process, not per thread (`policy.rs` `tid()` is 0 there): while
  a slice runs, the app's other threads are checked against the set's frame as well.
* The console uses a further script per line (at most 255 per VM).
* The set's name is fixed when the set is made (in the UI language of that moment): it names the
  frame in plat's records.
* On Linux the demo's font lookup reads `~/.fonts.conf`, which its PERMISSIONS do not allow (a
  PERMDENY line on stderr in the tests; harmless).
