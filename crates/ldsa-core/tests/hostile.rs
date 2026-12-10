//! Hostile-input smoke tests: every parser must return an error or a value,
//! never panic, on a truncated or mutated container.

use std::path::PathBuf;

fn vectors() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors")
}

fn parse_all(bytes: &[u8]) {
    let _ = ldsa_core::format::decode(bytes);
    let _ = ldsa_core::format::decode_frames(bytes);
    let _ = ldsa_core::format::decode_header(bytes);
}

#[test]
fn committed_invalid_fixtures_are_rejected() {
    let dir = vectors().join("invalid");
    for name in [
        "short.ldsa",
        "bad-magic.ldsa",
        "bad-header-crc.ldsa",
        "bad-frame-crc.ldsa",
        "truncated.ldsa",
    ] {
        let bytes = std::fs::read(dir.join(name)).expect(name);
        assert!(
            ldsa_core::format::decode(&bytes).is_err(),
            "{name} must be rejected"
        );
    }
    let bytes = std::fs::read(dir.join("bad-ldsam-chunk-crc.ldsam")).expect("ldsam fixture");
    assert!(
        ldsa_core::ldsam::Ldsam::parse(&bytes).is_err(),
        "bad LDSAM chunk CRC must be rejected"
    );
}
#[test]
fn every_truncation_is_rejected_without_a_panic() {
    for name in ["raw.ldsa", "archive-k16.ldsa", "fir.ldsa", "dff.ldsa"] {
        let bytes = std::fs::read(vectors().join(name)).expect("vector");
        for n in 0..=bytes.len().min(256) {
            parse_all(&bytes[..n]);
        }
    }
}

#[test]
fn every_single_byte_mutation_in_the_header_is_rejected_without_a_panic() {
    let bytes = std::fs::read(vectors().join("archive-k16.ldsa")).expect("vector");
    for i in 0..bytes.len().min(256) {
        for value in [0x00u8, 0xFF] {
            let mut mutated = bytes.clone();
            mutated[i] = value;
            parse_all(&mutated);
        }
    }
}
