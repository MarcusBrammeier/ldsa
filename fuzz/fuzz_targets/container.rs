#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // Every public container parser must return or refuse; none may panic.
    let _ = ldsa_core::format::decode(data);
    let _ = ldsa_core::format::decode_frames(data);
    if let Ok(sb) = ldsa_core::format::decode_header(data) {
        let _ = ldsa_core::format::read_extension(data, &sb);
        let _ = ldsa_core::frame::FrameLayout::from_slice(data, &sb);
    }
});
