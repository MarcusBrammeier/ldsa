//! File-backed decode planning: header, index, extension block, footer and tag.
//!
//! `format::decode` validates a whole archive from a slice. The streaming tools
//! cannot hold the archive, so they need the same strict preamble over a file:
//! read the superblock, the frame index, the `EXTB` block and the `LEND` footer,
//! and refuse exactly the shapes `decode` refuses. That logic lives here, in the
//! permissive core, so the scalar CLI and the accelerated one share one
//! implementation and cannot drift.
//!
//! Nothing in this module is parallel: [`plan_file`] does bounded reads and a
//! single sequential digest pass over the footer-protected body.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use crate::canonical::HASH_FOURCC;
use crate::format::{
    self, Crc64, Priors, Superblock, TagSource, EXT_MAX, FLAG_FOOTER, FLAG_PRIORS, FOOTER_LEN,
    FOOTER_MAGIC, META_FOURCC, PRIO_FOURCC, SUPERBLOCK_LEN, TABLE_DEFLATE_MIN_MINOR,
};
use crate::frame::FrameLayout;

/// Everything a streaming decoder needs besides the byte stream itself.
#[derive(Clone, Debug)]
pub struct StreamPlan {
    pub sb: Superblock,
    pub priors: Option<Priors>,
    pub layout: FrameLayout,
    pub tag: TagSource,
    pub hash: Option<[u8; 32]>,
}

#[derive(Default)]
struct Ext {
    priors: Option<Priors>,
    hash: Option<[u8; 32]>,
    tag: TagSource,
}

/// Read the header, index, extension block and tag. Mirrors the sequential
/// `unpack` preamble exactly; both refuse the same malformed shapes.
pub fn plan_file(path: &str) -> Result<StreamPlan, String> {
    let mut f = File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let file_len = f.metadata().map_err(|e| format!("{path}: {e}"))?.len();
    let mut head = [0u8; SUPERBLOCK_LEN];
    f.read_exact(&mut head)
        .map_err(|e| format!("{path}: {e}"))?;
    let sb = format::decode_header(&head).map_err(|e| format!("{path}: {e}"))?;
    let footer = sb.flags & FLAG_FOOTER != 0;
    let ext_at = if sb.flags & format::FLAG_EXTENSIONS != 0 {
        Some(u64::from_le_bytes(head[52..60].try_into().unwrap()))
    } else {
        None
    };

    let mut index = Vec::new();
    if format::is_compressed(&sb) {
        let bytes = sb
            .frame_count
            .checked_mul(8)
            .ok_or_else(|| "frame index size overflows".to_string())?;
        if sb
            .index_offset
            .checked_add(bytes)
            .map(|n| n > file_len)
            .unwrap_or(true)
        {
            return Err("frame index runs past the file".into());
        }
        f.seek(SeekFrom::Start(sb.index_offset))
            .map_err(|e| e.to_string())?;
        let mut raw = vec![
            0u8;
            usize::try_from(bytes)
                .map_err(|_| "frame index does not fit this platform")?
        ];
        f.read_exact(&mut raw).map_err(|e| e.to_string())?;
        index = raw
            .chunks_exact(8)
            .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
            .collect();
    }

    let ext = if let Some(at) = ext_at {
        read_extension_stream(&mut f, path, &sb, at, file_len, footer)?
    } else {
        Ext::default()
    };

    if ext.priors.as_ref().map(|p| p.deflated).unwrap_or(false)
        && sb.version_minor < TABLE_DEFLATE_MIN_MINOR
    {
        return Err("deflated PRIO table on an old minor".into());
    }
    if sb.flags & FLAG_PRIORS != 0 {
        let p = ext
            .priors
            .as_ref()
            .ok_or_else(|| "PRIORS flag without a table".to_string())?;
        if sb.context_k != 0 && sb.context_k != p.k {
            return Err("context_k disagrees with PRIO.k".into());
        }
    } else {
        // `decode` refuses this shape; audit and unpack used to accept it, so
        // a file could pass verification here while a player rejected it.
        if ext.priors.is_some() {
            return Err("PRIO chunk present but the PRIORS flag is clear".into());
        }
        if sb.context_k > 8 {
            return Err("context_k above 8 without a PRIO table".into());
        }
    }

    // The footer is the whole-stream integrity record. `audit` is the archival
    // verification command, so it must check it exactly as `decode` does, not
    // skip it because the frames happened to be readable.
    verify_footer_stream(&mut f, path, &sb, file_len)?;

    let layout = FrameLayout::from_parts(file_len, &sb, ext_at, &index)
        .map_err(|e| format!("{path}: {e}"))?;

    Ok(StreamPlan {
        sb,
        priors: ext.priors,
        layout,
        tag: ext.tag,
        hash: ext.hash,
    })
}

/// Read the extension block through the same strict walk `ldsa-core` uses.
///
/// This used to be a third parser with its own rules: it read chunk headers
/// past the block end, left trailing bytes out of the CRC and never checked that
/// the walk consumed the whole area, so a file could pass here and fail
/// `each_chunk`. The spec caps the block at `EXT_MAX`, so reading it whole is
/// bounded and there is no longer a second framing implementation.
fn read_extension_stream(
    f: &mut File,
    path: &str,
    sb: &Superblock,
    ext_at: u64,
    file_len: u64,
    footer: bool,
) -> Result<Ext, String> {
    let _ = sb;
    let end = if footer {
        file_len
            .checked_sub(FOOTER_LEN as u64)
            .ok_or("file shorter than its footer")?
    } else {
        file_len
    };
    if ext_at < SUPERBLOCK_LEN as u64 || ext_at >= end {
        return Err("extension pointer is outside the file".into());
    }
    let area_len = end - ext_at;
    // `end` already excludes the footer, so the block is the 12-byte EXTB
    // header plus at most EXT_MAX bytes of chunks; adding FOOTER_LEN here
    // would accept 32 bytes past the spec.
    let cap = 12u64 + EXT_MAX as u64;
    if area_len > cap {
        return Err(format!(
            "extension block is {area_len} bytes; the spec caps it at {cap}"
        ));
    }
    f.seek(SeekFrom::Start(ext_at)).map_err(|e| e.to_string())?;
    let mut block = vec![0u8; area_len as usize];
    f.read_exact(&mut block)
        .map_err(|e| format!("{path}: extension block: {e}"))?;
    // `block` already ends where the footer starts, so the walk is told there is
    // no footer to exclude.
    let mut ext = Ext::default();
    for (fourcc, body) in format::each_chunk(&block, false)? {
        let off = body.as_ptr() as usize - block.as_ptr() as usize;
        if fourcc == *PRIO_FOURCC {
            ext.priors = Some(Priors::unpack(body)?);
        } else if fourcc == *HASH_FOURCC {
            if body.len() != 34 || body[0] != 1 || body[1] != 0 {
                return Err("HASH chunk is not a 34-byte SHA-256 entry with flags 0".into());
            }
            let mut d = [0u8; 32];
            d.copy_from_slice(&body[2..]);
            ext.hash = Some(d);
        } else if fourcc == *META_FOURCC {
            ext.tag = TagSource::FileRange {
                path: std::path::PathBuf::from(path),
                offset: ext_at + off as u64,
                len: body.len() as u64,
            };
        }
    }
    Ok(ext)
}

/// Validate the `LEND` footer without loading the file: read the 32-byte
/// trailer, compare its counts against the header, then digest the body
/// incrementally. `decode` does the same thing over a slice; this is the
/// file-backed form so `audit` and `unpack` can afford it on any size.
fn verify_footer_stream(
    f: &mut File,
    path: &str,
    sb: &Superblock,
    file_len: u64,
) -> Result<(), String> {
    if sb.flags & FLAG_FOOTER == 0 {
        return Ok(());
    }
    let at = file_len
        .checked_sub(FOOTER_LEN as u64)
        .ok_or_else(|| format!("{path}: footer flag set but the file is too short"))?;
    if at < SUPERBLOCK_LEN as u64 {
        return Err(format!("{path}: footer flag set but the file is too short"));
    }
    f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    let mut foot = [0u8; FOOTER_LEN];
    f.read_exact(&mut foot)
        .map_err(|e| format!("{path}: footer: {e}"))?;
    if &foot[0..4] != FOOTER_MAGIC {
        return Err(format!("{path}: footer magic missing"));
    }
    let frames = u64::from_le_bytes(foot[4..12].try_into().unwrap());
    let bits = u64::from_le_bytes(foot[12..20].try_into().unwrap());
    let digest = u64::from_le_bytes(foot[20..28].try_into().unwrap());
    if foot[28..32] != [0u8; 4] {
        return Err(format!("{path}: footer reserved bytes 28..32 are not zero"));
    }
    if frames != sb.frame_count {
        return Err(format!(
            "{path}: footer says {frames} frames, header says {}",
            sb.frame_count
        ));
    }
    if bits != sb.total_bits_per_channel {
        return Err(format!(
            "{path}: footer disagrees with the header about stream length"
        ));
    }
    f.seek(SeekFrom::Start(SUPERBLOCK_LEN as u64))
        .map_err(|e| e.to_string())?;
    let mut crc = Crc64::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut left = at - SUPERBLOCK_LEN as u64;
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        f.read_exact(&mut buf[..n])
            .map_err(|e| format!("{path}: {e}"))?;
        crc.update(&buf[..n]);
        left -= n as u64;
    }
    let got = crc.finish();
    if got != digest {
        return Err(format!(
            "{path}: stream digest mismatch: {digest:#018x} != {got:#018x}"
        ));
    }
    Ok(())
}

/// Offset and length of frame `k` under a validated layout.
pub fn frame_span(layout: &FrameLayout, k: u64) -> Option<(u64, u64)> {
    match layout {
        FrameLayout::Fixed {
            data_start,
            stride,
            frame_count,
            frame_end,
        } => {
            if k >= *frame_count {
                return None;
            }
            let off = data_start.checked_add(k.checked_mul(*stride)?)?;
            let next = off.checked_add(*stride)?;
            Some((off, next.min(*frame_end)))
        }
        FrameLayout::Indexed {
            offsets, frame_end, ..
        } => {
            let k = usize::try_from(k).ok()?;
            let off = *offsets.get(k)?;
            let end = offsets.get(k + 1).copied().unwrap_or(*frame_end);
            Some((off, end))
        }
    }
}
