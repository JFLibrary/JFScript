// scriptfloatt -- (S5) checks of hardware float (script::fpu, docs/FLOAT.md): the probe's cases
// against num, the probe on this machine, the math sweeps over the FPU with num's hashes, a
// small corpus without a difference, a float-heavy script with the FPU and with num (the same
// output and fuel), and the guard: flush to zero and denormals-are-zero set on this thread
// (x86-64: MXCSR, ARM64: FPCR) fail the probe, a VM started then computes with num, and a host
// function that sets them in the middle of a run moves the VM to num at once
//
//   run(t)    group "scriptfloat"

use alloc::format;
use alloc::string::String;

use script::{fpu, Cx, Fail, Host, Limits, Status, Value, Vm};

use crate::scriptlibt::{math_sweeps, SWEEP_HASHES};
use crate::T;

/// a script with every kind of float work of the VM: + - * / of floats and of ints with floats,
/// subnormals, overflow, NaN, -0, the conversions, % and the comparisons, the math functions,
/// range and linspace
const FLOATS: &str = r#"
let tiny = 5e-324
let small = 2.2250738585072014e-308
let big = 1.7976931348623157e308
let xs = [tiny + tiny, small * 0.5, small / 3, small - tiny, big + big, big * -2, 0.0 * -1, -0.0 + 0.0,
  1 / 3, 2 / 3.0, 7 - 0.1, 3 * 0.1, 0.1 + 0.2, (big * 2) - (big * 2), 1e308 * 10 / 1e308,
  int(1e18 + 0.5), float(9007199254740993), 9007199254740993 + 0.0, int(-2.9), 9223372036854775807 * 1.0,
  5.5 % 2, -5.5 % 2, 1e300 % 7, tiny < small, -0.0 == 0.0, (0.0 / 0.0) == (0.0 / 0.0),
  math.sqrt(2), math.sqrt(tiny), math.sqrt(-1), math.sqrt(-0.0), math.exp(1), math.log(10), math.log2(3),
  math.log10(2), math.pow(2, 0.5), math.pow(-8, 1 / 3), math.sin(1e22), math.cos(0.5), math.tan(1.5),
  math.asin(0.5), math.acos(-0.25), math.atan(3), math.atan2(-1, -1), math.sin_deg(30), math.cos_deg(60),
  math.tan_deg(135), math.round(2.5), math.round(-0.5), math.hypot(3, 4, tiny)]
let s = 0.0
for i in 0..20000 { s = s * 0.999 + math.sin(i * 0.37) / (i + 1) - tiny * i }
let r = list.range(0.1, 50.3, 0.7)
let l = list.linspace(-1e308, 1e308, 9)
print(xs, s, r[len(r) - 1], len(r), l)
"#;

/// run src to its end with or without hardware float: (output, fuel, whether the last run used the
/// FPU)
fn run_floats(host: &mut dyn Host, src: &str, hardware: bool) -> (String, u64, bool) {
    let prog = match script::compile_with("floats", src, &["ftz_on", "ftz_off"]) {
        Ok(p) => p,
        Err(d) => return (format!("compile: {:?}", d), 0, false),
    };
    let mut vm = Vm::new(&prog, Limits::default());
    vm.set_hardware_float(hardware);
    let st = vm.run(host, u64::MAX);
    let mut out = vm.take_output();
    if let Status::Error(e) = st {
        out.push_str(&format!("error: {}", e.msg));
    }
    (out, vm.call_fuel(), vm.hardware_float())
}

/// a host with ftz_on() and ftz_off(): flush to zero and denormals-are-zero on this thread
struct Modes {
    saved: Option<u64>,
}

impl Host for Modes {
    fn call(&mut self, _: &mut Cx, name: &str, _: &[Value]) -> Result<Value, Fail> {
        match name {
            "ftz_on" => {
                if self.saved.is_none() {
                    self.saved = fp_modes::set_flush();
                }
                Ok(Value::Nil)
            }
            "ftz_off" => {
                if let Some(m) = self.saved.take() {
                    fp_modes::restore(m);
                }
                Ok(Value::Nil)
            }
            _ => Err(Fail::Unknown),
        }
    }
}

pub fn run(t: &mut T) {
    t.check("the probe's cases give num's bits", fpu::probe_reference());
    t.check("the probe passes on this machine", fpu::probe());
    let (first, second) = math_sweeps(true);
    t.eq("math sweep hash over the FPU", first.as_str(), SWEEP_HASHES.0);
    t.eq("math sweep hash of S1 over the FPU", second.as_str(), SWEEP_HASHES.1);
    let r = fpu::corpus(0);
    t.eq("a small corpus: num and the FPU differ nowhere", (r.mismatches, r.first.first().cloned()), (0, None));
    t.check("the small corpus has over two million operations", r.ops > 2_000_000);

    // the same script with the FPU and with num: the same output and fuel
    let mut host = Modes { saved: None };
    let (hw_out, hw_fuel, hw_used) = run_floats(&mut host, FLOATS, true);
    let (sw_out, sw_fuel, sw_used) = run_floats(&mut host, FLOATS, false);
    t.check("a run takes the FPU when the probe passes", hw_used);
    t.check("set_hardware_float(false) keeps a VM on num", !sw_used);
    t.eq("floats: the same output with the FPU and with num", hw_out.as_str(), sw_out.as_str());
    t.eq("floats: the same fuel with the FPU and with num", hw_fuel, sw_fuel);
    t.check("floats: the script ran to its end", hw_out.contains("1e308") && !hw_out.contains("error"));

    // the guard: flush to zero on the thread before the run, and set by the host during a run
    if let Some(saved) = fp_modes::set_flush() {
        let probe = fpu::probe();
        let (out, fuel, used) = run_floats(&mut host, FLOATS, true);
        let r = fpu::corpus(0);
        fp_modes::restore(saved);
        t.check("flush to zero fails the probe", !probe);
        t.check("the corpus sees flush to zero", !r.probe && r.mismatches > 0);
        t.check("a VM started under flush to zero computes with num", !used);
        t.eq("floats under flush to zero: num's output", out.as_str(), sw_out.as_str());
        t.eq("floats under flush to zero: the same fuel", fuel, sw_fuel);
        t.check("the probe passes again once the modes are back", fpu::probe());
        // set in the middle: the VM probes after the host call and moves to num
        let src = format!("let t = 5e-324\nlet a = [t + t, t * 2]\nftz_on()\nlet b = [t + t, 2.2250738585072014e-308 * 0.5, math.sqrt(t), t * 1e300]\nftz_off()\n{}", "print(a, b)");
        let (out, fuel, _) = run_floats(&mut host, &src, true);
        if let Some(m) = host.saved.take() {
            fp_modes::restore(m);
        }
        let (want, want_fuel, _) = run_floats(&mut host, &src, false);
        if let Some(m) = host.saved.take() {
            fp_modes::restore(m);
        }
        t.eq("flush to zero set by a host function: the run goes on with num", out.as_str(),
             "[1e-323, 1e-323] [1e-323, 1.1125369292536007e-308, 2.2227587494850775e-162, 4.940656458412466e-24]\n");
        t.eq("flush to zero set by a host function: as with num alone", (out.as_str(), fuel), (want.as_str(), want_fuel));
    }
}

/// the floating-point modes of this thread (the test changes them; nothing else may)
#[allow(unsafe_code)]
mod fp_modes {
    /// set flush to zero and denormals-are-zero; Some(the modes before) where the processor has
    /// them (x86-64, ARM64), None elsewhere (wasm has no such modes)
    #[cfg(target_arch = "x86_64")]
    pub fn set_flush() -> Option<u64> {
        let mut csr: u32 = 0;
        // SAFETY: stmxcsr stores the 32-bit MXCSR of this thread into csr, which is writable
        unsafe { core::arch::asm!("stmxcsr [{}]", in(reg) &mut csr, options(nostack)) };
        let on = csr | 1 << 15 | 1 << 6; // FTZ, DAZ
        // SAFETY: ldmxcsr loads a valid MXCSR (only the FTZ and DAZ bits changed) for this thread
        unsafe { core::arch::asm!("ldmxcsr [{}]", in(reg) &on, options(nostack, readonly)) };
        Some(csr as u64)
    }

    #[cfg(target_arch = "x86_64")]
    pub fn restore(saved: u64) {
        let csr = saved as u32;
        // SAFETY: the MXCSR set_flush read back
        unsafe { core::arch::asm!("ldmxcsr [{}]", in(reg) &csr, options(nostack, readonly)) };
    }

    #[cfg(target_arch = "aarch64")]
    pub fn set_flush() -> Option<u64> {
        let fpcr: u64;
        // SAFETY: reads this thread's FPCR
        unsafe { core::arch::asm!("mrs {}, fpcr", out(reg) fpcr, options(nostack)) };
        // SAFETY: FZ (bit 24) flushes subnormal inputs and results to zero on this thread
        unsafe { core::arch::asm!("msr fpcr, {}", in(reg) fpcr | 1 << 24, options(nostack)) };
        Some(fpcr)
    }

    #[cfg(target_arch = "aarch64")]
    pub fn restore(saved: u64) {
        // SAFETY: the FPCR set_flush read back
        unsafe { core::arch::asm!("msr fpcr, {}", in(reg) saved, options(nostack)) };
    }

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    pub fn set_flush() -> Option<u64> {
        None
    }

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    pub fn restore(_: u64) {}
}
