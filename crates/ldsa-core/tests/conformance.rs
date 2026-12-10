//! Every committed vector must decode, frame for frame, to `base.dsf`.

use std::path::Path;

use ldsa_core::{dsf, format};

fn vectors() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors")
}

fn payload(name: &str) -> Vec<Vec<u8>> {
    let bytes = std::fs::read(vectors().join(name)).expect("read vector");
    let l = format::decode(&bytes).expect("decode vector");
    let ch = l.sb.channels as usize;
    let mut out = vec![Vec::new(); ch];
    for f in &l.frames {
        for (dst, src) in out.iter_mut().zip(&f.payload) {
            dst.extend_from_slice(src);
        }
    }
    out
}

#[test]
fn every_vector_decodes_to_the_reference_payload() {
    let base = std::fs::read(vectors().join("base.dsf")).expect("base.dsf");
    let d = dsf::parse_dsf(&base).expect("parse base.dsf");
    let want: Vec<Vec<u8>> = d.planar;
    for name in [
        "raw.ldsa",
        "archive-k16.ldsa",
        "fir.ldsa",
        "archive-k16-tagged.ldsa",
        "fir-tagged.ldsa",
        "dff.ldsa",
    ] {
        assert_eq!(payload(name), want, "{name}");
    }
}

#[test]
fn matrix_vectors_decode_to_their_sources() {
    let base_bytes = std::fs::read(vectors().join("base.dsf")).expect("base.dsf");
    let base = dsf::parse_dsf(&base_bytes).expect("parse base.dsf");
    for name in ["footer.ldsa", "faststart.ldsa", "k8.ldsa"] {
        assert_eq!(payload(name), base.planar, "{name}");
    }

    let fir64 = payload("fir-64k.ldsa");
    let n = base.planar[0].len();
    for (c, channel) in base.planar.iter().enumerate() {
        assert_eq!(&fir64[c][..n], &channel[..], "fir-64k channel {c}");
    }
    let fir64_sb = format::decode(&std::fs::read(vectors().join("fir-64k.ldsa")).unwrap())
        .expect("fir-64k")
        .sb;
    assert_ne!(fir64_sb.flags & format::FLAG_BLOB_LEN32, 0);
    assert_ne!(fir64_sb.flags & format::FLAG_FIR, 0);

    let pattern = dsf::parse_dsf(&std::fs::read(vectors().join("pattern.dsf")).unwrap()).unwrap();
    assert_eq!(payload("pattern-fir.ldsa"), pattern.planar);

    let six = dsf::parse_dsf(&std::fs::read(vectors().join("sixch.dsf")).unwrap()).unwrap();
    assert_eq!(payload("sixch.ldsa"), six.planar);
    let six_sb = format::decode(&std::fs::read(vectors().join("sixch.ldsa")).unwrap())
        .expect("sixch")
        .sb;
    assert_eq!(six_sb.channels, 6);

    let tail = dsf::parse_dsf(&std::fs::read(vectors().join("tailbits.dsf")).unwrap()).unwrap();
    assert_eq!(payload("tailbits.ldsa"), tail.planar);
    assert_ne!(tail.bits_per_channel % 8, 0);
}

#[test]
fn pattern_vector_decodes_to_its_own_source_and_is_not_palindromic() {
    let src = std::fs::read(vectors().join("pattern.dsf")).expect("pattern.dsf");
    let d = dsf::parse_dsf(&src).expect("parse pattern.dsf");
    let got = payload("pattern.ldsa");
    assert_eq!(got, d.planar);
    let bytes = &d.planar[0];
    let reversed: Vec<u8> = bytes.iter().rev().copied().collect();
    let bit_reversed: Vec<u8> = bytes.iter().map(|b| b.reverse_bits()).collect();
    assert_ne!(bytes, &reversed, "pattern must not be byte-palindromic");
    assert_ne!(bytes, &bit_reversed, "pattern must not be bit-palindromic");
}

#[test]
fn the_current_wire_is_the_revision_this_build_writes() {
    let bytes = std::fs::read(vectors().join("archive-k16.ldsa")).unwrap();
    let sb = format::decode_header(&bytes).unwrap();
    assert_eq!(sb.version_minor, format::VERSION_MINOR);
    assert_eq!(bytes[63], 16, "context_k");
}

/// A published revision is never reinterpreted: a revision-1 file keeps the
/// narrower superblock CRC span it was written with, even though this build
/// writes revision 2. Relabel one and re-stamp the old CRC to prove the reader
/// keys the span off the file's own revision byte.
#[test]
fn revision_one_files_still_verify_with_their_own_crc_span() {
    let mut bytes = std::fs::read(vectors().join("fir.ldsa")).unwrap();
    bytes[6..8].copy_from_slice(&1u16.to_le_bytes());
    let mut v = Vec::new();
    v.extend_from_slice(&bytes[0..48]);
    v.extend_from_slice(&bytes[52..60]);
    let crc = format::crc32c(&v);
    bytes[48..52].copy_from_slice(&crc.to_le_bytes());
    let sb = format::decode_header(&bytes).expect("revision 1 header");
    assert_eq!(sb.version_minor, 1);
    assert!(
        format::decode(&bytes).is_ok(),
        "revision 1 body must decode"
    );

    // The same file relabelled revision 2 must fail: the wider span does not
    // match, so a downgrade cannot launder bytes 60..64.
    bytes[6..8].copy_from_slice(&2u16.to_le_bytes());
    assert!(format::decode_header(&bytes).is_err());
}

#[test]
fn dff_vector_parses_to_the_same_planar_payload() {
    let bytes = std::fs::read(vectors().join("base.dff")).expect("base.dff");
    let d = ldsa_core::dff::parse_dff(&bytes).expect("parse dff");
    let base = std::fs::read(vectors().join("base.dsf")).expect("base.dsf");
    let s = dsf::parse_dsf(&base).expect("parse base.dsf");
    assert_eq!(d.planar, s.planar);
    assert_eq!(d.rate, s.rate);
    assert_eq!(d.channels, s.channels);
}

#[test]
fn ldsam_vector_targets_the_reference_payload() {
    let bytes = std::fs::read(vectors().join("base.ldsam")).expect("base.ldsam");
    let l = ldsa_core::ldsam::Ldsam::parse(&bytes).expect("parse ldsam");
    assert_eq!(
        u16::from_le_bytes([bytes[4], bytes[5]]),
        ldsa_core::ldsam::LDSAM_VERSION
    );
    let base = std::fs::read(vectors().join("base.dsf")).expect("base.dsf");
    let d = dsf::parse_dsf(&base).expect("parse base.dsf");
    let container = dsf::from_dsf(&d, 4096);
    assert_eq!(l.target_sha256, ldsa_core::canonical::digest_of(&container));
    assert_eq!(
        l.target_bits_per_channel,
        container.sb.total_bits_per_channel
    );
    assert_eq!(l.target_rate_hz, 2_822_400);
    assert_eq!(l.target_channels, 2);
    assert!(l.chunk(b"TAGS").is_some());
    assert!(l.chunk(b"ORIG").is_some());
}
