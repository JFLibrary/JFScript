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
  möchte eine Datei schreiben: …"); "Einmal erlauben" adds exactly that one rule (`rule_for`: the
  path, the URL's scheme, the host and port, the program) to the frame until the set goes,
  "Ablehnen" keeps it out and it is not asked again. The script got a refusal the first time and
  tries again (as with plat's own Pending). The app's bound still holds above it: plat checks the
  app's rules after the scope, and an ask line of the app asks once more.
* **The host's own work** for the object model runs inside the slice too, so the frame applies to
  it; a host does file work of its own (an autosave, its document's file) outside the slice, or
  after it.

The checks: `idedemo --check` (group rights) and [`tests/rights.uis`](../idedemo/tests/rights.uis)
(the user's script in three folders: allowed, asked -- refused, then allowed --, refused; a
document's script refused, asked, allowed once, then a new set refused and not asked again).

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
next change. `Editor::gutter` turns on the breakpoints' column for wave 2.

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
