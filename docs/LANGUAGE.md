# The language JFScript

This page came from section 29 of JFLib's guide. The crate is `jfscript` in [`script/`](../script/lib.rs); programs name it `script` (`script::compile`).

## Compiler and VM

[`script/`](../script/lib.rs) runs JFNetworker's `.jfs` scripts: `compile` turns the
source into bytecode, a `Vm` runs it with fuel (virtual CPU time), a heap of its own with a
mark-and-sweep collector and hard limits. Everything is deterministic: no clock, no randomness,
float arithmetic with the bits of `script::num` (integer routines; since S5 computed on the FPU
with the NaN made one, wherever the thread's probe passes: [FLOAT.md](FLOAT.md)), so a script
gives the same bits on every target, and a run split into slices of any size gives the same
result as one uninterrupted run. The
syntax and the editor helpers (`check`, `tokens`, `outline`) are in the crate comment.

The messages are German, the language they were written in. (S3) A host may choose English
(S6: or Spanish, Italian, French) instead, for all of them and for the texts of the editor
helpers: `script::set_language("en")` once for the process (G9 of [RICHTUNG.md](RICHTUNG.md);
[HOST.md](HOST.md#the-language-of-the-messages-s3) has the details). Keywords, names and the
text of values stay the same in every language, so a script gives the same result under every
host; only a caught message's text changes.

```rust
use script::{Cx, Fail, Host, Limits, Status, Value, Vm};

let prog = match script::compile_named("server.jfs", src) {
    Ok(p) => p,
    Err(diags) => return show(&diags),                 // "3:5: Fehler: …", warnings left out
};
let mut vm = Vm::new(&prog, Limits::default());       // the top-level code is pending
let mut host = MyHost::default();
loop {
    match vm.run(&mut host, 10_000) {                 // at most 10 000 fuel per slice
        Status::Done(_) => break,
        Status::Yielded => continue,                  // a simulator would let time pass here
        Status::Error(e) => { log(&e.to_string()); break }   // message, position, stack trace
    }
}
for w in vm.take_warnings() {                         // what natives warned about (cx.warn)
    log(&format!("{}:{}", w.file, w));                // "server.jfs:7:3: Warnung: …"
}
let req = vm.new_str("GET /")?;
vm.call("on_request", &[req])?;                       // a global function, then run() again
let v = vm.global("hits");                            // read and set globals
```

A host gives scripts their functions by name. The standard library (below) answers first, so
names such as `str.split` or `list.map` never reach the host:

```rust
#[derive(Default)]
struct MyHost { handlers: Vec<script::Pin>, parts: Vec<(String, u32)> }

impl Host for MyHost {
    fn call(&mut self, cx: &mut Cx, name: &str, args: &[Value]) -> Result<Value, Fail> {
        match name {
            "log" => { emit(&cx.display(args[0])); Ok(Value::Nil) }      // log(x)
            "http.serve" => { self.handlers.push(cx.pin(args[1])); Ok(Value::Nil) }
            "map.json" => {                                             // res.json(200, v)
                let body = cx.json_encode(args[2], 0)?;                 // like json.encode
                send(&body);
                Ok(Value::Nil)
            }
            "list.each" => {                                            // [1, 2].each(f)
                let items = cx.list(args[0]).map(|l| l.to_vec()).unwrap_or_default();
                for x in &items {
                    cx.keep(*x);                                        // f may empty the list
                }
                for x in items {
                    cx.spend(1)?;                                       // fuel by the work
                    cx.call(self, args[1], &[x])?;                      // f runs to its end
                }
                Ok(Value::Nil)
            }
            "fail" => Err(cx.error("kaputt")),                          // a catchable exception
            "model.add" => {                                            // where the script said it
                let at = cx.position();                                 // file, line, col of the call
                self.parts.push((at.file, at.line));
                if floating(args) { cx.warn("das Teil schwebt 2 cm über dem Boden") }
                Ok(Value::Nil)
            }
            _ => Err(Fail::Unknown),                                    // "Unbekannte Funktion …"
        }
    }
    fn knows(&self, name: &str) -> bool { name == "log" }              // `let f = log` works
}
```

* Names: a name the script does not declare comes from the host. `print`, `len`, `type`,
  `str`, `int`, `float` are built in (`print` writes to `vm.output()` / `take_output()`,
  capped by `Limits::output`), the standard library comes next. `f(..)` and `ns.f(..)` call
  `Host::call` with `"f"` / `"ns.f"`; `obj.m(..)` calls a function stored in a map under `m`,
  then the built-ins and the library, then `Host::call("list.m", [obj, ..])` (the type name
  first, the object as the first argument). `vm.set_global("config", map)` gives a host name a
  value, which then wins: `config.port`, or `math.sqrt(2.0)` when `math` is a map holding
  `vm.native("math.sqrt")`.
* (S2) Objects of the host: `cx.new_object("mesh", id)` / `cx.new_value("vec", &data)` make
  them, `Host::get`, `set`, `method`, `op`, `listen`, `to_str` and `drop` answer for them (all
  with defaults), `vm.emit(host, obj, "click", &[e])` runs the listeners of `obj.on(..)`, and
  `script::Api` describes them for the editor and the object catalogue: [HOST.md](HOST.md), and
  below (Host objects) as a script sees them.
* Natives: `cx.spend(n)?` adds fuel for the work done and ends the invocation once
  `Limits::fuel` is used up (call it as a long job goes; `cx.charge(n)` only adds),
  `cx.yield_now()` ends the run after the call (`Status::Yielded`, the next `run` continues),
  `cx.call(self, f, &args)` runs a callback to its end (no yield and (S3) no await in between,
  nested at most 20 deep; an exception that leaves it keeps its position and stack trace).
  (S3) `cx.promise()` starts a long operation the script can `await` ([HOST.md](HOST.md#long-operations-promises-and-await)). Objects a native
  allocates stay alive until it returns; values it only holds while calling back need
  `cx.keep(v)`. `cx.json_encode(v, indent)` / `cx.json_decode(text)` (and
  `vm.json_encode` / `vm.json_decode` between runs) work like `json.encode` / `json.decode`.
  `cx.fuel()` is the fuel of the invocation so far, over all its runs and this call included:
  a host that turns fuel into time knows the moment a native is called at (JFNetworker's
  scripts send a packet then: `apps/JFNetworker/crates/jfn_sim/scriptsvc.rs`).
* Where a native was called: `cx.position()` gives a `Position { file, line, col }` of the
  script's call that reached it, from the line table (the file is `Program::name`, a module's
  path or the name of a script of `add_script`; line and column from 1, the column of the
  called name as in errors). In a callback that a native runs through `cx.call` (the host's
  own, `list.map`, `list.sort`) it is the call inside the callback; a native that a library
  function calls directly (`[1, 2].map(log)`) gets that function's call. Yields, slices of any
  size, a debugger and clones of the VM do not change it.
* Warnings: `cx.warn(text)` notes a `Warning { file, line, col, msg }` at `cx.position()` and
  the script goes on (no fuel, no output, nothing catchable). The host takes them with
  `vm.take_warnings()` (oldest first; `vm.warnings()` only looks); a VM keeps at most
  `script::MAX_WARNINGS` (1000) between two takes and counts the others
  (`vm.warnings_dropped()`, since the VM was made). A host that never takes them sees no
  difference. `Warning`'s text is `3:5: Warnung: …` like a `Diagnostic`'s; the file in front is
  the host's to add. Scripts themselves have no `warn(..)` (it would be a new global name, which
  a host may already use).
* Values (`Value`, 16 bytes) refer to the VM's heap. A value the host keeps beyond the next
  `run` must be pinned (`pin` / `pinned` / `unpin`), e.g. a request handler; `valid(v)` tells
  a stale one, and the API returns `None` or an error instead of crashing on it. The host's own
  allocations between runs can collect too (a callback that allocates nothing itself must not
  fill the heap with its arguments): what the host made since the last `run` stays until the next
  one, a value it took out of a pin or a map only while the pin or the map still holds it.
* Fuel: one per instruction, more for copying (string and list concatenation, literals, map
  iteration). `run(host, fuel)` stops before the next instruction once `fuel` is used (it may
  use a little more: `last_fuel()`). `Limits::fuel` caps one invocation over all its runs, so
  an endless loop ends with `ErrorKind::Fuel` ("Rechenzeit aufgebraucht …"); (S3) an invocation
  that waits in `await` gets it for each stretch between two waits (below). JFNetworker turns
  fuel into simulated CPU time.
* Limits (`Limits`): heap bytes (accounted the same way on every target), stack values, call
  depth, fuel per invocation, print output. Crossing one ends the invocation at once; scripts
  cannot catch it. Runtime errors (`1 / 0`, a bad index, wrong types, unknown functions) throw
  a `str` with a message (German, or in the language the host chose) that `try`/`catch` can
  catch; uncaught, they end the invocation with an `Error` (`kind`, `msg`, `line`, `col`,
  `trace`). The VM stays usable:
  globals keep their values, `call` works again; `cancel()` drops a pending invocation.
* `Vm: Clone + Send`: a clone is a full copy (heap included) that runs on independently, also
  from the middle of a yielded invocation; a `Program` is shared (`Arc`) between VMs.
* Semantics for script writers: `nil` and `false` are falsy, everything else is truthy; `int`
  is i64 with wrapping `+ - *`, `/` and `%` truncate and throw on 0 (`7 / 2` is `3`; the editor
  warns where both sides are certainly ints, below); an `int` meeting a `float`
  becomes a `float`; `==` compares numbers exactly across types, `str` and `bytes` by content,
  lists, maps and functions by identity, (S2) host objects by identity and a host value type's
  objects by their data (below: Host objects); maps keep insertion order, keys are `str`, `int` or
  `bool`, a missing key reads `nil`; `for k, v in map` visits the keys present at its start;
  missing arguments are `nil` ((S3) or the parameter's default), extra ones are dropped;
  closures capture variables (a loop variable afresh each round).
* Testing: `coretest --only script` (parser), `coretest --only scriptvm` (compiler, VM,
  collector, fuel, yield at every instruction against an uninterrupted run, soft float against
  the hardware) and `coretest --only scriptlib` (the standard library); (S3) `scripttest --only
  scriptawait` (await: the syntax, waiting invocations, their order, slices, clones, the
  collector, the debugger, fuel per stretch) and `scripttest --only scriptsyn` (the syntax pass:
  parsing and recovery, scopes, semantics, errors, named arguments to script functions, the
  host and the library, slices, the debugger, the language services, the formatter, the
  int-division warning); (S7) `scripttest --only scripttype` (type annotations: the forms, the
  run-time identity, each warning and what gets none, the services, the formatter);
  `program.disasm()` prints the bytecode.

**The standard library** ([`stdlib.rs`](../script/stdlib.rs) and its neighbours) is part of
every VM, whatever the host. Methods take the value first, so `s.split(",")` and
`str.split(s, ",")` are the same call; a map's own field of the same name wins over a map
method (`map.keys(m)` always reaches the library), and a script may shadow a module with a
variable (`let list = []`). `script::library()` lists every name for editors.

| Module | Functions and constants |
|---|---|
| built in | `print(..)`, `len(x)`, `type(x)` (`"nil" "bool" "int" "float" "str" "bytes" "list" "map" "fn"`, or the host's name of a host object's type), `str(x)`, `int(x)` (truncates floats, parses `"42"`, `"0x1F"`, `"-0b11"`, throws otherwise), `float(x)` |
| `str` | `s.len()` `s.slice(start, end)` `s.split(sep, n)` `sep.join(list)` `s.trim(chars)` `s.trim_start(chars)` `s.trim_end(chars)` `s.find(sub, from)` `s.find_last(sub)` `s.contains(sub)` `s.starts_with(p)` `s.ends_with(p)` `s.count(sub)` `s.replace(from, to, n)` `s.upper()` `s.lower()` `s.repeat(n)` `s.chars()` `s.bytes()` `s.code(i)` `str.from_code(n, ..)` `s.format(args..)` `s.hash()` |
| `list` | `l.len()` `l.push(x, ..)` `l.pop()` `l.insert(i, x)` `l.remove(i)` `l.slice(start, end)` `l.reverse()` `l.sort(cmp)` `l.map(f)` `l.filter(f)` `l.reduce(f, init)` `l.contains(x)` `l.index(x)` `l.join(sep)`; `list.range(start, end, step)` `list.range(end)` `list.linspace(start, end, n)` |
| `map` | `m.len()` `m.keys()` `m.values()` `m.entries()` `m.has(k)` `m.get(k, default)` `m.delete(k)` `m.merge(other, ..)` |
| `bytes` | `bytes()` `bytes("text")` (UTF-8) `bytes([1, 2])` `bytes(1, 2)` `b.len()` `b.slice(start, end)` `b.hex()` `bytes.from_hex(hex)` `b.text(lossy)` `b.hash()`; also `b[i]`, `b + b`, `for x in b` |
| `math` | `abs` `min` `max` `clamp` `floor` `ceil` `round` `trunc` `sqrt` `pow` `exp` `log` `log2` `log10` `sin` `cos` `tan` `asin` `acos` `atan` `atan2(y, x)` `hypot(x, y, ..)` `sin_deg` `cos_deg` `tan_deg` `is_nan` `is_finite`; `math.pi` `math.e` `math.tau` `math.inf` `math.nan` |
| `json` | `json.encode(v, indent)` `json.decode(text)` |
| `int`, `float` | `int.parse(s, base)` `float.parse(s)` (`nil` when `s` is no number), `int.max` `int.min` |

```js
// a request path and a header
let parts = "/users/42/posts".split("/").filter(fn(p) { return len(p) > 0 })
let id = int.parse(parts[1]) ?? 0                    // 42; nil for "abc", so ?? gives 0
let kv = "Content-Type:  text/html".split(":", 2)    // ["Content-Type", "  text/html"]
print(kv[0].lower(), kv[1].trim())                   // content-type text/html

// records sorted stably by a comparison (a number, or a bool: true puts a first)
let jobs = [{n: "b", prio: 2}, {n: "a", prio: 1}, {n: "c", prio: 2}]
jobs.sort(fn(x, y) { return x.prio - y.prio })       // a, b, c
print(jobs.map(fn(j) { return j.n }).join(", "))     // a, b, c

// JSON keeps the order of maps; ints stay ints, floats floats
let t = json.encode({id: 7, tags: ["x"], load: 0.5}) // {"id":7,"tags":["x"],"load":0.5}
let v = json.decode(t)
print("{:>4}|{:.2}|{:#x}".format(v.id, v.load, 255)) //    7|0.50|0xff

// math with the same bits on every machine
let backoff = math.min(30.0, 0.1 * math.pow(2, 5))   // 3.2
let load = 100 + 50 * math.sin(2 * math.pi * 3 / 24) // a daily curve
let shard = "user:42".hash() % 8                     // FNV-1a, stable everywhere
```

* Strings: lengths and indexes count characters (`"Größe".len()` is 5, `.find("ö")` 2);
  `slice` takes negative indexes from the end and clamps the others; `find` answers `nil`
  when there is no match; `split()` without a separator splits at runs of white space,
  `split("")` into characters, `n` caps the parts (the last keeps the rest); `upper` / `lower`
  map Unicode fully (`"straße".upper()` is `"STRASSE"`); `hash()` is FNV-1a (32 bits) of the
  UTF-8 bytes, for hash rings and shards.
* `format`: `{}` the next argument, `{0}` one by position, `{name}` a field of the first
  argument (a map), `{{` and `}}` for braces; after a colon
  `[[fill]align][+][#][0][width][.precision][type]` with align `<` `>` `^`, type `x X b o d`
  (ints), `f e` (numbers), `s`. A precision rounds the exact value (ties to even:
  `"{:.1}".format(0.25)` is `0.2`); width at most 10 000, precision at most 100.
* Lists: `insert`, `remove`, `reverse` and `sort` change the list (`reverse` / `sort` return
  it), the others make a new one; `insert` takes `0..=len`, `remove` `0..len`. `map` /
  `filter` call `f(item)` with the item alone (so `l.map(str.trim)` works) on the items the
  list had at the call; `reduce` without `init` starts with the first item. `sort` is a stable
  merge sort of its own (the same comparisons on every target): without `cmp` it orders
  numbers by value (ints against floats exactly, `nan` last), strings and bytes by their
  bytes, and throws for other or mixed types; an error or an exception in `cmp` leaves the
  list as it was.
* New lists of numbers (functions of the module, like `str.from_code`: `[1].range(3)` is
  `list.range([1], 3)`, an error): `list.range(start, end, step)` gives `start`, `start + step`,
  … while before `end` (`end` excluded, as `a..b` in a `for`; `step` 1 by default, a negative one
  counts down: `list.range(10, 0, -3)` is `[10, 7, 4, 1]`), `list.range(n)` counts from 0. Ints
  when all three are ints (exact up to `int.max`), else floats computed as `start + i * step`, so
  no error adds up (`list.range(0, 1, 0.1)` has 10 values, the fourth
  `0.30000000000000004` as in JavaScript and numpy). `list.linspace(start, end, n)` gives `n`
  floats from `start` to `end`, both included, `start + (i * (end - start)) / (n - 1)` as in
  MATLAB (`list.linspace(0, 1, 11)` holds `0.3`, `list.linspace(0, 360, 7)` exactly `60.0`,
  `120.0` …; huge spans in halves without overflow). Errors: `step` 0, a value that is no
  number, `nan` or infinite, a negative `n`. The name `range` follows Python and the
  `Iterator.range` proposal of JavaScript; both live in `list` because they make lists and a new
  global name could collide with a host's.
* Maps: `keys` / `values` / `entries` in insertion order; `delete` answers whether the key was
  there; `merge` makes a new map (later maps win, a key keeps its first position);
  `get(k, d)` answers `d` for a missing key.
* math: `abs`, `min`, `max`, `clamp`, `floor`, `ceil`, `round` and `trunc` keep ints as ints
  (`math.floor(7)` is `7`, `math.floor(2.5)` is `2.0`); `round` rounds halves away from zero;
  `min` / `max` take arguments or one list and answer `nan` when one is `nan`. The float
  functions ([`math.rs`](../script/math.rs)) are fdlibm in its FreeBSD / musl form on
  `script::num` (S5: or on the FPU with the same bits, [FLOAT.md](FLOAT.md)): errors below 1
  ulp, exact where the result is (`math.log2(8)` is `3.0`,
  `math.pow(2, 10)` is `1024.0`), `exp` and `pow` bit for bit like Java's `StrictMath`
  except that `pow` follows C99 where Java answers NaN (`pow(1, nan)`, `pow(-1, inf)` and
  `pow(1, inf)` are 1; `pow(x, 0)` is 1 even for `nan`); `sin` / `cos` / `tan` reduce their
  argument exactly, so `sin(1e300)` is right too. `tan`, `asin`, `acos`, `atan` and `atan2(y, x)`
  are fdlibm's as well and give Java's `StrictMath` bits; `atan2` takes FreeBSD's fix where
  `|y / x| > 2^60` and `x < 0` (π/2 rounded, fdlibm one ulp above). C99's special values:
  `asin(2)` is `nan`, `atan(inf)` π/2, `atan2(±0, -0)` ±π, `atan2(±0, +0)` ±0,
  `atan2(inf, -inf)` 3π/4. `hypot(x, y, ..)` (also of one list, like `min`) is the length of the
  vector, correctly rounded (the sum of the squares is exact, no overflow on the way:
  `hypot(1e308, 1e308)` is `1.4142135623730951e308`), `inf` when a value is infinite even
  beside `nan`, `0.0` without values; so `hypot(a, b) == hypot(a, b, 0)` always. Angles in
  degrees: `sin_deg`, `cos_deg` and `tan_deg` reduce exactly (by 360, then to the nearest
  multiple of 90, then 128 bits of π/180) and are exact wherever the result is a float: at
  multiples of 30° (`0`, `±0.5`, `±1`; `sin_deg(45)` is `sqrt(0.5)` rounded, the same as
  `cos_deg(45)`) and for `tan_deg` at multiples of 45° (`±1`, and `inf` at 90°, `-inf` at
  270°); by Niven's theorem there are no other such points. Zeros carry the signs of `sinPi`,
  `cosPi` and `tanPi` of IEEE 754-2019 (`sin_deg(-180)` is `-0.0`, `cos_deg(90)` `0.0`,
  `tan_deg(180)` `-0.0`). Elsewhere they are below 1 ulp like the others.
  `tools/script_math_check.py [--target both] [--java]` checks them against Python's `decimal`
  (and Windows against Linux, and with `--java` every function against `StrictMath`: `tan`,
  `asin`, `acos`, `atan` and `exp` bit for bit; `atan2` except the fix; `hypot` where fdlibm's
  is not correctly rounded, 6 % of random cases; `pow` at C99's special values; `sin`, `cos`
  and `log` in under 1 % of the cases and `log10` in 14 %, from FreeBSD's newer kernels).
* json: `encode` writes compact JSON (or `indent` 1 to 8 spaces per level); int and bool keys
  become their text; `nan` / `inf`, bytes, functions, colliding keys (`1` and `"1"`), data
  that contains itself and more than 64 levels throw. `decode` takes a str or bytes and makes
  maps in member order, numbers without a point or exponent ints (floats when they do not
  fit), the others floats; errors throw with the position:
  `json.decode: Hier fehlt ein Doppelpunkt (Zeile 1, Spalte 6)`.
* Errors in arguments throw a catchable `str` (German unless the host chose a language), named
  after the function and the parameter (`str.split: sep muss str sein, nicht int`,
  `list.insert: Index 5 liegt außerhalb der Liste (Länge 3)`).
* Fuel follows the work, on top of the 1 of the call: 1 per new object, 1 per 64 bytes of text
  read or written, 1 per 8 list values and 1 per 4 map entries copied or visited, 1 per
  comparison of a sort, 2 for `sqrt`, 4 for `exp log log2 log10 sin cos tan asin acos atan
  atan2 sin_deg cos_deg tan_deg` and `hypot` (plus 1 per 8 values), 8 for `pow`, 1 per float
  that `list.range` or `list.linspace` makes (on top of the list), plus what callbacks cost.
  Long operations pay as they go, so `Limits::fuel` stops a huge sort, split or JSON job in
  the middle (`ErrorKind::Fuel`, not catchable), and a list being sorted stays as it was.
* Heap: results are allocated in the VM, so `Limits::heap` holds for them (`ErrorKind::Heap`,
  not catchable), and a text or list whose size is known before it is built (`repeat`,
  `replace`, `join`, `format`, `list.range`, `list.linspace`) is checked first:
  `"x".repeat(1000000000000)` and `list.range(0, 1e18)` fail at once instead of allocating.
  JSON needs up to about three times the heap limit as temporary memory for its
  syntax tree.

**Hosts with names of their own**: `compile` checks names against `script::GLOBALS` (the host
API of JFNetworker) and only warns about others. A host with another set passes its names to
`script::compile_with(name, src, &["document", "fetch"])`: the built-ins and the standard
library are known anyway, and a name that is neither declared nor known is an error with its
line and column ("Unbekannter Name prnt – meinst du print?"), so a typing error stops the script
before it runs. `check_with(src, globals)` gives the editor's diagnostics for such a host. (S3) A
host with a description (`script::Api`, [HOST.md](HOST.md#descriptions)) compiles with
`script::compile_api(name, src, &api)`: the same program and errors, and in the same parse the
warnings `ls::check` gives (members a host type does not have, removed names, a division of two
ints), also for the modules the script imports.

**Suggestions** ("meinst du print?") name only a name that is really close to the unknown one:
one inserted, deleted or changed character or two swapped neighbours (`prnt`, `pirnt`) for names
of 3 to 5 characters, two for 6 to 8, three for longer ones, from two on with the same first
letter; a difference in case alone always (`PRINT`). Names of 1 or 2 characters get none. Members
of a host's namespace or type are compared without the namespace, with the members there only.

**A division of two ints** truncates (`7 / 2` is `3`, as in C, Rust and Go; JavaScript has only
one number). That stays (G7.2 of the direction paper), and `check` / `check_with` warn where both
sides are certainly ints ([`intdiv.rs`](../script/intdiv.rs)): int literals, `len(..)` and
`int(..)` (the built-ins, not a variable of that name), `-a` and `+ - * / %` of such values,
`a ?? b` of two, and variables whose every assignment in the file is one (`let`, `=`, `+=` …,
also in nested functions; a `let` without a value counts, `nil` throws in arithmetic) and the
variable of a `for` over `a..b`. Parameters, fields, indexes, calls and the other loop variables
never are, so the warning is never wrong within the file (a later script of `add_script` or a
host's `set_global` could still change a top-level variable unseen). Exact divisions of literals
(`6 / 2`) and by `0` get none. The message names both ways out:

```text
3:9: Warnung: Ganzzahlige Division: n / 3 schneidet ab (7 / 2 ist 3) – float(n) / 3 rechnet mit Komma, int(n / 3) schneidet ausdrücklich ab
```

`int(n / 3)` says the truncation is meant and is not warned about; `compile` ignores the warning
like every other.

## Host objects

(S2) An app gives scripts objects of its own: a shape, a page, a mesh, an element of a page, a
vector. How a host makes them is in [HOST.md](HOST.md); a script uses them like JavaScript
objects:

```js
let m = cube(1)                       // a mesh of the host
let b = m.bevel(0.1, 2)               // a method gives a new one
print(type(m), m.faces, b.faces)      // mesh 6 30
shape.text = "Hallo"                  // a property: read and set through the host
shape.text += "!"                     // get, +, set
let v = vec(1, 2, 3) * 2 + vec(0, 1, 0)   // operators of the host's value type
print(v, v.x, -v == vec(-2, -5, -6))  // vec(2.0, 5.0, 6.0) 2.0 true

btn.on("click", fn(e) {               // events: e is an object of the host
  print(e.type, e.target.name)
  e.stop()                            // whether it goes on up to the page is the host's
})
btn.off("click")                      // all functions of the event; off("click", f) one
```

* What an object has is the host's: `obj.name` reads a property, `obj.name = v` (and `+=` ..) sets
  it, `obj.m(..)` calls a method. A name it does not have throws a catchable error with the
  type's name ("mesh hat keine Eigenschaft color"), a read-only property the host's own ("shape.id
  ist nur lesbar"); errors of the host carry the line and column of the property or the call.
* `type(x)` is the host's name for the type, and (S3) so is every message that names a value's
  type ("str.split: sep muss str sein, nicht mesh", "int(…) braucht eine Zahl oder einen Text,
  nicht vec"); `print`, `str(x)` and `"${x}"` show the host's text
  (`mesh(6 Flächen)`), else `<mesh 3>` or, for a value type, `vec(1.0, 2.0, 3.0)`. Host objects
  are truthy; they cannot be map keys, indexed, iterated with `for` or written as JSON (methods of
  the host give lists where it makes sense).
* `==` of two objects compares identity (the host gives the same object for the same thing:
  `doc.find("a") == doc.find("a")`); objects of a value type (a vector, a point, a color) compare
  their type and data, so `vec(1, 2) == vec(1, 2)` and `[v].contains(w)` work. A value type's
  object never changes: `v += w` makes a new one, other variables keep the old.
* Operators (`+ - * / %`, `< <= > >=`, unary `-`) on host objects are the host's, also with the
  object on the right (`2 * v`); one it does not have throws "Der Operator + passt nicht zu vec
  und str". Maps and other script values have no operators of their own (G4.3).
* Events: `obj.on("type", f)` adds `f` (the same function twice is one listener; an event the
  object does not have throws "element hat kein Ereignis x"), `obj.off("type", f)` removes it,
  `obj.off("type")` all of the event. The host calls them when the event happens, each as a call
  of its own with fresh fuel and the limits: a listener that throws or runs too long ends alone,
  the next one runs. Whether an event goes up (shape, page, document) and what its object offers
  (`e.stop()`) is the host's.
* The editor knows the host's objects from its description (`script::Api`): completion after a
  dot, hover, signature help and warnings for members a known type does not have (below).

## Waiting: await

(S3) A long operation of the host -- a file dialog, a download, a pause -- gives a promise, and
`await` waits for its value while the app stays usable:

```js
let path = await ui.open_file("*.vsdx")   // the dialog is open, the app and its events go on
if path != nil {
  let doc = await app.open(path)
  for page in doc.pages { page.zoom = 1 }
}

let a = fetch(url1)                       // two operations at once: start both,
let b = fetch(url2)                       // then wait for each
print(await a, await b)

try {
  await net.send(msg)
} catch e {
  print("nicht gesendet:", e)            // the host rejected the promise
}
```

* `await e` is an expression with a prefix like `-` and `!`: `await f(x).y + 1` is
  `(await f(x).y) + 1`, `-await x` and `await await p` work. It may stand anywhere an expression
  may: at the top level of a script or a module, in any function, in loops, in `try`.
* `e` a promise: its value once the host has it. A promise the host rejects throws its reason at
  the `await` (`try` / `catch` catches it; uncaught, the error has the line and column of the
  `await` and the calls). Any other value: the value itself (`await 7` is `7`), as in JavaScript;
  so is a promise that is settled already.
* While it waits, the invocation (the top-level code, a call of the host, an event listener, a
  timer's callback) stands still with all its calls and variables, and other code runs: event
  listeners, other macros, timers. When the value is there, it goes on where it stopped, in the
  order the host settled the promises. Globals may have changed meanwhile, as in JavaScript.
* Functions are not marked (no `async`): a function that awaits waits together with its callers,
  and `let b = load()` gets load's result after the wait. JavaScript would need `async` and a
  second `await` for that; here the whole invocation waits.
* Where it cannot wait: in a function that `list.map`, `list.filter`, `list.reduce`, `list.sort` or
  a function of the host runs as a callback -- it runs to its end inside that call. An `await` of a
  promise that is not settled throws there ("await kann in einem Rückruf … nicht warten", with its
  position), and `check` warns where it sees it (a `fn` literal or a top-level function given to
  `.map(..)` and the like). A `for` loop can wait. Event listeners (`obj.on`) and timer callbacks
  are invocations of their own: they can wait.
* Fuel (the user's decision of 2026-11-27): `Limits::fuel` holds for each stretch of an
  invocation between two waits, so a macro that waits often -- for dialogs, the network, a host
  operation per shape -- is not ended only because it is long in all; an endless loop without a
  wait still ends with `ErrorKind::Fuel` ("… seit dem letzten await …" once it waited). The
  invocation's own count goes on over the waits: `vm.call_fuel()` and `cx.fuel()` count from
  its start (JFNetworker turns them into simulated time). A run split into slices of any size
  gives the same as one run, waits included.
* `type(p)` is `"promise"`; `print(p)` shows `<promise 3 ausstehend>`, `<promise 3 erfüllt: 42>`
  or `<promise 3 abgelehnt: "…">`. Promises come from the host (the language has no constructor
  for them yet).
* `await` is a keyword (S3): no variable or function can be called so; as a map key
  (`{await: 1}`) and a field (`m.await`) it still works.

How a host makes promises and lets waiting code go on: [HOST.md](HOST.md#long-operations-promises-and-await).
The runner `jfs` has `timer.sleep(ms, value)` for it.

## The syntax of S3

(S3) A pass over the syntax after the model of known languages (G1 d of
[RICHTUNG.md](RICHTUNG.md)); the forms are the user's of 2026-11-27, the details below. Every
script of before means what it meant: `?` alone, `name:` inside the parentheses of a call and
`for` inside a list literal were syntax errors.

```js
let size = w > 100 ? "groß" : "klein"         // a conditional expression
fn box(w, h = w, d = 1) { return w * h * d }  // defaults
print(box(2, d: 3))                           // 12: a named argument
let [x, y] = point                            // destructuring a list
let {width, height: h = 1} = opts             // .. a map (or a host object)
for [i, name] in pairs { print(i, name) }
for {name, age} in people { print(name, age) }
[a, b] = [b, a]                               // an assignment through a pattern
let m = {width, h}                            // {width: width, h: h}
let squares = [x * x for x in xs if x > 0]    // a list from a loop
```

* **The conditional** `c ? a : b`: `c` counts as for `if` (`nil` and `false` are falsy), and only
  the branch it picks runs. It binds loosest of all operators (only assignment, a statement, is
  looser): `a ?? b ? c : d` is `(a ?? b) ? c : d` and `a || b ? 1 : 2` is `(a || b) ? 1 : 2`, as
  in JavaScript. The branches are whole expressions and it is right-associative: `a ? b : c ? d
  : e` is `a ? b : (c ? d : e)`, `a ? b ? 1 : 2 : 3` works. A line that starts with `?` or `:`
  continues the one above, so long ones can be laid out on lines of their own.
* **Defaults** `fn f(a, b = 2, c = a + b)`, also in `fn` literals and inside patterns. A
  default applies when the argument is `nil`: left out or passed as `nil` (decision: JFScript
  has no `undefined` -- a left-out argument has always been `nil` and a function could not tell
  them apart, and a function that passes on what it got, `fn g(x, b) { return f(x, b) }`, should
  give `f` its default; JavaScript's `undefined` plays that part there). `false` and `0` stay.
  A default is evaluated at each call (a new `[]` every time) in the function's scope: it sees
  the parameters before it and the names around the function; a later parameter's name means
  what it means outside.
* **Named arguments** `f(x, width: 2)` come after the positional ones (decision: as in Python a
  positional argument after a named one is a syntax error -- the order stays readable and
  nothing has to guess); the same name twice is an error; the arguments are evaluated in the
  order they are written.
  * A function of the script binds them at run time by its parameters' names (the callee is a
  value): the positional ones first (extra ones are dropped, as always), each named one into its
  parameter, `nil` (so the default) in the gaps. A name that is no parameter, or one whose
  parameter already has a positional argument, throws a catchable error at the call with its
  position ("f hat keinen Parameter widht – meinst du width?", "f: der Parameter a hat schon
  ein Argument"). A parameter that is a pattern has no name. `check` warns already where the
  callee is a `fn` of the file that nothing assigns to.
  * A function or method of the host binds them by the host's description (`script::Api`,
  [HOST.md](HOST.md#named-arguments-s3)): a program of `compile_api` keeps it; the host gets
  the values by position. Without a description a named argument to a host function is an
  error -- at compile time where the call names it (`box(w: 1)`), else at run time.
  * The standard library binds them by the parameters of its descriptions (`ls::library_doc`, a
  method's object first): `math.clamp(x, lo: 0, hi: 1)`, `s.split(sep: ",", n: 2)`,
  `list.range(0, 10, step: 2)`, `json.encode(v, indent: 2)`, `l.sort(cmp: f)`, `m.get(k,
  default: 0)`, `len(x: l)`. So these names are part of the library now. A rest parameter
  (`math.min(a, ..)`) takes positional ones only. Where the call names the function, the
  compiler checks them ("math.clamp hat keinen Parameter low – meinst du lo?"), else the run.
* **Destructuring** in `let`, in parameters (`fn f([x, y], {w, h})`), in `for` (both variables:
  `for k, [a, b] in m`) and in the `for` clauses of a comprehension, nested to any depth:
  `[a, b, ...rest]` (the rest a new list of the items after them, last and a name), `{a, b: c,
  "k": d, e = 1}` (`b: c` renames, a key in quotes is any key, `= 1` a default; defaults work in
  list items too). Decisions: a missing item or key is `nil`, as a missing map key, and extra
  items are left (JavaScript's way; Python would throw); a value of the wrong type throws a
  catchable error at the pattern ("Das Muster [..] braucht eine Liste, nicht int", "Das Muster
  {..} braucht eine Map oder ein Objekt des Hosts, nicht str"); `{..}` reads a host object's
  properties through the host (`let {x, y} = v` of a vector); `[..]` takes lists only, an empty
  pattern is an error, a rest in a map pattern is not in S3. The names of a top-level pattern
  are globals; a default sees the names of the pattern before it.
  An assignment through a pattern without `let`: `[a, b] = [b, a]`, also into fields and
  indexes (`[m.x, l[i]] = v`) and nested lists, without rest and defaults; there is no `{a, b} =
  m` (a `{` at a statement's start is a block, as in JavaScript).
* **The shorthand** `{a, b}` is `{a: a, b: b}`, mixable with `k: v`; it takes names only.
* **Lists from a loop** `[e for x in xs if c]` as in Python: `if` clauses keep the rounds whose
  condition is truthy, several `for` clauses nest (`[a + b for a in xs for b in ys]`: the first
  is the outer loop), the clauses come in any order after the first `for`. A `for` clause takes
  what a `for` loop takes -- lists, maps (`for k, v in m`), ranges (`for i in 0..n`), strings,
  bytes -- and patterns. Its variables belong to the expression: the first source is read
  outside it (`[x for x in x]`), later ones see the variables before them, a closure in it
  keeps each round's value. No map comprehensions (not decided). It is compiled in line (no
  function): it can `await`, and it costs what a `for` loop with a `push` costs.

**Tools**: `tokens` marks `?` and `...` as operators; `parse_partial` keeps the tree of the rest
after a broken form; `check` resolves the names of patterns and comprehensions in their scopes
(duplicates are errors, a comprehension's variable used after it is unknown) and checks named
arguments as above; the int-division warning stays never wrong (a destructured name, a
parameter with a default and a comprehension's variable over a list are never certain ints, one
over a range is, as is `c ? 7 : 3`); the language services know the names of patterns and
comprehensions (hover, definition, references, rename: the rename of a shorthand `{a}` writes
`{a: new}`, the rename of a parameter its named arguments at the calls of its function), offer
the parameters still to name after `(` and `,` (`width:`, from a function of the script, the
host's description or the library), make a named argument's parameter the active one in
signature help and infer types through destructuring (`let {x} = v` of a `vec` is a `float`)
and comprehensions (`[box(i) for ..]` is a `list<mesh>`); the formatter lays out every form and
keeps the comments; the debugger shows destructured names as locals.

## Type annotations

(S7, G3 b of [RICHTUNG.md](RICHTUNG.md)) A script may say which types it means, in TypeScript's
form. The language stays dynamic: annotations have **no effect at run time**. `check`, `compile_api`
and the language services read them, the compiler does not.

```js
let x: int = 5
let names: list<str> = []
fn area(r: float, h?: float, scale: float = 1): float { return r * (h ?? r) * scale }
let f = fn(a: int): str { return str(a) }
fn norm({x, y}: vec): float { return math.hypot(x, y) }   // vec: a type of the host
let [a, b]: list<int> = pair
let found: str | nil = nil
```

**The grammar** ([`parse.rs`](../script/parse.rs)):

```text
let PATTERN [: TYPE] [= e]          fn [name](PARAM, ..) [: TYPE] { .. }
PARAM = PATTERN [: TYPE] [= e]  |  name? [: TYPE] [= e]
TYPE  = ALT { | ALT }               ALT = word  |  list<TYPE>  |  promise<TYPE>
```

* The type words are those of `script::Api` ([HOST.md](HOST.md#descriptions)): `int float number str
  bool bytes list map fn nil any promise`, `list<T>`, `promise<T>`, unions, and the names of the
  host's types. There are no type aliases, no types for a map's fields, no function types with
  parameters and no generics of a script; the messages say what to write instead (`map`, `fn`,
  `list<int>` for `int[]`, `int | nil` for `int?`).
* An annotation stands after a name or a whole pattern in `let` and in parameters, before the `=` of
  the value; a result's after the `)`. Inside a map pattern the `:` renames as before (`{a: b}`;
  `{x: float}` binds the name `float`), so a pattern has no types in it; `for` and `catch`
  variables have none (the list gives a loop variable its type), and in a call `name:` is a named
  argument.
* `name?` marks a parameter that a call may leave out; in the function it is `T | nil`. `name?`
  alone works too, and so does `name?: T = v` (as in a host's description; the default alone says
  as much, and in the function it is a `T`). `?` after a pattern is an error (a pattern of `nil`
  throws; it takes a default), and so is `?` in `let` (`let x: int | nil`).
* The `:` and the `|` may start a line (no statement begins with them); the type may stand on the
  next line when that is indented more than the statement. `list<list<int>>` and `let x:
  list<int>= []` work: the lexer has no `>>`, and the parser takes `>=` after a type as `>` and `=`.
  `c ? fn(a): int { 1 } : b` is a conditional with a fn literal whose result is an `int`.
* Types nest 8 deep at most (each `<` also counts as a level of `MAX_DEPTH`) and have at most 32
  words: every pass over a type is bounded.
* A syntax error in an annotation is an error like any other. A type that is missing or half typed
  is reported and left out, and the rest of the statement and the script parses on.

**What it means.** Everything about types but their syntax is a warning, never an error.

* **At run time: nothing.** The tree keeps annotations beside the patterns and functions, not as
  nodes, so the bytecode, the line table, the fuel, the output, the positions of errors and the
  traces are those of the same source with its annotations blanked out (`scripttest --only
  scripttype` compares them). `let x: int = "a"` runs, and so does a call that leaves out `r`.
  `fn half(x: float): float { return x / 2 }` gives `half(5)` as `2`: 5 stays an int.
* **An annotation is the declaration.** The inference takes it instead of guessing, also after
  assignments that would have made the type unknown before: `p.` completes inside `fn f(p: mesh)`,
  and a member `mesh` does not have is warned about. The names of an annotated pattern get what the
  type tells (`{x, y}: vec`: the properties' types; `[a, b]: list<int>`: ints). `any` is "not known".
* **Warnings** ([`typechk.rs`](../script/typechk.rs)), each where both types are known and no value
  can have both:

| Where | Example | Message |
|---|---|---|
| the value of a `let`, a default | `let x: int = "a"` | `x muss int sein, nicht str` |
| a later assignment, also `+=`, `[a, b] = [1, "x"]` | `x = 1.5` | `x muss int sein, nicht float` |
| an argument, by position or by name, of a `fn` of the file that nothing assigns to | `area("3")` | `area: r muss float sein, nicht str` |
| a left-out argument: no `?`, no default, a type without `nil` | `area()` | `area: der Parameter r fehlt` |
| `return e`, and `return` alone, which is `nil` | `return "a"` | `f soll int zurückgeben, nicht str` |
| no `return e` at all in a function whose result excludes `nil` | `fn f(): int { }` | `f soll int zurückgeben, hat aber kein return mit einem Wert` |
| (S7b) the same arguments of a `fn` of an imported module | `geo.area("3")` | `geo.area: r muss float sein, nicht str` |
| (S7b) any of these where a condition makes it certain | `if x == nil { area(x) }` | `area: r muss float sein, nicht nil` |
| a type name nobody knows, with the host's description | `let m: mehs` | `Unbekannter Typ mehs – meinst du mesh?` |

* **Certain** means: where a type is not known, nothing is said. Known are literals, operators,
  declared names and results, names whose every assignment in the file has one type, and what the
  host's description tells. Types fit as in `api::fits`: an int fits `float` and `number`, a `list`
  every `list<T>`; a `float` does not fit an `int`, also where the variable may hold an int at run
  time, because the declaration counts (`int(x)` says it). (S7b) Known are also what a condition
  tells, the results of the library and the declared names of imported modules (all three below).
  Decisions on the side of silence:
  * a value whose type is a union is warned about only when none of its types fits, so
    `let s: shape = doc.find("a")` (`shape | nil`) is fine, with an `if s != nil` around it and
    without. `number` counts as `int | float`.
  * of `c ? a : b` each branch is looked at alone, of `a ?? b` the `b` and what `a` is besides
    `nil`, of a list literal for a `list<T>` each item (`xs[1] muss int sein, nicht str`), of
    `[e for ..]` the `e`.
  * `nil` fits a parameter with `?` or a default (the default applies).
  * `let x: int` without a value gets no warning: it is assigned later, as in TypeScript.
  * A function with some `return e` gets none for falling off its end: whether it does can depend on
    values (`if a < 0 { .. } else if a >= 0 { .. }`). One without any gets none either when it
    throws somewhere or has a `while true`, (S7b) or when its last statement calls a `fn` of the
    file, assigned nowhere, that has no `return` and throws as its last statement
    (`fn todo(): int { fail("x") }`).
  * A type name that is neither the language's nor described may be a host type nobody described:
    without the description it is no warning, and it never clashes with anything.
  * With syntax errors in the file only declared types count (a statement that did not parse may be
    an assignment), without conditions and modules, and the lines of an error get no warning.
  * The int-division warning ignores annotations: a parameter `n: int` is no proof that it is one at
    run time.

**What conditions tell** (S7b, [`narrow.rs`](../script/narrow.rs)). In a script with annotations a
variable has the type that a condition around it leaves:

```js
fn show(x: int | str | nil, f?: fn) {
  if x == nil { return }              // after it x is int | str
  if type(x) == "int" {
    print(x + 1)                      // an int
  } else {
    print(x.upper())                  // a str; x.push(1) is not offered
  }
  while f && f(x) { }                 // f is a fn on the right side of && and in the body
}
```

* Conditions about one variable: `x != nil`, `x == nil` (either side), `x` and `!x` (`nil` and
  `false` are falsy, nothing else), `type(x) == "int"` and `!=` with a literal (the language's names
  and the host's types; `type` must be the built-in), and those with `&&`, `||`, `!` and
  parentheses.
* They hold in the blocks of `if`, `else if` and `else`, the body of `while`, the branches of
  `c ? a : b`, the right side of `&&` and `||`, what a comprehension's `if` guards, and in the rest
  of the block after an `if` whose branch ends with `return`, `throw`, `break` or `continue`.
* They end at the next assignment to the variable (also `+=` and `[x, y] = ..`) and before a loop
  that assigns it anywhere. A variable that another function writes is never narrowed, nor one that
  a function shares with its other calls and writes: a call or an `await` in between could change
  it. A nested function keeps a fact only when nothing assigns the variable. A top-level `let` gives
  functions only what a `nil` cannot pass (they may run before it).
* An assignment is checked against the declared type, not the narrowed one, and a `T | nil` goes
  into a `T` without a warning, with a condition and without. When nothing can pass (`x: int` and
  `x == nil`), the type is not known and nothing is warned about.
* This is no control flow graph: `x = 5` tells nothing about what comes after it, a `while` nothing
  about what comes after it, `m.x != nil` and `x == y` tell nothing.

**The results of the library** (S7b, the column in [`lsdoc.rs`](../script/lsdoc.rs)):
`"a,b".split(",")` is a `list<str>`, `"abc".find("b")` an `int | nil`, `math.sqrt(x)` and `math.pi`
are `float`, `list.range(3)` is a `list<int>`; `sort`, `reverse`, `filter` and `slice` of a
`list<T>` give a `list<T>`, `pop` a `T | nil`. `abs`, `min`, `max`, `clamp`, `floor`, `ceil`,
`round` and `trunc` are `int` when every argument is one, else `number` (a declared `float` may hold
an int, which stays one). What the values decide is not known (`map.get`, `reduce`, `json.decode`).
Every entry is run in the VM (`scripttest --only scripttype`). Only results are known: the arguments
of library calls are not checked. For the warnings, not for completion and hover:

* The items of a list in a variable **without an annotation** count only when no use of the variable
  in the file changes the list or hands it on (`xs.push(..)`, `xs[0] = ..`, `f(xs)`, `let ys = xs`,
  `return xs`; [`kept.rs`](../script/kept.rs)), and the items of a list in such a list never.
  `let xs: list<str> = ..` says it.
* The names of `let [a, b] = xs` without an annotation are `T | nil` (an item that is not there is
  `nil`), one with a default has a type only when the default is of the same.
* A method of a map is not known (`m.keys()` may be a `fn` under the key `keys`); `map.keys(m)` is.

**Imported modules** (S7b, [`lsmod.rs`](../script/lsmod.rs)): with a reader of files
(`ls::Context::load`; `jfs --check` and the editor of `jfscript-ide` have one, `compile_api` and the
run none, so they change nothing), in a script with
annotations, for a top-level `let m = import("x.jfs")` that nothing assigns:

* `m.f(..)` is checked against the annotations of `f` as a call in the same file is, and has `f`'s
  declared result, when nothing in its file assigns `f`. `m.x` has the declared type of an annotated
  `let` with a value (without one it is `nil` in the map, see
  [Modules](#the-runner-the-services-modules-the-debugger)).
* The map is an ordinary one that every importer gets. So nothing is known of any module when one of
  the files that the imports lead to, the script included, changes such a map or hands it on
  (`m.f = g`, `m.delete("f")`, `g(m)`, `let n = m`), imports a path that is no literal, or cannot be
  read. Each file is read once per check, at most 32 of them with 512 KB in all; a circle of imports
  ends there.
* A module with syntax errors or without annotations, and names that start with `_`, are not known.

**Tools.** `tokens` marks type words as `TokKind::Type` (class `TokClass::Type`), also `nil` and
`fn`, and the `|` between them as an operator; completion offers the types after the `:`, `<` and `|`
of an annotation (the host's first) and the members of annotated names, of results and of what
comes out of them -- with the description, and without one for `str`, `list`, `map` and `bytes`;
hover and signature help show declarations as written (`fn area(r: float, h?: float, scale: float =
1): float`, `h?: float`, an imported module's too) and tell what a type word is. Type words are no
variables: definition, references, rename, the outline's names and folding ignore them. The
formatter writes `name: T`, `name?: T = v`, `): T {`, `list<T>`, `A | B`. In a script with at least
one annotation the services and checks also know (S7b) the results of the library, what conditions
tell (hover shows the type a name has where it stands: `x: int` inside `if x != nil` for an `x?: int`)
and the declared names of imported modules, what `a ?? b` takes away, and -- without a description --
the types of all names; a script without any is treated exactly as before.

## The runner, the services, modules, the debugger

**The runner `jfs`** ([`apps/jfs`](../jfs/README.md)) runs scripts on the command line:

```sh
jfs hello.jfs Anna Ben                  # config.args = ["Anna", "Ben"]
jfs -e "print([3, 1, 2].sort())"        # a one-liner; "-" reads the script from stdin
jfs --check hello.jfs                   # only the diagnostics: hello.jfs:4:1: Fehler: …
jfs --virtual-time --seed 7 sim.jfs     # timers without waiting, rand() reproducible
jfs --disk store.json -c port=7000 --fuel 0 --heap 64M server.jfs
```

Its console host answers the names of `GLOBALS`: `print` to stdout, `log` to stderr, `now`,
`rand`, `config` (from `JFS_CONFIG`, `--config K=V` and `--env NAME`), `timer` (an event loop on
the real clock or with `--virtual-time` a virtual one; the program ends when no timer and no
callback is left, or at `--until MS`) and `disk` (in memory, or in a JSON file with
`--disk FILE`); `net`, `dns`, `http` and `metrics` throw a catchable error. So a script that
uses only the standard library, `print`, `log` and `timer` runs the same in JFNetworker and in
`jfs`. The limits come from `--fuel`, `--heap`, `--depth` and `--stack` (else
`Limits::default()`). Errors of the compiler and of the run go to stderr with file, line,
column, the source line and the calls; exit code 1 (2 for a wrong command line). Warnings of
host functions (`cx.warn`; the runner's own: `timer.every` below 10 µs) go to stderr as
`FILE:LINE:COL: Warnung: …` in order with the log lines and leave the exit code. Its tests
are example scripts with their expected stdout, stderr, exit code and files
(`apps/jfs/tests/cases/*.test`), run by `python build_rs.py test jfs` on Windows and Linux.

**Language services and the formatter** ([`script::ls`](../script/ls.rs),
[`script::fmt`](../script/fmt.rs)) are what an editor or IDE needs, without editor types:
positions are bytes into the source, results carry `Span`s (lines and columns from 1). They
work on code that does not parse (what `parse_partial` made of it), so completion and hover
keep working while a line is half typed.

```rust
use script::ls::{self, CompleteCx, HostItem};

// the host's names with a short description (JFNetworker: workspace/devwin/scriptls.rs)
let host = [
    HostItem { name: "net.listen", params: Some("port, handlers"), doc: "Wartet auf TCP-Verbindungen" },
    HostItem { name: "config", params: None, doc: "Die Einstellungen des Dienstes" },
];
let load = |path: &str| fs_read(path);                  // the text of import("path"), if any
let cx = CompleteCx { host: &host, load: Some(&load) };

let c = ls::complete(src, caret, &cx);                   // items for src[c.start..c.end]
for i in &c.items { show(&i.label, i.kind, &i.detail, &i.doc); }
let h = ls::hover(src, at, &cx);                         // "fn greet(name)\nFunktion\n<doc>"
let s = ls::signature(src, caret, &cx);                  // "greet(name, greeting)", active 1
let d = ls::definition(src, at, &cx);                    // Location { path: None, span }
let r = ls::references(src, at);                         // the declaration and every use
let e = ls::rename(src, at, "count")?;                   // Vec<Edit> or a reason
let new_src = ls::apply(src, &e);
let folds = ls::folding(src);                            // Fold { line, end, kind }
let outline = ls::symbols(src);                          // fns (nested ones as children), lets
let tidy = script::fmt::format(src)?;                    // or the syntax errors
```

* (S2) A host with a description (`script::Api`, [HOST.md](HOST.md#descriptions)) passes
  `ls::Context::new(&api)` instead of a `CompleteCx` (the functions take either): completion
  after a dot then lists the members of the host type the code before it has (a host value, a
  function's or method's result, a property, a chain, a `let` of one, a `for` over a `list<T>`,
  the parameter of a listener), hover shows declarations with types (`mesh.bevel(width: float,
  segments: int = 1): mesh`, `let m: mesh`), signature help the typed parameters, and
  `ls::check(src, &cx)` warns about members the type does not have. Where the type is not known,
  everything is as without a description.
* The index (`ls::index`) follows the scope rules of `ast.rs`: top-level `let` and `fn` are the
  script's globals (visible in every function, in top-level code after the `let` ran), a block's
  `fn`s in the whole block, a `let` from the next statement on, parameters around the body, `for`
  and `catch` variables around their block; an inner declaration shadows. `Index::at(pos)` is
  the symbol of a name, `Index::resolve(name, pos)` the one a name would mean there.
* (S7) `Symbol` has the declared type (`declared`), `optional` for `name?` and a fn's result
  (`ret`); `params` are the labels with their types. The types themselves: [Type
  annotations](#type-annotations).
* Doc comments are the `///` lines right above a `fn` or `let`. Hover shows the signature
  (`fn greet(name)`, `let f = fn(a, b)`, `let m = import("x.jfs")`), the kind ("Parameter von
  greet", "lokale Variable in handle") and the doc; for the library and the host their
  description (`ls::library_doc(name)` has the library's, in our own words, German or English).
* Completion ranks the exact-case prefix first, then by kind: names in scope (locals before
  the script's globals), the host's names, the built-ins and library modules, keywords (the
  statement keywords only where a statement may start, `else` / `catch` after a `}`, `in` after
  `for x`). After a dot: the members of a host namespace or a library module, the top-level
  names of an imported module (through `CompleteCx::load`), the methods of `str` / `list` /
  `map` / `bytes` when a literal or a known call tells the type (`let s = "a"`, `.split(..)`),
  else of all four (a method on several types lists their signatures). Nothing in comments and
  strings; in `${..}` as in code.
* `rename` refuses keywords, invalid names, a name declared in the same scope, a rename that
  would change what any name means (it resolves the renamed source again and compares), and
  code with syntax errors (statements that did not parse would be missed).
* `fmt::format` (two blanks per level; `format_with(src, "    ")`): one statement per line, the
  `{` of a block on its line, `else` / `catch` after the `}`, indentation by the open brackets
  plus one level for a continued statement, blanks around operators and after `,` and `:`,
  none inside brackets; (S3) blanks around the `?` and `:` of a conditional (a line that starts
  with one is a continued one), none after the `...` of a rest, `{a, b}` stays a shorthand; the
  line breaks inside expressions, comments and up to one blank line
  stay. It refuses code with syntax errors, and it checks that the tree of its result equals
  the original's (`Program::sexpr`) -- so the compiled program is the same. Idempotent.
* Tests: `coretest --only scriptls` (definitions and references with shadowing, closures, loops;
  rename and its refusals; completion in scope, after a dot, of an import and on broken code;
  hover; signature help; folding; the outline; the formatter on every syntax form, idempotent,
  the same code).
**Scripts of one VM** ([`module.rs`](../script/module.rs)), as a page has several `<script>`
elements: `vm.add_script(name, src)` links a further script while the VM is idle, then `run()` runs
its top-level code with fresh fuel. Their top-level names are one scope: a script sees the `fn`s and
`let`s of the program and of the scripts before it, the same variables, and a name it declares again
is that variable; it does not see the names of a later one. It is compiled the way the program was
(`compile_with`: an unknown name is an error). `Err` gives its diagnostics and the VM goes on as it
was; an error while it runs ends only that invocation, and errors and traces name each script's file.

```rust
let stub = script::compile_with("", "", HOST_NAMES)?;
let mut vm = Vm::new(&stub, limits);
vm.run(&mut host, u64::MAX);                     // the empty program
for (name, src) in scripts {
    match vm.add_script(name, src) {
        Ok(()) => { vm.run(&mut host, u64::MAX); }   // Done or Error; the next one runs anyway
        Err(diags) => report(&diags),
    }
}
```

**Modules** ([`module.rs`](../script/module.rs)): `import(path)` is a function, not
syntax. It gives the top-level names of another file as a map -- its `fn`s and `let`s, without
the names that start with `_` -- with the values they have when the module's code has run:

```js
// lib/util.jfs
let _calls = 0                          // private: not in the map
fn shout(s) { _calls += 1; return s.upper() + "!" }
fn calls() { return _calls }            // the module's functions see its globals as they change

// main.jfs
let util = import("lib/util.jfs")       // relative to this file
print(util.shout("hallo"), util.calls())   // HALLO! 1
```

The host reads the files: `Host::load(cx, path) -> Result<String, String>` (the source, or the
German reason; the default has no modules). The VM resolves a relative path against the
importing file's directory, normalises it (`/` between the parts, a `\` counts as one, no `.`
or `..`) and runs each path once per VM: the first import compiles the file the way the
program was compiled (`compile_named`, or `compile_with` with the same host names), links its
code behind the VM's own and runs its top-level code as a call inside the importing
invocation, with the same fuel, limits, heap and output, so it yields, pauses and steps like
any call; later imports give the same map. Errors are catchable strings: a cycle
(`Zyklischer Import: a.jfs → b.jfs → a.jfs`), a missing file (`Modul lib/x.jfs: die Datei gibt
es nicht`), a module that does not compile (`lib/x.jfs:3:9: Hier fehlt …`; uncaught, the
`Error` has the module's file, line and column). A module whose top-level code throws is
forgotten, the next import runs it again. From now on `Diagnostic`, `Error` and `TraceLine`
carry a `file`; `Error`'s text names it only where a call is in another file than the error,
so messages of single files stay as they were. The program's own host values (`config`) hold
for its modules too. `script::check` stays per file: a module's members are dynamic.

**The debug interface** ([`debug.rs`](../script/debug.rs)) has no UI; the runner's
`--debug` and JFNetworker's script services build on it. The compiler keeps a line table
(`Program::line_table()`: every instruction's function, line, column and whether a statement
starts there; `break_lines()` lists the lines a breakpoint can stop at), the locals of every
function with the instructions where they are visible, and the names of upvalues.

```rust
use script::{PauseReason, Status, Step};

vm.set_breakpoint("lib/util.jfs", 7, None)?;          // also before the module is loaded
vm.set_breakpoint("main.jfs", 12, Some("n > 100"))?;  // a condition in jfs
loop {
    match vm.run(&mut host, 10_000) {
        Status::Paused(p) => {                          // before the statement of p.line
            for f in vm.frames() { show(&f.func, &f.file, f.line) }   // innermost first
            for (name, v) in vm.locals(0) { show_var(&name, &vm.preview(v, 80)) }
            let x = vm.eval(0, "n * 2 + len(items)");  // read-only, no calls, fuel unchanged
            vm.step(Step::Over);                        // Into, Over, Out; or nothing: continue
        }
        Status::Yielded => {}
        Status::Done(_) | Status::Error(_) => break,
    }
}
vm.request_pause();                                     // stops at the next statement
```

* Stops: before a statement (the first one of a line; a `for` loop's head and a `while` loop's
  condition each round) and, while stepping, at the first instruction after a return from the
  function the step began in, also when an exception leaves it. `Into` stops at the next
  statement anywhere, `Over` at the next one of this function or a caller, `Out` back in the
  caller; breakpoints stop meanwhile. A breakpoint on a line without a statement stops at the
  next line with one; one whose condition fails stops with `Pause::error`. A pause ends the
  step, and so does the end of the invocation.
* `run` returns `Status::Paused(Pause { reason, file, line, col, breakpoint, error })` also in
  the middle of its fuel; the next `run` goes on from there, and a run that pauses equals one
  that does not (result, output, fuel). Code a native runs through `Cx::call` (a callback of
  `list.map` or `list.sort`) never stops: the native is in the middle of its work.
* Inspecting: `frames()`, `locals(i)` (an inner variable hides an outer one), `upvalues(i)`,
  `frame_globals(i)` and `globals_of(file)` (the private `_` ones too), `modules()`,
  `repr(v)` / `preview(v, max)` / `children(v)` for a variables view that expands lists and
  maps; `eval(i, expr)` knows literals, the names of the frame, operators, fields, indexes
  and `len`, `str`, `type`, `int`, `float`, (S3) `await` of a settled promise (one that is not
  settled is an error: the expression does not wait). `script::debug::check_expr` checks a
  condition.
* (S3) A step goes with its invocation across an `await`: while it waits, other invocations run
  without stopping for it; after `vm.wake()` it stops where it would have without the wait
  (`Over` across `let x = await f()`: at the next statement), and `frames`, `locals` and `eval`
  show the woken invocation.
* Cost: without a breakpoint, step or pause request the VM runs as without a debugger (`run`
  uses the instruction loop as it is; `coretest --bench vm` measures it); with one, `run`
  drives it one instruction at a time and checks the statement starts and breakpoints in
  between, about four times slower.

**Tests in jfs**: `assert(cond, msg)` throws `Annahme verletzt: msg` when `cond` is falsy;
`assert_eq(a, b, msg)` compares numbers and texts as `==` does and lists and maps by their
content (maps in any order) and throws `msg: erwartet B, ist A` with both values as in a list.
`jfs --test FILE…` runs every top-level function `test_*` of the files in a fresh VM (the
top-level code first, so each test has fresh globals and modules; then its timers on the
virtual clock, at most 60 s or `--until`) and prints `ok` or `FEHLER` with file, line, column,
message and what the test printed, then the count; exit code 1 when a test failed or there was
none. `jfs --debug FILE` is a small console debugger on standard input (`break FILE:LINE [if
COND]`, `run`, `step`, `next`, `finish`, `continue`, `print EXPR`, `bt`, `locals`, `quit`).
Tests: `coretest --only scriptmod` (modules, the line table, breakpoints and every step kind
through recursion, closures, `try` / `catch` and module boundaries, a pause in the middle of
the fuel, paused runs equal to uninterrupted ones, the stack, `eval`, `assert`, the benchmark's
programs with and without a debugger) and the runner's cases.
