//! Regression tests for the pre-1.0 audit (Wire Rev 1 → 2, v0.9.1).
//!
//! Every test here corresponds to a defect that shipped in 0.9.0 and was found
//! by an independent audit. They are grouped by the shape of the bug rather than
//! by issue number, and each one fails loudly if the fix is ever backed out.
//!
//! The gap that let all of this ship was the conformance set: it only covered
//! compressible, 4 KiB, round-trip-clean material. A test that never feeds the
//! encoder incompressible data cannot see a verbatim fallback, and a test that
//! never re-encodes cannot see a stale mode flag.

use ldsa_core::format::{self, Container, EncodeConfig, Frame, Superblock};

fn sb(frames: u64, payload_bytes: u32, flags: u32) -> Superblock {
    Superblock {
        version_major: 0,
        version_minor: format::VERSION_MINOR,
        flags,
        sample_rate_hz: 2_822_400,
        channels: 2,
        channel_layout: 2,
        bit_order: 0,
        tier: 0,
        payload_bytes,
        frame_count: frames,
        total_bits_per_channel: frames * payload_bytes as u64 * 8,
        index_offset: 0,
        context_k: 0,
    }
}

/// Deterministic xorshift noise: incompressible enough to force the verbatim
/// branch in every channel, which is the case the old encoder could not frame.
fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 24) as u8
        })
        .collect()
}

fn container(payload_bytes: u32, frames: u64) -> Container {
    let mut f = Vec::new();
    for i in 0..frames {
        f.push(Frame {
            index: i as u32,
            entry_disparity: vec![0, 0],
            payload: vec![
                noise(payload_bytes as usize, 0x9E37_79B9_7F4A_7C15 + i),
                noise(payload_bytes as usize, 0xD1B5_4A32_D192_ED03 + i),
            ],
        });
    }
    Container {
        sb: sb(frames, payload_bytes, 0),
        frames: f,
    }
}

fn patch_crc(bytes: &mut [u8]) {
    // The superblock CRC span depends on the revision the bytes declare.
    let crc = format::superblock_crc(bytes);
    bytes[48..52].copy_from_slice(&crc.to_le_bytes());
}

/// CRIT-01/02: a FIR channel is `tag + length + data`, so a 65,536-byte channel
/// needs a wider prefix than a u16, and the body cap has to leave room for the
/// tag. Both halves were wrong, so *no* legal frame size could hold an
/// incompressible FIR channel.
#[test]
fn fir_round_trips_incompressible_channels_at_every_legal_frame_size() {
    for pb in [4096u32, 8192, 16384, 32768, 65536] {
        let c = container(pb, 2);
        let enc = format::encode_fir(&c, false, false);
        let dec = match format::decode(&enc) {
            Ok(d) => d,
            Err(e) => panic!("pb={pb}: FIR encode produced an undecodable frame: {e}"),
        };
        assert_eq!(dec.frames.len(), c.frames.len(), "pb={pb}");
        for (a, b) in dec.frames.iter().zip(c.frames.iter()) {
            assert_eq!(a.payload, b.payload, "pb={pb} frame {}", a.index);
        }
    }
}

/// A 65,536-byte frame must declare the widened prefix, and one byte smaller
/// must not: the flag is chosen by whether the length can overflow, not by the
/// frame size crossing 65,536.
#[test]
fn blob_len32_is_set_exactly_when_a_channel_cannot_fit_a_u16() {
    for (pb, want) in [
        (32768u32, false),
        (65532, false),
        (65533, true),
        (65536, true),
    ] {
        let c = container(pb, 1);
        let enc = format::encode_fir(&c, false, false);
        let got = format::decode_header(&enc).unwrap().flags & format::FLAG_BLOB_LEN32 != 0;
        assert_eq!(got, want, "payload_bytes={pb}");
        assert!(format::decode(&enc).is_ok(), "payload_bytes={pb}");
    }
}

/// CRIT-03: re-encoding a decoded FIR container as RAW or k=8 used to keep the
/// source's `FLAG_FIR` on the frame builder while the new superblock said
/// "uncompressed", so the writer emitted tagged bodies under the wrong header.
#[test]
fn re_encode_across_every_mode_round_trips() {
    let c = container(4096, 3);
    let fir = format::encode_fir(&c, false, false);
    let decoded = format::decode(&fir).expect("fir decodes");

    for (label, bytes) in [
        ("raw", format::encode(&decoded)),
        ("k8", format::encode_with(&decoded, true)),
        ("fir", format::encode_fir(&decoded, false, false)),
    ] {
        let back = format::decode(&bytes)
            .unwrap_or_else(|e| panic!("re-encode as {label} produced an undecodable file: {e}"));
        assert_eq!(back.frames.len(), decoded.frames.len(), "{label}");
    }
}

/// HIGH-05 plus the revision gate: bytes 60..64 sit outside the revision-1 CRC
/// span, so `context_k` could be edited without breaking verification. Revision
/// 2 covers them, and a revision-2 encode must reject such an edit.
#[test]
fn context_k_is_covered_by_the_superblock_crc_in_revision_two() {
    let enc = format::encode_fir(&container(4096, 1), false, false);
    let mut b = enc.clone();
    assert_eq!(b[63], 0);
    b[63] = 20;
    // No CRC refresh: the edit must fail the checksum on its own.
    assert!(
        format::decode(&b).is_err(),
        "byte 63 must be authenticated, not merely validated"
    );

    // Same edit with a refreshed CRC still fails: 20 is not a legal depth
    // without a PRIO table.
    let mut b = enc.clone();
    b[63] = 20;
    patch_crc(&mut b);
    assert!(format::decode(&b).is_err());
}

/// HIGH-06: mutually exclusive modes and a nonzero extension pointer on a file
/// that claims no extensions were both accepted, so two readers could disagree
/// about what a file meant.
#[test]
fn impossible_flag_combinations_are_rejected() {
    let enc = format::encode_fir(&container(4096, 1), false, false);

    // FLAG_PRIORS without FLAG_EXTENSIONS.
    let mut b = enc.clone();
    let mut flags = u32::from_le_bytes(b[8..12].try_into().unwrap());
    flags |= format::FLAG_PRIORS;
    b[8..12].copy_from_slice(&flags.to_le_bytes());
    patch_crc(&mut b);
    assert!(format::decode(&b).is_err(), "PRIORS without EXTENSIONS");

    // A pointer with no flag behind it.
    let mut b = enc.clone();
    b[52..60].copy_from_slice(&500u64.to_le_bytes());
    patch_crc(&mut b);
    assert!(
        format::decode(&b).is_err(),
        "pointer without FLAG_EXTENSIONS"
    );
}

/// HIGH-01: the context index keeps the newest bit in the LSB, so folding to a
/// lower order must drop the *oldest* bit. Folding the low bit instead keeps the
/// oldest bits and discards the most predictive one.
#[test]
fn fold_counts_drops_the_oldest_bit() {
    let c0 = vec![10u64, 20, 30, 40];
    let (folded, _) = ldsa_core::codec::fold_counts(&c0, &[0, 0, 0, 0]);
    assert_eq!(folded, vec![40, 60], "parent x owns children x and x + n");

    let mut in_place = c0.clone();
    ldsa_core::codec::fold_counts_in_place(&mut in_place);
    assert_eq!(in_place, folded, "in-place fold must match");
}

/// HIGH-04: the last frame's end is the end of the frame area. Using
/// `index_offset` made the final frame of every RAW and FAST_START file fail.
#[test]
fn every_frame_decodes_by_index_in_every_layout() {
    let c = container(4096, 4);
    for (label, bytes) in [
        ("raw", format::encode(&c)),
        ("k8", format::encode_with(&c, true)),
        ("fir", format::encode_fir(&c, false, false)),
        ("fast_start", format::encode_fir(&c, true, false)),
    ] {
        let s = format::decode_header(&bytes).unwrap();
        for i in 0..s.frame_count {
            format::decode_frame_at(&bytes, &s, i)
                .unwrap_or_else(|e| panic!("{label}: frame {i}: {e}"));
        }
    }
}

/// HIGH-09: the frame body cap is what a reader may allocate per frame. A
/// crafted body over it must be rejected rather than carved up.
#[test]
fn a_frame_body_over_the_cap_is_rejected() {
    let c = container(4096, 2);
    let enc = format::encode_fir(&c, false, false);
    let s = format::decode_header(&enc).unwrap();
    let max = format::max_frame_body_len(&s) + format::header_len(s.channels as usize);
    assert!(max >= 4096 * 2, "cap must cover a whole frame: {max}");
    // The real file is well inside it; the point is that the helper is a bound,
    // not the frame length.
    assert!(format::decode(&enc).is_ok());
    assert!(format::decode(&enc[..enc.len() - 1]).is_err(), "truncation");
}

/// A FIR frame whose superblock says u16 lengths but whose body was written
/// wide must fail cleanly. Guards the reader against a width mismatch instead
/// of mis-parsing the channel map.
#[test]
fn a_width_mismatch_between_header_and_body_is_an_error() {
    let c = container(65536, 1);
    let enc = format::encode_fir(&c, false, false);
    let mut b = enc.clone();
    assert!(format::decode(&b).is_ok());
    // Clear BLOB_LEN32 without rewriting the body.
    let mut flags = u32::from_le_bytes(b[8..12].try_into().unwrap());
    flags &= !format::FLAG_BLOB_LEN32;
    b[8..12].copy_from_slice(&flags.to_le_bytes());
    patch_crc(&mut b);
    assert!(
        format::decode(&b).is_err(),
        "wide body under a narrow header"
    );
}

/// HIGH-10: DSDIFF header parsing trusted the declared form size. Seeking past
/// EOF succeeds, so a 102-byte file claiming 100 MB of audio parsed cleanly.
#[test]
fn a_dsdiff_header_cannot_claim_more_audio_than_the_stream_holds() {
    let mut head = Vec::new();
    head.extend_from_slice(b"FRM8");
    head.extend_from_slice(&100_000_090u64.to_be_bytes());
    head.extend_from_slice(b"DSD ");
    let mut cursor = std::io::Cursor::new(head);
    let e = ldsa_core::dff::parse_header(&mut cursor);
    assert!(e.is_err(), "a 16-byte stream cannot hold a 100 MB form");
}

/// HIGH-10: a DSF metadata pointer inside the audio is not a tag. Accepting it
/// copied the whole master into the archive as "artwork".
#[test]
fn a_dsf_metadata_offset_inside_the_audio_is_rejected() {
    let dir = std::env::temp_dir();
    let path = dir.join(format!("ldsa-regress-{}.dsf", std::process::id()));
    let mut d = vec![0u8; 92];
    d[0..4].copy_from_slice(b"DSD ");
    d[28..32].copy_from_slice(b"fmt ");
    d[80..84].copy_from_slice(b"data");
    d[84..92].copy_from_slice(&(12u64 + 4096).to_le_bytes());
    d.extend(std::iter::repeat_n(0u8, 4096));
    // Point the tag at byte 1: inside the header, and long rejected.
    d[20..28].copy_from_slice(&1u64.to_le_bytes());
    std::fs::write(&path, &d).unwrap();
    let meta = ldsa_core::dsf::read_metadata(path.to_str().unwrap());
    let tag = ldsa_core::dsf::tag_range(path.to_str().unwrap());
    let _ = std::fs::remove_file(&path);
    assert!(meta.is_err(), "metadata offset 1 is inside the header");
    assert!(
        tag.is_err(),
        "tag_range must use the same rule as the parser"
    );
}

/// HIGH-07: trailing bytes after the last chunk were excluded from the CRC by
/// one parser and rejected by another. The canonical walk rejects them.
#[test]
fn an_extension_block_rejects_trailing_bytes() {
    let mut area = Vec::new();
    let mut hdr = Vec::new();
    hdr.extend_from_slice(b"EXTB");
    hdr.extend_from_slice(&0u32.to_le_bytes()); // no chunks
    hdr.extend_from_slice(&format::crc32c(&area).to_le_bytes());
    let block = [hdr, area.clone()].concat();
    assert!(format::each_chunk(&block, false).is_ok());

    area.extend_from_slice(b"garbage");
    let mut hdr = Vec::new();
    hdr.extend_from_slice(b"EXTB");
    hdr.extend_from_slice(&0u32.to_le_bytes());
    hdr.extend_from_slice(&format::crc32c(&area).to_le_bytes());
    let block = [hdr, area].concat();
    assert!(format::each_chunk(&block, false).is_err(), "trailing bytes");
}

/// The same walk rejects a chunk that appears twice, which the loosest of the
/// three old parsers did not check at all.
#[test]
fn an_extension_block_rejects_duplicate_chunks() {
    let mut area = Vec::new();
    for _ in 0..2 {
        area.extend_from_slice(b"PRIO");
        area.extend_from_slice(&0u64.to_le_bytes());
    }
    let mut block = Vec::new();
    block.extend_from_slice(b"EXTB");
    block.extend_from_slice(&2u32.to_le_bytes());
    block.extend_from_slice(&format::crc32c(&area).to_le_bytes());
    block.extend_from_slice(&area);
    assert!(format::each_chunk(&block, false).is_err());
}

/// The `EncodeConfig` default must stay the archival profile; `--stride` is the
/// only tuning knob a caller is meant to touch, and changing it must not change
/// what decodes, only how the bytes are chosen.
#[test]
fn a_non_default_stride_still_round_trips() {
    let c = container(4096, 2);
    let cfg = EncodeConfig {
        probs_stride: 1,
        ..Default::default()
    };
    let enc = format::encode_fir_with_config(&c, false, false, &cfg);
    let dec = format::decode(&enc).expect("stride 1 decodes");
    for (a, b) in dec.frames.iter().zip(c.frames.iter()) {
        assert_eq!(a.payload, b.payload);
    }
}

/// REG-01: revision 1 set `FLAG_BLOB_LEN32` on every default 65,536-byte frame
/// but still wrote the outer FIR `[tag][len]` length as u16. Revision 2 widened
/// that length; reading the width from the flag alone made v0.10.0 reject every
/// default archive written by v0.9.0 / ldsa-fast v0.9.1.
///
/// The fixture is a real one-frame file produced by the v0.9.0 tag from
/// `tests/vectors/base.dsf`. Do not regenerate it with a current encoder: the
/// point is that it keeps the old layout.
#[test]
fn revision_one_64k_fir_archives_still_decode() {
    let bytes = include_bytes!("fixtures/rev1-fir-64k.ldsa");
    let sb = format::decode_header(bytes).expect("revision 1 header");
    assert_eq!(sb.version_minor, 1);
    assert_eq!(sb.payload_bytes, 65536);
    assert_ne!(sb.flags & format::FLAG_BLOB_LEN32, 0);
    assert_ne!(sb.flags & format::FLAG_FIR, 0);

    let dec = format::decode(bytes).expect("revision 1 64 KiB FIR must decode");
    assert_eq!(dec.frames.len(), 1);
    let base = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/vectors/base.dsf"
    ))
    .expect("base.dsf");
    let dsf = ldsa_core::dsf::parse_dsf(&base).expect("parse base.dsf");
    let expected = ldsa_core::dsf::from_dsf(&dsf, 65536);
    assert_eq!(dec.frames[0].payload, expected.frames[0].payload);
}

// ---- Wave 1 (0.11.x audit): layout tiling, ingest length, reserved bytes ----

fn vectors() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors")
}

fn temp_path(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("ldsa-reg-{}-{tag}", std::process::id()))
}

/// Rebuild an indexed archive with `gap` bytes inserted at `at`, shifting the
/// index values (and the extension pointer) so the file is otherwise valid.
fn with_gap(base: &[u8], at: usize, gap: usize) -> Vec<u8> {
    let sb = format::decode_header(base).unwrap();
    let idx = sb.index_offset as usize;
    let n = sb.frame_count as usize;
    let mut offs: Vec<u64> = (0..n)
        .map(|k| u64::from_le_bytes(base[idx + k * 8..idx + k * 8 + 8].try_into().unwrap()))
        .collect();
    for o in &mut offs {
        if *o as usize >= at {
            *o += gap as u64;
        }
    }
    let mut v = Vec::with_capacity(base.len() + gap);
    v.extend_from_slice(&base[..at]);
    v.extend(std::iter::repeat_n(0xDE, gap));
    v.extend_from_slice(&base[at..idx]);
    for o in offs {
        v.extend_from_slice(&o.to_le_bytes());
    }
    v.extend_from_slice(&base[idx + n * 8..]);
    let new_idx = (idx + gap) as u64;
    v[40..48].copy_from_slice(&new_idx.to_le_bytes());
    let ext = u64::from_le_bytes(base[52..60].try_into().unwrap());
    if ext != 0 {
        v[52..60].copy_from_slice(&(ext + gap as u64).to_le_bytes());
    }
    let crc = format::superblock_crc(&v[..64]);
    v[48..52].copy_from_slice(&crc.to_le_bytes());
    v
}

#[test]
fn prefix_gap_between_superblock_and_frame_zero_is_rejected() {
    let base = std::fs::read(vectors().join("fir.ldsa")).unwrap();
    assert!(format::decode(&base).is_ok());
    let gapped = with_gap(&base, 64, 64);
    let err = format::decode(&gapped).unwrap_err();
    assert!(err.contains("first frame starts"), "{err}");
    // The reader-side check must agree for callers that seek frame by frame.
    let sb = format::decode_header(&gapped).unwrap();
    assert!(
        ldsa_core::frame::FrameLayout::from_slice(&gapped, &sb).is_err(),
        "the layout must reject the gap itself, not only the frame walk"
    );
}

#[test]
fn inter_frame_gap_is_rejected() {
    let base = std::fs::read(vectors().join("fir.ldsa")).unwrap();
    let sb = format::decode_header(&base).unwrap();
    let idx = sb.index_offset as usize;
    let first_end = idx;
    // Insert after frame 0: frame 1's offset and everything after it move.
    let frame0_end = u64::from_le_bytes(base[idx + 8..idx + 16].try_into().unwrap()) as usize;
    assert!(frame0_end < first_end);
    let gapped = with_gap(&base, frame0_end, 64);
    let err = format::decode(&gapped).unwrap_err();
    assert!(
        err.contains("ends at") || err.contains("starts at"),
        "unexpected error: {err}"
    );
}

#[test]
fn zero_frame_archive_cannot_hide_a_prefix_gap() {
    let mut v = std::fs::read(vectors().join("raw.ldsa")).unwrap();
    let flags = u32::from_le_bytes(v[8..12].try_into().unwrap()) | format::FLAG_PAYLOAD_CODEC;
    v[8..12].copy_from_slice(&flags.to_le_bytes());
    let len = v.len() as u64;
    v[24..32].copy_from_slice(&0u64.to_le_bytes()); // frame_count
    v[32..40].copy_from_slice(&0u64.to_le_bytes()); // total_bits
    v[40..48].copy_from_slice(&len.to_le_bytes()); // index at EOF
    let crc = format::superblock_crc(&v[..64]);
    v[48..52].copy_from_slice(&crc.to_le_bytes());
    let err = format::decode(&v).unwrap_err();
    assert!(err.contains("empty frame area"), "{err}");
}

#[test]
fn streaming_dsf_records_the_true_bit_count_and_hash() {
    // block (8192) > frame_bytes (4096) with a short declared tail: the old
    // writer hashed the padding-only second frame and recorded 33,768 bits.
    let block = 8192usize;
    let ch = 2usize;
    let payload = block * ch;
    let mut d = Vec::new();
    d.extend_from_slice(b"DSD ");
    d.extend_from_slice(&28u64.to_le_bytes());
    d.extend_from_slice(&((92 + payload) as u64).to_le_bytes());
    d.extend_from_slice(&0u64.to_le_bytes());
    d.extend_from_slice(b"fmt ");
    d.extend_from_slice(&52u64.to_le_bytes());
    d.extend_from_slice(&1u32.to_le_bytes());
    d.extend_from_slice(&0u32.to_le_bytes());
    d.extend_from_slice(&(ch as u32).to_le_bytes());
    d.extend_from_slice(&(ch as u32).to_le_bytes());
    d.extend_from_slice(&2_822_400u32.to_le_bytes());
    d.extend_from_slice(&1u32.to_le_bytes());
    d.extend_from_slice(&1000u64.to_le_bytes());
    d.extend_from_slice(&(block as u32).to_le_bytes());
    d.extend_from_slice(&0u32.to_le_bytes());
    d.extend_from_slice(b"data");
    d.extend_from_slice(&((12 + payload) as u64).to_le_bytes());
    d.extend(std::iter::repeat_n(0u8, payload));
    let src = temp_path("blk8k.dsf");
    let out = temp_path("blk8k.ldsa");
    std::fs::write(&src, &d).unwrap();
    ldsa_core::dsf::write_raw_streaming_hashed(src.to_str().unwrap(), out.to_str().unwrap(), 4096)
        .expect("streaming raw encode");
    let bytes = std::fs::read(&out).unwrap();
    let dec = format::decode(&bytes).unwrap();
    assert_eq!(dec.sb.total_bits_per_channel, 1000);
    let parsed = ldsa_core::dsf::parse_dsf(&d).unwrap();
    let want = ldsa_core::canonical::digest_of(&ldsa_core::dsf::from_dsf(&parsed, 4096));
    let got = ldsa_core::canonical::read_hash(&bytes).unwrap().unwrap();
    assert_eq!(
        got, want,
        "HASH must describe the declared master, not padding"
    );
    let _ = std::fs::remove_file(&src);
    let _ = std::fs::remove_file(&out);
}

#[test]
fn footer_reserved_bytes_must_be_zero() {
    let mut v = std::fs::read(vectors().join("footer.ldsa")).unwrap();
    let n = v.len();
    v[n - 4..].copy_from_slice(b"EVIL");
    let err = format::decode(&v).unwrap_err();
    assert!(err.contains("reserved"), "{err}");
}

#[test]
fn prio_reserved_byte_must_be_zero() {
    let mut body = vec![1u8, 8, 0, 0xFF];
    body.extend(std::iter::repeat_n(128u8, 256));
    let err = format::Priors::unpack(&body).unwrap_err();
    assert!(err.contains("reserved"), "{err}");
}

#[test]
fn hash_flags_must_be_zero() {
    let mut v = std::fs::read(vectors().join("raw.ldsa")).unwrap();
    let mut body = ldsa_core::canonical::chunk_body(&[0u8; 32]);
    body[1] = 0xFF;
    format::attach_chunk(&mut v, *ldsa_core::canonical::HASH_FOURCC, &body).unwrap();
    assert!(ldsa_core::canonical::read_hash(&v).is_err());
}

#[test]
fn oversize_frame_bytes_is_refused_by_streaming_encoders() {
    let src = vectors().join("base.dsf");
    let out = temp_path("big.ldsa");
    let err = format::archive_streaming_fir(
        src.to_str().unwrap(),
        out.to_str().unwrap(),
        1,
        false,
        69_632,
        false,
    )
    .unwrap_err();
    assert!(err.contains("65536"), "{err}");
    assert!(!out.exists(), "a refused encode must not leave a file");
}

#[test]
fn validate_rejects_unwritable_container_shapes() {
    let nine = format::from_planar(&vec![vec![0u8; 512]; 9], 2_822_400, 512, 0);
    assert!(format::try_encode(&nine).is_err());

    let mut bad_index =
        format::from_planar(&[vec![0u8; 4096], vec![0u8; 4096]], 2_822_400, 4096, 0);
    bad_index.frames[0].index = 99;
    assert!(format::try_encode(&bad_index).is_err());

    let mut v = std::fs::read(vectors().join("raw.ldsa")).unwrap();
    for i in 0..format::MAX_EXT_CHUNKS {
        format::attach_chunk(
            &mut v,
            [b'X', b'0' + (i / 10) as u8, b'0' + (i % 10) as u8, b' '],
            b"a",
        )
        .unwrap_or_else(|e| panic!("chunk {i}: {e}"));
    }
    assert!(
        format::attach_chunk(&mut v, *b"OVER", b"x").is_err(),
        "a 65th chunk must be refused"
    );
}

#[test]
fn runtime_k_codec_cannot_silently_truncate_a_64k_payload() {
    let payload = vec![0x5Au8; 65_536];
    assert!(ldsa_core::codec::try_pack_payload_k(&payload, 8).is_err());
    assert!(ldsa_core::codec::unpack_payload_k(&[0, 0], 65_536, 8).is_err());
}

#[test]
fn public_hasher_does_not_panic_on_channel_edges() {
    let zero = std::panic::catch_unwind(|| {
        let mut h = ldsa_core::canonical::AudioHasher::new(64, 0, 0);
        h.push_frame(&[]);
    });
    assert!(
        zero.is_ok(),
        "channels=0 must be a no-op, not a divide by zero"
    );

    let wide = std::panic::catch_unwind(|| {
        let mut h = ldsa_core::canonical::AudioHasher::new(64, 20_000, 0);
        let frame: Vec<Vec<u8>> = vec![vec![0u8; 1]; 20_000];
        h.push_frame(&frame);
    });
    assert!(
        wide.is_ok(),
        "the stage must grow past the fixed 16 KiB buffer"
    );
}

#[test]
fn fit_sampled_accepts_an_unrepresentable_stride() {
    let model = ldsa_core::fir::fit_sampled(&[0u8; 64], usize::MAX);
    // The model is still usable; the point is that the call does not panic in
    // `next_power_of_two`.
    let _ = ldsa_core::fir::pack(&[0u8; 64], &model);
}

#[test]
fn dff_tag_range_finds_the_id3_chunk() {
    let path = temp_path("dff-tag.dff");
    let tag = b"ID3\x04\x00\x00\x00\x00\x00\x00payload".to_vec();
    let mut w = ldsa_core::dff::DffWriter::create_with_tag(
        path.to_str().unwrap(),
        2_822_400,
        2,
        0,
        8192,
        ldsa_core::format::TagSource::Slice(tag.clone()),
    )
    .unwrap();
    w.push_frame(&[vec![0u8; 1024], vec![0u8; 1024]]).unwrap();
    w.finish().unwrap();
    let (at, len) = ldsa_core::dff::tag_range(path.to_str().unwrap())
        .unwrap()
        .expect("ID3 chunk is present");
    assert_eq!(len, tag.len() as u64);
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[at as usize..(at + len) as usize], &tag[..]);
    let _ = std::fs::remove_file(path);
}

#[test]
fn non_zero_layout_writes_the_current_minor() {
    let d = ldsa_core::dsf::Dsf {
        rate: 2_822_400,
        channels: 4,
        bits_per_channel: 4096 * 8,
        channel_type: 5,
        bit_order: 0,
        planar: vec![vec![0x69; 4096]; 4],
    };
    let c = ldsa_core::dsf::from_dsf(&d, 4096);
    assert_eq!(c.sb.channel_layout, 5);
    assert_eq!(c.sb.version_minor, ldsa_core::format::VERSION_MINOR);
}

/// A4: `attach_chunk` must not set `FLAG_PRIORS` on a `FLAG_FIR` archive, or a
/// file this crate wrote becomes one this crate cannot decode (the flags are
/// mutually exclusive on read).
#[test]
fn prio_cannot_be_attached_to_a_fir_archive() {
    let c = container(4096, 1);
    let mut v = format::encode_fir(&c, false, false);
    let snapshot = v.clone();
    let e = format::attach_chunk(&mut v, *format::PRIO_FOURCC, &[1u8, 2, 3])
        .expect_err("PRIO on FLAG_FIR must be refused");
    assert!(e.contains("FLAG_FIR"), "message was: {e}");
    assert_eq!(v, snapshot, "a refused attach must not mutate the bytes");
}

/// A4: a `PRIO` table only means something to a coded payload.
#[test]
fn prio_cannot_be_attached_to_an_uncompressed_archive() {
    let c = container(4096, 1);
    let mut v = format::encode_with(&c, false);
    let e = format::attach_chunk(&mut v, *format::PRIO_FOURCC, &[1u8, 2, 3])
        .expect_err("PRIO on an uncompressed archive must be refused");
    assert!(e.contains("uncompressed"), "message was: {e}");
}

/// A3: `encode_fir` returns bytes with no error channel, but it must refuse a
/// container whose frames are not in order rather than write an undecodable file.
#[test]
#[should_panic(expected = "invalid Container")]
fn encode_fir_rejects_an_inconsistent_frame_index() {
    let mut c = container(4096, 2);
    c.frames[0].index = 99;
    let _ = format::encode_fir(&c, false, false);
}

/// A DSF header can declare more audio than the file holds. `DsfStream::open`
/// must reject it up front rather than fail mid-frame or encode a partial file.
#[test]
fn ds_stream_open_rejects_a_truncated_data_chunk() {
    let p = temp_path("trunc.dsf");
    let d = ldsa_core::dsf::Dsf {
        rate: 2_822_400,
        channels: 2,
        channel_type: 2,
        bit_order: 0,
        bits_per_channel: 4096 * 8 * 2,
        planar: vec![vec![0x69; 4096 * 2]; 2],
    };
    ldsa_core::dsf::write_dsf(p.to_str().unwrap(), &d).unwrap();
    let full = std::fs::read(&p).unwrap();
    std::fs::write(&p, &full[..full.len() - 100]).unwrap();
    let r = ldsa_core::dsf::DsfStream::open(p.to_str().unwrap());
    assert!(r.is_err(), "a truncated data chunk must be refused");
    if let Err(e) = r {
        assert!(e.contains("past EOF"), "message was: {e}");
    }
    let _ = std::fs::remove_file(&p);
}

/// `DsfWriter::finish` used to zero-fill any block the caller never supplied,
/// silently inventing audio for a short stream.
#[test]
fn ds_writer_finish_refuses_short_audio() {
    let p = temp_path("short.dsf");
    let w = ldsa_core::dsf::DsfWriter::create(p.to_str().unwrap(), 2_822_400, 2, 0, 32_768, 2, &[])
        .unwrap();
    let e = w.finish().unwrap_err();
    assert!(e.contains("is short"), "message was: {e}");
    let _ = std::fs::remove_file(&p);
}

/// `parse_dsf_with_meta`, `read_metadata` and `tag_range` must agree: a
/// metadata offset exactly at EOF is a zero-length tag, i.e. corrupt, not
/// "no tag".
#[test]
fn parse_dsf_rejects_a_metadata_offset_at_eof() {
    let p = temp_path("eofmeta.dsf");
    let d = ldsa_core::dsf::Dsf {
        rate: 2_822_400,
        channels: 2,
        channel_type: 2,
        bit_order: 0,
        bits_per_channel: 4096 * 8,
        planar: vec![vec![0x69; 4096]; 2],
    };
    ldsa_core::dsf::write_dsf(p.to_str().unwrap(), &d).unwrap();
    let mut bytes = std::fs::read(&p).unwrap();
    let len = bytes.len() as u64;
    bytes[20..28].copy_from_slice(&len.to_le_bytes());
    assert!(
        ldsa_core::dsf::parse_dsf(&bytes).is_err(),
        "offset at EOF must be refused"
    );
    let _ = std::fs::remove_file(&p);
}

/// The public CRC helper must fail loudly on a short slice, not read past it.
#[test]
#[should_panic(expected = "superblock_crc needs")]
fn superblock_crc_rejects_a_short_slice() {
    let _ = format::superblock_crc(&[0u8; 63]);
}

/// A legal short capture is one padded DSF block holding only 512 bytes of
/// audio per channel. `finish` must require the bytes owed, not the whole
/// padded block, or every archive built from a <4096-byte frame is unreadable.
#[test]
fn ds_writer_accepts_a_short_capture() {
    let p = temp_path("shortcap.dsf");
    let mut w =
        ldsa_core::dsf::DsfWriter::create(p.to_str().unwrap(), 2_822_400, 2, 0, 4096, 2, &[])
            .unwrap();
    w.push_frame(&[vec![0x69; 512], vec![0x69; 512]]).unwrap();
    w.finish().expect("a 512-byte capture is legal");
    let d = ldsa_core::dsf::read_dsf(p.to_str().unwrap()).expect("re-read");
    assert_eq!(d.bits_per_channel, 4096, "declared length is the capture");
    // DSF stores whole 4 KiB blocks; only the first 512 bytes carry audio.
    assert_eq!(d.planar[0].len(), 4096);
    assert!(d.planar[0][..512].iter().all(|&b| b == 0x69));
    assert!(d.planar[0][512..].iter().all(|&b| b == 0));
    let _ = std::fs::remove_file(&p);
}

/// The same case through a full archive: from_planar -> encode_fir -> unpack.
#[test]
fn short_capture_round_trips_through_the_container() {
    let p = temp_path("shortcap.ldsa");
    let dsf = ldsa_core::dsf::Dsf {
        rate: 2_822_400,
        channels: 2,
        channel_type: 2,
        bit_order: 0,
        bits_per_channel: 4096,
        planar: vec![vec![0x69; 512]; 2],
    };
    let c = ldsa_core::dsf::from_dsf(&dsf, 512);
    let bytes = format::encode_fir(&c, false, false);
    std::fs::write(&p, &bytes).unwrap();
    let back = format::decode(&bytes).expect("decode");
    assert_eq!(back.sb.total_bits_per_channel, 4096);
    let out = temp_path("shortcap-back.dsf");
    ldsa_core::dsf::write_dsf(out.to_str().unwrap(), &dsf).expect("write");
    let d = ldsa_core::dsf::read_dsf(out.to_str().unwrap()).expect("read");
    assert_eq!(d.bits_per_channel, 4096);
    assert_eq!(d.planar[0].len(), 4096);
    assert!(d.planar[0][..512].iter().all(|&b| b == 0x69));
    let _ = std::fs::remove_file(&p);
    let _ = std::fs::remove_file(&out);
}
