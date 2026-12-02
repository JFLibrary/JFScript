# JFScript

**[JFScript on jflib.org](https://jflib.org/jfscript.html)** · [jflib.org](https://jflib.org) · [Discord](https://discord.gg/cX3jUxVvTm)

A small, dynamically typed scripting language written in Rust for programs built with
[JFLib](https://jflib.org): a compiler to bytecode and a stack VM with fuel (virtual CPU time), a
heap of its own with a mark-and-sweep collector, hard limits for memory, depth and steps, modules,
a debug interface and language services for editors. A program gives scripts objects of its own
with properties, methods, operators and events, and describes them for the editor and an object
catalogue ([docs/HOST.md](docs/HOST.md)). Scripts may have type annotations in TypeScript's form,
which the editor checks and the run ignores. Everything is deterministic: no clock, no
randomness, and float arithmetic gives the same bits on every target (on the processor's FPU with
the NaN made one, checked bit for bit against an integer implementation: [docs/FLOAT.md](docs/FLOAT.md)).

JFScript runs the `.jfs` scripts of [JFNetworker](https://github.com/JFLibrary/JFNetworker), where
virtual hosts run services written in it. It came out of JFLib's repository.

```text
let greet = fn(name) { return "Hallo, ${name}!" }
for n in config.args { print(greet(n)) }
```

## What is here

| Folder | What it is |
|---|---|
| [`script/`](script/lib.rs) | the language: the crate `jfscript`, used as `script` (`script::compile`, `script::Vm`) |
| [`jfs/`](jfs/README.md) | the runner `jfs`: `.jfs` files on the command line, like `python file.py` |
| [`scripttest/`](scripttest/src/main.rs) | the self-checks: lexer, parser, VM, standard library, language services, modules, type annotations, the table of messages |
| [`ide/`](ide/lib.rs) | the crate `jfscript-ide`, used as `ide`: scripts in an app -- a runner with fuel per call and per frame, rights per script set (`plat::policy`), console, editor ([docs/IDE.md](docs/IDE.md)) |
| [`idedemo/`](idedemo/src/main.rs) | the app that shows it: a drawing board whose shapes scripts automate |
| [`docs/LANGUAGE.md`](docs/LANGUAGE.md) | the language, its type annotations, its standard library, the host interface, modules, the debugger |
| [`docs/HOST.md`](docs/HOST.md) | how an app gives scripts its objects: properties, methods, operators, events, the description for the editor and the object catalogue, and the language of the messages (German, English, Spanish, Italian or French) |
| [`docs/FLOAT.md`](docs/FLOAT.md) | (S5) hardware float: the method, the guard against flush to zero, the proof on every target and its commands |
| [`docs/RICHTUNG.md`](docs/RICHTUNG.md) | the direction (German): what JFScript is for and its stages |
| [`tools/`](tools) | `linux_test.py` (the tests on Linux from Windows), `script_math_check.py` (the math against Python's decimal module, with `--java` against Java's StrictMath), `floatcorpus/` (the float corpus for Android and wasm32, docs/FLOAT.md) |

## Use it in a program

JFScript is not on crates.io. A program names this repository:

```toml
[dependencies]
script = { package = "jfscript", git = "https://github.com/JFLibrary/JFScript" }
```

`Cargo.lock` keeps the commit; `cargo update -p jfscript` takes a newer one. The crate is
`no_std` and needs only `jflib-agent-core` and `jflib-rt` from JFLib.

## Build and test

You need Rust through rustup (1.98 or later). JFLib comes from crates.io. The tests run through
[`cargo jflib`](https://crates.io/crates/cargo-jflib) (`cargo install cargo-jflib`); the helper
scripts need Python 3.11.

```sh
cargo build --workspace                       # jfs, scripttest, idedemo
cargo run -p jfs -- -e "print(1 + 2)"          # a one-liner
cargo jflib test -p jfs                       # the runner's example cases
cargo jflib test -p scripttest                # every self-check
cargo jflib test -p idedemo                   # jfscript-ide: its checks and window scripts
python tools/linux_test.py                    # all three on Linux, from Windows through WSL
```

The same commands work on Windows, Linux and macOS, without `--target`.

## License

MIT or Apache-2.0, like JFLib ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)).
