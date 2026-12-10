#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = ldsa_core::dsf::parse_dsf(data);
    let _ = ldsa_core::dsf::parse_dsf_with_meta(data);
});
