//! Channel pairing in the FIR decoder.
//!
//! A stereo frame decodes its two FIR channels in one lockstep loop, and the
//! pairing is by *adjacent tag-2 channels*. These tests pin the boundaries:
//! mono, odd channel counts, and frames where a verbatim/k=8 channel sits
//! between FIR ones, so a pairing rule can never shift a model onto the wrong
//! channel. Each test also asserts the tag layout it believes it built, so it
//! cannot silently stop covering the case it was written for.

use ldsa_core::canonical::AudioHasher;
use ldsa_core::format::{self, Container, Frame, Superblock, SUPERBLOCK_LEN};
use ldsa_core::frame::{decode_frame_body, decode_frame_body_canonical};
use ldsa_core::{codec, fir};

fn sb(ch: usize, frames: u64, payload_bytes: u32) -> Superblock {
    Superblock {
        version_major: 0,
        version_minor: format::VERSION_MINOR,
        flags: 0,
        sample_rate_hz: 2_822_400,
        channels: ch as u8,
        channel_layout: 0,
        bit_order: 0,
        tier: 0,
        payload_bytes,
        frame_count: frames,
        total_bits_per_channel: frames * payload_bytes as u64 * 8,
        index_offset: 0,
        context_k: 0,
    }
}

/// Incompressible bytes: the encoder always picks the verbatim tag for these.
fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut s = seed | 1;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 24) as u8
        })
        .collect()
}

/// A short-period pattern: the 64-tap fit predicts it almost perfectly, so the
/// encoder picks the FIR tag. `period` keeps the channels' models distinct.
fn tone(n: usize, period: usize, phase: usize) -> Vec<u8> {
    (0..n)
        .map(|i| {
            if (i + phase) % period < period / 2 {
                0x00
            } else {
                0xFF
            }
        })
        .collect()
}

fn container(ch: usize, payload_bytes: u32) -> (Container, Vec<Vec<u8>>) {
    let mut payload = Vec::with_capacity(ch);
    for c in 0..ch {
        // Distinct patterns per channel: a swapped pair would decode the wrong
        // channel's bytes even though both models are valid.
        payload.push(tone(payload_bytes as usize, 5 + 2 * c, 3 * c));
    }
    let frames = vec![Frame {
        index: 0,
        entry_disparity: vec![0; ch],
        payload: payload.clone(),
    }];
    let c = Container {
        sb: sb(ch, 1, payload_bytes),
        frames,
    };
    (c, payload)
}

/// Tags of the first frame, in channel order.
fn tags(enc: &[u8], ch: usize, payload_bytes: u32) -> Vec<u8> {
    let wide = payload_bytes as usize + format::FIR_CHANNEL_PREFIX > u16::MAX as usize;
    let prefix = if wide {
        format::FIR_CHANNEL_PREFIX_WIDE
    } else {
        format::FIR_CHANNEL_PREFIX
    };
    let mut at = SUPERBLOCK_LEN + format::header_len(ch);
    let mut out = Vec::with_capacity(ch);
    for _ in 0..ch {
        out.push(enc[at]);
        at += prefix;
        // skip the channel data; the next prefix follows it
        let len = if wide {
            u32::from_le_bytes(enc[at - prefix + 1..at - prefix + 5].try_into().unwrap()) as usize
        } else {
            u16::from_le_bytes([enc[at - prefix + 1], enc[at - prefix + 2]]) as usize
        };
        at += len;
    }
    out
}

fn round_trip(ch: usize, payload_bytes: u32) -> (Vec<u8>, Vec<Vec<u8>>) {
    let (c, payload) = container(ch, payload_bytes);
    let enc = format::encode_fir(&c, false, false);
    let dec = format::decode(&enc).expect("decode");
    assert_eq!(dec.frames.len(), 1);
    assert_eq!(dec.frames[0].payload, payload, "ch={ch}");
    (tags(&enc, ch, payload_bytes), payload)
}

#[test]
fn mono_fir_frame_decodes() {
    let (t, _) = round_trip(1, 8192);
    assert_eq!(t, vec![2], "mono has no pair, but must still decode");
}

#[test]
fn three_channels_pair_then_leave_the_odd_one_scalar() {
    let (t, _) = round_trip(3, 8192);
    assert_eq!(t, vec![2, 2, 2]);
}

#[test]
fn five_channels_pair_twice_then_leave_the_odd_one_scalar() {
    let (t, _) = round_trip(5, 8192);
    assert_eq!(t, vec![2, 2, 2, 2, 2]);
}

#[test]
fn six_channels_decode_as_four_plus_two() {
    let (t, _) = round_trip(6, 8192);
    assert_eq!(t, vec![2, 2, 2, 2, 2, 2]);
}

#[test]
fn eight_channels_decode_as_two_quads() {
    let (t, _) = round_trip(8, 8192);
    assert_eq!(t, vec![2; 8]);
}

fn vectors() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors")
}

/// The first frame body of a fixed-superblock `encode_fir` container.
fn frame_body(enc: &[u8], ch: usize, _payload_bytes: u32) -> &[u8] {
    let hi = SUPERBLOCK_LEN + format::header_len(ch);
    let stored = u32::from_le_bytes(
        enc[SUPERBLOCK_LEN + 8..SUPERBLOCK_LEN + 12]
            .try_into()
            .unwrap(),
    ) as usize;
    &enc[hi..hi + stored]
}

/// `audit` decodes canonical MSB-first bytes; the source path decodes DSF
/// order. Both must hash to the same digest, byte for byte the reverse.
fn assert_canonical_matches(enc: &[u8], ch: usize, pb: u32) {
    let dec = format::decode(enc).expect("decode");
    let sb = dec.sb.clone();
    let body = frame_body(enc, ch, pb);

    let mut source = Frame {
        index: 0,
        entry_disparity: vec![0; ch],
        payload: vec![Vec::new(); ch],
    };
    let mut canonical = Frame {
        index: 0,
        entry_disparity: vec![0; ch],
        payload: vec![Vec::new(); ch],
    };
    decode_frame_body(body, &sb, None, &mut source).expect("source order");
    decode_frame_body_canonical(body, &sb, None, &mut canonical).expect("canonical order");
    for c in 0..ch {
        for i in 0..pb as usize {
            assert_eq!(
                canonical.payload[c][i],
                source.payload[c][i].reverse_bits(),
                "channel {c} byte {i}"
            );
        }
    }

    let mut source_hash = AudioHasher::new(u64::MAX, ch, sb.bit_order);
    source_hash.push_frame(&source.payload);
    let mut canonical_hash = AudioHasher::new_canonical(u64::MAX, ch);
    canonical_hash.push_frame(&canonical.payload);
    assert_eq!(source_hash.finish(), canonical_hash.finish());
}

#[test]
fn canonical_decode_is_the_bit_reverse_of_source_order() {
    let ch = 6usize;
    let pb = 8192u32;
    let (c, _) = container(ch, pb);
    let enc = format::encode_fir(&c, false, false);
    assert_eq!(tags(&enc, ch, pb), vec![2; 6]);
    assert_canonical_matches(&enc, ch, pb);
}

#[test]
fn canonical_decode_reverses_a_verbatim_channel_too() {
    // [raw, fir, fir, fir, fir, fir]: the quad runs 1..5, the raw channel is
    // handled by the tag-0 branch, and both must land in canonical order.
    let ch = 6usize;
    let pb = 8192u32;
    let mut payload = vec![noise(pb as usize, 0x5EED_1234)];
    for c in 1..ch {
        payload.push(tone(pb as usize, 5 + 2 * c, 3 * c));
    }
    let c = Container {
        sb: sb(ch, 1, pb),
        frames: vec![Frame {
            index: 0,
            entry_disparity: vec![0; ch],
            payload: payload.clone(),
        }],
    };
    let enc = format::encode_fir(&c, false, false);
    assert_eq!(tags(&enc, ch, pb), vec![0, 2, 2, 2, 2, 2]);
    assert_eq!(
        format::decode(&enc).expect("decode").frames[0].payload,
        payload
    );
    assert_canonical_matches(&enc, ch, pb);
}

#[test]
fn canonical_decode_leaves_msb_first_payloads_alone() {
    // bit_order 1 (DSDIFF-sourced archive): the decoder already emits MSB-first
    // in both modes, so canonical must be byte-identical, not reversed.
    let ch = 2usize;
    let pb = 8192u32;
    let (mut c, _) = container(ch, pb);
    c.sb.bit_order = 1;
    let enc = format::encode_fir(&c, false, false);
    let dec = format::decode(&enc).expect("decode");
    assert_eq!(dec.sb.bit_order, 1);
    let sb = dec.sb.clone();
    let body = frame_body(&enc, ch, pb);
    let mut normal = Frame {
        index: 0,
        entry_disparity: vec![0; ch],
        payload: vec![Vec::new(); ch],
    };
    let mut canonical = Frame {
        index: 0,
        entry_disparity: vec![0; ch],
        payload: vec![Vec::new(); ch],
    };
    decode_frame_body(body, &sb, None, &mut normal).expect("source order");
    decode_frame_body_canonical(body, &sb, None, &mut canonical).expect("canonical order");
    assert_eq!(canonical.payload, normal.payload);

    let mut source_hash = AudioHasher::new(u64::MAX, ch, 1);
    source_hash.push_frame(&normal.payload);
    let mut canonical_hash = AudioHasher::new_canonical(u64::MAX, ch);
    canonical_hash.push_frame(&canonical.payload);
    assert_eq!(source_hash.finish(), canonical_hash.finish());
}

#[test]
fn canonical_decode_reverses_tag_one_payloads() {
    // A k=8 (tag 1) channel also decodes MSB-first in the codec, so the
    // canonical audit path must reverse it relative to DSF-order output.
    let bytes = std::fs::read(vectors().join("fir-tag1.ldsa")).expect("fir-tag1");
    let dec = format::decode(&bytes).expect("decode");
    let sb = dec.sb.clone();
    let ch = sb.channels as usize;
    let pb = sb.payload_bytes;
    assert!(
        tags(&bytes, ch, pb).contains(&1),
        "fir-tag1.ldsa no longer has a tag-1 channel"
    );
    let body = frame_body(&bytes, ch, pb);
    let mut normal = Frame {
        index: 0,
        entry_disparity: vec![0; ch],
        payload: vec![Vec::new(); ch],
    };
    let mut canonical = Frame {
        index: 0,
        entry_disparity: vec![0; ch],
        payload: vec![Vec::new(); ch],
    };
    decode_frame_body(body, &sb, None, &mut normal).expect("source order");
    decode_frame_body_canonical(body, &sb, None, &mut canonical).expect("canonical order");
    for c in 0..ch {
        for i in 0..pb as usize {
            assert_eq!(canonical.payload[c][i], normal.payload[c][i].reverse_bits());
        }
    }
    let mut source_hash = AudioHasher::new(u64::MAX, ch, sb.bit_order);
    source_hash.push_frame(&normal.payload);
    let mut canonical_hash = AudioHasher::new_canonical(u64::MAX, ch);
    canonical_hash.push_frame(&canonical.payload);
    assert_eq!(source_hash.finish(), canonical_hash.finish());
}

#[test]
fn a_verbatim_first_channel_does_not_shift_the_pair() {
    // [raw, fir, fir]: the pair must start at channel 1, not 0.
    let ch = 3usize;
    let pb = 8192u32;
    let payload = vec![
        noise(pb as usize, 0xA5A5_1234),
        tone(pb as usize, 5, 0),
        tone(pb as usize, 9, 2),
    ];
    let c = Container {
        sb: sb(ch, 1, pb),
        frames: vec![Frame {
            index: 0,
            entry_disparity: vec![0; ch],
            payload: payload.clone(),
        }],
    };
    let enc = format::encode_fir(&c, false, false);
    assert_eq!(tags(&enc, ch, pb), vec![0, 2, 2]);
    let dec = format::decode(&enc).expect("decode");
    assert_eq!(dec.frames[0].payload, payload);
}

#[test]
fn a_verbatim_middle_channel_breaks_the_pair() {
    // [fir, raw, fir]: no pair may span the raw channel.
    let ch = 3usize;
    let pb = 8192u32;
    let payload = vec![
        tone(pb as usize, 5, 0),
        noise(pb as usize, 0x0BAD_F00D),
        tone(pb as usize, 9, 2),
    ];
    let c = Container {
        sb: sb(ch, 1, pb),
        frames: vec![Frame {
            index: 0,
            entry_disparity: vec![0; ch],
            payload: payload.clone(),
        }],
    };
    let enc = format::encode_fir(&c, false, false);
    assert_eq!(tags(&enc, ch, pb), vec![2, 0, 2]);
    let dec = format::decode(&enc).expect("decode");
    assert_eq!(dec.frames[0].payload, payload);
}

#[test]
fn a_verbatim_second_channel_in_a_stereo_frame_stays_scalar() {
    let ch = 2usize;
    let pb = 8192u32;
    let payload = vec![tone(pb as usize, 5, 0), noise(pb as usize, 0xDEAD_BEEF)];
    let c = Container {
        sb: sb(ch, 1, pb),
        frames: vec![Frame {
            index: 0,
            entry_disparity: vec![0; ch],
            payload: payload.clone(),
        }],
    };
    let enc = format::encode_fir(&c, false, false);
    assert_eq!(tags(&enc, ch, pb), vec![2, 0]);
    let dec = format::decode(&enc).expect("decode");
    assert_eq!(dec.frames[0].payload, payload);
}

#[test]
fn five_channels_with_one_raw_middle_pair_only_where_adjacent() {
    // [fir, raw, fir, fir, fir]: pair (2,3) only; 4 scalar.
    let ch = 5usize;
    let pb = 8192u32;
    let payload = vec![
        tone(pb as usize, 5, 0),
        noise(pb as usize, 0x1234_5678),
        tone(pb as usize, 7, 1),
        tone(pb as usize, 9, 2),
        tone(pb as usize, 11, 3),
    ];
    let c = Container {
        sb: sb(ch, 1, pb),
        frames: vec![Frame {
            index: 0,
            entry_disparity: vec![0; ch],
            payload: payload.clone(),
        }],
    };
    let enc = format::encode_fir(&c, false, false);
    assert_eq!(tags(&enc, ch, pb), vec![2, 0, 2, 2, 2]);
    let dec = format::decode(&enc).expect("decode");
    assert_eq!(dec.frames[0].payload, payload);
}

/// The pair kernel itself, both bit orders, against the single-channel decoder.
#[test]
fn pair_kernel_matches_single_channel_decode() {
    let n = 4096usize;
    let a = tone(n, 5, 0);
    let b = tone(n, 9, 2);
    for lsb in [true, false] {
        let wa = codec::reorder_bits(&a, lsb);
        let wb = codec::reorder_bits(&b, lsb);
        let ma = fir::fit(&wa);
        let mb = fir::fit(&wb);
        let ba = fir::pack(&wa, &ma);
        let bb = fir::pack(&wb, &mb);
        let mut oa = Vec::new();
        let mut ob = Vec::new();
        fir::unpack_pair_into(&ba, &bb, n, &ma, &mb, &mut oa, &mut ob, lsb).expect("pair decode");
        let mut sa = Vec::new();
        let mut sb = Vec::new();
        fir::unpack_into(&ba, n, &ma, &mut sa).expect("single decode");
        fir::unpack_into(&bb, n, &mb, &mut sb).expect("single decode");
        // Single-channel decode returns the model order; pair decode returns the
        // payload order when lsb is set. Compare against the same target.
        if lsb {
            assert_eq!(oa, a);
            assert_eq!(ob, b);
            assert_eq!(sa.iter().map(|x| x.reverse_bits()).collect::<Vec<u8>>(), a);
            assert_eq!(sb.iter().map(|x| x.reverse_bits()).collect::<Vec<u8>>(), b);
        } else {
            assert_eq!(oa, wa);
            assert_eq!(ob, wb);
            assert_eq!(sa, wa);
            assert_eq!(sb, wb);
        }
    }
}
