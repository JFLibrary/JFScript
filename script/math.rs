// math -- the transcendental functions of the script library: exp, log, log2, log10, pow, sin,
// cos, tan, asin, acos, atan, atan2, the sine, cosine and tangent of degrees and round,
// bit-identical on every target
//
//   exp(x) log(x) log2(x) log10(x)   ports of fdlibm (as in FreeBSD and musl), error below
//   pow(x, y) sin(x) cos(x) tan(x)   1 ulp; exact where the result is exact: log2(8) = 3,
//   asin(x) acos(x) atan(x)          pow(2, 10) = 1024, pow(x, 0.5) = sqrt(x), exp(0) = 1,
//   atan2(y, x)                      atan2(1, 1) = pi/4 rounded
//   sin_deg(x) cos_deg(x) tan_deg(x) x in degrees: the argument reduced exactly (fmod by 360,
//                                    the quadrant, the rest r in [-45, 45] times 128 bits of
//                                    pi/180), then fdlibm's kernels; exact wherever the result
//                                    is a float (sin and cos at multiples of 30 degrees, tan
//                                    at multiples of 45: Niven's theorem says there are no
//                                    others), signed zeros and infinities as sinPi, cosPi and
//                                    tanPi of IEEE 754-2019 (tan_deg(90) = inf, tan_deg(180)
//                                    = -0)
//   round(x)                         to the nearest integer, halves away from zero
//   scalbn(x, n)                     x * 2^n, rounded once
//   soft::.. / hard::..              (S5) the same functions over num's integer routines (the
//                                    reference; math::exp .. are these) and over fpu's
//                                    hardware arithmetic (the VM's after a passed probe):
//                                    the same bits for every input
//
// Every float operation is one of num's correctly rounded routines or fpu's equal hardware ones
// (fdlibm.rs, the body of both modules), so the results depend on nothing but the input bits.
// sin, cos and tan reduce their argument exactly: integer Payne-Hanek with 1280 bits of 2/pi
// (computed with Python's integers from Machin's formula), so sin(1e300) is as good as sin(1).
// NaN results are num::NAN; special values follow C99 Annex F (pow(x, 0) = 1 even for NaN,
// pow(-1, inf) = 1, log(0) = -inf, sin(inf) = NaN, asin(2) = NaN, atan2(+-0, -0) = +-pi).  The
// constants of tan, atan, atan2, asin and acos are fdlibm's (checked bit for bit against Java's
// StrictMath, which is fdlibm); atan2 takes FreeBSD's fix for |y / x| > 2^60 with x < 0 (pi/2
// rounded, where fdlibm 5.3 is one ulp above).  hypot is in num (correctly rounded).

/// the functions over num (integer arithmetic): the reference
pub mod soft {
    use crate::num as fp;
    include!("fdlibm.rs");
}

/// the functions over fpu (the FPU, NaN made the one NaN): for a thread whose probe passed
pub mod hard {
    use crate::fpu as fp;
    include!("fdlibm.rs");
}

pub use soft::*;
