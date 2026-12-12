//! The one frame reader shared by the archival decoder and a streaming player.
//!
//! `format::decode` and `format::decode_frames` walk a whole byte slice; a
//! streaming reader walks a file on the audio thread. Both used to parse the
//! frame header,
//! check the CRCs, split blobs and decode payloads independently. That is how
//! the scrub path silently disagreed with the archival path. This module is
//! the single implementation.
//!
//! The reader deliberately does not hash the whole file for the footer: that
//! is an archival operation and belongs to `format::verify_footer`. It also
//! does not own policy: a frame error is returned to the caller, which either
//! aborts (`decode`) or conceals the frame (`decode_frames`, the player).

use std::fmt;
use std::io::{Read, Seek, SeekFrom};

use crate::format::{
    crc32c_fast, header_len, sb_extension_offset, Frame, Priors, Superblock, FLAG_BLOB_LEN32,
    FLAG_EXTENSIONS, FLAG_FAST_START, FLAG_FOOTER, FLAG_PAYLOAD_CODEC, FOOTER_LEN, FRAME_SYNC,
    SUPERBLOCK_LEN,
};

/// A frame-level error with enough location for `audit` to point at the file.
#[derive(Clone, Debug)]
pub struct FrameError {
    pub frame: u64,
    pub offset: u64,
    pub message: String,
}

impl FrameError {
    pub fn layout(message: impl Into<String>) -> Self {
        Self {
            frame: 0,
            offset: 0,
            message: message.into(),
        }
    }

    fn at(frame: u64, offset: u64, message: impl Into<String>) -> Self {
        Self {
            frame,
            offset,
            message: message.into(),
        }
    }
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.frame == 0 && self.offset == 0 {
            f.write_str(&self.message)
        } else {
            write!(
                f,
                "frame {} at {}: {}",
                self.frame, self.offset, self.message
            )
        }
    }
}

impl std::error::Error for FrameError {}

/// Parsed fixed part of a frame header. `entry_disparity` is copied to the
/// caller's reusable vector, so a steady read allocates nothing.
#[derive(Clone, Debug)]
pub struct FrameHeader {
    pub index: u32,
    pub body_len: usize,
    pub payload_crc: u32,
    pub header_crc: u32,
}

/// Parse and range-check a frame header. CRC validation is separate so the
/// reader can reuse one scratch vector.
pub fn parse_frame_header(
    h: &[u8],
    channels: usize,
    compressed: bool,
    wide: bool,
    fir: bool,
    payload_bytes: usize,
) -> Result<FrameHeader, String> {
    let hl = header_len(channels);
    if h.len() < hl {
        return Err("frame header shorter than its declared size".into());
    }
    if &h[0..4] != FRAME_SYNC {
        return Err("frame sync lost".into());
    }
    let index = u32::from_le_bytes(h[4..8].try_into().unwrap());
    let stored = u32::from_le_bytes(h[8..12].try_into().unwrap()) as usize;
    let payload_crc = u32::from_le_bytes(h[12..16].try_into().unwrap());
    let header_crc = u32::from_le_bytes(h[16..20].try_into().unwrap());
    let body_len = if compressed {
        // A k=8 blob is one length prefix plus the coded stream; a FIR channel
        // is a tag, a length prefix and the payload. Omitting the tag byte made
        // the cap one byte per channel too small, so every verbatim fallback in
        // a FIR frame was rejected by this check alone.
        let hdr: usize = if wide { 4 } else { 2 };
        let tag: usize = usize::from(fir);
        let cap = payload_bytes
            .checked_mul(channels)
            .and_then(|n| n.checked_add(hdr.checked_mul(channels)?))
            .and_then(|n| n.checked_add(tag.checked_mul(channels)?))
            .ok_or("frame body size overflows")?;
        if stored == 0 {
            return Err("stored payload length is zero".into());
        }
        if stored > cap {
            return Err(format!(
                "stored payload length {} exceeds its {}-byte cap",
                stored, cap
            ));
        }
        stored
    } else {
        if stored != payload_bytes {
            return Err(format!(
                "uncompressed frame stores {} payload bytes, header says {}",
                stored, payload_bytes
            ));
        }
        payload_bytes
            .checked_mul(channels)
            .ok_or("frame body size overflows")?
    };
    Ok(FrameHeader {
        index,
        body_len,
        payload_crc,
        header_crc,
    })
}

/// Rebuild and hash the header CRC source in a reusable vector.
pub fn frame_header_crc(h: &[u8], channels: usize, out: &mut Vec<u8>) -> u32 {
    out.clear();
    out.extend_from_slice(&h[0..16]);
    out.extend_from_slice(&h[20..20 + 4 * channels]);
    crc32c_fast(out)
}

/// Copy the disparity entries out of a header into a reusable vector.
pub fn copy_entry_disparity(h: &[u8], channels: usize, out: &mut Vec<i32>) {
    out.clear();
    out.reserve(channels);
    for c in 0..channels {
        out.push(i32::from_le_bytes(
            h[20 + 4 * c..24 + 4 * c].try_into().unwrap(),
        ));
    }
}

/// Split a FIR-mode body into `(tag, data)` per channel.
///
/// One tag byte, then a 2- or 4-byte length. Revision 1 set BLOB_LEN32 at
/// 65,536-byte frames but still wrote this *outer* length as u16; only the
/// inner k=8 blob (tag 1) honoured the flag. Gate the outer width on the
/// revision so every valid v0.9.x archive keeps decoding.
fn parse_fir_channels<'a>(body: &'a [u8], sb: &Superblock) -> Result<Vec<(u8, &'a [u8])>, String> {
    let ch = sb.channels as usize;
    let wide = sb.flags & FLAG_BLOB_LEN32 != 0;
    let fir_wide = wide && sb.version_minor >= crate::format::FIR_LEN32_MIN_MINOR;
    let prefix = if fir_wide {
        crate::format::FIR_CHANNEL_PREFIX_WIDE
    } else {
        crate::format::FIR_CHANNEL_PREFIX
    };
    let mut at = 0usize;
    let mut chans: Vec<(u8, &[u8])> = Vec::with_capacity(ch);
    for _ in 0..ch {
        if at + prefix > body.len() {
            return Err("fir channel tag runs past the body".into());
        }
        let tag = body[at];
        let len = if fir_wide {
            u32::from_le_bytes(body[at + 1..at + 5].try_into().unwrap()) as usize
        } else {
            u16::from_le_bytes([body[at + 1], body[at + 2]]) as usize
        };
        at += prefix;
        let end = at.checked_add(len).ok_or("fir channel length overflows")?;
        if end > body.len() {
            return Err("fir channel runs past the body".into());
        }
        chans.push((tag, &body[at..end]));
        at = end;
    }
    if at != body.len() {
        return Err(format!(
            "{} trailing bytes after the fir channels",
            body.len() - at
        ));
    }
    Ok(chans)
}

/// Decode a frame body into a reusable `Frame`. The caller has already checked
/// the payload CRC and the header CRC.
pub fn decode_frame_body(
    body: &[u8],
    sb: &Superblock,
    priors: Option<&Priors>,
    out: &mut Frame,
) -> Result<(), String> {
    decode_frame_body_mode(body, sb, priors, out, false)
}

/// Decode a frame body into canonical (MSB-first) bytes.
///
/// `audit` hashes the master bits, not DSF byte order, so it can ask the
/// decoder for the canonical order directly instead of reversing every byte
/// again in the hasher. Identical bits, one less full pass per frame.
pub fn decode_frame_body_canonical(
    body: &[u8],
    sb: &Superblock,
    priors: Option<&Priors>,
    out: &mut Frame,
) -> Result<(), String> {
    decode_frame_body_mode(body, sb, priors, out, true)
}

fn decode_frame_body_mode(
    body: &[u8],
    sb: &Superblock,
    priors: Option<&Priors>,
    out: &mut Frame,
    canonical: bool,
) -> Result<(), String> {
    let ch = sb.channels as usize;
    let pb = sb.payload_bytes as usize;
    if out.payload.len() < ch {
        out.payload.resize(ch, Vec::new());
    } else if out.payload.len() > ch {
        out.payload.truncate(ch);
    }
    if sb.flags & FLAG_PAYLOAD_CODEC == 0 {
        if body.len() != pb * ch {
            return Err(format!(
                "uncompressed body is {} bytes, expected {}",
                body.len(),
                pb * ch
            ));
        }
        for c in 0..ch {
            out.payload[c].clear();
            out.payload[c].extend_from_slice(&body[c * pb..(c + 1) * pb]);
            if canonical && crate::format::walks_lsb(sb) {
                for b in out.payload[c].iter_mut() {
                    *b = b.reverse_bits();
                }
            }
        }
        return Ok(());
    }

    let wide = sb.flags & FLAG_BLOB_LEN32 != 0;

    if sb.flags & crate::format::FLAG_FIR != 0 {
        // FIR-mode body: per channel `[tag][len][data]`. The tag lets a frame
        // fall back to verbatim or k=8 when prediction loses on that channel.
        // Parse every channel first: two adjacent FIR channels then decode in
        // one lockstep loop, which overlaps two dependency chains.
        let chans = parse_fir_channels(body, sb)?;
        let pb = sb.payload_bytes as usize;
        let lsb = crate::format::walks_lsb(sb) && !canonical;
        let mut c = 0usize;
        while c < ch {
            let (tag, data) = chans[c];
            // Four adjacent tag-2 channels decode as one quad. This covers 4ch
            // frames whole, 8ch as two quads, and 6ch as 4+2 (the pair branch
            // below takes the last two).
            if tag == 2
                && c + 3 < ch
                && chans[c + 1].0 == 2
                && chans[c + 2].0 == 2
                && chans[c + 3].0 == 2
            {
                let data1 = chans[c + 1].1;
                let data2 = chans[c + 2].1;
                let data3 = chans[c + 3].1;
                for d in [data, data1, data2, data3] {
                    if d.len() < crate::fir::MODEL_LEN {
                        return Err("fir channel shorter than its model".into());
                    }
                }
                let m0 = crate::fir::FirModel::from_bytes(&data[..crate::fir::MODEL_LEN])?;
                let m1 = crate::fir::FirModel::from_bytes(&data1[..crate::fir::MODEL_LEN])?;
                let m2 = crate::fir::FirModel::from_bytes(&data2[..crate::fir::MODEL_LEN])?;
                let m3 = crate::fir::FirModel::from_bytes(&data3[..crate::fir::MODEL_LEN])?;
                let (_, rest) = out.payload.split_at_mut(c);
                let (q0, rest) = rest.split_at_mut(1);
                let (q1, rest) = rest.split_at_mut(1);
                let (q2, q3) = rest.split_at_mut(1);
                crate::fir::unpack_quad_into(
                    [
                        &data[crate::fir::MODEL_LEN..],
                        &data1[crate::fir::MODEL_LEN..],
                        &data2[crate::fir::MODEL_LEN..],
                        &data3[crate::fir::MODEL_LEN..],
                    ],
                    pb,
                    [&m0, &m1, &m2, &m3],
                    [&mut q0[0], &mut q1[0], &mut q2[0], &mut q3[0]],
                    lsb,
                )?;
                c += 4;
                continue;
            }
            if tag == 2 && c + 1 < ch && chans[c + 1].0 == 2 {
                let data1 = chans[c + 1].1;
                if data.len() < crate::fir::MODEL_LEN || data1.len() < crate::fir::MODEL_LEN {
                    return Err("fir channel shorter than its model".into());
                }
                let m0 = crate::fir::FirModel::from_bytes(&data[..crate::fir::MODEL_LEN])?;
                let m1 = crate::fir::FirModel::from_bytes(&data1[..crate::fir::MODEL_LEN])?;
                let (lo, hi) = out.payload.split_at_mut(c + 1);
                crate::fir::unpack_pair_into(
                    &data[crate::fir::MODEL_LEN..],
                    &data1[crate::fir::MODEL_LEN..],
                    pb,
                    &m0,
                    &m1,
                    &mut lo[c],
                    &mut hi[0],
                    lsb,
                )?;
                c += 2;
                continue;
            }
            match tag {
                0 => {
                    if data.len() != pb {
                        return Err(format!(
                            "verbatim fir channel is {} bytes, expected {pb}",
                            data.len()
                        ));
                    }
                    out.payload[c].clear();
                    out.payload[c].extend_from_slice(data);
                    if canonical && crate::format::walks_lsb(sb) {
                        for b in out.payload[c].iter_mut() {
                            *b = b.reverse_bits();
                        }
                    }
                }
                1 => {
                    crate::codec::unpack_payload_w_into(data, pb, wide, &mut out.payload[c])?;
                    if lsb {
                        for b in out.payload[c].iter_mut() {
                            *b = b.reverse_bits();
                        }
                    }
                }
                2 => {
                    if data.len() < crate::fir::MODEL_LEN {
                        return Err("fir channel shorter than its model".into());
                    }
                    let m = crate::fir::FirModel::from_bytes(&data[..crate::fir::MODEL_LEN])?;
                    crate::fir::unpack_into(
                        &data[crate::fir::MODEL_LEN..],
                        pb,
                        &m,
                        &mut out.payload[c],
                    )?;
                    if lsb {
                        for b in out.payload[c].iter_mut() {
                            *b = b.reverse_bits();
                        }
                    }
                }
                other => return Err(format!("unknown fir codec tag {other}")),
            }
            c += 1;
        }
        return Ok(());
    }

    let hdr = if wide { 4 } else { 2 };
    let mut at = 0usize;
    for c in 0..ch {
        let end = at.checked_add(hdr).ok_or("blob prefix overflows")?;
        if end > body.len() {
            return Err("blob prefix runs past the body".into());
        }
        let n = if wide {
            u32::from_le_bytes(body[at..at + 4].try_into().unwrap()) as usize
        } else {
            u16::from_le_bytes([body[at], body[at + 1]]) as usize
        };
        let blob_end = end.checked_add(n).ok_or("blob length overflows")?;
        if blob_end > body.len() {
            return Err("blob runs past the body".into());
        }
        let blob = &body[at..blob_end];
        let decoded = match priors {
            Some(p) => p.unpack_payload_into(blob, pb, wide, &mut out.payload[c]),
            None => crate::codec::unpack_payload_w_into(blob, pb, wide, &mut out.payload[c]),
        };
        decoded?;
        at = blob_end;
    }
    if at != body.len() {
        return Err(format!(
            "{} trailing bytes after the channel blobs",
            body.len() - at
        ));
    }
    // Wire revision 1 codes bits in the order `bit_order` names; the codec always
    // walks MSB-first, so an LSB-first file was byte-reversed on the way in.
    if crate::format::walks_lsb(sb) && !canonical {
        for p in out.payload.iter_mut() {
            for b in p.iter_mut() {
                *b = b.reverse_bits();
            }
        }
    }
    Ok(())
}

/// How frames are laid out in a file. Constructing this validates the index and
/// the external boundaries once; every consumer then walks the same offsets.
#[derive(Clone, Debug)]
pub enum FrameLayout {
    Fixed {
        data_start: u64,
        stride: u64,
        frame_count: u64,
        frame_end: u64,
    },
    Indexed {
        data_start: u64,
        offsets: Vec<u64>,
        frame_end: u64,
    },
}

impl FrameLayout {
    pub fn frame_count(&self) -> u64 {
        match self {
            FrameLayout::Fixed { frame_count, .. } => *frame_count,
            FrameLayout::Indexed { offsets, .. } => offsets.len() as u64,
        }
    }

    pub fn data_start(&self) -> u64 {
        match self {
            FrameLayout::Fixed { data_start, .. } | FrameLayout::Indexed { data_start, .. } => {
                *data_start
            }
        }
    }

    pub fn frame_end(&self) -> u64 {
        match self {
            FrameLayout::Fixed { frame_end, .. } | FrameLayout::Indexed { frame_end, .. } => {
                *frame_end
            }
        }
    }

    pub fn offset(&self, frame: u64) -> Option<u64> {
        match self {
            FrameLayout::Fixed {
                data_start,
                stride,
                frame_count,
                ..
            } => {
                if frame >= *frame_count {
                    None
                } else {
                    data_start.checked_add(frame.checked_mul(*stride)?)
                }
            }
            FrameLayout::Indexed { offsets, .. } => {
                offsets.get(usize::try_from(frame).ok()?).copied()
            }
        }
    }

    pub fn offsets(&self) -> &[u64] {
        match self {
            FrameLayout::Fixed { .. } => &[],
            FrameLayout::Indexed { offsets, .. } => offsets,
        }
    }

    /// Build from a whole file. The index bytes are read here, once.
    pub fn from_slice(bytes: &[u8], sb: &Superblock) -> Result<Self, FrameError> {
        let ext_at = if sb.flags & FLAG_EXTENSIONS != 0 {
            Some(sb_extension_offset(bytes).map_err(FrameError::layout)? as u64)
        } else {
            None
        };
        let mut index = Vec::new();
        if sb.flags & FLAG_PAYLOAD_CODEC != 0 {
            let at = usize::try_from(sb.index_offset)
                .map_err(|_| FrameError::layout("index offset does not fit usize"))?;
            let count = usize::try_from(sb.frame_count)
                .map_err(|_| FrameError::layout("frame count does not fit usize"))?;
            let _end = count
                .checked_mul(8)
                .and_then(|n| at.checked_add(n))
                .filter(|n| *n <= bytes.len())
                .ok_or_else(|| FrameError::layout("frame index runs past the file"))?;
            index.reserve(count);
            for k in 0..count {
                let o = at + k * 8;
                index.push(u64::from_le_bytes(bytes[o..o + 8].try_into().unwrap()));
            }
        }
        Self::from_parts(bytes.len() as u64, sb, ext_at, &index)
    }

    /// Build from a file length and an already-read index. Used by the player so
    /// opening a 500 MB file does not read 500 MB of audio.
    pub fn from_parts(
        len: u64,
        sb: &Superblock,
        ext_at: Option<u64>,
        index: &[u64],
    ) -> Result<Self, FrameError> {
        let footer_start = if sb.flags & FLAG_FOOTER != 0 {
            len.checked_sub(FOOTER_LEN as u64)
                .ok_or_else(|| FrameError::layout("footer flag set but file is too short"))?
        } else {
            len
        };
        let boundary = match ext_at {
            Some(at) => {
                if at < SUPERBLOCK_LEN as u64 || at >= footer_start {
                    return Err(FrameError::layout(format!(
                        "extension pointer {} is outside the file",
                        at
                    )));
                }
                at.min(footer_start)
            }
            None => footer_start,
        };

        if sb.flags & FLAG_PAYLOAD_CODEC != 0 {
            let boundary_usize = usize::try_from(boundary)
                .map_err(|_| FrameError::layout("file length does not fit this platform"))?;
            let at = usize::try_from(sb.index_offset)
                .map_err(|_| FrameError::layout("index offset does not fit usize"))?;
            if at < SUPERBLOCK_LEN {
                return Err(FrameError::layout("frame index overlaps the superblock"));
            }
            let count = usize::try_from(sb.frame_count)
                .map_err(|_| FrameError::layout("frame count does not fit usize"))?;
            let index_end = at
                .checked_add(
                    count
                        .checked_mul(8)
                        .ok_or_else(|| FrameError::layout("index size overflows"))?,
                )
                .ok_or_else(|| FrameError::layout("index end overflows"))?;
            if index_end > boundary_usize {
                return Err(FrameError::layout(
                    "frame index runs into the extension/footer",
                ));
            }
            let fast = sb.flags & FLAG_FAST_START != 0;
            let data_start = if fast {
                let n = count
                    .checked_mul(8)
                    .and_then(|n| SUPERBLOCK_LEN.checked_add(n))
                    .ok_or_else(|| FrameError::layout("fast-start data offset overflows"))?;
                if at != SUPERBLOCK_LEN || index_end != n {
                    return Err(FrameError::layout(
                        "FAST_START index does not occupy [64, 64+8*frame_count)",
                    ));
                }
                n as u64
            } else {
                if index_end != boundary_usize {
                    return Err(FrameError::layout(
                        "frame index does not end at the extension/footer/EOF",
                    ));
                }
                SUPERBLOCK_LEN as u64
            };
            if index.len() != count {
                return Err(FrameError::layout(
                    "index length disagrees with frame_count",
                ));
            }
            let frame_end = if fast { boundary } else { at as u64 };
            // A zero-frame archive has no offsets to anchor frame 0, so the
            // frame area itself must be empty. Without this, a file could set
            // frame_count = 0 and leave an arbitrary unauthenticated region
            // between the superblock/index and the extension block.
            if count == 0 && data_start != frame_end {
                return Err(FrameError::layout(format!(
                    "empty frame area spans {data_start}..{frame_end}; it must be empty"
                )));
            }
            let mut offsets = Vec::with_capacity(count);
            for (k, &off) in index.iter().enumerate() {
                if k == 0 {
                    // Frame 0 must start exactly at the first frame byte. A
                    // gap here is unauthenticated by any frame CRC.
                    if off != data_start {
                        return Err(FrameError::layout(format!(
                            "first frame starts at {off}, layout says {data_start}"
                        )));
                    }
                } else if off <= offsets[k - 1] {
                    return Err(FrameError::layout(format!(
                        "frame {} index offset {} is not strictly increasing",
                        k, off
                    )));
                }
                if off >= frame_end {
                    return Err(FrameError::layout(format!(
                        "frame {} index offset {} is outside the frame area",
                        k, off
                    )));
                }
                offsets.push(off);
            }
            Ok(FrameLayout::Indexed {
                data_start,
                offsets,
                frame_end,
            })
        } else {
            let stride = header_len(sb.channels as usize)
                .checked_add(
                    (sb.payload_bytes as usize)
                        .checked_mul(sb.channels as usize)
                        .ok_or_else(|| FrameError::layout("frame size overflows"))?,
                )
                .ok_or_else(|| FrameError::layout("frame size overflows"))?;
            if stride == 0 {
                return Err(FrameError::layout("frames have a zero stride"));
            }
            let end = sb
                .frame_count
                .checked_mul(stride as u64)
                .and_then(|n| (SUPERBLOCK_LEN as u64).checked_add(n))
                .ok_or_else(|| FrameError::layout("frame area overflows"))?;
            if end != boundary {
                return Err(FrameError::layout(format!(
                    "frames end at {}, but the footer/extension starts at {}",
                    end, boundary
                )));
            }
            Ok(FrameLayout::Fixed {
                data_start: SUPERBLOCK_LEN as u64,
                stride: stride as u64,
                frame_count: sb.frame_count,
                frame_end: boundary,
            })
        }
    }
}

/// Parse one frame image's header, verify both CRCs, and return its body.
///
/// Shared by the single-frame and the paired decoder so the two cannot drift
/// on header rules, CRC coverage or index handling.
fn parse_frame_image<'a>(
    image: &'a [u8],
    sb: &Superblock,
    hcrc: &mut Vec<u8>,
    out: &mut Frame,
) -> Result<&'a [u8], String> {
    let ch = sb.channels as usize;
    let hl = header_len(ch);
    if image.len() < hl {
        return Err(format!(
            "frame image is {} bytes, shorter than its {hl} byte header",
            image.len()
        ));
    }
    let wide = sb.flags & FLAG_BLOB_LEN32 != 0;
    let hdr = parse_frame_header(
        &image[..hl],
        ch,
        sb.flags & FLAG_PAYLOAD_CODEC != 0,
        wide,
        sb.flags & crate::format::FLAG_FIR != 0,
        sb.payload_bytes as usize,
    )?;
    if frame_header_crc(&image[..hl], ch, hcrc) != hdr.header_crc {
        return Err("header CRC mismatch".into());
    }
    let end = hl.checked_add(hdr.body_len).ok_or("frame end overflows")?;
    if image.len() != end {
        return Err(format!(
            "frame image is {} bytes, its header says {end}",
            image.len()
        ));
    }
    let body = &image[hl..end];
    if crc32c_fast(body) != hdr.payload_crc {
        return Err("payload CRC mismatch".into());
    }
    out.index = hdr.index;
    copy_entry_disparity(&image[..hl], ch, &mut out.entry_disparity);
    Ok(body)
}

/// Decode one complete frame image (its header followed by the stored body) with
/// no container around it, into a reusable `Frame`.
///
/// This is the writer's self-check: it costs one frame of memory, where decoding
/// a whole container costs one file. An encoder can therefore prove each frame
/// round-trips as it writes it, without ever re-reading the result.
pub fn decode_frame_image_into(
    image: &[u8],
    sb: &Superblock,
    priors: Option<&Priors>,
    hcrc: &mut Vec<u8>,
    out: &mut Frame,
) -> Result<(), String> {
    decode_frame_image_into_mode(image, sb, priors, hcrc, out, false)
}

/// [`decode_frame_image_into`] for a caller that wants canonical MSB-first
/// bytes (the archival digest), not the source container's byte order.
pub fn decode_frame_image_into_canonical(
    image: &[u8],
    sb: &Superblock,
    priors: Option<&Priors>,
    hcrc: &mut Vec<u8>,
    out: &mut Frame,
) -> Result<(), String> {
    decode_frame_image_into_mode(image, sb, priors, hcrc, out, true)
}

fn decode_frame_image_into_mode(
    image: &[u8],
    sb: &Superblock,
    priors: Option<&Priors>,
    hcrc: &mut Vec<u8>,
    out: &mut Frame,
    canonical: bool,
) -> Result<(), String> {
    let body = parse_frame_image(image, sb, hcrc, out)?;
    decode_frame_body_mode(body, sb, priors, out, canonical)
}

/// Decode two frame images, overlapping four tag-2 chains when both frames are
/// stereo FIR frames whose channels all used the FIR tag.
///
/// Two frames are independent by construction, so this is the only place the
/// decoder can expose more instruction-level parallelism than a frame holds.
/// Any other shape — mono, multichannel, or a frame that fell back to the
/// k=8/verbatim tag on one channel — falls back to decoding each image with
/// [`decode_frame_image_into`], which keeps the fast path from being a second
/// implementation of the fallback rules.
#[allow(clippy::too_many_arguments)]
pub fn decode_frame_image_pair_into(
    image0: &[u8],
    image1: &[u8],
    sb: &Superblock,
    priors: Option<&Priors>,
    hcrc: &mut Vec<u8>,
    out0: &mut Frame,
    out1: &mut Frame,
) -> Result<(), String> {
    decode_frame_image_pair_into_mode(image0, image1, sb, priors, hcrc, out0, out1, false)
}

/// [`decode_frame_image_pair_into`] for canonical MSB-first output (`audit`).
#[allow(clippy::too_many_arguments)]
pub fn decode_frame_image_pair_into_canonical(
    image0: &[u8],
    image1: &[u8],
    sb: &Superblock,
    priors: Option<&Priors>,
    hcrc: &mut Vec<u8>,
    out0: &mut Frame,
    out1: &mut Frame,
) -> Result<(), String> {
    decode_frame_image_pair_into_mode(image0, image1, sb, priors, hcrc, out0, out1, true)
}

#[allow(clippy::too_many_arguments)]
fn decode_frame_image_pair_into_mode(
    image0: &[u8],
    image1: &[u8],
    sb: &Superblock,
    priors: Option<&Priors>,
    hcrc: &mut Vec<u8>,
    out0: &mut Frame,
    out1: &mut Frame,
    canonical: bool,
) -> Result<(), String> {
    let body0 = parse_frame_image(image0, sb, hcrc, out0)?;
    let body1 = parse_frame_image(image1, sb, hcrc, out1)?;
    let ch = sb.channels as usize;
    let lsb = crate::format::walks_lsb(sb) && !canonical;
    let fir = sb.flags & crate::format::FLAG_PAYLOAD_CODEC != 0
        && sb.flags & crate::format::FLAG_FIR != 0;
    if fir && ch == 2 {
        // `parse_fir_channels` only needs the body and the superblock; a shape
        // it rejects is a frame `decode_frame_body` will produce a real error
        // for, so fall back rather than reporting out of here.
        if let (Ok(c0), Ok(c1)) = (parse_fir_channels(body0, sb), parse_fir_channels(body1, sb)) {
            if c0.len() == 2
                && c1.len() == 2
                && c0
                    .iter()
                    .all(|c| c.0 == 2 && c.1.len() >= crate::fir::MODEL_LEN)
                && c1
                    .iter()
                    .all(|c| c.0 == 2 && c.1.len() >= crate::fir::MODEL_LEN)
            {
                let models = [
                    crate::fir::FirModel::from_bytes(&c0[0].1[..crate::fir::MODEL_LEN]),
                    crate::fir::FirModel::from_bytes(&c0[1].1[..crate::fir::MODEL_LEN]),
                    crate::fir::FirModel::from_bytes(&c1[0].1[..crate::fir::MODEL_LEN]),
                    crate::fir::FirModel::from_bytes(&c1[1].1[..crate::fir::MODEL_LEN]),
                ];
                if let [Ok(m0), Ok(m1), Ok(m2), Ok(m3)] = models {
                    for out in [&mut *out0, &mut *out1] {
                        if out.payload.len() < ch {
                            out.payload.resize(ch, Vec::new());
                        } else if out.payload.len() > ch {
                            out.payload.truncate(ch);
                        }
                    }
                    let (p0, p1) = out0.payload.split_at_mut(1);
                    let (p2, p3) = out1.payload.split_at_mut(1);
                    return crate::fir::unpack_quad_into(
                        [
                            &c0[0].1[crate::fir::MODEL_LEN..],
                            &c0[1].1[crate::fir::MODEL_LEN..],
                            &c1[0].1[crate::fir::MODEL_LEN..],
                            &c1[1].1[crate::fir::MODEL_LEN..],
                        ],
                        sb.payload_bytes as usize,
                        [&m0, &m1, &m2, &m3],
                        [&mut p0[0], &mut p1[0], &mut p2[0], &mut p3[0]],
                        lsb,
                    );
                }
            }
        }
    }
    decode_frame_body_mode(body0, sb, priors, out0, canonical)?;
    decode_frame_body_mode(body1, sb, priors, out1, canonical)
}

/// Streaming frame reader over any `Read + Seek`. It keeps its buffers; a
/// steady `next_into` does not allocate.
pub struct FrameReader<R> {
    input: R,
    sb: Superblock,
    priors: Option<Priors>,
    layout: FrameLayout,
    next: u64,
    position: u64,
    hbuf: Vec<u8>,
    body: Vec<u8>,
    hcrc: Vec<u8>,
    /// Emit canonical MSB-first bytes (audit) instead of the source container's
    /// byte order (unpack).
    canonical: bool,
}

impl<R: Read + Seek> FrameReader<R> {
    pub fn new(
        mut input: R,
        sb: Superblock,
        priors: Option<Priors>,
        layout: FrameLayout,
    ) -> Result<Self, FrameError> {
        let data_start = layout.data_start();
        input
            .seek(SeekFrom::Start(data_start))
            .map_err(|e| FrameError::layout(format!("seek to first frame: {}", e)))?;
        let hl = header_len(sb.channels as usize);
        Ok(Self {
            input,
            sb,
            priors,
            layout,
            next: 0,
            position: data_start,
            hbuf: vec![0u8; hl],
            body: Vec::new(),
            hcrc: Vec::new(),
            canonical: false,
        })
    }

    /// Ask this reader for canonical MSB-first payloads (what `audit` hashes)
    /// instead of the source container's byte order.
    pub fn set_canonical(&mut self, yes: bool) {
        self.canonical = yes;
    }

    pub fn superblock(&self) -> &Superblock {
        &self.sb
    }

    pub fn layout(&self) -> &FrameLayout {
        &self.layout
    }

    pub fn frame_count(&self) -> u64 {
        self.layout.frame_count()
    }

    pub fn data_offset(&self) -> u64 {
        self.layout.data_start()
    }

    /// Seek to a frame. The next `next_into` reads that frame. Seeking to
    /// `frame_count()` is allowed and positions at the layout end, so a caller
    /// can seek to EOF and get `None` rather than an error.
    pub fn seek_to(&mut self, frame: u64) -> Result<(), FrameError> {
        let off = if frame == self.layout.frame_count() {
            self.layout.frame_end()
        } else {
            self.layout
                .offset(frame)
                .ok_or_else(|| FrameError::at(frame, 0, "frame past the index"))?
        };
        self.input
            .seek(SeekFrom::Start(off))
            .map_err(|e| FrameError::at(frame, off, format!("seek failed: {}", e)))?;
        self.next = frame;
        self.position = off;
        Ok(())
    }

    /// Read one frame into `out`. `None` means end of stream. A returned error
    /// consumes that frame number; the next call starts at the next offset, so
    /// recovery can conceal one bad frame without losing sync.
    pub fn next_into(&mut self, out: &mut Frame) -> Option<Result<(), FrameError>> {
        let result = self.next_into_inner(out);
        if matches!(result, Some(Err(_))) {
            // A read may have failed halfway through a header or body, leaving
            // the file cursor somewhere inside the frame. Invalidate the cached
            // position so the next call always seeks.
            self.position = u64::MAX;
        }
        result
    }

    fn next_into_inner(&mut self, out: &mut Frame) -> Option<Result<(), FrameError>> {
        let k = self.next;
        if k >= self.layout.frame_count() {
            return None;
        }
        self.next += 1;
        let off = match self.layout.offset(k) {
            Some(v) => v,
            None => {
                return Some(Err(FrameError::at(
                    k,
                    0,
                    "frame offset missing from layout",
                )));
            }
        };
        if off != self.position {
            if let Err(e) = self.input.seek(SeekFrom::Start(off)) {
                self.position = off;
                return Some(Err(FrameError::at(k, off, format!("seek failed: {}", e))));
            }
            self.position = off;
        }
        let hl = header_len(self.sb.channels as usize);
        if let Err(e) = self.input.read_exact(&mut self.hbuf[..hl]) {
            return Some(Err(FrameError::at(
                k,
                off,
                format!("header read failed: {}", e),
            )));
        }
        self.position = self.position.saturating_add(hl as u64);
        let wide = self.sb.flags & FLAG_BLOB_LEN32 != 0;
        let hdr = match parse_frame_header(
            &self.hbuf,
            self.sb.channels as usize,
            self.sb.flags & FLAG_PAYLOAD_CODEC != 0,
            wide,
            self.sb.flags & crate::format::FLAG_FIR != 0,
            self.sb.payload_bytes as usize,
        ) {
            Ok(v) => v,
            Err(e) => return Some(Err(FrameError::at(k, off, e))),
        };
        if hdr.index != k as u32 {
            return Some(Err(FrameError::at(
                k,
                off,
                format!("header says index {}", hdr.index),
            )));
        }
        if frame_header_crc(&self.hbuf, self.sb.channels as usize, &mut self.hcrc) != hdr.header_crc
        {
            return Some(Err(FrameError::at(k, off, "header CRC mismatch")));
        }
        let end = off
            .checked_add(hl as u64)
            .and_then(|n| n.checked_add(hdr.body_len as u64))
            .ok_or_else(|| FrameError::at(k, off, "frame end overflows"));
        let end = match end {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        if k + 1 == self.layout.frame_count() && end != self.layout.frame_end() {
            return Some(Err(FrameError::at(
                k,
                off,
                format!(
                    "last frame ends at {}, but the layout ends at {}",
                    end,
                    self.layout.frame_end()
                ),
            )));
        }
        if k + 1 < self.layout.frame_count() {
            if let Some(next) = self.layout.offset(k + 1) {
                if end != next {
                    // A gap here is not covered by any frame CRC, so it could
                    // carry data no verifier ever looks at. The layout must
                    // tile exactly.
                    return Some(Err(FrameError::at(
                        k,
                        off,
                        format!(
                            "frame body ends at {end}, but frame {} starts at {next}",
                            k + 1
                        ),
                    )));
                }
            }
        }
        self.body.resize(hdr.body_len, 0);
        if let Err(e) = self.input.read_exact(&mut self.body[..hdr.body_len]) {
            return Some(Err(FrameError::at(
                k,
                off,
                format!("body read failed: {}", e),
            )));
        }
        self.position = self.position.saturating_add(hdr.body_len as u64);
        if crc32c_fast(&self.body[..hdr.body_len]) != hdr.payload_crc {
            return Some(Err(FrameError::at(k, off, "payload CRC mismatch")));
        }
        out.index = hdr.index;
        copy_entry_disparity(
            &self.hbuf,
            self.sb.channels as usize,
            &mut out.entry_disparity,
        );
        let decoded = if self.canonical {
            decode_frame_body_canonical(
                &self.body[..hdr.body_len],
                &self.sb,
                self.priors.as_ref(),
                out,
            )
        } else {
            decode_frame_body(
                &self.body[..hdr.body_len],
                &self.sb,
                self.priors.as_ref(),
                out,
            )
        };
        if let Err(e) = decoded {
            return Some(Err(FrameError::at(k, off, e)));
        }
        Some(Ok(()))
    }

    /// Convenience allocating form for whole-file decoders.
    #[allow(clippy::should_implement_trait)] // not an Iterator; it allocates a Frame
    pub fn next(&mut self) -> Option<Result<Frame, FrameError>> {
        let mut f = Frame {
            index: 0,
            entry_disparity: Vec::new(),
            payload: Vec::new(),
        };
        match self.next_into(&mut f) {
            Some(Ok(())) => Some(Ok(f)),
            Some(Err(e)) => Some(Err(e)),
            None => None,
        }
    }
}
