#![no_main]
//! cargo-fuzz entry point; the invariants live in `cirquora_fuzzlike::targets::profile_import`.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    cirquora_fuzzlike::targets::profile_import(data);
});
