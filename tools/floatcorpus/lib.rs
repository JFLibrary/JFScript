// floatcorpus -- (S5) script::fpu::corpus for a program with std (main.rs) and, on wasm32, for
// Node (run.mjs): corpus(scale) runs it and keeps the report's text, text_ptr() and failed() tell
// JavaScript where the text is and whether a bit differed or the probe failed

/// the corpus's report as text, and whether it failed (a difference, or the probe failed)
pub fn report(scale: u32) -> (String, bool) {
    let r = script::fpu::corpus(scale);
    (r.text(), r.mismatches != 0 || !r.probe)
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use std::sync::Mutex;

    /// the last report's text and whether it failed
    static LAST: Mutex<(Vec<u8>, bool)> = Mutex::new((Vec::new(), false));

    /// run the corpus; the length of its text
    #[unsafe(no_mangle)]
    pub extern "C" fn corpus(scale: u32) -> u32 {
        let (text, failed) = super::report(scale);
        let mut last = LAST.lock().unwrap();
        *last = (text.into_bytes(), failed);
        last.0.len() as u32
    }

    /// where the text of the last report starts in the memory
    #[unsafe(no_mangle)]
    pub extern "C" fn text_ptr() -> u32 {
        LAST.lock().unwrap().0.as_ptr() as u32
    }

    /// 1 when the last report found a difference or the probe failed
    #[unsafe(no_mangle)]
    pub extern "C" fn failed() -> u32 {
        LAST.lock().unwrap().1 as u32
    }
}
