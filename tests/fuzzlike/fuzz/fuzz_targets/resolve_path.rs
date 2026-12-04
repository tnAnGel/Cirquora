#![no_main]
//! cargo-fuzz entry point; the invariants live in `cirquora_fuzzlike::targets::resolve_path`.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    cirquora_fuzzlike::targets::resolve_path(data);
});
