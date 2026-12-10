//! Writes the conformance fixtures: a deterministic DSF and one archive per
//! live layout. Run from the repo root:
//!
//!     cargo run --release --bin genvec -- tests/vectors
//!
//! The output is committed, so the vectors are stable evidence rather than
//! something regenerated at test time.

use std::io::Write;

// A DSDIFF sibling: same planar payload, byte-interleaved, MSB-first.
fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Canonical master digest of a committed source or container.
fn canonical_of(path: &str, frame_bytes: usize) -> [u8; 32] {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let container = if path.ends_with(".dff") {
        let d = ldsa_core::dff::parse_dff(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
        ldsa_core::dff::from_dff(&d, frame_bytes)
    } else if path.ends_with(".ldsa") {
        ldsa_core::format::decode(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"))
    } else {
        let d = ldsa_core::dsf::parse_dsf(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
        ldsa_core::dsf::from_dsf(&d, frame_bytes)
    };
    ldsa_core::canonical::digest_of(&container)
}

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(id);
    v.extend_from_slice(&(body.len() as u64).to_be_bytes());
    v.extend_from_slice(body);
    if body.len() & 1 != 0 {
        v.push(0);
    }
    v
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "tests/vectors".into());
    std::fs::create_dir_all(&dir).expect("mkdir");

    // 2 ch, 2.8224 MHz, 4 frames of 4096 bytes. A mix of a slow square wave and
    // a PRBS keeps both codecs honest: the wave gives the FIR something linear
    // to predict, the PRBS stops the LUT from winning on repetition alone.
    let frames = 4usize;
    let pb = 4096usize;
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut next = || {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let mut planar = vec![Vec::new(); 2];
    for c in 0..2 {
        for f in 0..frames {
            for i in 0..pb {
                let n = f * pb + i;
                let wave = (n / 7) % 2 == 0;
                let noise = (next() >> 61) as usize & 3 == 0;
                planar[c].push(if wave ^ noise { 0xFF } else { 0x00 });
            }
        }
    }
    let dsf = ldsa_core::dsf::Dsf {
        rate: 2_822_400,
        channels: 2,
        bits_per_channel: (frames * pb * 8) as u64,
        channel_type: 2,
        bit_order: 0,
        planar,
    };
    let dsf_path = format!("{dir}/base.dsf");
    ldsa_core::dsf::write_dsf(&dsf_path, &dsf).expect("write dsf");

    // A deliberately non-palindromic source: arbitrary bytes across both
    // channels. `base.dsf` is a two-value framing fixture; a byte- or
    // bit-reversal bug cannot hide here.
    let mut pstate = 0x9E37_79B9_7F4A_7C15u64;
    let mut pattern = vec![Vec::with_capacity(pb); 2];
    for c in 0..2 {
        for _ in 0..pb {
            pstate ^= pstate << 13;
            pstate ^= pstate >> 7;
            pstate ^= pstate << 17;
            pattern[c].push((pstate >> 24) as u8);
        }
    }
    let pattern_dsf = ldsa_core::dsf::Dsf {
        rate: 2_822_400,
        channels: 2,
        bits_per_channel: (pb * 8) as u64,
        channel_type: 2,
        bit_order: 0,
        planar: pattern,
    };
    ldsa_core::dsf::write_dsf(&format!("{dir}/pattern.dsf"), &pattern_dsf)
        .expect("write pattern dsf");
    let pattern_l = ldsa_core::dsf::from_dsf(&pattern_dsf, pb);
    let pattern_raw = ldsa_core::format::encode_with(&pattern_l, false);
    std::fs::write(format!("{dir}/pattern.ldsa"), &pattern_raw).expect("write pattern ldsa");
    std::fs::write(
        format!("{dir}/pattern-fir.ldsa"),
        ldsa_core::format::encode_fir(&pattern_l, false, false),
    )
    .expect("write pattern fir ldsa");

    // Multi-channel and a non-byte-multiple total: both change the frame
    // layout/trimming code without changing the codec.
    let mut sstate = 0xA5A5_5A5A_1234_5678u64;
    let mut six_planar = vec![Vec::with_capacity(pb); 6];
    for c in 0..6 {
        for _ in 0..pb {
            sstate ^= sstate << 13;
            sstate ^= sstate >> 7;
            sstate ^= sstate << 17;
            six_planar[c].push((sstate >> 24) as u8);
        }
    }
    let six_dsf = ldsa_core::dsf::Dsf {
        rate: 2_822_400,
        channels: 6,
        bits_per_channel: (pb * 8) as u64,
        channel_type: 7,
        bit_order: 0,
        planar: six_planar,
    };
    ldsa_core::dsf::write_dsf(&format!("{dir}/sixch.dsf"), &six_dsf).expect("write sixch dsf");
    let six_l = ldsa_core::dsf::from_dsf(&six_dsf, pb);
    std::fs::write(
        format!("{dir}/sixch.ldsa"),
        ldsa_core::format::encode_with(&six_l, false),
    )
    .expect("write sixch ldsa");

    let mut tstate = 0xDEAD_BEEF_CAFE_F00Du64;
    let mut tail_planar = vec![Vec::with_capacity(pb); 2];
    for c in 0..2 {
        for _ in 0..pb {
            tstate ^= tstate << 13;
            tstate ^= tstate >> 7;
            tstate ^= tstate << 17;
            tail_planar[c].push((tstate >> 24) as u8);
        }
    }
    let tail_bits = (pb * 8) as u64 - 3;
    let tail_dsf = ldsa_core::dsf::Dsf {
        rate: 2_822_400,
        channels: 2,
        bits_per_channel: tail_bits,
        channel_type: 2,
        bit_order: 0,
        planar: tail_planar,
    };
    ldsa_core::dsf::write_dsf(&format!("{dir}/tailbits.dsf"), &tail_dsf)
        .expect("write tailbits dsf");
    let tail_l = ldsa_core::dsf::from_dsf(&tail_dsf, pb);
    std::fs::write(
        format!("{dir}/tailbits.ldsa"),
        ldsa_core::format::encode_with(&tail_l, false),
    )
    .expect("write tailbits ldsa");

    let mut snd = Vec::new();
    snd.extend_from_slice(&chunk(b"FS  ", &2_822_400u32.to_be_bytes()));
    let mut chnl = Vec::new();
    chnl.extend_from_slice(&2u16.to_be_bytes());
    chnl.extend_from_slice(b"SLFTSRGT");
    snd.extend_from_slice(&chunk(b"CHNL", &chnl));
    let mut cmpr = Vec::new();
    cmpr.extend_from_slice(b"DSD ");
    cmpr.push(3);
    cmpr.extend_from_slice(b"DSD");
    snd.extend_from_slice(&chunk(b"CMPR", &cmpr));
    let mut prop = Vec::new();
    prop.extend_from_slice(b"SND ");
    prop.extend_from_slice(&snd);
    let mut audio = Vec::with_capacity(frames * pb * 2);
    for i in 0..frames * pb {
        audio.push(dsf.planar[0][i]);
        audio.push(dsf.planar[1][i]);
    }
    let mut form = Vec::new();
    form.extend_from_slice(b"DSD ");
    form.extend_from_slice(&chunk(b"PROP", &prop));
    form.extend_from_slice(&chunk(b"DSD ", &audio));
    let mut dff = Vec::new();
    dff.extend_from_slice(b"FRM8");
    dff.extend_from_slice(&(form.len() as u64).to_be_bytes());
    dff.extend_from_slice(&form);
    std::fs::write(format!("{dir}/base.dff"), &dff).expect("write dff");
    let dff_parsed = ldsa_core::dff::parse_dff(&dff).expect("parse dff");
    let dff_l = ldsa_core::dff::from_dff(&dff_parsed, pb);
    let dff_ldsa = ldsa_core::format::encode_fir(&dff_l, false, false);
    std::fs::write(format!("{dir}/dff.ldsa"), &dff_ldsa).expect("write dff ldsa");

    let l = ldsa_core::dsf::from_dsf(&dsf, pb);

    // Current-wire 64 KiB FIR: the outer channel length uses BLOB_LEN32.
    let l64 = ldsa_core::dsf::from_dsf(&dsf, 65_536);
    std::fs::write(
        format!("{dir}/fir-64k.ldsa"),
        ldsa_core::format::encode_fir(&l64, false, false),
    )
    .expect("write fir-64k ldsa");

    // LDSAM golden vector: target hash + the two initial chunk classes.
    let digest = ldsa_core::canonical::digest_of(&l);
    let mut sidecar = ldsa_core::ldsam::Ldsam::new(
        digest,
        l.sb.total_bits_per_channel,
        l.sb.sample_rate_hz,
        l.sb.channels,
    );
    let gv = env!("CARGO_PKG_VERSION");
    sidecar.push_chunk(
        *b"TAGS",
        format!("encoder=genvec;version={gv}").into_bytes(),
    );
    sidecar.push_chunk(
        *b"ORIG",
        format!(
            "{{\"origin\":\"native_1bit\",\"confidence\":\"verified\",\"tool\":{{\"name\":\"genvec\",\"version\":\"{gv}\"}},\"target_rate_hz\":2822400}}"
        )
        .into_bytes(),
    );
    std::fs::write(format!("{dir}/base.ldsam"), sidecar.to_bytes()).expect("write ldsam");

    // Uncompressed container: the current wire with no codec flag.
    let raw = ldsa_core::format::encode_with(&l, false);
    std::fs::write(format!("{dir}/raw.ldsa"), &raw).expect("write raw");

    // A real PRIO table so the k=16 / context_k path is pinned.
    let chunks: Vec<&[u8]> = l
        .frames
        .iter()
        .flat_map(|f| f.payload.iter().map(|p| p.as_slice()))
        .collect();
    let table16 = ldsa_core::codec::train_priors_u8(&chunks, 16);
    let p15 = ldsa_core::format::Priors {
        k: 16,
        mode: 0,
        table: table16,
        deflated: false,
    };
    let v_arch = ldsa_core::format::encode_priors(&l, &p15, false, false);
    std::fs::write(format!("{dir}/archive-k16.ldsa"), &v_arch).expect("write archive");

    std::fs::write(
        format!("{dir}/faststart.ldsa"),
        ldsa_core::format::encode_priors(&l, &p15, true, false),
    )
    .expect("write faststart");
    std::fs::write(
        format!("{dir}/footer.ldsa"),
        ldsa_core::format::encode_footer(&l, false, false),
    )
    .expect("write footer");

    let table8 = ldsa_core::codec::train_priors_u8(&chunks, 8);
    let p8 = ldsa_core::format::Priors {
        k: 8,
        mode: 0,
        table: table8.clone(),
        deflated: false,
    };
    std::fs::write(
        format!("{dir}/k8.ldsa"),
        ldsa_core::format::encode_priors(&l, &p8, false, false),
    )
    .expect("write k8");

    // Standalone k=8: context_k 0, no PRIO chunk. Distinct from k8.ldsa.
    std::fs::write(
        format!("{dir}/k8-standalone.ldsa"),
        ldsa_core::format::encode_with(&l, true),
    )
    .expect("write standalone k8");

    // PRIO version 2: the table is deflated inside the chunk.
    let p8v2 = ldsa_core::format::Priors {
        k: 8,
        mode: 0,
        table: table8,
        deflated: true,
    };
    std::fs::write(
        format!("{dir}/prio-v2.ldsa"),
        ldsa_core::format::encode_priors(&l, &p8v2, false, false),
    )
    .expect("write prio v2");

    // A HASH-carrying container: raw audio plus the canonical digest.
    let mut hashed = ldsa_core::format::encode_with(&l, false);
    ldsa_core::format::attach_chunk(
        &mut hashed,
        *ldsa_core::canonical::HASH_FOURCC,
        &ldsa_core::canonical::chunk_body(&digest),
    )
    .expect("attach hash");
    std::fs::write(format!("{dir}/hash.ldsa"), &hashed).expect("write hash");

    // Non-zero channel_layout: 4 channels declared as DSF type 5 (an alternate
    // quad mapping), which is the case a zero-layout vector cannot pin.
    let layout_planar: Vec<Vec<u8>> = (0..4)
        .map(|c| vec![if c % 2 == 0 { 0x69 } else { 0x96 }; 4096])
        .collect();
    let layout_dsf = ldsa_core::dsf::Dsf {
        rate: 2_822_400,
        channels: 4,
        bits_per_channel: 4096 * 8,
        channel_type: 5,
        bit_order: 0,
        planar: layout_planar,
    };
    ldsa_core::dsf::write_dsf(&format!("{dir}/layout-5.dsf"), &layout_dsf)
        .expect("write layout dsf");
    let layout_l = ldsa_core::dsf::from_dsf(&layout_dsf, 4096);
    std::fs::write(
        format!("{dir}/layout-5.ldsa"),
        ldsa_core::format::encode_with(&layout_l, false),
    )
    .expect("write layout ldsa");

    // FIR channel tag 1: a k=8 body inside an archive that sets FLAG_FIR. The
    // encoder only picks tag 1 when FIR loses to k=8, which does not happen on
    // the base fixture, so build the frame images directly.
    let mut fir_tag1 = {
        let fir_bytes = ldsa_core::format::encode_fir(&l, false, false);
        let sb = ldsa_core::format::decode_header(&fir_bytes).expect("fir header");
        let lsb = sb.bit_order == 0;
        let mut out = vec![0u8; 64];
        let mut offsets = Vec::with_capacity(l.frames.len());
        for f in &l.frames {
            offsets.push(out.len() as u64);
            let mut body = Vec::new();
            for p in &f.payload {
                let walk = ldsa_core::codec::reorder_bits(p, lsb);
                let blob = ldsa_core::codec::pack_payload_w(&walk, false);
                body.push(1u8);
                ldsa_core::format::push_channel_len(&mut body, blob.len(), false);
                body.extend_from_slice(&blob);
            }
            let img = ldsa_core::format::frame_image(&sb, f, &body).expect("tag1 frame");
            out.extend_from_slice(&img);
        }
        let index_offset = out.len() as u64;
        for off in offsets {
            out.extend_from_slice(&off.to_le_bytes());
        }
        let mut head: [u8; 64] = fir_bytes[..64].try_into().unwrap();
        head[24..32].copy_from_slice(&(l.sb.frame_count).to_le_bytes());
        head[32..40].copy_from_slice(&l.sb.total_bits_per_channel.to_le_bytes());
        head[40..48].copy_from_slice(&index_offset.to_le_bytes());
        let crc = ldsa_core::format::superblock_crc(&head);
        head[48..52].copy_from_slice(&crc.to_le_bytes());
        out[..64].copy_from_slice(&head);
        out
    };
    std::fs::write(format!("{dir}/fir-tag1.ldsa"), &mut fir_tag1).expect("write fir tag1");

    let v_fir = ldsa_core::format::encode_fir(&l, false, false);
    std::fs::write(format!("{dir}/fir.ldsa"), &v_fir).expect("write fir");

    // A tagged variant: audio plus a multi-KB ID3v2 tail, the shape a real
    // library file has (cover art). Both layouts must carry it byte for byte.
    let tag = {
        let mut t = Vec::with_capacity(4096);
        t.extend_from_slice(b"ID3\x04\x00\x00\x00\x00\x0f\x00");
        for i in 0..4000u32 {
            t.push((i.wrapping_mul(31) & 0xFF) as u8);
        }
        t
    };
    let tagged_path = format!("{dir}/base-tagged.dsf");
    ldsa_core::dsf::write_dsf_with_meta(&tagged_path, &dsf, &tag).expect("write tagged dsf");
    let tb = std::fs::read(&tagged_path).expect("read tagged");
    let (tl_dsf, ttag) = ldsa_core::dsf::parse_dsf_with_meta(&tb).expect("parse tagged");
    let tl = ldsa_core::dsf::from_dsf(&tl_dsf, pb);
    for (name, mut bytes) in [
        (
            "archive-k16-tagged.ldsa",
            ldsa_core::format::encode_priors(&tl, &p15, false, false),
        ),
        (
            "fir-tagged.ldsa",
            ldsa_core::format::encode_fir(&tl, false, false),
        ),
    ] {
        ldsa_core::format::attach_metadata(&mut bytes, &ttag).expect("attach tag");
        std::fs::write(format!("{dir}/{name}"), &bytes).expect("write tagged archive");
    }

    // The README is hand-maintained prose — it explains the tagged variants and
    // the DSDIFF fixture, which this generator cannot derive.
    //
    // Canonical master digests, separate from file hashes. A non-Rust decoder
    // can check its decoded payload without reproducing `genvec`.
    let canon_order = [
        "base.dsf",
        "base.dff",
        "base.ldsam",
        "base-tagged.dsf",
        "archive-k16-tagged.ldsa",
        "archive-k16.ldsa",
        "fir-tagged.ldsa",
        "fir.ldsa",
        "pattern.dsf",
        "pattern.ldsa",
        "pattern-fir.ldsa",
        "sixch.dsf",
        "sixch.ldsa",
        "tailbits.dsf",
        "tailbits.ldsa",
        "fir-64k.ldsa",
        "faststart.ldsa",
        "footer.ldsa",
        "k8.ldsa",
        "k8-standalone.ldsa",
        "prio-v2.ldsa",
        "hash.ldsa",
        "fir-tag1.ldsa",
        "layout-5.dsf",
        "layout-5.ldsa",
        "raw.ldsa",
        "dff.ldsa",
    ];
    let mut canon = String::new();
    for name in canon_order {
        let path = std::path::Path::new(&dir).join(name);
        let digest = if name.ends_with(".ldsam") {
            ldsa_core::ldsam::Ldsam::parse(&std::fs::read(&path).unwrap())
                .expect("parse ldsam")
                .target_sha256
        } else {
            canonical_of(path.to_str().unwrap(), pb)
        };
        canon.push_str(&format!("{}  {name}\n", hex(&digest)));
    }
    std::fs::write(std::path::Path::new(&dir).join("CANONICAL-HASHES"), canon).unwrap();

    // Re-stamp SHA256SUMS here rather than by hand: the vectors change with the
    // wire revision, and a stale sums file is a silent lie about what the
    // directory contains.
    let order = [
        "base.dsf",
        "base.dff",
        "base.ldsam",
        "base-tagged.dsf",
        "archive-k16-tagged.ldsa",
        "archive-k16.ldsa",
        "fir-tagged.ldsa",
        "fir.ldsa",
        "pattern.dsf",
        "pattern.ldsa",
        "pattern-fir.ldsa",
        "sixch.dsf",
        "sixch.ldsa",
        "tailbits.dsf",
        "tailbits.ldsa",
        "fir-64k.ldsa",
        "faststart.ldsa",
        "footer.ldsa",
        "k8.ldsa",
        "k8-standalone.ldsa",
        "prio-v2.ldsa",
        "hash.ldsa",
        "fir-tag1.ldsa",
        "layout-5.dsf",
        "layout-5.ldsa",
        "raw.ldsa",
        "dff.ldsa",
        "CANONICAL-HASHES",
    ];
    let mut sums = String::new();
    for name in order {
        let path = std::path::Path::new(&dir).join(name);
        let bytes =
            std::fs::read(&path).unwrap_or_else(|e| panic!("SHA256SUMS: {}: {e}", path.display()));
        let d = ldsa_core::sha256::digest(&bytes);
        sums.push_str(&format!("{}  {name}\n", hex(&d)));
    }
    std::fs::write(std::path::Path::new(&dir).join("SHA256SUMS"), sums).unwrap();
    println!(
        "wrote {dir}/base.dsf, raw.ldsa ({} B), archive-k16.ldsa ({} B), fir.ldsa ({} B), SHA256SUMS",
        raw.len(),
        v_arch.len(),
        v_fir.len()
    );
}
