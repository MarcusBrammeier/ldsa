//! Sequential read paths for `ldsa audit` and `ldsa unpack`.
//!
//! These are the reference (permissive) decoders: one thread, one frame at a
//! time, through [`ldsa_core::frame::FrameReader`] — the same framing walk
//! `ldsa_core::format::decode` uses. The parallel equivalents live in the
//! accelerated GPL binary (`ldsa-fast`); keeping concurrency out of this crate
//! is the licence boundary, not an oversight.
//!
//! Both commands are decode-bound: the scalar core decodes about 12–13 MB/s of
//! payload. Threading buys roughly 5× on that pass, which is why it is the paid
//! tier's job. This module stays deliberately dumb: bounded memory, in-order,
//! no queues.

use std::fs::File;
use std::io::BufReader;

use ldsa_core::canonical::AudioHasher;
use ldsa_core::format::{Frame, Superblock};
use ldsa_core::frame::FrameReader;
use ldsa_core::stream::plan_file;

pub struct AuditReport {
    pub sb: Superblock,
    pub frames: u64,
    pub bad: u64,
    pub first_bad: Option<u64>,
    pub want: Option<[u8; 32]>,
    pub got: Option<[u8; 32]>,
}

pub fn audit(path: &str) -> Result<AuditReport, String> {
    let plan = plan_file(path)?;
    let ch = plan.sb.channels as usize;
    let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut reader = FrameReader::new(
        BufReader::with_capacity(1 << 20, file),
        plan.sb.clone(),
        plan.priors.clone(),
        plan.layout.clone(),
    )
    .map_err(|e| format!("{path}: {e}"))?;
    // The digest is over canonical MSB-first bytes; decode straight into that
    // order instead of reversing every byte again in the hasher.
    reader.set_canonical(true);

    let mut hasher = AudioHasher::new_canonical(plan.sb.total_bits_per_channel, ch);
    let mut frame = Frame {
        index: 0,
        entry_disparity: vec![0; ch],
        payload: vec![Vec::new(); ch],
    };
    let mut frames = 0u64;
    let mut bad = 0u64;
    let mut first_bad = None;
    let mut seq = 0u64;
    while let Some(res) = reader.next_into(&mut frame) {
        match res {
            Ok(()) => {
                frames += 1;
                if u64::from(frame.index) != seq {
                    bad += 1;
                    if first_bad.is_none() {
                        first_bad = Some(seq);
                    }
                    eprintln!(
                        "frame at offset {} says index {}, but it is sequence {}",
                        seq, frame.index, seq
                    );
                } else if bad == 0 {
                    // Once a frame is bad the digest is meaningless.
                    hasher.push_frame(&frame.payload);
                }
            }
            Err(e) => {
                frames += 1;
                bad += 1;
                if first_bad.is_none() {
                    first_bad = Some(seq);
                }
                eprintln!("frame {seq}: {e}");
            }
        }
        seq += 1;
    }
    if bad == 0 && frames != plan.sb.frame_count {
        eprintln!(
            "archive declares {} frames, the reader produced {frames}",
            plan.sb.frame_count
        );
        bad += 1;
    }
    Ok(AuditReport {
        sb: plan.sb,
        frames,
        bad,
        first_bad,
        want: plan.hash,
        got: if bad == 0 {
            Some(hasher.finish())
        } else {
            None
        },
    })
}

pub fn unpack(path: &str, out: &str, dff: bool) -> Result<u64, String> {
    if crate::same_file(path, out) {
        return Err(format!("{out}: input and output are the same file"));
    }
    let plan = plan_file(path)?;
    let tmp = crate::unique_temp(out);
    let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut reader = FrameReader::new(
        BufReader::with_capacity(1 << 20, file),
        plan.sb.clone(),
        plan.priors.clone(),
        plan.layout.clone(),
    )
    .map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{path}: {e}")
    })?;

    let ch = plan.sb.channels as usize;
    let mut frame = Frame {
        index: 0,
        entry_disparity: vec![0; ch],
        payload: vec![Vec::new(); ch],
    };
    let mut frames = 0u64;
    let mut seq = 0u64;

    macro_rules! run {
        ($writer:expr) => {{
            // The writer owns an open file handle on `tmp`. Removing the temp
            // file inside this block would race the handle on Windows, so the
            // block returns a result, the writer is dropped at its end, and
            // only then is a failed temp removed.
            let result = (|| -> Result<(), String> {
                let mut writer = match $writer {
                    Ok(w) => w,
                    Err(e) => return Err(format!("{out}: {e}")),
                };
                while let Some(res) = reader.next_into(&mut frame) {
                    if let Err(e) = res {
                        return Err(format!("frame {seq}: {e}"));
                    }
                    if u64::from(frame.index) != seq {
                        return Err(format!(
                            "frame at offset {} says index {}, but it is sequence {}",
                            seq, frame.index, seq
                        ));
                    }
                    writer
                        .push_frame(&frame.payload)
                        .map_err(|e| e.to_string())?;
                    frames += 1;
                    seq += 1;
                }
                writer.finish().map_err(|e| format!("{out}: {e}"))?;
                Ok(())
            })();
            if let Err(e) = result {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        }};
    }

    if dff {
        run!(ldsa_core::dff::DffWriter::create_with_tag(
            &tmp,
            plan.sb.sample_rate_hz,
            ch,
            plan.sb.bit_order,
            plan.sb.total_bits_per_channel,
            plan.tag,
        ));
    } else {
        run!(ldsa_core::dsf::DsfWriter::create_with_tag(
            &tmp,
            plan.sb.sample_rate_hz,
            ch,
            plan.sb.bit_order,
            plan.sb.total_bits_per_channel,
            plan.sb.channel_layout,
            plan.tag,
        ));
    }
    crate::commit_tmp(&tmp, out)?;
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn vectors() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors")
    }

    #[test]
    fn serial_audit_matches_the_written_hash() {
        let p = vectors().join("hash.ldsa");
        let rep = audit(p.to_str().unwrap()).expect("audit");
        assert_eq!(rep.bad, 0);
        assert_eq!(rep.got.expect("digest"), rep.want.expect("HASH"));
    }

    #[test]
    fn serial_unpack_is_byte_identical() {
        let src = vectors().join("base.dsf");
        let out = std::env::temp_dir().join(format!("ldsa-ser-{}.dsf", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let frames = unpack(
            vectors().join("fir.ldsa").to_str().unwrap(),
            out.to_str().unwrap(),
            false,
        )
        .expect("unpack");
        assert!(frames > 0);
        assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(&src).unwrap());
        let _ = std::fs::remove_file(&out);
    }
}
