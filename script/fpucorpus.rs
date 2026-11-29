// fpucorpus -- (S5) the proof that fpu gives num's bits: a deterministic corpus of operands,
// each operation through both, the count of differences and a checksum of fpu's results
// (docs/FLOAT.md; fpu::corpus and fpu::Report are this module's)
//
//   corpus(scale) -> Report    scale 1: about 22 million operations, scale n: n times as many
//                              (the pairs of boundaries stay), scale 0: a tenth; the
//                              same Report on every target whose probe passes
//   Report::text()             what scripttest --float-corpus and floatcorpus print
//
// The kinds of operands, in this order:
//   random bits      pairs of random 64-bit patterns (NaNs with payloads, subnormals, all)
//   normals          random normal values, half of the pairs with close exponents (cancellation)
//   subnormals       a subnormal with a subnormal, a small normal, a value near 1 or a large one
//   boundaries       +-0, +-inf, NaNs (quiet and signalling, payloads, both signs), +-max, +-min
//                    normal, +-smallest and largest subnormal, 1 +- ulp, 2^53, 2^63 ..: every
//                    pair, each with random values, and their square roots
//   halfway          sums, products and conversions exactly halfway between two floats (ties,
//                    also at the top and in the subnormal range) and next to it; quotients and
//                    roots next to a halfway point (division and sqrt never tie exactly)
//   over/underflow   products and quotients near 2^1024 and near 2^-1022 .. 2^-1080, sums near
//                    the largest float
//   sqrt             square roots of random bits, subnormals, exact squares and their
//                    neighbours, values near 1, 2 and 4
//   conversions      i64 -> f64 near +-2^53 and +-2^63, random, all magnitudes; f64 -> i64
//                    near +-2^63 and +-2^53, fractions, random bits
//   math             math::soft against math::hard: exp, log, log2, log10, sin, cos, tan, asin,
//                    acos, atan, sin_deg, cos_deg, tan_deg, round, pow, atan2
// Each pair (a, b) goes through + - * /.  The operands pass core::hint::black_box, so the
// compiler cannot fold an operation with its own rounding.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::hint::black_box;

use crate::{fpu, math, num};

/// what corpus() found
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub scale: u32,
    /// fpu::probe() on this thread before the corpus ran
    pub probe: bool,
    pub ops: u64,
    /// operations whose bits differ between num and fpu (0 is the proof)
    pub mismatches: u64,
    /// FNV-1a over the result bits of every fpu operation, in order (equal on every target)
    pub checksum: u64,
    /// (kind, operations, mismatches) in the order of the module comment
    pub kinds: Vec<(&'static str, u64, u64)>,
    /// the first mismatches: "kind op(a, b): num r, fpu r" in hex bits
    pub first: Vec<String>,
}

impl Report {
    /// the report as lines of text
    pub fn text(&self) -> String {
        let mut s = format!(
            "float corpus, scale {}: the probe {} on this thread\n",
            self.scale,
            if self.probe { "passed (the VM computes in hardware)" } else { "FAILED (the VM computes with num)" }
        );
        for (k, ops, bad) in &self.kinds {
            s.push_str(&format!("  {:<15} {:>10} operations, {} differ\n", k, ops, bad));
        }
        s.push_str(&format!("  {:<15} {:>10} operations, {} differ, checksum {:016x}\n", "all", self.ops, self.mismatches, self.checksum));
        for f in &self.first {
            s.push_str(&format!("  differs: {}\n", f));
        }
        s
    }
}

/// how many mismatches the report keeps as text
const FIRST: usize = 20;

const FRAC: u64 = (1 << 52) - 1;
const SIGN: u64 = 1 << 63;

/// splitmix64
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn sign(&mut self) -> u64 {
        self.next() & SIGN
    }
    /// a random normal float with the biased exponent e
    fn with_exp(&mut self, e: u64) -> f64 {
        let s = self.sign();
        mk(s, e, self.next())
    }
    /// a random float with a biased exponent from base to base + span - 1
    fn exp_in(&mut self, base: u64, span: u64) -> f64 {
        let e = base + self.below(span);
        self.with_exp(e)
    }
}

/// a float from its sign bit, biased exponent and fraction
fn mk(sign: u64, e: u64, frac: u64) -> f64 {
    f64::from_bits(sign | (e << 52) | (frac & FRAC))
}

/// FNV-1a over 64-bit words
fn mix(h: u64, w: u64) -> u64 {
    (h ^ w).wrapping_mul(0x0000_0100_0000_01B3)
}

/// the values every kind meets: zeros, infinities, NaNs, the edges of the ranges, the numbers
/// next to 1 and the powers of two that matter
const SPECIALS: [u64; 41] = [
    0x0000_0000_0000_0000, 0x8000_0000_0000_0000, // +-0
    0x7FF0_0000_0000_0000, 0xFFF0_0000_0000_0000, // +-inf
    0x7FF8_0000_0000_0000, 0xFFF8_0000_0000_0000, // the quiet NaNs without payload
    0x7FF8_0000_0000_0001, 0xFFF8_0000_0000_0001, // quiet with a payload
    0x7FFF_FFFF_FFFF_FFFF, 0xFFFF_FFFF_FFFF_FFFF, // all payload bits
    0x7FF0_0000_0000_0001, 0xFFF0_0000_0000_0001, // signalling
    0x7FF4_0000_0000_0000, 0x7FFC_0000_DEAD_BEEF, // signalling, quiet with payload
    0x7FEF_FFFF_FFFF_FFFF, 0xFFEF_FFFF_FFFF_FFFF, // +-max
    0x0010_0000_0000_0000, 0x8010_0000_0000_0000, // +-min normal
    0x0000_0000_0000_0001, 0x8000_0000_0000_0001, // +-smallest subnormal
    0x000F_FFFF_FFFF_FFFF, 0x800F_FFFF_FFFF_FFFF, // +-largest subnormal
    0x0008_0000_0000_0000,                        // 2^-1023
    0x3FF0_0000_0000_0000, 0xBFF0_0000_0000_0000, // +-1
    0x3FF0_0000_0000_0001, 0x3FEF_FFFF_FFFF_FFFF, // 1 + ulp, 1 - ulp
    0x4000_0000_0000_0000, 0x3FE0_0000_0000_0000, // 2, 0.5
    0x4008_0000_0000_0000, 0x3FD5_5555_5555_5555, // 3, 1/3
    0x4340_0000_0000_0000, 0x3CA0_0000_0000_0000, // 2^53, 2^-53
    0x4340_0000_0000_0001, 0x433F_FFFF_FFFF_FFFF, // 2^53 + 2, 2^53 - 1
    0x43E0_0000_0000_0000, 0xC3E0_0000_0000_0000, // +-2^63
    0x7FE0_0000_0000_0000, 0x0360_0000_0000_0000, // 2^1023, 2^-969
    0x4009_21FB_5444_2D18, 0x7FE1_CCF3_85EB_C8A0, // pi, 1e308
];

struct Run {
    ops: u64,
    mismatches: u64,
    sum: u64,
    first: Vec<String>,
    kinds: Vec<(&'static str, u64, u64)>,
    kind: &'static str,
    kind_ops: u64,
    kind_bad: u64,
}

impl Run {
    fn begin(&mut self, kind: &'static str) {
        self.kind = kind;
        self.kind_ops = 0;
        self.kind_bad = 0;
    }

    fn end(&mut self) {
        self.kinds.push((self.kind, self.kind_ops, self.kind_bad));
    }

    /// one operation: its operands and both results as bits
    #[inline]
    fn put(&mut self, op: &'static str, a: u64, b: u64, soft: u64, hard: u64) {
        self.ops += 1;
        self.kind_ops += 1;
        self.sum = mix(self.sum, hard);
        if soft != hard {
            self.miss(op, a, b, soft, hard);
        }
    }

    #[cold]
    #[inline(never)]
    fn miss(&mut self, op: &'static str, a: u64, b: u64, soft: u64, hard: u64) {
        self.mismatches += 1;
        self.kind_bad += 1;
        if self.first.len() < FIRST {
            self.first.push(format!("{} {}({:016x}, {:016x}): num {:016x}, fpu {:016x}", self.kind, op, a, b, soft, hard));
        }
    }

    /// a + b, a - b, a * b, a / b
    fn pair(&mut self, a: f64, b: f64) {
        let (a, b) = black_box((a, b));
        let (x, y) = (a.to_bits(), b.to_bits());
        self.put("add", x, y, num::add(a, b).to_bits(), fpu::add(a, b).to_bits());
        self.put("sub", x, y, num::sub(a, b).to_bits(), fpu::sub(a, b).to_bits());
        self.put("mul", x, y, num::mul(a, b).to_bits(), fpu::mul(a, b).to_bits());
        self.put("div", x, y, num::div(a, b).to_bits(), fpu::div(a, b).to_bits());
    }

    fn root(&mut self, a: f64) {
        let a = black_box(a);
        self.put("sqrt", a.to_bits(), 0, num::sqrt(a).to_bits(), fpu::sqrt(a).to_bits());
    }

    fn from_int(&mut self, i: i64) {
        let i = black_box(i);
        self.put("from_i64", i as u64, 0, num::from_i64(i).to_bits(), fpu::from_i64(i).to_bits());
    }

    fn to_int(&mut self, x: f64) {
        let x = black_box(x);
        let (soft, hard) = (num::to_i64(x), fpu::to_i64(x));
        self.ops += 1;
        self.kind_ops += 1;
        self.sum = mix(mix(self.sum, hard.is_some() as u64), hard.unwrap_or(0) as u64);
        if soft != hard {
            // (None shows as ffffffffffffffff, like -1)
            let code = |r: Option<i64>| r.map_or(u64::MAX, |i| i as u64);
            self.miss("to_i64", x.to_bits(), 0, code(soft), code(hard));
        }
    }

    fn f1(&mut self, op: &'static str, x: f64, soft: fn(f64) -> f64, hard: fn(f64) -> f64) {
        let x = black_box(x);
        self.put(op, x.to_bits(), 0, soft(x).to_bits(), hard(x).to_bits());
    }

    fn f2(&mut self, op: &'static str, x: f64, y: f64, soft: fn(f64, f64) -> f64, hard: fn(f64, f64) -> f64) {
        let (x, y) = black_box((x, y));
        self.put(op, x.to_bits(), y.to_bits(), soft(x, y).to_bits(), hard(x, y).to_bits());
    }
}

/// run the corpus (see the module comment); deterministic, no clock, no output
pub fn corpus(scale: u32) -> Report {
    let probe = fpu::probe();
    let n = |base: u64| if scale == 0 { base / 10 } else { base * scale as u64 };
    let mut r = Rng(0x5EED_F10A_7C0B_B05E);
    let mut run = Run { ops: 0, mismatches: 0, sum: 0xCBF2_9CE4_8422_2325, first: Vec::new(), kinds: Vec::new(), kind: "", kind_ops: 0, kind_bad: 0 };

    run.begin("random bits");
    for _ in 0..n(1_000_000) {
        let (a, b) = (f64::from_bits(r.next()), f64::from_bits(r.next()));
        run.pair(a, b);
        run.root(a);
    }
    run.end();

    run.begin("normals");
    for i in 0..n(1_000_000) {
        let ea = 1 + r.below(2046);
        let eb = if i % 2 == 0 { 1 + r.below(2046) } else { (ea + r.below(64)).saturating_sub(32).clamp(1, 2046) };
        let (a, b) = (r.with_exp(ea), r.with_exp(eb));
        run.pair(a, b);
        run.root(a);
    }
    run.end();

    run.begin("subnormals");
    for i in 0..n(500_000) {
        let sub = |r: &mut Rng| {
            let s = r.sign();
            let f = (r.next() & FRAC) >> r.below(52);
            mk(s, 0, if f == 0 { 1 } else { f })
        };
        let a = sub(&mut r);
        let b = match i % 4 {
            0 => sub(&mut r),
            1 => r.exp_in(1, 60),
            2 => r.exp_in(1023 - 30, 60),
            _ => r.exp_in(1023, 1023),
        };
        run.pair(a, b);
        run.root(a);
    }
    run.end();

    run.begin("boundaries");
    for &x in &SPECIALS {
        for &y in &SPECIALS {
            run.pair(f64::from_bits(x), f64::from_bits(y));
        }
        run.root(f64::from_bits(x));
        run.to_int(f64::from_bits(x));
    }
    for &x in &SPECIALS {
        let s = f64::from_bits(x);
        for i in 0..n(2_000) {
            let v = if i % 2 == 0 { f64::from_bits(r.next()) } else { r.exp_in(1, 2046) };
            run.pair(s, v);
            run.pair(v, s);
        }
    }
    run.end();

    run.begin("halfway");
    for _ in 0..n(150_000) {
        // a + b exactly halfway between two floats (and next to it): b is half an ulp of a,
        // three halves, a little more or less, or random in [half, 1) ulp
        let ea = 54 + r.below(2046 - 54);
        let a = r.with_exp(ea);
        for b in [mk(0, ea - 53, 0), mk(0, ea - 52, 1 << 51), mk(0, ea - 53, 1), mk(0, ea - 54, FRAC), mk(0, ea - 53, r.next())] {
            let s = r.sign();
            run.pair(a, f64::from_bits(b.to_bits() | s));
        }
        // a * b with a 54-bit product of two odd 27-bit mantissas (a tie), a 55-bit one, in the
        // normal range, just below 2^1024 and in the subnormal range
        let m1 = ((r.next() >> 37) | 1 << 26 | 1) as i64;
        let m2 = ((r.next() >> 37) | 1 << 26 | 1) as i64;
        let m3 = ((r.next() >> 36) | 1 << 27) as i64;
        let target = match r.below(3) {
            0 => r.below(800) as i32 - 400 - 53,
            1 => 966 + r.below(8) as i32,
            _ => -1133 + r.below(60) as i32,
        };
        let pa = -500 - r.below(50) as i32;
        let pa = if target > 0 { -pa } else { pa };
        let pb = target - pa;
        let (fa, fb, fc) = (num::from_i64(m1), num::from_i64(m2), num::from_i64(m3));
        let (sa, sb) = (r.sign(), r.sign());
        let a = f64::from_bits(math::scalbn(fa, pa).to_bits() | sa);
        let b = f64::from_bits(math::scalbn(fb, pb).to_bits() | sb);
        let c = f64::from_bits(math::scalbn(fc, pa).to_bits() | sb);
        run.pair(a, b);
        run.pair(c, b);
        // a / b next to a halfway point: a = q * b rounded, so a / b is within an ulp of q
        let q = r.exp_in(1023 - 20, 40);
        let d = math::scalbn(num::from_i64(((r.next() >> 38) | 1) as i64), r.below(100) as i32 - 50);
        run.pair(num::mul(q, d), d);
        let odd = num::from_i64(3 + 2 * r.below(30) as i64);
        run.pair(r.exp_in(1, 2046), odd);
        // sqrt next to a halfway point: the square of a random value and its neighbours
        let h = f64::from_bits(r.exp_in(1023 - 100, 200).to_bits() & !SIGN);
        let sq = num::mul(h, h);
        run.root(sq);
        run.root(f64::from_bits(sq.to_bits() + 1));
        run.root(f64::from_bits(sq.to_bits() - 1));
        // i64 -> f64 exactly halfway (a 53-bit mantissa, then one half bit) and next to it
        let s = 1 + r.below(10) as u32;
        let m = ((r.next() >> 11) | 1 << 52) << s;
        let tie = (m | 1 << (s - 1)) as i64;
        let neg = r.next() & 1 != 0;
        for i in [tie, tie + 1, tie - 1] {
            run.from_int(if neg { -i } else { i });
        }
    }
    run.end();

    run.begin("over/underflow");
    for i in 0..n(300_000) {
        // the unbiased exponent of the product (mul) or quotient (div)
        let over = i % 2 == 0;
        let eu = if over { 1020 + r.below(8) as i64 } else { -1022 - r.below(60) as i64 + 5 };
        let (lo, hi) = if i % 4 < 2 { (eu - 1023, eu + 1022) } else { (eu - 1022, eu + 1023) };
        let (lo, hi) = (lo.max(-1022), hi.min(1023));
        let ea = lo + r.below((hi - lo + 1) as u64) as i64;
        let eb = if i % 4 < 2 { eu - ea } else { ea - eu };
        let (a, b) = (r.with_exp((ea + 1023) as u64), r.with_exp((eb + 1023) as u64));
        run.pair(a, b);
        // sums near the largest float
        let s = r.sign();
        let big = mk(s, 2046, FRAC - r.below(16));
        let e = 2046 - r.below(54);
        let t = mk(if r.next() & 1 == 0 { s } else { s ^ SIGN }, e, r.next());
        run.pair(big, t);
    }
    run.end();

    run.begin("sqrt");
    for i in 0..n(1_000_000) {
        let x = match i % 6 {
            0 => f64::from_bits(r.next()),
            1 => mk(0, 0, (r.next() & FRAC) >> r.below(52)),
            2 | 3 => {
                // an exact square (scaled by an even power of two), or a neighbour of it
                let m = 1 + r.below(1 << 26) as i64;
                let k = 2 * (r.below(800) as i32 - 400);
                let sq = math::scalbn(num::from_i64(m * m), k);
                if i % 6 == 2 { sq } else { f64::from_bits(sq.to_bits().wrapping_add(if r.next() & 1 == 0 { 1 } else { u64::MAX })) }
            }
            4 => {
                let f = r.below(1 << 20);
                mk(0, 1022 + r.below(3), if r.next() & 1 == 0 { f } else { FRAC - f })
            }
            _ => mk(0, 1 + r.below(2046), r.next()),
        };
        run.root(x);
    }
    run.end();

    run.begin("conversions");
    for _ in 0..n(250_000) {
        let two53 = 1i64 << 53;
        let d = r.below(4001) as i64 - 2000;
        run.from_int(two53 + d);
        run.from_int(-two53 - d);
        run.from_int(i64::MAX - r.below(5000) as i64);
        run.from_int(i64::MIN + r.below(5000) as i64);
        run.from_int(r.next() as i64);
        run.from_int((r.next() as i64) >> r.below(64));
        // f64 -> i64 near +-2^63 and +-2^53, values from 1/4 to 2^67, random bits
        let k = r.below(3000);
        let p63 = 0x43E0_0000_0000_0000u64;
        let near63 = if r.next() & 1 == 0 { p63 - k } else { p63 + k };
        run.to_int(f64::from_bits(near63 | r.sign()));
        run.to_int(f64::from_bits((0x4340_0000_0000_0000u64 + r.below(4000)).wrapping_sub(2000) | r.sign()));
        run.to_int(r.exp_in(1021, 70));
        run.to_int(f64::from_bits(r.next()));
    }
    run.end();

    run.begin("math");
    let one: [(&'static str, fn(f64) -> f64, fn(f64) -> f64); 14] = [
        ("exp", math::soft::exp, math::hard::exp),
        ("log", math::soft::log, math::hard::log),
        ("log2", math::soft::log2, math::hard::log2),
        ("log10", math::soft::log10, math::hard::log10),
        ("sin", math::soft::sin, math::hard::sin),
        ("cos", math::soft::cos, math::hard::cos),
        ("tan", math::soft::tan, math::hard::tan),
        ("asin", math::soft::asin, math::hard::asin),
        ("acos", math::soft::acos, math::hard::acos),
        ("atan", math::soft::atan, math::hard::atan),
        ("sin_deg", math::soft::sin_deg, math::hard::sin_deg),
        ("cos_deg", math::soft::cos_deg, math::hard::cos_deg),
        ("tan_deg", math::soft::tan_deg, math::hard::tan_deg),
        ("round", math::soft::round, math::hard::round),
    ];
    let arg = |r: &mut Rng, i: u64| -> f64 {
        match i % 5 {
            0 => f64::from_bits(r.next()),
            1 => r.exp_in(1023 - 30, 60),
            2 => num::div(num::from_i64((r.below(2_000_000)) as i64 - 1_000_000), 1000.0),
            3 => r.exp_in(1023 - 2, 4),
            _ => num::div(num::from_i64(r.below(1_500_000) as i64 - 750_000), 1000.0),
        }
    };
    for (name, soft, hard) in one {
        for &x in &SPECIALS {
            run.f1(name, f64::from_bits(x), soft, hard);
        }
        for i in 0..n(40_000) {
            let x = arg(&mut r, i);
            run.f1(name, x, soft, hard);
        }
    }
    let two: [(&'static str, fn(f64, f64) -> f64, fn(f64, f64) -> f64); 2] =
        [("pow", math::soft::pow, math::hard::pow), ("atan2", math::soft::atan2, math::hard::atan2)];
    for (name, soft, hard) in two {
        for &x in &SPECIALS {
            for &y in &SPECIALS {
                run.f2(name, f64::from_bits(x), f64::from_bits(y), soft, hard);
            }
        }
        for i in 0..n(40_000) {
            let x = arg(&mut r, i);
            let y = if i % 3 == 0 { f64::from_bits(r.next()) } else { num::div(num::from_i64(r.below(20_000) as i64 - 10_000), 100.0) };
            run.f2(name, x, y, soft, hard);
        }
    }
    run.end();

    Report { scale, probe, ops: run.ops, mismatches: run.mismatches, checksum: run.sum, kinds: run.kinds, first: run.first }
}
