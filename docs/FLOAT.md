# Hardware float (S5)

(S5, decision G2 b of [RICHTUNG.md](RICHTUNG.md)) JFScript computes `+ − × ÷` and the square root
of floats on the processor's floating-point unit, every NaN made one NaN, because the results are
bit for bit those of the integer implementation `script::num` that it used before, on every target.
This page has the rule, the guard, the proof and how to run the proof on each target.

## What runs where

| Work | Since S5 | Before |
| --- | --- | --- |
| `+ − × ÷` of floats, of an int with a float | FPU, then the NaN rule ([`fpu.rs`](../script/fpu.rs)) | `num` |
| `math.sqrt` | FPU on x86-64 and ARM64 (`sqrtsd` / `fsqrt` through JFLib's `rt::fx::sqrtd`); `num::sqrt` on wasm32 and Android x86-64, where `rt` has no instruction either | `num` |
| int → float (`float(i)`, an int meeting a float, the math functions' arguments) | FPU (`cvtsi2sd` / `scvtf` / `f64.convert_i64_s`, rounded to nearest) | `num` |
| float → int (`int(x)`) | FPU (`as` after a range check: `None` for NaN, ±inf, outside i64) | `num` |
| `math.exp`, `log`, `log2`, `log10`, `pow`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sin_deg`, `cos_deg`, `tan_deg`, `round` | fdlibm over the FPU (`math::hard`) | fdlibm over `num` (`math::soft`) |
| `list.range`, `list.linspace` with floats | FPU | `num` |
| `%` of floats (fmod), comparisons, `floor`, `ceil`, `trunc`, `abs`, unary minus, `math.hypot`, `math.min` / `max` / `clamp` | `num` (unchanged) | `num` |
| parsing (`float("1.5")`, literals, JSON) and formatting | core's: integer arithmetic, and an exact fast path whose operands and results are normal (flush to zero cannot touch it); `num::fmt` picks the notation by the bits (below) | the same |
| the debugger's evaluator, a host's own float work | `num` (unchanged) | `num` |

Why the rest stays: `%` has no instruction on any target (Rust's `%` calls a libm `fmod`); the
comparisons, `floor` .. and the unary minus are a few integer operations on the bits, as fast as
the FPU and blind to its modes; `hypot` sums the squares exactly in integers. `math::soft` (the
same as `script::math::exp` ..) and `script::num` stay public as the reference.

## The NaN rule

Every operation that gives a NaN gives **`0x7FF8_0000_0000_0000`** -- positive, the quiet bit, no
payload (`num::NAN`, what `num` always returned): a NaN operand (any sign, any payload, quiet or
signalling), `inf − inf`, `0 × inf`, `0 / 0`, `inf / inf`, `sqrt` of a negative number or of
`-inf`. x86-64 makes `0xFFF8..` (negative), ARM64 and wasm keep a payload or not as they like, and
LLVM may change NaN bits; `fpu.rs` replaces any NaN result (`x != x`) with the one NaN after
**every** operation, including each step inside the math functions. The result passes
`core::hint::black_box` before the test: LLVM takes an operation that gives a NaN to give any NaN,
so it may fold `isnan(op) ? NAN : op` to `op` and keep the hardware's NaN. Rust 1.98's LLVM did so
for the square root (CI on 2026-11-29: `0xFFF8..` instead of `0x7FF8..` in the corpus' sqrt of
negative numbers; Rust 1.100 did not). The barrier costs about 3 % on three float operations, 14 %
on `math.sin` and a third on `pow` with `exp` (each step of fdlibm passes it); the numbers under
[Speed](#speed) are from before it. Zeros keep IEEE's signs with
rounding to nearest, as `num` does: `x + (−x) = +0`, `−0 + −0 = −0`, `−0 × 5 = −0`,
`sqrt(−0) = −0`. Unary minus and `math.abs` of a NaN give the one NaN as before.

## Why the bits are the same

IEEE 754 defines `+ − × ÷` and `sqrt` as the exact result, rounded once (to nearest, ties to even);
`num` computes exactly that with integers, with IEEE's special values. So with rounding to
nearest, subnormals kept and no fused multiply-add, every finite result and every infinity is the
same; only the NaN bits are free, and the rule removes that. The conversions are the same:
int → float rounds once to nearest, float → int truncates. The fdlibm ports read every operation
through one module (`fdlibm.rs`, included twice: with `fp` = `num` in `math::soft`, with `fp` =
`fpu` in `math::hard`), and their branches look only at the bits of results, so equal bits for each
operation give equal bits for each function.

The requirements, and how they are met:

* **Rounding to nearest-even, no flush to zero, no denormals-are-zero:** the default of every
  target (x86-64 MXCSR, ARM64 FPCR, wasm has no modes at all). A host thread can change it; the
  probe below catches that.
* **No fused multiply-add:** Rust never contracts `a * b + c` (LLVM gets no `contract` flag),
  whatever the target features; nothing in the crate calls `mul_add`. `-C target-cpu=native` makes
  FMA available but does not fuse.
* **No x87:** x86-64 computes with SSE2, ARM64 with its FPU, wasm32 with its own f64; 32-bit x86
  is no target.
* **The compiler folds constants correctly:** LLVM rounds constant expressions like IEEE (to
  nearest, subnormals kept); the probe and the corpus pass their operands through
  `core::hint::black_box`, so they ask the FPU and not the compiler.

## The guard

`fpu::probe()` computes six cases on the FPU and compares the bits with what `num` gives (the
group `scriptfloat` checks that the cases are `num`'s):

| Case | Right | Catches |
| --- | --- | --- |
| `2^-1074 + 2^-1074` | `2^-1073` | flush to zero (0) and denormals-are-zero (0) |
| `2^-1022 − 2^-1074` | the largest subnormal | flush to zero (0), denormals-are-zero (`2^-1022`) |
| `1 + 2^-53` | `1` | rounding upwards (`1 + 2^-52`) |
| `(1 + 2^-52) + 2^-53` | `1 + 2^-51` | rounding down or towards zero (`1 + 2^-52`) |
| `−(1 + 2^-52) − 2^-53` | `−(1 + 2^-51)` | rounding up or towards zero |
| `inf − inf` | `0x7FF8…` | the NaN rule |

Flush to zero, denormals-are-zero and the rounding mode are modes of the thread that hold for
every operation (x86-64: MXCSR, ARM64: FPCR, also ARM's FIZ / AH; wasm has none), so additions and
subtractions show them. A first version also multiplied, divided, took a root and converted with
subnormals: the same verdict, but a subnormal product costs this Ryzen tens of cycles (37 ns per
probe against about 8 ns now; `scripttest --bench vm` prints the cost).

**When:** the VM forgets the probe's verdict when a run starts (so for every slice, `emit` and
`wake`), when a native calls back into the script (`cx.call`) and after every call into the host
(natives, properties, methods, operators, `listen`, `load`), because only code on the thread can
change its modes, and a host function may load a library built with `-ffast-math` or call a driver
that sets them. The next float operation then probes. A run without float work never probes, and a
host call costs nothing extra (probing right after each call would add the 8 ns, about 7 % of a
call to the host).

**What happens:** a passed probe lets the VM compute on the FPU until it forgets the verdict; a
failed one keeps it on `num` until a probe passes again. The results are the same either way, only
the speed differs; the output and the fuel do not change (`scriptfloat` runs a float-heavy script
with flush to zero set before the run and set by a host function in the middle of it). Not
covered: `Host::to_str` and `Host::drop` must leave the modes alone (the VM does not probe after
them; [HOST.md](HOST.md#floating-point-on-the-hosts-threads-s5) says what hosts must do).
`vm.set_hardware_float(false)` keeps a VM on `num` for good; `vm.hardware_float()` tells the last
probe's verdict.

Why a probe and not a look at MXCSR / FPCR: the crate has no `unsafe` code (`#![forbid(unsafe_code)]`);
a probe needs none, tests what the FPU really does (also modes nobody thought of, such as ARM's
alternative handling), and works the same on every target. Why at these points and not per
operation: a thread's modes change only through code on the thread, and these are the points where
other code had control.

**Found on the way:** `num::fmt` chose between `1e-323` and `0.000…01` with `{:?}`, which decides
by comparing floats -- a thread with denormals-are-zero printed subnormals the long way (and the
output's length changed the fuel of `print`). It decides by the bits now; on a normal thread
nothing changes.

## The proof

`script::fpu::corpus(scale)` ([`fpucorpus.rs`](../script/fpucorpus.rs)) runs every operation
through `num` and through `fpu`, counts the operations whose bits differ and prints a checksum
(FNV-1a over the bits of every `fpu` result, in order). It is deterministic (a fixed seed), so the
checksum is the same on every target where the probe passes. Scale 1:

| Kind | Operations | What |
| --- | ---: | --- |
| random bits | 5 000 000 | pairs of random 64-bit patterns through `+ − × ÷` and `sqrt` (NaNs with payloads, subnormals, everything) |
| normals | 5 000 000 | random normal values, half the pairs with close exponents (cancellation) |
| subnormals | 2 500 000 | a subnormal with a subnormal, a small normal, a value near 1 or a large one |
| boundaries | 662 806 | ±0, ±inf, NaNs (quiet, signalling, payloads, both signs), ±max, ±min normal, ±smallest and largest subnormal, 1 ± ulp, 2^53, ±2^63 ..: every pair, each against 2000 random values, their roots and conversions |
| halfway | 6 300 000 | sums and products exactly halfway between two floats (ties) and next to them, also just below 2^1024 and in the subnormal range; quotients and roots next to a halfway point (exact ties are impossible there); i64 → f64 ties |
| over/underflow | 2 400 000 | products and quotients near 2^1024 and near 2^-1022 .. 2^-1080, sums near the largest float |
| sqrt | 1 000 000 | random bits, subnormals, exact squares and their neighbours, values near 1, 2 and 4 |
| conversions | 2 500 000 | i64 → f64 near ±2^53 and ±2^63, random, every magnitude; f64 → i64 near ±2^63 and ±2^53, fractions, random bits |
| math | 643 936 | `math::soft` against `math::hard` for the 16 functions: the boundaries (every pair for `pow` and `atan2`) and 40 000 arguments each |
| **all** | **26 006 742** | **checksum `06abf733bef1c7a6`, 0 differ** |

A check of the check: with the NaN rule taken out, 151 232 of 2.6 million operations of scale 0
differ (and the probe fails); with flush to zero set, the corpus differs as well (`scriptfloat`
checks that).

### Results

Checksums: scale 0 (2 610 342 operations) **`d2f48452d08b8c1b`**, scale 1 (26 006 742)
**`06abf733bef1c7a6`**, scale 4 (103 994 742) **`0d675e3ff9f42eb8`**.

| Target | Machine | Program | Scales | Differ | Time of scale 1 |
| --- | --- | --- | --- | ---: | ---: |
| x86-64 Windows 11 | Ryzen 5 3600 | `scripttest --float-corpus` (release) | 0, 1, 4 | 0 | 3.2 s |
| x86-64 Linux (WSL, Ubuntu 24.04) | the same | `scripttest` from `linux_test.py` (debug) | 0, 1, 4 | 0 | 3.7 s |
| wasm32 in Node 22.17 | the same | `floatcorpus.wasm` + `run.mjs` | 0, 1, 4 | 0 | 11.5 s |
| x86-64 Windows, with std | the same | `floatcorpus.exe` | 0 | 0 | 0.3 s (scale 0) |
| ARM64 macOS 27.2 | Mac mini M2 | `scripttest --float-corpus` (release, built there), `--only scriptfloat` 19 of 19 | 0, 1 | 0 | 0.95 s |
| Android ARM64 (arm64-v8a) | Samsung A56 (SM-A566B) | `floatcorpus` over `adb shell` | 0, 1 | 0 | 1.2 s |
| Android x86-64 (the emulator, API 35) | the Ryzen | `floatcorpus` over `adb shell` | 0, 1 | 0 | 5.3 s |
| ARM64 Linux (the VM in WSL) | -- | `scripttest`, cross-built (below) | not run: the VM booted into emergency mode without its original start script; ARM64 is covered by the two real ARM64 devices above, the VM would only test qemu's emulation | | |

(Measured on 2026-11-29 while other sessions loaded the machine to about 80 %; the times vary
by a factor of up to 1.5 between runs. On wasm32 the square root is `num::sqrt` itself, so its
cases there compare `num` with `num`.)

### Running it

The report ends with `all … 0 differ, checksum 06abf733bef1c7a6`; the exit code is 0 only with no
difference and a passed probe. `SCALE` (after the flag) multiplies the corpus; 0 runs a tenth.

**Windows, Linux, macOS (x86-64 and ARM64):** `scripttest` prints it.

```sh
cargo run --release -p scripttest -- --float-corpus        # in the repository (also on the Mac mini)
cargo run --release -p scripttest -- --only scriptfloat    # the checks of the guard (they set FTZ / FPCR.FZ for a moment)
python -u tools/linux_test.py                              # Linux from Windows: builds target/x86_64-unknown-linux-gnu
wsl -d Ubuntu-24.04 -e target/x86_64-unknown-linux-gnu/debug/scripttest --float-corpus
```

**ARM64 Linux (a VM, a Raspberry Pi):** one file that needs only the system's glibc
(`/lib/ld-linux-aarch64.so.1`, `libc.so.6`), cross-built on Windows with rust-lld as
`linux_test.py` does for x86-64:

```sh
cargo build --release -p scripttest --target aarch64-unknown-linux-gnu --config "target.aarch64-unknown-linux-gnu.rustflags=['-C','linker=rust-lld','-C','linker-flavor=ld.lld']"
scp -P 2222 target/aarch64-unknown-linux-gnu/release/scripttest user@localhost:   # copy it to the machine
./scripttest --float-corpus                                                      # there
./scripttest --only scriptfloat                                                  # the guard there too (FPCR.FZ)
```

**Android (the emulator x86-64, a phone ARM64):** JFLib's runtime starts no console program on
Android (the app's Java side starts it), so `tools/floatcorpus` is the corpus as a plain program
with std, linked by the NDK's clang (NDK r29 under `%LOCALAPPDATA%\Android\Sdk\ndk`, as JFLib's
`tools/android.py` finds it):

```sh
cd tools/floatcorpus
set NDK=%LOCALAPPDATA%\Android\Sdk\ndk\29.0.14206865\toolchains\llvm\prebuilt\windows-x86_64\bin
cargo build --release --target aarch64-linux-android --config "target.aarch64-linux-android.linker='%NDK%\aarch64-linux-android26-clang.cmd'"
cargo build --release --target x86_64-linux-android --config "target.x86_64-linux-android.linker='%NDK%\x86_64-linux-android26-clang.cmd'"
adb push target/aarch64-linux-android/release/floatcorpus /data/local/tmp/     # the A56 (x86_64-linux-android for the emulator)
adb shell chmod 755 /data/local/tmp/floatcorpus
adb shell /data/local/tmp/floatcorpus          # scale 1; `floatcorpus 0` for a quick tenth
```

Both are position-independent executables for Android 8 (API 26) and later that need only
`libc.so` and `libdl.so` (checked with `llvm-readelf`); the program uses std, so std's allocator
and panic handler stand in for those of JFLib's runtime (`jflib-rt` with its feature `std`).

**wasm32 in Node:** the same crate as a module; `run.mjs` loads it and prints the report.

```sh
cd tools/floatcorpus
cargo rustc --release --lib --crate-type cdylib --target wasm32-unknown-unknown
node run.mjs                          # or: node tools/floatcorpus/run.mjs 1 path/to/floatcorpus.wasm
```

`floatcorpus` runs on the desktop too (`cargo run --release` in `tools/floatcorpus`), with the same
report.

## Speed

Measured on 2026-11-29 on a Ryzen 5 3600 under Windows 11, release builds of `origin/main`
(1641228, before) and of this branch (after), run in turns; the machine was about 80 % busy with
other sessions (an Android emulator, builds), so the numbers are noisy: the same program against a
copy of itself differed by up to 17 % (best of 8 rounds) and 36 % (median).

Float work, `jfs` (the loop times itself with `now()`; best of 7 rounds, ns per round; the results
were the same bits):

| Loop | Rounds | Before | After | After / before |
| --- | ---: | ---: | ---: | ---: |
| empty (`s = i`) | 3 000 000 | 32.6 | 32.0 | 0.98 |
| three int operations (`s = (s + i * 3) % 1000`) | 3 000 000 | 81.3 | 87.1 | 1.07 |
| three float operations (`x = x * 0.999 + y / 3.0`) | 3 000 000 | 161.5 | 105.7 | 0.65 |
| with an int (`s = s * 0.5 + i * 0.25`) | 3 000 000 | 134.5 | 104.1 | 0.77 |
| `s += math.sin(i * 0.001)` | 300 000 | 902.0 | 236.6 | 0.26 |
| `s += math.sqrt(i * 1.5)` | 3 000 000 | 798.6 | 188.2 | 0.24 |
| `s = s + math.pow(1.0001, i * 0.01) + math.exp(i * 0.00001)` | 300 000 | 3667.0 | 530.7 | 0.14 |

A float operation now costs about what an int operation costs (the VM itself, about 30 ns per
round here, carries the rest); `sin` drops from about 0.85 µs to about 0.2 µs, `sqrt` from
0.75 µs (num's integer root) to a few nanoseconds, `pow` from about 3 µs to 0.4 µs.

`scripttest --bench vm` (12 rounds in turns; ns per unit of fuel, the host lines ns per round; the
fuel was the same in every line):

| Line | Before (best / median) | After (best / median) |
| --- | ---: | ---: |
| calls | 7.15 / 8.57 | 7.62 / 8.84 |
| loop | 5.33 / 6.37 | 6.38 / 6.65 |
| for | 5.54 / 6.29 | 6.34 / 6.67 |
| strings | 17.36 / 20.50 | 17.81 / 20.03 |
| maps | 25.75 / 30.97 | 27.66 / 30.27 |
| closures | 6.26 / 7.49 | 6.83 / 8.16 |
| all | 7.82 / 9.21 | 8.77 / 9.37 |
| debugger | 44.06 / 53.59 | 43.19 / 50.10 |
| host map field | 42.4 / 50.1 | 40.3 / 51.7 |
| host set prop | 104.2 / 116.7 | 104.9 / 120.2 |
| host get prop | 105.6 / 115.4 | 100.2 / 117.3 |
| host vec + | 243.3 / 295.8 | 259.6 / 311.0 |
| host method | 97.0 / 115.4 | 95.9 / 114.0 |
| fpu probe | -- | 7.6 ns |

These programs have no float work; the differences lie within the noise above (medians from
0.98 to 1.09). The float operation is out of line (`float_op` in `vm.rs`): a first version had
it inlined into `exec`, whose speed for every instruction depends on what LLVM inlines there
(the comment above `builtin` in `vm.rs`), and measured its int loops 5 to 20 % slower -- within
the noise, as it turned out, but out of line `exec` stays as before S5 and a float operation pays
only a call.

## Checks

* `scripttest` group `scriptfloat` ([`scriptfloatt.rs`](../scripttest/src/scriptfloatt.rs)): the
  probe's cases against `num`, the probe on the machine, the two math sweeps of `scriptlib` over the
  FPU with the same hashes, a corpus of scale 0 without a difference, a float-heavy script (every
  kind of float work of the VM) with the FPU and with `num`: the same output and fuel; flush to
  zero and denormals-are-zero set before a run (the probe fails, the VM takes `num`, the same
  output and fuel) and by a host function in the middle of a run (the run goes on with `num`).
* Every other group as before, bit for bit (they now run on the FPU), `jfs`'s cases, idedemo,
  `tools/script_math_check.py` (the reference `math::soft`).
