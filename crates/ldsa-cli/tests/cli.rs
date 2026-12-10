use std::path::PathBuf;
use std::process::Command;

fn vectors() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("vectors")
}

fn tmp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ldsa-cli-{}-{name}", std::process::id()))
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ldsa"))
        .args(args)
        .output()
        .expect("run ldsa")
}

#[test]
fn info_and_audit_read_the_current_vectors() {
    let v = vectors();
    for name in ["raw.ldsa", "archive-k16.ldsa", "fir.ldsa"] {
        let p = v.join(name);
        let out = run(&["audit", p.to_str().unwrap()]);
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("CLEAN"),
            "{name}"
        );
    }
}

#[test]
fn convert_matches_the_raw_vector_frames_and_adds_hash() {
    let v = vectors();
    let out = tmp("converted.ldsa");
    let _ = std::fs::remove_file(&out);
    let base = v.join("base.dsf");
    let o = run(&[
        "convert",
        base.to_str().unwrap(),
        out.to_str().unwrap(),
        "--frame-bytes",
        "4096",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got_bytes = std::fs::read(&out).expect("read converted");
    let want_bytes = std::fs::read(v.join("raw.ldsa")).expect("read raw vector");
    let got = ldsa_core::format::decode(&got_bytes).expect("decode converted");
    let want = ldsa_core::format::decode(&want_bytes).expect("decode raw vector");
    assert_eq!(
        got.frames.len(),
        want.frames.len(),
        "convert must keep the raw frames"
    );
    for (a, b) in got.frames.iter().zip(want.frames.iter()) {
        assert_eq!(a.index, b.index);
        assert_eq!(a.payload, b.payload);
    }
    assert_eq!(got.sb.payload_bytes, want.sb.payload_bytes);
    assert!(
        ldsa_core::canonical::read_hash(&got_bytes)
            .expect("read hash")
            .is_some(),
        "convert must write a canonical HASH"
    );
    let _ = std::fs::remove_file(&out);
}

#[test]
fn convert_unpack_round_trips_the_master() {
    let v = vectors();
    let out = tmp("wrap.ldsa");
    let back = tmp("back.dsf");
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&back);

    let base = v.join("base.dsf");
    let o = run(&["convert", base.to_str().unwrap(), out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = run(&["unpack", out.to_str().unwrap(), back.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    assert_eq!(std::fs::read(&base).unwrap(), std::fs::read(&back).unwrap());
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&back);
}

#[test]
fn streaming_unpack_carries_tagged_vectors() {
    let v = vectors();
    let expected = std::fs::read(v.join("base-tagged.dsf")).unwrap();
    for name in ["archive-k16-tagged.ldsa", "fir-tagged.ldsa"] {
        let back = tmp(name);
        let _ = std::fs::remove_file(&back);
        let p = v.join(name);
        let o = run(&["unpack", p.to_str().unwrap(), back.to_str().unwrap()]);
        assert!(
            o.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(std::fs::read(&back).unwrap(), expected, "{name}");
        let _ = std::fs::remove_file(&back);
    }
}

#[test]
fn dff_convert_produces_an_auditable_container() {
    let v = vectors();
    let out = tmp("dff.ldsa");
    let _ = std::fs::remove_file(&out);
    let dff = v.join("base.dff");
    let o = run(&["convert", dff.to_str().unwrap(), out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = run(&["audit", out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("CLEAN"));
    let _ = std::fs::remove_file(&out);
}

#[test]
fn dff_convert_unpack_round_trips_the_master() {
    let v = vectors();
    let out = tmp("dff-wrap.ldsa");
    let back = tmp("dff-back.dsf");
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&back);

    let dff = v.join("base.dff");
    let o = run(&["convert", dff.to_str().unwrap(), out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = run(&["unpack", out.to_str().unwrap(), back.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let want = ldsa_core::dsf::parse_dsf(&std::fs::read(v.join("base.dsf")).unwrap()).unwrap();
    let got = ldsa_core::dsf::parse_dsf(&std::fs::read(&back).unwrap()).unwrap();
    assert_eq!(got.planar, want.planar);
    assert_eq!(got.bits_per_channel, want.bits_per_channel);
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&back);
}

#[test]
fn dff_unpack_streams_and_matches_the_master() {
    let v = vectors();
    let out = tmp("dff-stream.ldsa");
    let back = tmp("dff-stream-back.dff");
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&back);

    let dff = v.join("base.dff");
    let o = run(&["convert", dff.to_str().unwrap(), out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = run(&[
        "unpack",
        out.to_str().unwrap(),
        back.to_str().unwrap(),
        "--dff",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let want = ldsa_core::dff::read_dff(dff.to_str().unwrap()).unwrap();
    let got = ldsa_core::dff::read_dff(back.to_str().unwrap()).unwrap();
    assert_eq!(got.planar, want.planar);
    assert_eq!(got.bits_per_channel, want.bits_per_channel);
    assert_eq!(got.bit_order, want.bit_order);
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&back);
}

#[test]
fn dff_pack_produces_an_auditable_container_with_a_hash() {
    let v = vectors();
    let out = tmp("dff-packed.ldsa");
    let _ = std::fs::remove_file(&out);
    let dff = v.join("base.dff");
    let o = run(&[
        "pack",
        dff.to_str().unwrap(),
        out.to_str().unwrap(),
        "--frame-bytes",
        "4096",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = run(&["audit", out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let stdout = String::from_utf8_lossy(&o.stdout);
    assert!(stdout.contains("CLEAN"), "{stdout}");
    assert!(stdout.contains("hash       ok"), "{stdout}");
    let _ = std::fs::remove_file(&out);
}

#[test]
fn pack_raw_writes_an_uncompressed_container() {
    let v = vectors();
    let out = tmp("packed-raw.ldsa");
    let _ = std::fs::remove_file(&out);
    let base = v.join("base.dsf");
    let o = run(&[
        "pack",
        "--raw",
        base.to_str().unwrap(),
        out.to_str().unwrap(),
        "--frame-bytes",
        "4096",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = run(&["info", out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("raw"),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    let o = run(&["audit", out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("CLEAN"));
    let _ = std::fs::remove_file(&out);
}

#[test]
fn pack_produces_an_auditable_container() {
    let v = vectors();
    let out = tmp("packed.ldsa");
    let _ = std::fs::remove_file(&out);
    let base = v.join("base.dsf");
    let o = run(&[
        "pack",
        base.to_str().unwrap(),
        out.to_str().unwrap(),
        "--frame-bytes",
        "4096",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = run(&["audit", out.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("CLEAN"));
    let _ = std::fs::remove_file(&out);
}

fn gap_after_superblock(base: &[u8]) -> Vec<u8> {
    let sb = ldsa_core::format::decode_header(base).unwrap();
    let idx = sb.index_offset as usize;
    let n = sb.frame_count as usize;
    let mut v = Vec::with_capacity(base.len() + 64);
    v.extend_from_slice(&base[..64]);
    v.extend(std::iter::repeat_n(0xDE, 64));
    v.extend_from_slice(&base[64..idx]);
    for k in 0..n {
        let o = u64::from_le_bytes(base[idx + k * 8..idx + k * 8 + 8].try_into().unwrap()) + 64;
        v.extend_from_slice(&o.to_le_bytes());
    }
    v.extend_from_slice(&base[idx + n * 8..]);
    v[40..48].copy_from_slice(&((idx + 64) as u64).to_le_bytes());
    let ext = u64::from_le_bytes(base[52..60].try_into().unwrap());
    if ext != 0 {
        v[52..60].copy_from_slice(&(ext + 64).to_le_bytes());
    }
    let crc = ldsa_core::format::superblock_crc(&v[..64]);
    v[48..52].copy_from_slice(&crc.to_le_bytes());
    v
}

#[test]
fn audit_rejects_a_prefix_gap() {
    let base = std::fs::read(vectors().join("fir.ldsa")).unwrap();
    let gapped = gap_after_superblock(&base);
    let p = tmp("prefix-gap.ldsa");
    std::fs::write(&p, &gapped).unwrap();
    let o = run(&["audit", p.to_str().unwrap()]);
    assert!(
        !o.status.success(),
        "audit must not call a gap CLEAN: {}",
        String::from_utf8_lossy(&o.stdout)
    );
    let _ = std::fs::remove_file(&p);
}

#[test]
fn failed_unpack_preserves_an_existing_output_file() {
    let out = tmp("precious.dsf");
    std::fs::write(&out, b"IMPORTANT").unwrap();
    let bad = vectors().join("invalid/bad-frame-crc.ldsa");
    let o = run(&["unpack", bad.to_str().unwrap(), out.to_str().unwrap()]);
    assert!(!o.status.success());
    assert_eq!(
        std::fs::read(&out).unwrap(),
        b"IMPORTANT",
        "a failed decode must not touch the old file"
    );
    let _ = std::fs::remove_file(&out);
}

#[test]
fn convert_refuses_the_same_input_and_output_path() {
    let out = tmp("same.dsf");
    std::fs::copy(vectors().join("base.dsf"), &out).unwrap();
    let before = std::fs::read(&out).unwrap();
    let o = run(&["convert", out.to_str().unwrap(), out.to_str().unwrap()]);
    assert!(!o.status.success());
    assert_eq!(std::fs::read(&out).unwrap(), before);
    let _ = std::fs::remove_file(&out);
}

#[test]
fn dff_unpack_keeps_the_metadata_chunk() {
    let out = tmp("tagged.dff");
    let _ = std::fs::remove_file(&out);
    let tagged = vectors().join("fir-tagged.ldsa");
    let o = run(&[
        "unpack",
        tagged.to_str().unwrap(),
        out.to_str().unwrap(),
        "--dff",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let bytes = std::fs::read(&out).unwrap();
    assert!(
        bytes.windows(4).any(|w| w == b"ID3 "),
        "the DSDIFF writer dropped the source ID3 tag"
    );
    let _ = std::fs::remove_file(&out);
}
