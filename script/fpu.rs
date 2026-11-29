// fpu -- (S5, G2 b of docs/RICHTUNG.md) float arithmetic on the processor's floating-point unit
// with num's results, bit for bit: + - * / and the square root in hardware, then every NaN made
// num's one NaN; the conversions between i64 and f64 in hardware.  Everything else stays num's
// (comparisons, %, floor, ceil, trunc, abs, neg, hypot, fmt): exact integer work that is as fast
// as the hardware and does not depend on the FPU's modes.  docs/FLOAT.md has the method, the
// guard and the proof.
//
//   add sub mul div sqrt     IEEE 754 binary64 in hardware (to nearest, ties to even), NaN ->
//                            num::NAN; sqrt in hardware on x86-64 and ARM64 (JFLib's
//                            rt::fx::sqrtd), num::sqrt on wasm32 and Android x86-64 (rt has no
//                            hardware sqrt there)
//   from_i64 to_i64          hardware: rounded to nearest; truncated, None for NaN, infinity and
//                            values outside i64 (as num)
//   NAN, is_nan, neg ..      num's, so math.rs reads the same with either (fdlibm.rs)
//   probe()                  whether this thread's FPU gives num's results now: subnormals in
//                            and out (flush to zero, denormals are zero), the rounding mode, the
//                            NaN; a few nanoseconds
//   Arith::{Soft, Hard}      which arithmetic a VM uses: Hard while probe() passes, else num;
//                            Arith::now() probes
//   corpus(scale)            the proof: millions of operations through both (fpucorpus.rs)
//
// Equal results need what IEEE 754 and every target of JFLib give by default: rounding to
// nearest-even, subnormals kept, no fused multiply-add (Rust never contracts a * b + c, and
// nothing here calls mul_add).  The NaN bits are what differs between x86-64, ARM64 and wasm (and
// what the compiler may change); the one NaN removes that.  A thread with flush to zero or
// another rounding mode (set by a GPU driver, an audio plugin, a library built with -ffast-math)
// fails the probe, and the VM computes with num as before S5.

use core::hint::black_box;

use crate::num;

pub use crate::fpucorpus::{corpus, Report};
pub use crate::num::{abs, ceil, cmp, cmp_int, eq, floor, is_nan, le, lt, neg, rem, trunc, NAN};

/// num's one NaN for any NaN.  x passes black_box first: LLVM may take an operation that gives a
/// NaN to give any NaN, so it may fold `isnan(op) ? NAN : op` to `op` and keep the hardware's NaN
/// (Rust 1.98's LLVM did so for the square root, `_mm_sqrt_pd`: CI saw 0xFFF8.. instead of num's
/// 0x7FF8..); what black_box returns is no operation, the test and the NaN stay
#[inline(always)]
fn canon(x: f64) -> f64 {
    let x = black_box(x);
    if x.is_nan() { NAN } else { x }
}

/// a + b
#[inline]
pub fn add(a: f64, b: f64) -> f64 {
    canon(a + b)
}

/// a - b
#[inline]
pub fn sub(a: f64, b: f64) -> f64 {
    canon(a - b)
}

/// a * b
#[inline]
pub fn mul(a: f64, b: f64) -> f64 {
    canon(a * b)
}

/// a / b
#[inline]
pub fn div(a: f64, b: f64) -> f64 {
    canon(a / b)
}

/// the square root (NaN for negative numbers, sqrt(-0) = -0)
#[cfg(any(all(target_arch = "x86_64", not(target_os = "android")), target_arch = "aarch64"))]
#[inline]
pub fn sqrt(a: f64) -> f64 {
    canon(rt::fx::sqrtd(a))
}

/// the square root: num's where rt::fx::sqrtd is no instruction either (wasm32, Android x86-64)
#[cfg(not(any(all(target_arch = "x86_64", not(target_os = "android")), target_arch = "aarch64")))]
#[inline]
pub fn sqrt(a: f64) -> f64 {
    num::sqrt(a)
}

/// i as a float, rounded to nearest
#[inline]
pub fn from_i64(i: i64) -> f64 {
    i as f64
}

/// x truncated towards zero; None for NaN, infinity and values outside i64
#[inline]
pub fn to_i64(x: f64) -> Option<i64> {
    // -2^63 <= x < 2^63 is false for NaN; `as` truncates in any rounding mode
    if x >= -9_223_372_036_854_775_808.0 && x < 9_223_372_036_854_775_808.0 { Some(x as i64) } else { None }
}

// ---- the probe

/// add and sub of both arithmetics, for the probe and its reference
trait AddSub {
    fn add(a: f64, b: f64) -> f64;
    fn sub(a: f64, b: f64) -> f64;
}

/// num's
struct Soft;
/// this module's
struct Hard;

impl AddSub for Soft {
    fn add(a: f64, b: f64) -> f64 {
        num::add(a, b)
    }
    fn sub(a: f64, b: f64) -> f64 {
        num::sub(a, b)
    }
}

impl AddSub for Hard {
    #[inline(always)]
    fn add(a: f64, b: f64) -> f64 {
        add(a, b)
    }
    #[inline(always)]
    fn sub(a: f64, b: f64) -> f64 {
        sub(a, b)
    }
}

/// the probe's operands; black_box hides them from the compiler, which would otherwise fold the
/// operations with its own (correct) rounding and never ask the FPU
const PROBE_IN: [f64; 5] = [
    f64::from_bits(1),                     // 0: 2^-1074, the smallest subnormal
    f64::from_bits(0x0010_0000_0000_0000), // 1: 2^-1022, the smallest normal
    f64::from_bits(0x3CA0_0000_0000_0000), // 2: 2^-53, half an ulp of 1
    f64::from_bits(0x3FF0_0000_0000_0001), // 3: 1 + 2^-52
    f64::INFINITY,                         // 4
];

/// what num gives for the cases of probe_cases (scripttest checks that it does)
const PROBE_WANT: [u64; 6] = [
    0x0000_0000_0000_0002, // 2^-1074 + 2^-1074 = 2^-1073: 0 with flush to zero or with DAZ
    0x000F_FFFF_FFFF_FFFF, // 2^-1022 - 2^-1074, the largest subnormal: 0 with FTZ, 2^-1022 with DAZ
    0x3FF0_0000_0000_0000, // 1 + 2^-53 = 1: the tie goes to the even neighbour (upwards: 1 + ulp)
    0x3FF0_0000_0000_0002, // (1 + 2^-52) + 2^-53 = 1 + 2^-51 (towards zero or down: 1 + 2^-52)
    0xBFF0_0000_0000_0002, // the same negative (towards zero or up: -(1 + 2^-52))
    0x7FF8_0000_0000_0000, // inf - inf: the one NaN
];

/// the probe's cases through one arithmetic: 0 when each gives PROBE_WANT's bits
#[inline(always)]
fn probe_cases<A: AddSub>(v: [f64; 5]) -> u64 {
    let got = [
        A::add(v[0], v[0]),
        A::sub(v[1], v[0]),
        A::add(1.0, v[2]),
        A::add(v[3], v[2]),
        A::sub(A::sub(0.0, v[3]), v[2]),
        A::sub(v[4], v[4]),
    ];
    let mut diff = 0;
    for (g, w) in got.iter().zip(PROBE_WANT) {
        diff |= g.to_bits() ^ w;
    }
    diff
}

/// whether the FPU of the calling thread gives num's results now: round to nearest-even, no flush
/// to zero, no denormals-are-zero, NaN made the one NaN.  These are modes of the thread that hold
/// for every operation (MXCSR on x86-64, FPCR on ARM64; wasm has none), so additions and
/// subtractions show them, and they cost nothing extra, where a subnormal product costs a
/// processor tens of cycles.  A thread's modes change only through code that runs on it: the VM
/// probes at the first float operation of a run and after the host had control (vm.rs:
/// float_arith)
#[inline(never)]
pub fn probe() -> bool {
    probe_cases::<Hard>(black_box(PROBE_IN)) == 0
}

/// the probe's cases computed with num give the probe's expected bits (a check for scripttest)
pub fn probe_reference() -> bool {
    probe_cases::<Soft>(PROBE_IN) == 0
}

// ---- the choice of a VM

/// which arithmetic a VM uses for + - * /, sqrt, the math functions and the conversions; the
/// results are the same with both, Hard is faster
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arith {
    /// num's integer routines (the reference, and the fallback)
    Soft,
    /// this module's, while probe() passes
    Hard,
}

impl Arith {
    /// Hard when probe() passes on this thread now, else Soft
    pub fn now() -> Arith {
        if probe() { Arith::Hard } else { Arith::Soft }
    }

    #[inline(always)]
    pub fn add(self, a: f64, b: f64) -> f64 {
        match self {
            Arith::Hard => add(a, b),
            Arith::Soft => num::add(a, b),
        }
    }

    #[inline(always)]
    pub fn sub(self, a: f64, b: f64) -> f64 {
        match self {
            Arith::Hard => sub(a, b),
            Arith::Soft => num::sub(a, b),
        }
    }

    #[inline(always)]
    pub fn mul(self, a: f64, b: f64) -> f64 {
        match self {
            Arith::Hard => mul(a, b),
            Arith::Soft => num::mul(a, b),
        }
    }

    #[inline(always)]
    pub fn div(self, a: f64, b: f64) -> f64 {
        match self {
            Arith::Hard => div(a, b),
            Arith::Soft => num::div(a, b),
        }
    }

    #[inline(always)]
    pub fn sqrt(self, a: f64) -> f64 {
        match self {
            Arith::Hard => sqrt(a),
            Arith::Soft => num::sqrt(a),
        }
    }

    #[inline(always)]
    pub fn from_i64(self, i: i64) -> f64 {
        match self {
            Arith::Hard => from_i64(i),
            Arith::Soft => num::from_i64(i),
        }
    }

    #[inline(always)]
    pub fn to_i64(self, x: f64) -> Option<i64> {
        match self {
            Arith::Hard => to_i64(x),
            Arith::Soft => num::to_i64(x),
        }
    }

    /// one of a pair of functions: the first for Soft, the second for Hard (math.rs has both)
    #[inline(always)]
    pub fn pick<F>(self, soft: F, hard: F) -> F {
        match self {
            Arith::Hard => hard,
            Arith::Soft => soft,
        }
    }
}
