// floatcorpus [SCALE] -- (S5) the float corpus (docs/FLOAT.md): the report of
// script::fpu::corpus(SCALE) (1 by default) on stdout, exit code 1 when a bit differs or the
// probe fails.  For Android through `adb shell`; elsewhere `scripttest --float-corpus` is the same

fn main() {
    let scale = std::env::args().nth(1).and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
    let t0 = std::time::Instant::now();
    let (text, failed) = floatcorpus::report(scale);
    println!("{}  ({} ms)", text.trim_end(), t0.elapsed().as_millis());
    std::process::exit(if failed { 1 } else { 0 });
}
