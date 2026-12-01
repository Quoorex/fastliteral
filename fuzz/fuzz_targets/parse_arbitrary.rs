#![no_main]

use fastliteral_core::{parse, RustBuilder};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let mut builder = RustBuilder::default();
        let _ = parse(text, &mut builder);
    }

    let lossy = String::from_utf8_lossy(data);
    let mut builder = RustBuilder::default();
    let _ = parse(&lossy, &mut builder);
});
