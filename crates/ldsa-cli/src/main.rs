#![forbid(unsafe_code)]
#![allow(clippy::type_complexity)] // worker state is a tuple of buffers
#![allow(unknown_lints, clippy::chunks_exact_to_as_chunks)] // fixed stride is the point

//! Reference LDSA command line: info, audit, convert, pack, unpack.
//!
//! This is deliberately the small reference surface: info, audit, convert,
//! pack and unpack.

use std::path::Path;
use std::process::exit;

use ldsa_core::{canonical, dsf, format};

mod decode;

fn usage() -> ! {
    eprintln!("ldsa — the LDSA reference container tool");
    eprintln!("  ldsa info <file.ldsa> [--json]");
    eprintln!("  ldsa audit <file.ldsa> [--strict-signal]");
    eprintln!("  ldsa convert <in.dsf|in.dff> [out.ldsa] [--frame-bytes N]");
    eprintln!("  ldsa pack <in.dsf|in.dff> <out.ldsa> [--frame-bytes N] [--stride N] [--raw]");
    eprintln!("  ldsa unpack <in.ldsa> <out.dsf|out.dff> [--dff]");
    eprintln!("  --frame-bytes is a multiple of 4096 in 4096..=65536;");
    eprintln!("  --strict-signal makes bitstream warnings fatal.");
    eprintln!("  Threaded audit/unpack live in ldsa-fast.");
    exit(2);
}

fn fail(msg: impl AsRef<str>) -> ! {
    eprintln!("ldsa: {}", msg.as_ref());
    exit(1);
}

/// Usage errors (unknown flags, wrong arity) exit 2, matching `ldsa-fast` and
/// the documented convention: 0 clean, 1 damaged, 2 unreadable/usage.
fn usage_fail(msg: impl AsRef<str>) -> ! {
    eprintln!("ldsa: {}", msg.as_ref());
    exit(2);
}

/// Confirm the archive we just wrote describes the audio we meant to write.
///
/// `ldsa pack` printed "verified" for `.dff` sources without reading anything
/// back, so a badly written archive still reported success. Decoding the whole
/// file to check it costs more than the encode itself on a DSDIFF source, and
/// DSDIFF is streamed rather than held in memory, so a re-read plus decode is
/// not free; this compares the `HASH` chunk against the digest of the source
/// container instead.
///
/// That is exactly the check the old code was missing: padding counted as
/// audio, or a recorded bit count that disagrees with the master, both change
/// the digest. Frame-level verification is `ldsa audit`'s job, and the DSF path
/// already decodes every frame as it writes.
fn verify_hash_of_written(path: &str, expected: &[u8; 32]) -> Result<(), String> {
    let want = canonical::chunk_body(expected);
    let got = format::read_chunk_file(path, *canonical::HASH_FOURCC)?
        .ok_or_else(|| format!("{path}: no HASH chunk in a file we just wrote"))?;
    if got != want {
        return Err(format!(
            "{path}: the written HASH does not describe the audio it stores"
        ));
    }
    Ok(())
}

fn opt(args: &[String], name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    match args.get(i + 1) {
        Some(v) => Some(v.clone()),
        // A trailing value-taking flag used to fall through to the default,
        // so `--frame-bytes` with no value silently wrote 64 KiB frames.
        None => usage_fail(format!("{name} requires a value")),
    }
}

fn frame_bytes(args: &[String]) -> usize {
    let n = match opt(args, "--frame-bytes") {
        None => 65_536,
        // A value that does not parse is a user error, not a request for the
        // default: silently writing 64 KiB frames hid the typo.
        Some(s) => s.parse::<usize>().unwrap_or_else(|_| {
            fail(format!(
                "--frame-bytes {s:?} is not a number (4096..=65536, multiple of 4096)"
            ))
        }),
    };
    if n < 4096 || !n.is_multiple_of(4096) || n > 65_536 {
        fail("--frame-bytes must be a multiple of 4096 in 4096..=65536");
    }
    n
}

fn hash_of_file(f: &mut std::fs::File, len: u64, sb: &format::Superblock) -> Option<[u8; 32]> {
    use std::io::{Read, Seek, SeekFrom};
    if sb.flags & format::FLAG_EXTENSIONS == 0 {
        return None;
    }
    let mut head = [0u8; 64];
    f.seek(SeekFrom::Start(0)).ok()?;
    f.read_exact(&mut head).ok()?;
    let ext_at = u64::from_le_bytes(head[52..60].try_into().ok()?);
    let end = if sb.flags & format::FLAG_FOOTER != 0 {
        len.checked_sub(32)?
    } else {
        len
    };
    if ext_at < 64 || ext_at >= end {
        return None;
    }
    let area_len = end - ext_at;
    // The block starts with the 12-byte EXTB header; EXT_MAX bounds the chunk
    // area alone. Capping at EXT_MAX would reject the top 12 valid sizes.
    if area_len > 12 + format::EXT_MAX as u64 {
        return None;
    }
    let mut block = vec![0u8; usize::try_from(area_len).ok()?];
    f.seek(SeekFrom::Start(ext_at)).ok()?;
    f.read_exact(&mut block).ok()?;
    canonical::read_hash_from_block(&block, false)
        .ok()
        .flatten()
}

fn info(path: &str, json: bool) {
    use std::io::Read;
    let mut f = std::fs::File::open(path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
    let len = f
        .metadata()
        .map(|m| m.len())
        .unwrap_or_else(|e| fail(format!("{path}: {e}")));
    let mut head = [0u8; 64];
    f.read_exact(&mut head)
        .unwrap_or_else(|e| fail(format!("{path}: {e}")));
    let sb = format::decode_header(&head).unwrap_or_else(|e| fail(format!("{path}: {e}")));
    let secs = sb.total_bits_per_channel as f64 / sb.sample_rate_hz as f64;
    let hash = hash_of_file(&mut f, len, &sb);
    if json {
        // Hand-rolled to keep the crate dependency-free; one object, stable key
        // order, and the same numbers the human output prints.
        let master_bytes = (sb.total_bits_per_channel as u128 * sb.channels as u128).div_ceil(8);
        let ratio = if len == 0 {
            0.0
        } else {
            master_bytes as f64 / len as f64
        };
        println!(
            "{{\"path\":\"{}\",\"channels\":{},\"sample_rate_hz\":{},\"frames\":{},\
             \"duration_s\":{:.3},\"revision_minor\":{},\"bit_order\":{},\
             \"payload_bytes\":{},\"channel_layout\":{},\"compressed\":{},\
             \"bytes\":{},\"master_bytes\":{},\"ratio\":{:.4},\"hash\":{}}}",
            json_escape(path),
            sb.channels,
            sb.sample_rate_hz,
            sb.frame_count,
            secs,
            sb.version_minor,
            sb.bit_order,
            sb.payload_bytes,
            sb.channel_layout,
            format::is_compressed(&sb),
            len,
            master_bytes,
            ratio,
            match &hash {
                Some(h) => format!("\"{}\"", hex(h)),
                None => "null".to_string(),
            }
        );
        return;
    }
    println!("{path}");
    println!(
        "  {} ch, {} Hz, {} frames, {:.3} s",
        sb.channels, sb.sample_rate_hz, sb.frame_count, secs
    );
    println!(
        "  revision {}, bit_order {}, payload {} B/ch, layout {}, {}",
        sb.version_minor,
        sb.bit_order,
        sb.payload_bytes,
        sb.channel_layout,
        if format::is_compressed(&sb) {
            "compressed"
        } else {
            "raw"
        }
    );
    if let Some(hash) = hash {
        println!("  hash {}", hex(&hash));
    }
}

fn json_escape(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn audit(path: &str, strict_signal: bool) {
    let rep = decode::audit(path).unwrap_or_else(|e| fail(e));
    let sb = &rep.sb;
    println!("ldsa audit {path}");
    println!(
        "  {} ch, {} Hz, {} frames, {} B/ch",
        sb.channels, sb.sample_rate_hz, rep.frames, sb.payload_bytes
    );
    let bad = rep.bad as usize;
    println!(
        "  frames     {} ok, {} bad",
        (rep.frames as usize).saturating_sub(bad),
        bad
    );

    let mut hash_ok = true;
    if bad == 0 {
        if let Some(want) = rep.want {
            let got = rep.got.unwrap_or([0u8; 32]);
            hash_ok = got == want;
            println!("  hash       {}", if hash_ok { "ok" } else { "MISMATCH" });
        } else {
            println!("  hash       none");
        }
    } else {
        println!("  hash       not checked (bad frames)");
    }

    // Bitstream-health signals: warnings normally, failures under --strict-signal.
    let master_bytes = (sb.total_bits_per_channel as u128 * sb.channels as u128).div_ceil(8);
    let file_bytes = std::fs::metadata(path)
        .map(|m| m.len() as u128)
        .unwrap_or(0);
    let mut signals: Vec<String> = Vec::new();
    if rep.want.is_none() {
        signals.push("no master digest (HASH) present".into());
    }
    if file_bytes >= master_bytes && master_bytes > 0 {
        signals.push(format!(
            "no compression: {file_bytes} B container for {master_bytes} B master"
        ));
    }
    for s in &signals {
        println!("  signal     {s}");
    }
    if let Some(seq) = rep.first_bad {
        println!("  first bad  frame {seq}");
    }

    if bad == 0 && hash_ok {
        if strict_signal && !signals.is_empty() {
            println!("  verdict    FAILED (strict signal)");
            exit(1);
        }
        println!("  verdict    CLEAN");
    } else {
        println!("  verdict    FAILED");
        exit(1);
    }
}

/// Write to a sibling file and rename only once the whole encode succeeded.
///
/// Both `pack` and `convert` used to open the destination path directly, so an
/// error halfway through (a bad frame, a tag that failed to attach, ENOSPC)
/// left a truncated archive exactly where a healthy one had been.
pub(crate) fn unique_temp(out: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{out}.{}.{nanos}.part", std::process::id())
}

pub(crate) fn same_file(a: &str, b: &str) -> bool {
    use std::path::Path;
    let (pa, pb) = (Path::new(a), Path::new(b));
    if pa == pb {
        return true;
    }
    let resolve = |p: &Path| -> Option<std::path::PathBuf> {
        if let Ok(c) = p.canonicalize() {
            return Some(c);
        }
        p.parent()
            .and_then(|d| d.canonicalize().ok())
            .map(|d| d.join(p.file_name().unwrap_or_default()))
    };
    match (resolve(pa), resolve(pb)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

pub(crate) fn commit_tmp(tmp: &str, out: &str) -> Result<(), String> {
    match std::fs::rename(tmp, out) {
        Ok(()) => Ok(()),
        Err(first) => {
            #[cfg(windows)]
            if std::path::Path::new(out).exists() {
                if let Err(e) = std::fs::remove_file(out) {
                    let _ = std::fs::remove_file(tmp);
                    return Err(format!("{out}: {e}"));
                }
                return std::fs::rename(tmp, out).map_err(|e| {
                    let _ = std::fs::remove_file(tmp);
                    format!("{out}: {e}")
                });
            }
            let _ = std::fs::remove_file(tmp);
            Err(format!("{out}: {first}"))
        }
    }
}

fn convert(inp: &str, out: &str, frame_bytes: usize) -> Result<(), String> {
    if same_file(inp, out) {
        return Err(format!(
            "{out}: input and output are the same file; choose a different output"
        ));
    }
    let tmp = unique_temp(out);
    if let Err(e) = convert_into(inp, &tmp, out, frame_bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    commit_tmp(&tmp, out)
}

fn convert_into(inp: &str, out: &str, label: &str, frame_bytes: usize) -> Result<(), String> {
    let is_dff = std::path::Path::new(inp)
        .extension()
        .map(|e| e.eq_ignore_ascii_case("dff"))
        .unwrap_or(false);
    if !is_dff {
        let (bytes, frames) = dsf::write_raw_streaming_hashed(inp, out, frame_bytes)?;
        match dsf::tag_range(inp) {
            Ok(Some((offset, len))) => {
                format::attach_metadata_file_source(
                    out,
                    format::TagSource::FileRange {
                        path: std::path::PathBuf::from(inp),
                        offset,
                        len,
                    },
                )
                .map_err(|e| format!("attach tag: {e}"))?;
            }
            Ok(None) => {}
            Err(e) => return Err(format!("read tag: {e}")),
        }
        // `bytes` is the pre-tag container size; report the file on disk.
        let bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(bytes);
        println!("{label}: {bytes} bytes ({frames} frames)");
        return Ok(());
    }
    // DSDIFF streams one interleaved block at a time. The header parser seeks
    // over the audio, so a 1 GB `.dff` no longer costs a 1 GB allocation.
    let mut s = ldsa_core::dff::DffStream::open(inp)?;
    let total_bits = s.total_bits_per_channel;
    let mut w = format::RawWriter::create(out, s.rate, s.channels, 0, s.bit_order, frame_bytes)?;
    let mut hasher = canonical::AudioHasher::new(u64::MAX, s.channels, s.bit_order);
    let mut pending: Option<Vec<Vec<u8>>> = None;
    let mut frames = 0u64;
    while let Some(frame) = s.next_frame(frame_bytes)? {
        if let Some(prev) = pending.take() {
            w.push_frame(&prev)?;
            hasher.push_frame(&prev);
        }
        pending = Some(frame);
        frames += 1;
    }
    let tail_bits = total_bits % (frame_bytes as u64 * 8);
    match pending {
        None => return Err("the recording is empty".into()),
        Some(last) if tail_bits > 0 => {
            hasher.push_last_frame(&last, tail_bits);
            let digest = hasher.finish();
            w.finish_with_hash(Some((&last, tail_bits)), Some(&digest))?;
        }
        Some(last) => {
            w.push_frame(&last)?;
            hasher.push_frame(&last);
            let digest = hasher.finish();
            w.finish_with_hash(None, Some(&digest))?;
        }
    }
    // DSDIFF carries its ID3 as a top-level chunk. The streaming writer takes
    // no tag source, so attach the range after the audio is committed.
    match ldsa_core::dff::tag_range(inp) {
        Ok(Some((offset, len))) => {
            format::attach_metadata_file_source(
                out,
                format::TagSource::FileRange {
                    path: std::path::PathBuf::from(inp),
                    offset,
                    len,
                },
            )
            .map_err(|e| format!("attach tag: {e}"))?;
        }
        Ok(None) => {}
        Err(e) => return Err(format!("read tag: {e}")),
    }
    let bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    println!("{label}: {bytes} bytes ({frames} frames)");
    Ok(())
}

fn encode_config(args: &[String]) -> format::EncodeConfig {
    let mut c = format::EncodeConfig::default();
    if let Some(v) = opt(args, "--stride") {
        match v.parse::<usize>() {
            Ok(n) if (1..=1024).contains(&n) => c.probs_stride = n,
            _ => fail("--stride must be 1..=1024"),
        }
    }
    c
}

fn pack(
    inp: &str,
    out: &str,
    frame_bytes: usize,
    config: &format::EncodeConfig,
) -> Result<(), String> {
    if same_file(inp, out) {
        return Err(format!(
            "{out}: input and output are the same file; choose a different output"
        ));
    }
    let tmp = unique_temp(out);
    if let Err(e) = pack_into(inp, &tmp, out, frame_bytes, config) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    commit_tmp(&tmp, out)
}

fn pack_into(
    inp: &str,
    out: &str,
    label: &str,
    frame_bytes: usize,
    config: &format::EncodeConfig,
) -> Result<(), String> {
    let is_dff = std::path::Path::new(inp)
        .extension()
        .map(|e| e.eq_ignore_ascii_case("dff"))
        .unwrap_or(false);
    if is_dff {
        // Same bounded-memory path as `convert`: one interleaved block at a
        // time. The source digest is accumulated alongside the frames, so the
        // written HASH can still be checked without holding the container.
        let mut s = ldsa_core::dff::DffStream::open(inp)?;
        let total_bits = s.total_bits_per_channel;
        let mut w = format::FirWriter::create(out, s.rate, s.channels, s.bit_order, frame_bytes)?
            .with_layout(0)
            .with_config(*config);
        let mut hasher = canonical::AudioHasher::new(u64::MAX, s.channels, s.bit_order);
        let mut pending: Option<Vec<Vec<u8>>> = None;
        let mut frames = 0u64;
        while let Some(frame) = s.next_frame(frame_bytes)? {
            if let Some(prev) = pending.take() {
                w.push_frame(&prev)?;
                hasher.push_frame(&prev);
            }
            pending = Some(frame);
            frames += 1;
        }
        // Only the true bit count may be hashed and recorded, or the canonical
        // HASH describes 0x69 padding instead of the master.
        let tail_bits = total_bits % (frame_bytes as u64 * 8);
        match pending {
            None => return Err("the recording is empty".into()),
            Some(last) if tail_bits > 0 => {
                hasher.push_last_frame(&last, tail_bits);
                w.finish(Some((&last, tail_bits)), &[])?;
            }
            Some(last) => {
                w.push_frame(&last)?;
                hasher.push_frame(&last);
                w.finish(None, &[])?;
            }
        }
        // The stored HASH must describe the source master. This still does not
        // decode the frames; `ldsa audit` is the frame-level verifier.
        let expected = hasher.finish();
        verify_hash_of_written(out, &expected).map_err(|e| e.to_string())?;
        // DSDIFF carries its ID3 as a top-level chunk. `FirWriter` takes no tag
        // source, so attach the range once the audio is committed — the same
        // step `convert_into` performs, or `pack` would silently drop it.
        match ldsa_core::dff::tag_range(inp) {
            Ok(Some((offset, len))) => {
                format::attach_metadata_file_source(
                    out,
                    format::TagSource::FileRange {
                        path: std::path::PathBuf::from(inp),
                        offset,
                        len,
                    },
                )
                .map_err(|e| format!("attach tag: {e}"))?;
            }
            Ok(None) => {}
            Err(e) => return Err(format!("read tag: {e}")),
        }
        let bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
        println!("{label}: {bytes} bytes, {frames} frames, FIR, HASH verified");
        return Ok(());
    }
    let rep = format::archive_streaming_fir_config(inp, out, 1, true, frame_bytes, true, config)?;
    match dsf::tag_range(inp) {
        Ok(Some((offset, len))) => {
            format::attach_metadata_file_source(
                out,
                format::TagSource::FileRange {
                    path: std::path::PathBuf::from(inp),
                    offset,
                    len,
                },
            )
            .map_err(|e| format!("attach tag: {e}"))?;
        }
        Ok(None) => {}
        Err(e) => return Err(e),
    }
    // `rep.bytes` is the container before the extension tail (tag/`HASH`) is
    // attached, so report the file that is actually on disk.
    let bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(rep.bytes);
    // The FIR path does not choose a runtime k or mode; printing k=0, mode=0
    // made a successful encode look like it had fallen back to raw.
    let tuned = if rep.k > 0 {
        format!(", k={}, mode={}", rep.k, rep.mode)
    } else {
        String::new()
    };
    println!(
        "{label}: {} bytes, {} frames{}{}, {}",
        bytes,
        rep.frames,
        tuned,
        if rep.deflated { ", deflated" } else { "" },
        if rep.verified {
            "verified"
        } else {
            "unverified"
        }
    );
    Ok(())
}

fn unpack(inp: &str, out: &str, dff: bool) {
    let frames = decode::unpack(inp, out, dff).unwrap_or_else(|e| fail(e));
    if dff {
        println!("{out}: {frames} frames (DSDIFF)");
    } else {
        println!("{out}: {frames} frames");
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("ldsa {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let Some(cmd) = args.first().map(String::as_str) else {
        usage()
    };
    // Skip the value of every option that takes one, so `--threads 4` in any
    // position cannot be mistaken for a file name.
    let mut positional: Vec<&String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--stride" | "--frame-bytes" => i += 2,
            "--raw" | "--dff" | "--json" | "--strict-signal" => i += 1,
            "--help" | "-h" => usage(),
            // An unrecognised option used to be dropped, so a typo silently
            // changed what the command did.
            a if a.starts_with('-') => usage_fail(format!("unknown option {a}")),
            _ => {
                positional.push(&args[i]);
                i += 1;
            }
        }
    }
    // Flags are parsed globally above; reject the ones this subcommand does not
    // own so `ldsa audit --raw --dff` cannot look like it did something.
    let allowed: &[&str] = match cmd {
        "info" => &["--json"],
        "audit" => &["--strict-signal"],
        "convert" => &["--frame-bytes"],
        "pack" => &["--frame-bytes", "--stride", "--raw"],
        "unpack" => &["--dff"],
        _ => usage(),
    };
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        if a.starts_with('-') {
            if !allowed.contains(&a) {
                usage_fail(format!("ldsa {cmd} does not accept {a}"));
            }
            i += if a == "--stride" || a == "--frame-bytes" {
                2
            } else {
                1
            };
        } else {
            i += 1;
        }
    }
    // `ldsa audit *.ldsa` used to audit the first file and exit 0, which reads
    // as "the whole album passed". Each subcommand now states its arity.
    let (min, max) = match cmd {
        "info" | "audit" => (1, 1),
        "convert" => (1, 2),
        "pack" | "unpack" => (2, 2),
        _ => usage(),
    };
    if positional.len() < min || positional.len() > max {
        let range = if min == max {
            min.to_string()
        } else {
            format!("{min}..={max}")
        };
        usage_fail(format!(
            "ldsa {cmd} accepts {range} file argument(s), got {} (extra arguments are not ignored)",
            positional.len()
        ));
    }
    match cmd {
        "info" => {
            let Some(p) = positional.first() else { usage() };
            info(p, args.iter().any(|a| a == "--json"));
        }
        "audit" => {
            let Some(p) = positional.first() else { usage() };
            audit(p, args.iter().any(|a| a == "--strict-signal"));
        }
        "convert" => {
            let Some(inp) = positional.first() else {
                usage()
            };
            let out = positional.get(1).map(|s| s.to_string()).unwrap_or_else(|| {
                Path::new(inp.as_str())
                    .with_extension("ldsa")
                    .to_string_lossy()
                    .to_string()
            });
            convert(inp, &out, frame_bytes(&args)).unwrap_or_else(|e| fail(e));
        }
        "pack" => {
            let (Some(inp), Some(out)) = (positional.first(), positional.get(1)) else {
                usage()
            };
            if args.iter().any(|a| a == "--raw") {
                convert(inp, out, frame_bytes(&args)).unwrap_or_else(|e| fail(e));
            } else {
                pack(inp, out, frame_bytes(&args), &encode_config(&args))
                    .unwrap_or_else(|e| fail(e));
            }
        }
        "unpack" => {
            let (Some(inp), Some(out)) = (positional.first(), positional.get(1)) else {
                usage()
            };
            unpack(inp, out, args.iter().any(|a| a == "--dff"));
        }
        _ => usage(),
    }
}
