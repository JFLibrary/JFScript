# jfscript-ide: JFScript's tools in an app

Stage S4 of [RICHTUNG.md](RICHTUNG.md) (G5.1, G5.2, G5.5, G8.1): the crate `jfscript-ide` in
[`ide/`](../ide/lib.rs) (code says `ide::`) runs an app's scripts -- the user's own and those that
came in a document -- each set in a frame of rights of its own, with fuel per call and a fuel
budget per UI frame, and gives the app a console and an editor with JFScript's language services.
It is built only from JFLib's general widgets (`ui.code_editor` with its `CodeAssist` interface,
`ui.terminal`, buttons, info bars) and takes JFLib 0.2.2 from crates.io like the rest of this
workspace; JFLib has nothing of it (G8.1). The app that shows it is [`idedemo/`](../idedemo/src/main.rs),
a drawing board whose shapes scripts automate, as JFLib's `apps/editortest` shows the editor.

Wave 1 built the foundation (the runner, the rights, the console, the editor, the texts, the demo
and the seams), wave 2 the tools on it as panels: (a) the debugger view and the object catalogue,
(b) the window "Skripte" and the trust bar ([below](#panels-where-tools-plug-in)). No app takes
the crate yet: S6 (JFDiagrammer) was withdrawn on 2026-11-29, JFDiagrammer's decision F7 holds
("later, not in phase 2").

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
| [`debugger.rs`](../ide/debugger.rs) | `Debugger` (a panel): breakpoints, steps, the call stack, the variables as a tree, the watch list |
| [`catalogue.rs`](../ide/catalogue.rs) | `Catalogue` (a panel): the description as a tree with a filter |
| [`scripts.rs`](../ide/scripts.rs) | `ScriptsPanel` (a panel): the window "Skripte", the bindings to buttons and shortcuts |
| [`trust.rs`](../ide/trust.rs) | `TrustBar`, `TrustStore`: the bar of a document's scripts and the hashes it trusts |
| [`texts.rs`](../ide/texts.rs) | `t!` / `tf!` over [`locales/ide.tsv`](../ide/locales/ide.tsv) (de, en), `sync()` with the UI language |
| [`lib.rs`](../ide/lib.rs) | `Ide` (the parts together, the ui timer, the documents), `Config`, `Panel` and `standard_panels` |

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
  history. Every line is a further script of the set's VM: 65 535 of them, apart from its
  modules ([below](#the-debugger-and-the-catalogue)).

## The editor

`ui.code_editor_with` with JFScript's services through `CodeAssist` -- completion, hover and
signature help with `ls::Context::new(runner.api())`, so they know the app's object model and
`timer` -- the diagnostics of `ls::check` after each change, folding, F12 / Ctrl+click (definition),
Shift+Alt+F (`script::fmt`); a run-time error of the user's script is shown at its place until the
next change. (S7b) The services get the files of the user's scripts folder (`Editor::modules`, set by
`Ide::new`): completion, hover and signature help know the names of imported modules, and in a script
with type annotations the calls into them are checked
([LANGUAGE.md](LANGUAGE.md#type-annotations)). Nothing outside the folder is read for it, and a change
of a module shows with the script's next change. F12 stays in the script. `Editor::gutter` turns on the breakpoints' column for wave 2.

## The debugger and the catalogue

Wave 2 (a), in [`debugger.rs`](../ide/debugger.rs) and [`catalogue.rs`](../ide/catalogue.rs): two
panels of `standard_panels()`, so every app that shows `panels_pane` has the tabs "Debugger" and
"Objektkatalog"; the debugger's buttons sit in `Ide::toolbar` after Ausführen and Stopp, its keys
work through `Ide::frame_begin`.

**Breakpoints.** A click left of a line number, or F9 at the caret's line (while the editor has
the keyboard), sets one or takes it out; Ctrl+Shift+F9, or "Bedingung …" in the list, opens a
small flyout under the tool bar for a condition: a jfs expression (`n == 3`), checked with
`script::debug::check_expr` before it is taken. The debugger keeps the breakpoints by file name and
line and puts them into the user's set: `set_built` gives each new VM (Ausführen) the whole list,
and every frame and every tick the VM gets what changed -- only the breakpoints the debugger placed
itself, so it never takes out one an app set. The editor's gutter shows those of its file; when the
text changes they move with their lines (CodeDoc follows the edits, the debugger takes the lines
back every frame, a condition stays with its breakpoint; two that come onto one line become
one). Listeners and timers run as invocations of their own through `call_value`, so they stop at
breakpoints as the main code does. Breakpoints hold for the user's scripts: a document's scripts
are not in the editor (Anhalten does not reach them either; a pause of theirs would still show its
calls and variables).

**A pause.** When the runner holds a set in `Status::Paused`, the debugger's tab comes to the front,
the editor marks the line (`CodeDoc::set_exec_line`) and scrolls there in the next frame
(`ui.code_reveal`, without the keyboard focus). The panel says where and why ("Skripte des
Anwenders hält in main.jfs, Zeile 8 (Haltepunkt)"; a condition that failed with its message), lists
the calls, innermost first (a click chooses one: its line in the editor, its variables), and shows
three tabs below:

* **Variablen**: a tree of the chosen call's locals ("Lokal"), the variables its closure captured
  ("Erfasst") and its file's globals ("Global"), each `name = value` (as inside a list, at most 80
  characters) with its type; lists, maps and host value types open through `vm.children` (8
  levels, 200 children of a value with a row "… N weitere", 400 rows at most).
* **Überwachen**: expressions, each read with `vm.eval` in the chosen call -- read only (no calls
  but `len`, `str`, `type`, `int`, `float`; fuel, output and the script stay as they were). Their
  values are made once per pause and call, so a view drawn again and again does not fill the VM's
  heap with what the expressions allocate.
* **Haltepunkte**: the list with the conditions and how often each stopped in this run;
  "Bedingung …", one taken out, all taken out.

**Steps.** Fortsetzen (F5; without a pause F5 is Ausführen), Anhalten (Ctrl+F9: the user's set
stops at its next statement, of what runs now or of its next invocation), Einzelschritt (F11),
Prozedurschritt (F10), Ausführen bis Rücksprung (Shift+F11), Stopp (Shift+F5: the paused set, else
the user's, ends what it runs). A step is `vm.step(..)` and `Runner::resume(set)`; the next tick
goes on. The VM's rules hold ([script/debug.rs](../script/debug.rs)): Over and Out step over what
a call does, a step that leaves the invocation's outermost function ends with the invocation. The
keys are taken only when they have something to do (F10 and F11 only while paused, Ctrl+F9 while
the user's set runs or waits), so an app's own keys stay its own otherwise.

**The app goes on.** A paused set holds (no slices, its timers wait, its events queue), the other
sets share the frame's fuel, and the window answers: the checks run a document's endless loop on
while the user's set is paused; `debugger.uis` adds a shape meanwhile.

**F2** in the editor opens a small flyout over it with the name at the caret selected: "Umbenennen"
(or Enter) renames it at every place of the script (`ls::rename`, one undo step), a name that
does not fit, a keyword or a place without a declared name says why. It takes the ids `+ 0x10 ..
+ 0x13` of the editor, between the code editor's and the console's. `Editor::rename(at, to)` does
the same without the UI.

**The object catalogue** shows `ide.runner.api().catalogue()` as a tree: "Globale Namen"
(functions, values, namespaces with their members, the runner's `timer` too) and "Typen" (each
with its properties, methods, events and operators), each row with its declaration and its kind;
the chosen entry's declaration and description stand below the tree. The search field keeps the
entries whose name, declaration or description holds the text (case does not matter), open, with
what they belong to. Its texts are the description's: when the app gives the runner a description
in the new UI language (`Runner::set_api`, as the demo does), the tree follows; the kinds' words
are JFScript's (`EntryKind::word`). The rows are made again only when the description, the
language, the filter or what is open changed.

**The console's lines.** An expression runs as `let __konsole = (line)` (`runner::CONSOLE_VAR`): a
later script's `let` of a name the scripts before it declared assigns that variable, so all lines
share one global and only the last value stays alive. Each line is still a further script of the
VM, since what it declares (its functions, closures, listeners) lives on; the VM now counts its
further scripts apart from its modules -- 65 535 of them (`MAX_SCRIPTS` in
[script/module.rs](../script/module.rs)) besides the 255 modules --, so a console no longer stops
after 250 lines, and its lines take no room from the imports. Fuel and speed of the VM are the same
(`scripttest --bench vm`).

**The API.** `debugger::Debugger` (`toggle`, `set_condition`, `remove`, `clear`, `breakpoints`,
`hits`, `follow_editor`, `op`, `paused`, `frames`, `select_frame`, `frame`, `var_rows`, `vars`,
`add_watch`, `remove_watch`, `watches`, `watch_values`), `Op`, `Bp`, `VarRow`, `var_rows`,
`frame_text`, `key_of_path`, `ROWS_MAX`, `CHILDREN_MAX`, `DEPTH_MAX`, `WATCHES_MAX`;
`catalogue::Catalogue` (`rows`, `query`, `tree`), `CatRow`, `catalogue_rows`; `Editor::rename`;
`runner::CONSOLE_VAR`.

**Ids.** The debugger's view: `+ 1` its tabs, `+ 0x10 .. + 0x12` the watch field and its buttons,
`+ 0x20 .. + 0x22` the buttons under the breakpoints; its tool bar: `+ 0 .. + 4` the five buttons,
`+ 0x30 .. + 0x33` the condition's flyout. The catalogue's view: `+ 1` the search field. The lists
and trees (calls, variables, watch, breakpoints, the catalogue) take hashed ids in the panel's
scope (`ui.id_push(id)`), since their rows take id + 1 + row. In the demo: the editor `#1048576`,
the watch field `#1048848`, the search field `#1049089`.

**The checks.** `idedemo --check`, groups debugger (breakpoints into each new VM, in a listener,
in a timer, with a condition, moving with the text; every step kind; Anhalten while another set
goes on; Stopp; the call stack; the variables' tree with a list's, a map's and a nested value's
children; watch expressions in the chosen call, read only; the rename), catalogue (the tree, the
members with their kinds, the filter, English, a new description) and console (400 lines in one
set); the window scripts [`debugger.uis`](../idedemo/tests/debugger.uis) (a listener's breakpoint
by F9, the window answers while paused, F10, F5, a watch expression, the globals opened, the
breakpoint's list, Anhalten and Stopp of an endless loop),
[`debugger_steps.uis`](../idedemo/tests/debugger_steps.uis) (F10, Shift+F11, F11 into a call, the
caller's call chosen, a condition by Ctrl+Shift+F9, F2) and
[`catalogue.uis`](../idedemo/tests/catalogue.uis) (a type opened, a description, the filter,
English).

## Texts

jfscript-ide's own texts are German, English, Spanish, Italian and French (S6, the five UI
languages of JFDiagrammer) in [`ide/locales/ide.tsv`](../ide/locales/ide.tsv), in the form and
with the columns of `script/locales/messages.tsv`; `t!` and `tf!` take the German text as the key.
`texts::sync()` follows the UI language (`ui::i18n::language_code()`) and sets JFScript's
messages with it (`script::set_language`); the Ide calls it every frame. In JFLib 0.2.1
`language_code()` is the code of the app catalogue's current column (lower case, without the
region): an app whose catalogue has the five columns gets all five here; one with only `de` and
`en` shows English to a French user, its own texts and these alike; the demo offers the library's
languages (`Catalog::with_library_languages()`), so its UI can be French, and a language
JFScript has no column for (Dutch) shows English. The terms and the quotes are those of
[HOST.md](HOST.md#the-language-of-the-messages-s3). The app's own texts and the descriptions of
its object model are the app's (the demo: its `locales/ui.tsv`, German and English, the
description through `Api::map_docs`, rebuilt with `Runner::set_api` when the language changes).
`idedemo --check` (group texts) checks both tables against their sources: every key a row with a
cell in every language and the same placeholders, every row a key; then the texts and JFScript's
messages in English, Spanish, Italian and French after a switch of the UI language, and German
again.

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

They are off when it opens; the trust bar turns them on ([above](#the-window-skripte-and-the-trust-bar);
the test commands `cmd 811` and `cmd 812` stay for scripts). The tests
([`idedemo/tests`](../idedemo/tests)), run by `cargo jflib test -p idedemo`, by CI and by
`tools/linux_test.py`: `checks.uis` (`idedemo --check`: runner, rights, texts, the document, the
panels told of new VMs, the debugger, the catalogue, the console past its old limit, the trust
store, the bindings, the questions), `budget.uis` (fuel per frame), `runaway.uis` (a runaway
script ends with a message while the window answers; Stopp), `console.uis`, `rights.uis`,
`events.uis` (a listener, timers, await), `texts_en.uis` (English, then German at run time),
`debugger.uis`, `debugger_steps.uis`, `catalogue.uis`, `trust.uis`, `scripts.uis`.

## The public API

* `Ide`: `new`, `config`, `frame_begin`, `command`, `tick`, `flush`, `run_user`, `stop_user`,
  `open_document`, `close_document`, `document_set`, `emit`, `toolbar`, `questions_bar`, `bars`,
  `editor_pane`, `console_pane`, `panels_pane`, `view`, `add_panel`, `panel_count`, `state_text`;
  the fields `runner`, `editor`, `console`, `user`. `Config`, `Panel`, the id constants (`IDS`,
  `ID_EDITOR`, `ID_CONSOLE`, `ID_TOOLBAR`, `ID_ASK`, `ID_PANELS`, `ID_PANEL0`), `FRAME_MS`.
* `Runner`: `new`, `api`, `set_api`, `set_global`, `budget`, `set_budget`, `last_tick`, `now`,
  `add_set`, `replace`, `remove_set`, `sets`, `set`, `vm`, `vm_mut`, `state`, `paused`,
  `resume`, `enable`, `stop`, `call`, `emit`, `console_line`, `has_work`, `next_due`, `tick`,
  `take_lines`, `questions`, `answer`, `take_built` (the sets with a new VM; `Ide` tells its panels). `ScriptSet`: `id`, `kind`, `name`, `scripts`, `hash`,
  `errors`, `enabled`, `frame`, `vm`, `running`, `waiting`, `queued`, `timers`, `state`, the
  counters `done`, `failed`, `fuel`. `Budget`, `SetKind`, `Script`, `scripts_hash`, `Line`,
  `LineKind`, `Arg`, `Cause`, `SetState`, `TickStats`, the constants `CALL_FUEL`, `FRAME_FUEL`,
  `SLICE_MIN`, `QUEUE_MAX`, `LINES_MAX`.
* `rights`: `Frame` (`user`, `document`, `name`, `asks`, `restricted`, `rules`, `granted`,
  `decided`, `grant`, `refuse`, `run`), `Question`, `user_manifest`, `rule_for`.
* `host`: `library`, `Loader`, `EVERY_MIN`, `TIMERS_MAX`. `console::Console`, `editor::Editor`
  (with `Assist`), `ask::bar` / `what`, `texts::{sync, set_language, language, languages, rows,
  tr, fill, TABLE}`.
* The panels: `debugger::Debugger`, `catalogue::Catalogue`, `scripts::ScriptsPanel`,
  `trust::{TrustBar, TrustStore}` (sections above).

## Panels: where tools plug in

A tool of the IDE is a `Panel` (lib.rs); `standard_panels()` gives every app the debugger, the
catalogue and the window "Skripte", `Ide::add_panel` adds an app's own. Each hook gets the `Ide`
without the panels (they are taken out while one runs):

| Hook | When | The debugger, the catalogue | The window "Skripte" |
| --- | --- | --- | --- |
| `title`, `view(ui, id, ide)` | a tab of `panels_pane` (ids from the panel's range) | call stack, variables as a tree, watch; the catalogue's tree | the list of scripts and functions, the bindings |
| `bar(ui, id, ide)` | `Ide::bars` (also in `Ide::view`), above the document | -- | the trust bar |
| `toolbar(ui, id, ide)` | after Ausführen and Stopp | Fortsetzen, Anhalten, the step buttons | buttons bound to functions |
| `keys(ui, ide)` | every frame | F9, F10, F11 / Shift+F11, Shift+F5, Ctrl+F9 | shortcuts bound to functions |
| `set_built(ide, set)` | a set got a new VM, before anything of it ran | put the breakpoints into it | -- |
| `document_opened(ide, set)` | `Ide::open_document` (the set is off) | -- | the trust store: a trusted hash turns the set on |
| `ticked(ide)` | after every tick | a new pause: show its line | -- |

`set_built` reaches every panel for every new VM, also for one a panel built in its own hook
(the window "Skripte" rebuilding the user's set with `runner.replace`): the runner notes each
build (`Runner::take_built`), and the `Ide` tells the panels once no hook runs any more, at the
latest at the start of the next tick, before the VM runs (checked by `idedemo --check`, group
built).

## What would belong in lib/ui

Composed inside jfscript-ide for now (JFLib stays unchanged); general enough for JFLib's `lib/ui`:

* **An info bar with actions**: `ui.infobar` has only its close button; the questions' bar (and
  wave 2's trust bar) put a row of buttons under it. Something like `ui.infobar_actions(id,
  severity, title, msg, &["Erlauben", "Ablehnen"]) -> Option<usize>`, the buttons in the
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
* **Shortcuts that ignore Caps Lock and Num Lock**: the platforms put those bits into the
  modifiers and `ui.capture_shortcut` compares exactly, so F9 fails with Num Lock on; the debugger
  masks them itself (JFNetworker's IDE keys probably have the same bug).
* **A shortcut recorder** (the window "Skripte" offers Strg+Umschalt+1 to 9 in a combo box) and a
  check for "this chord with exactly these modifiers" that respects text boxes.
* **A flyout anchored at the code editor's caret** (`ui.code_caret_rect(id)`: the rename flyout
  hangs at the editor's top left) and an error text style for messages in flyouts.
* **A folder watcher or "redraw me in N ms"**: the window "Skripte" reads the scripts folder again
  at most once a second while it is shown.
* **A note in the docs** that list and tree rows take id + 1 + row, so a panel with a fixed id range
  needs hashed ids (`ui.id_push`) for them.

And in plat::policy (JFLib), for the rights:

* a quiet check of a request against a scope or the app's rules (only `audio_granted` exists) or a
  hook when a scope refuses would make the document questions exact; today they rest on the
  `denials()` ring (the last 64) and the scope's name;
* a pattern with an escape (or `PluginRights` from exact paths), so that a path with a space can be
  allowed one at a time: today such a question offers no "allow" (a real cost on Windows, "C:/Users/Max
  Mustermann/…");
* url rules finer than a scheme (a host or an exact URL), and per-name network rules that do not
  open port 53 to every address.

## Open points

* `Host::drop` gets no origin (it is the collector's report); with several VMs a drop means "this
  VM holds the object no longer" ([HOST.md](HOST.md#whose-call-the-origin-s4)).
* A native of the app that calls a script back with `cx.call(self, ..)` hands it the app's host:
  `timer.*` are unknown inside such a callback (the library's callbacks get the runner's host).
* On Android plat's scopes are per process, not per thread (`policy.rs` `tid()` is 0 there): while
  a slice runs, the app's other threads are checked against the set's frame as well.
* The console uses a further script per line (at most 65 535 per VM, apart from its modules); each
  stays linked and costs the memory of its code.
* The set's name is fixed when the set is made (in the UI language of that moment): it names the
  frame in plat's records.
* Breakpoints and Anhalten reach only the user's scripts (a document's are not in the editor);
  console lines wait while the user's set is paused (they could be evaluated in the paused call).
* Without `Ide::toolbar` the debugger does not learn its panel's index: no switch to its tab on a
  pause and no place for the condition flyout (an `Ide::show_panel` would be cleaner).
* The user's scripts can write `config://`, so the trust store and the bindings too: consistent
  with G5.1 (they have the app's rights), but plat has no rule that excludes a folder. `mem://`
  is not checked by plat: in test runs, where the IDE's files live there, a document's script
  could write them.
* Paths are compared as text (plat folds case with Unicode's lower case, NTFS with its own table;
  links are not resolved).
* Several documents waiting: one trust bar at a time, oldest first; the bar's "changed since you
  trusted it" rests on the document's name in the store.
* On Linux the demo's font lookup reads `~/.fonts.conf`, which its PERMISSIONS do not allow (a
  PERMDENY line on stderr in the tests; harmless).
