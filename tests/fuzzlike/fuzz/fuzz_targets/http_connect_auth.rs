#![no_main]
//! cargo-fuzz entry point; the invariants live in `cirquora_fuzzlike::targets::http_connect_auth`.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    cirquora_fuzzlike::targets::http_connect_auth(data);
});
