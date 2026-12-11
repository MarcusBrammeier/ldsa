//! LDSA — Leviathan Delta-Sigma Audio container for 1-bit delta-sigma audio.
//!
//! Implements the wire format in `docs/SPEC.md` (revision 1, not frozen): the
//! superblock, frame model, k=8 and FIR codecs, the PRIO table, the optional
//! footer and the extension block, plus the DSF and DSDIFF adapters. The
//! player, editor and PCM conversion paths are not part of this crate.

use std::io::Cursor;

use crate::frame::{FrameLayout, FrameReader};

pub const SUPERBLOCK_LEN: usize = 64;
/// Public file magic.
pub const MAGIC: &[u8; 4] = b"LDSA";
pub const FRAME_SYNC: &[u8; 4] = b"LFRM";
pub const VERSION_MAJOR: u16 = 0;
/// Wire revision this build writes.
pub const VERSION_MINOR: u16 = 2;
/// Oldest wire revision this build still reads. A published revision is never
/// reinterpreted: revision 1 files keep their layout and their CRC span.
pub const MIN_READ_MINOR: u16 = 1;
/// Revision whose superblock CRC also covers bytes 60..64. Before this, the
/// reserved bytes and `context_k` sat outside the checksum, so a single flipped
/// byte changed a header field without breaking verification.
pub const CRC_FULL_MIN_MINOR: u16 = 2;
/// Revision that introduced coded frames.
pub const CODED_MIN_MINOR: u16 = 1;
/// Revision that introduced tagged FIR frame bodies.
pub const FIR_MIN_MINOR: u16 = 1;
/// Newest wire revision this decoder knows. A producer that changes layout
/// semantics must bump the revision and the reader, not just stamp a larger
/// number.
pub const VERSION_MAX_MINOR: u16 = 2;
/// Revision that carries `context_k` at superblock byte 63. Zero remains legal
/// for k=8 and for a PRIO table that does not record a depth.
pub const CONTEXT_K_MIN_MINOR: u16 = 1;
/// Revision that carries the channel-layout byte at superblock offset 19.
pub const LAYOUT_MIN_MINOR: u16 = 1;
/// Revision that walks bits in the order `bit_order` names. There is no legacy
/// walk in the public format.
pub const BIT_ORDER_MIN_MINOR: u16 = 1;

/// Public encoder tuning. `probs_stride` is the one knob a caller may
/// legitimately want: it trades FIR probability sampling density for speed.
/// The archival profile (`empirical_sigma`) uses the exact two-pass histogram.
/// Other former process-global switches were debug/profiling knobs and are not
/// part of the public API.
#[derive(Clone, Copy, Debug)]
pub struct EncodeConfig {
    pub probs_stride: usize,
    pub empirical_sigma: bool,
    /// Evaluate the k=8 candidate even when FIR is already compact. This is
    /// the archival-quality profile; off is the normal speed/density trade.
    pub always_k8: bool,
    /// Optional cap, in frames, on one streaming batch. It is used only by
    /// [`archive_streaming_fir_config`]; whole-file encodes ignore it.
    pub batch_cap: Option<usize>,
}

impl Default for EncodeConfig {
    fn default() -> Self {
        Self {
            probs_stride: 16,
            empirical_sigma: false,
            always_k8: false,
            batch_cap: None,
        }
    }
}

/// True when this file's payload must be bit-reversed before a MSB-first walk
/// yields chronological order.
pub fn walks_lsb(sb: &Superblock) -> bool {
    sb.bit_order == 0 && sb.version_minor >= BIT_ORDER_MIN_MINOR
}

// ---------------------------------------------------------------- CRC-32C
//
// Castagnoli polynomial, reflected, init 0xFFFFFFFF, xorout 0xFFFFFFFF.
// (The spec names CRC-32C but never pinned the parameters; this is the choice.)

// Slice-by-8: eight 1 KiB tables, built at compile time so there is no
// OnceLock and no warm-up. Measured 525 -> 2134 MB/s on 4 KB frames, which
// is 5.6% -> 1.4% of a 27 MB/s encode. Output is bit-identical to the
// byte-at-a-time loop (and to the 0xE3069283 check vector in the test).

const CRC32C_POLY: u32 = 0x82F6_3B78;

const CRC32C_TABLES: [[u32; 256]; 8] = {
    let mut tables = [[0u32; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ CRC32C_POLY
            } else {
                crc >> 1
            };
            bit += 1;
        }
        tables[0][i] = crc;
        i += 1;
    }
    let mut t = 1;
    while t < 8 {
        let mut i = 0;
        while i < 256 {
            let prev = tables[t - 1][i];
            tables[t][i] = (prev >> 8) ^ tables[0][(prev & 0xFF) as usize];
            i += 1;
        }
        t += 1;
    }
    tables
};

pub fn crc32c(data: &[u8]) -> u32 {
    !crc32c_update(0xFFFF_FFFF, data)
}

/// Continue a CRC-32C over more bytes. `crc` is the internal (pre-inversion)
/// state: start at `0xFFFF_FFFF` and finish with `!crc`. Feeding a stream in
/// arbitrary pieces is exact because the trailing byte loop is the same
/// recurrence the one-shot function uses.
#[allow(unknown_lints, clippy::chunks_exact_to_as_chunks)] // explicit 8-byte stride keeps the CRC recurrence clear
pub fn crc32c_update(mut crc: u32, data: &[u8]) -> u32 {
    let mut chunks = data.chunks_exact(8);
    for chunk in &mut chunks {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        let lo = (word as u32) ^ crc;
        let hi = (word >> 32) as u32;
        crc = CRC32C_TABLES[7][(lo & 0xFF) as usize]
            ^ CRC32C_TABLES[6][((lo >> 8) & 0xFF) as usize]
            ^ CRC32C_TABLES[5][((lo >> 16) & 0xFF) as usize]
            ^ CRC32C_TABLES[4][(lo >> 24) as usize]
            ^ CRC32C_TABLES[3][(hi & 0xFF) as usize]
            ^ CRC32C_TABLES[2][((hi >> 8) & 0xFF) as usize]
            ^ CRC32C_TABLES[1][((hi >> 16) & 0xFF) as usize]
            ^ CRC32C_TABLES[0][(hi >> 24) as usize];
    }
    for &b in chunks.remainder() {
        crc = (crc >> 8) ^ CRC32C_TABLES[0][((crc ^ (b as u32)) & 0xFF) as usize];
    }
    crc
}

/// CRC-32C over a buffer. The public core uses the slice-by-8 software path;
/// the scalar implementation is the reference path.
pub fn crc32c_fast(data: &[u8]) -> u32 {
    crc32c(data)
}

// ---------------------------------------------------------------- structures

#[derive(Clone, Debug)]
pub struct Superblock {
    pub version_major: u16,
    pub version_minor: u16,
    pub flags: u32,
    pub sample_rate_hz: u32,
    pub channels: u8,
    /// Speaker layout, not a count: 0 unspecified, 1 mono, 2 stereo, 3 3ch,
    /// 4 quad, 5 4ch, 6 5ch, 7 5.1. It occupies superblock byte 19.
    pub channel_layout: u8,
    pub bit_order: u8, // 0 = LSB-first, 1 = MSB-first
    pub tier: u8,      // 0 = binary PDM
    pub payload_bytes: u32,
    pub frame_count: u64,
    pub total_bits_per_channel: u64,
    pub index_offset: u64,
    /// Range-coder context depth recorded in the superblock (byte 63).
    /// 0 = not recorded: k=8 when no PRIO table is present, otherwise the
    /// PRIO chunk's `k`. 8..=20 = explicit and must match PRIO when present.
    pub context_k: u8,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub index: u32,
    /// Per-channel running DC disparity at the first bit of THIS frame,
    /// signed (the historical v1 meaning). Values wrap as i32; an i64 or
    /// truly local count would be a v2 layout change, not a v1 reinterpretation.
    /// Readers should treat it as informational and `wrapping_add` when
    /// carrying it forward.
    pub entry_disparity: Vec<i32>,
    pub payload: Vec<Vec<u8>>, // per channel, payload_bytes each
}

#[derive(Clone, Debug)]
pub struct Container {
    pub sb: Superblock,
    pub frames: Vec<Frame>,
}

/// Whether this container's frames are compressed (variable length, indexed).
pub fn is_compressed(sb: &Superblock) -> bool {
    sb.flags & FLAG_PAYLOAD_CODEC != 0
}

pub fn header_len(channels: usize) -> usize {
    let raw = 20 + 4 * channels;
    raw.div_ceil(32) * 32
}

/// Per-channel overhead of a FIR-mode frame body: one tag byte plus a length
/// prefix. The prefix is 2 bytes, or 4 when `FLAG_BLOB_LEN32` is set.
pub const FIR_CHANNEL_PREFIX: usize = 1 + 2;
/// The same overhead with the widened prefix.
pub const FIR_CHANNEL_PREFIX_WIDE: usize = 1 + 4;
/// Wire revision that widened the *outer* FIR channel length from u16 to u32.
///
/// Revision 1 set `FLAG_BLOB_LEN32` on every 65,536-byte frame but still wrote
/// the outer `[tag][len]` length as u16; only the inner k=8 blob honoured the
/// flag. A reader must therefore gate the outer width on the revision, not on
/// the flag alone, or it cannot open a revision-1 64 KiB FIR archive.
pub const FIR_LEN32_MIN_MINOR: u16 = 2;

/// Upper bound on `stored` for one frame body, given the superblock. Every
/// reader that sizes a buffer from an index entry must clamp to this before
/// trusting the entry: an index is attacker-supplied data.
pub fn max_frame_body_len(sb: &Superblock) -> usize {
    let ch = sb.channels as usize;
    let pb = sb.payload_bytes as usize;
    let compressed = sb.flags & FLAG_PAYLOAD_CODEC != 0;
    if !compressed {
        return ch.saturating_mul(pb);
    }
    let wide = sb.flags & FLAG_BLOB_LEN32 != 0;
    let prefix = if sb.flags & FLAG_FIR != 0 {
        if wide {
            FIR_CHANNEL_PREFIX_WIDE
        } else {
            FIR_CHANNEL_PREFIX
        }
    } else if wide {
        4
    } else {
        2
    };
    ch.saturating_mul(pb.saturating_add(prefix))
}

/// Number of channels implied by a layout, or `None` for `0` (unspecified)
/// and unknown values. Quad (4) and four-channel (5) both imply four.
pub fn channel_layout_channels(layout: u8) -> Option<u8> {
    match layout {
        1 => Some(1),
        2 => Some(2),
        3 => Some(3),
        4 | 5 => Some(4),
        6 => Some(5),
        7 => Some(6),
        _ => None,
    }
}

/// A nonzero layout must agree with the `channels` field. Zero means the
/// file does not say, which is what pre-layout files and raw captures use.
pub fn channel_layout_matches(layout: u8, channels: u8) -> bool {
    layout == 0 || channel_layout_channels(layout) == Some(channels)
}

/// Running disparity `D = ones − zeros`, per channel, byte-LSB-first.
pub fn disparity(payload: &[u8]) -> i32 {
    let mut d = 0i32;
    for &b in payload {
        d = d.wrapping_add(2 * b.count_ones() as i32 - 8);
    }
    d
}

// ---------------------------------------------------------------- encode
/// Set in the superblock when frame bodies may be compressed and variable
/// length; readers must use the frame index rather than a fixed stride.
pub const FLAG_PAYLOAD_CODEC: u32 = 1 << 0;
/// The frame index sits immediately after the superblock instead of at the
/// tail, so an HTTP/range client can seek with one forward read. The reader
/// only ever follows `index_offset`, so nothing else changes.
pub const FLAG_FAST_START: u32 = 1 << 1;
/// A 32-byte `LEND` footer follows the last frame: exact counts and a
/// whole-stream CRC-64. Optional to read, verified when present.
pub const FLAG_FOOTER: u32 = 1 << 2;
/// A trailing extension block (`EXTB`) exists; the superblock pointer at
/// bytes 52..60 says where. Minor version 10 and up.
pub const FLAG_EXTENSIONS: u32 = 1 << 3;
/// The frame payloads were coded with the `PRIO` table in the extension block.
/// The table is **not** optional: a wrong table decodes to different bits that
/// still pass the frame CRC, which is silent corruption.
pub const FLAG_PRIORS: u32 = 1 << 4;
/// Per-channel blobs carry a 32-bit length instead of 16. Needed once
/// `payload_bytes` exceeds 65,535 — DSD1024's 11.61 ms frame is 65,536 bytes.
pub const FLAG_BLOB_LEN32: u32 = 1 << 5;
/// Coded frames carry a per-channel codec tag in the body: 0 verbatim, 1 k=8,
/// 2 FIR v2 (82-byte model followed by the range-coded residual stream). Files
/// with this flag never carry a PRIO block; the model travels in each frame.
pub const FLAG_FIR: u32 = 1 << 6;
pub const KNOWN_FLAGS: u32 = FLAG_PAYLOAD_CODEC
    | FLAG_FAST_START
    | FLAG_FOOTER
    | FLAG_EXTENSIONS
    | FLAG_PRIORS
    | FLAG_FIR
    | FLAG_BLOB_LEN32;
pub const EXT_MAGIC: &[u8; 4] = b"EXTB";
pub const PRIO_FOURCC: &[u8; 4] = b"PRIO";
pub const PRIO_VERSION: u8 = 1;
/// PRIO version 2 stores the table deflated with the coder that consumes it.
/// It is part of wire revision 1; a reader that does not know it must refuse
/// the file rather than guess.
pub const PRIO_VERSION_DEFLATED: u8 = 2;
pub const TABLE_DEFLATE_MIN_MINOR: u16 = 1;
pub const EXT_MIN_MINOR: u16 = 1;
/// Spec cap on the chunk area, so a hostile file cannot make a reader walk
/// gigabytes before it notices. 1 MiB + 4 KiB leaves room for a k=20 table
/// (1,048,576 bytes) and its chunk/block headers.
/// Cap on the extension chunk area. 1 MiB was sized for a k=20 PRIO table and
/// turned out too small for real cover art: a 440 MB Talking Heads track carries
/// a 3.87 MB ID3v2 tag, and a file written past the cap is unreadable. 16 MiB
/// holds a full-resolution embedded JPEG plus the largest table.
pub const EXT_MAX: usize = (16 << 20) + 4096;
pub const FOOTER_LEN: usize = 32;
pub const FOOTER_MAGIC: &[u8; 4] = b"LEND";

/// One warm-prior table, exactly as stored in the `PRIO` chunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Priors {
    pub k: u8,
    /// 0 = static (read-only), 1 = adapting (private copy per frame).
    pub mode: u8,
    /// `1 << k` entries, each P(0) scaled 1..=254. Always expanded in memory,
    /// whatever the storage form.
    pub table: Vec<u8>,
    /// True when this table is to be stored (or was read) deflated. Never
    /// inferred: the writer sets it, the reader reports it.
    pub deflated: bool,
}

impl Priors {
    pub fn is_valid(&self) -> bool {
        (8..=20).contains(&self.k)
            && self.mode <= 1
            && self.table.len() == 1usize << self.k
            && self.table.iter().all(|&p| (1..=254).contains(&p))
    }

    fn pack(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(4 + self.table.len());
        if self.deflated {
            let body = crate::codec::pack_priors_table(&self.table, self.k as u32);
            v.push(PRIO_VERSION_DEFLATED);
            v.push(self.k);
            v.push(self.mode);
            v.push(0);
            v.extend_from_slice(&body);
        } else {
            v.push(PRIO_VERSION);
            v.push(self.k);
            v.push(self.mode);
            v.push(0);
            v.extend_from_slice(&self.table);
        }
        v
    }

    /// Storage cost of this table in a PRIO chunk body, 4-byte header included.
    /// Used by the archival search to compare storage forms without encoding
    /// the file twice.
    pub fn packed_table_len(&self) -> usize {
        if self.deflated {
            4 + crate::codec::pack_priors_table(&self.table, self.k as u32).len()
        } else {
            4 + self.table.len()
        }
    }

    pub fn unpack(body: &[u8]) -> Result<Priors, String> {
        if body.len() < 4 {
            return Err("PRIO chunk shorter than its header".into());
        }
        if body[3] != 0 {
            return Err(format!("PRIO reserved byte is {}, not 0", body[3]));
        }
        let (table, deflated) = match body[0] {
            PRIO_VERSION => (body[4..].to_vec(), false),
            PRIO_VERSION_DEFLATED => {
                let k = body[1];
                if !(8..=20).contains(&k) {
                    return Err(format!("PRIO v2 k={k} outside 8..=20"));
                }
                let expanded = crate::codec::unpack_priors_table(&body[4..], 1usize << k, k as u32)
                    .map_err(|e| format!("PRIO v2 table: {e}"))?;
                (expanded, true)
            }
            v => return Err(format!("PRIO version {v} not supported")),
        };
        let p = Priors {
            k: body[1],
            mode: body[2],
            table,
            deflated,
        };
        if !p.is_valid() {
            return Err(format!(
                "PRIO table invalid: k={} mode={} entries={} (need {} entries in 1..=254)",
                p.k,
                p.mode,
                p.table.len(),
                1usize << p.k.min(30)
            ));
        }
        Ok(p)
    }

    pub fn pack_payload(&self, payload: &[u8], wide: bool) -> Vec<u8> {
        if self.mode == 0 {
            crate::codec::pack_payload_priors_static_w(payload, self.k as u32, &self.table, wide)
        } else {
            crate::codec::pack_payload_priors_adapt_w(payload, self.k as u32, &self.table, wide)
        }
    }

    pub fn unpack_payload(
        &self,
        blob: &[u8],
        expect: usize,
        wide: bool,
    ) -> Result<Vec<u8>, String> {
        if self.mode == 0 {
            crate::codec::unpack_payload_priors_static_w(
                blob,
                expect,
                self.k as u32,
                &self.table,
                wide,
            )
        } else {
            crate::codec::unpack_payload_priors_adapt_w(
                blob,
                expect,
                self.k as u32,
                &self.table,
                wide,
            )
        }
    }

    /// Buffer-reuse form, used by the player's scrub path and by any caller
    /// that decodes a frame on the audio thread.
    pub fn unpack_payload_into(
        &self,
        blob: &[u8],
        expect: usize,
        wide: bool,
        out: &mut Vec<u8>,
    ) -> Result<(), String> {
        if self.mode == 0 {
            crate::codec::unpack_payload_priors_static_w_into(
                blob,
                expect,
                self.k as u32,
                &self.table,
                wide,
                out,
            )
        } else {
            crate::codec::unpack_payload_priors_adapt_w_into(
                blob,
                expect,
                self.k as u32,
                &self.table,
                wide,
                out,
            )
        }
    }
}

/// Superblock CRC covers the pointer at 52..60, so the
/// hash is the two spans either side of the CRC field itself. `bytes` must be
/// the 64-byte superblock.
///
/// Revision 2 extends the covered span to byte 64, which closes the reserved
/// bytes and `context_k`; revision 1 files keep the narrower span they were
/// written with, because a revision is never reinterpreted.
///
/// # Panics
///
/// Panics if `bytes` is shorter than [`SUPERBLOCK_LEN`]. A short buffer would
/// have to be zero-padded to produce a CRC, and a silently wrong CRC is worse
/// than a clear refusal.
pub fn superblock_crc(bytes: &[u8]) -> u32 {
    assert!(
        bytes.len() >= SUPERBLOCK_LEN,
        "superblock_crc needs a {SUPERBLOCK_LEN}-byte superblock, got {} bytes",
        bytes.len()
    );
    let minor = u16::from_le_bytes([bytes[6], bytes[7]]);
    if minor >= CRC_FULL_MIN_MINOR {
        let mut v = Vec::with_capacity(60);
        v.extend_from_slice(&bytes[0..48]);
        v.extend_from_slice(&bytes[52..64]);
        crc32c_fast(&v)
    } else if minor >= EXT_MIN_MINOR {
        let mut v = Vec::with_capacity(56);
        v.extend_from_slice(&bytes[0..48]);
        v.extend_from_slice(&bytes[52..60]);
        crc32c_fast(&v)
    } else {
        crc32c_fast(&bytes[0..48])
    }
}

/// CRC-64/XZ. Per-frame CRC-32C locates damage inside an 11.6 ms slice; this
/// covers the whole stream, which is what catches a file truncated on a frame
/// boundary whose header count was trimmed to match.
///
/// The table is built once at compile time; the incremental form exists so a
/// streaming audit can digest the file body without holding it in RAM.
const CRC64_TABLE: [u64; 256] = {
    const POLY: u64 = 0xC96C_5795_D787_0F42;
    let mut table = [0u64; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u64;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ POLY } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

#[derive(Clone)]
pub struct Crc64(u64);

impl Crc64 {
    pub fn new() -> Self {
        Crc64(!0u64)
    }

    pub fn update(&mut self, data: &[u8]) {
        let mut crc = self.0;
        for &b in data {
            crc = CRC64_TABLE[((crc ^ b as u64) & 0xFF) as usize] ^ (crc >> 8);
        }
        self.0 = crc;
    }

    pub fn finish(self) -> u64 {
        !self.0
    }
}

impl Default for Crc64 {
    fn default() -> Self {
        Self::new()
    }
}

pub fn crc64(data: &[u8]) -> u64 {
    let mut c = Crc64::new();
    c.update(data);
    c.finish()
}

pub fn encode(container: &Container) -> Vec<u8> {
    encode_with(container, false)
}

pub fn encode_with(container: &Container, compress: bool) -> Vec<u8> {
    encode_layout(container, compress, false)
}

/// Add the `LEND` footer: exact counts plus a whole-stream CRC-64.
pub fn encode_footer(container: &Container, compress: bool, fast_start: bool) -> Vec<u8> {
    encode_full(container, compress, fast_start, true)
}

/// `fast_start` puts the seek index first. Only meaningful when compressing,
/// because an uncompressed file carries no index at all.
pub fn encode_layout(container: &Container, compress: bool, fast_start: bool) -> Vec<u8> {
    encode_full(container, compress, fast_start, false)
}

/// # Panics
///
/// Panics if `container` does not satisfy [`validate`]. The wire layout cannot
/// represent a malformed model, and writing a truncated body would be worse.
/// Use [`try_encode_full`] when the model may be malformed.
pub fn encode_full(
    container: &Container,
    compress: bool,
    fast_start: bool,
    footer: bool,
) -> Vec<u8> {
    if let Err(e) = validate(container) {
        panic!("invalid Container: {e}");
    }
    encode_core(container, compress, None, fast_start, footer)
}

/// Fallible form of [`encode_full`]: validates the model before writing.
pub fn try_encode_full(
    container: &Container,
    compress: bool,
    fast_start: bool,
    footer: bool,
) -> Result<Vec<u8>, String> {
    validate(container)?;
    Ok(encode_core(container, compress, None, fast_start, footer))
}

/// Fallible form of [`encode`].
pub fn try_encode(container: &Container) -> Result<Vec<u8>, String> {
    try_encode_full(container, false, false, false)
}

/// Fallible form of [`encode_with`].
pub fn try_encode_with(container: &Container, compress: bool) -> Result<Vec<u8>, String> {
    try_encode_full(container, compress, false, false)
}

/// Fallible form of [`archive`].
pub fn try_archive(
    container: &Container,
    fast_start: bool,
    footer: bool,
) -> Result<(Vec<u8>, Option<Priors>, usize), String> {
    validate(container)?;
    Ok(archive(container, fast_start, footer))
}

/// Check the invariants `encode_core` relies on.
///
/// The wire layout is fixed, but the model is a plain struct. Without this,
/// a frame whose payload is shorter than `payload_bytes` or whose
/// `entry_disparity` vector is short either writes a body the reader cannot
/// walk or panics halfway through the header.
pub fn validate(container: &Container) -> Result<(), String> {
    let sb = &container.sb;
    if sb.version_major != VERSION_MAJOR {
        return Err(format!(
            "major version {} cannot be written",
            sb.version_major
        ));
    }
    if !(MIN_READ_MINOR..=VERSION_MAX_MINOR).contains(&sb.version_minor) {
        // The output revision is stamped by the encoder, not copied from the
        // source, but a container this build cannot interpret must not be
        // written as though it could.
        return Err(format!(
            "wire revision {} cannot be written; this build writes revision {} and reads revisions {}..={}",
            sb.version_minor, VERSION_MINOR, MIN_READ_MINOR, VERSION_MAX_MINOR
        ));
    }
    if sb.tier != 0 {
        return Err(format!("tier {} is not implemented", sb.tier));
    }
    if sb.channels == 0 {
        return Err("zero channels".into());
    }
    if sb.channels > 8 {
        return Err(format!("{} channels is outside 1..=8", sb.channels));
    }
    if sb.payload_bytes == 0 {
        return Err("zero payload_bytes".into());
    }
    if sb.payload_bytes > 65_536 {
        return Err(format!(
            "payload_bytes {} exceeds the 65,536 maximum",
            sb.payload_bytes
        ));
    }
    if sb.sample_rate_hz == 0 {
        return Err("zero sample rate".into());
    }
    if sb.bit_order > 1 {
        return Err(format!("bit_order {} is not 0 or 1", sb.bit_order));
    }
    if sb.channel_layout > 7 {
        return Err(format!(
            "channel_layout {} is not a known layout",
            sb.channel_layout
        ));
    }
    if !channel_layout_matches(sb.channel_layout, sb.channels) {
        return Err(format!(
            "channel_layout {} does not match {} channels",
            sb.channel_layout, sb.channels
        ));
    }
    let ch = sb.channels as usize;
    let pb = sb.payload_bytes as usize;
    if container.frames.len() > u32::MAX as usize {
        return Err("more frames than the u32 frame index can name".into());
    }
    let capacity = (container.frames.len() as u64)
        .checked_mul(pb as u64)
        .and_then(|v| v.checked_mul(8))
        .ok_or("frame capacity overflows u64")?;
    if sb.total_bits_per_channel > capacity {
        return Err(format!(
            "total_bits_per_channel {} exceeds the {} bits the frames hold",
            sb.total_bits_per_channel, capacity
        ));
    }
    if container.frames.is_empty() && sb.total_bits_per_channel != 0 {
        return Err("frames are empty but total_bits_per_channel is nonzero".into());
    }
    for (i, f) in container.frames.iter().enumerate() {
        if f.index != i as u32 {
            return Err(format!(
                "frame {i} carries index {}, but frames are stored in order",
                f.index
            ));
        }
        if f.payload.len() != ch {
            return Err(format!(
                "frame {i} has {} channels, header says {ch}",
                f.payload.len()
            ));
        }
        for (c, p) in f.payload.iter().enumerate() {
            if p.len() != pb {
                return Err(format!(
                    "frame {i} channel {c} has {} bytes, header says {pb}",
                    p.len()
                ));
            }
        }
        if f.entry_disparity.len() != ch {
            return Err(format!(
                "frame {i} has {} disparity entries, header says {ch}",
                f.entry_disparity.len()
            ));
        }
    }
    Ok(())
}

/// Encode with the `PRIO` warm-prior table in a trailing extension block.
///
/// `priors` is written verbatim; it must already describe this content (see
/// [`archive`], which trains and picks it). The superblock is wire revision 1
/// when a channel layout is present; its CRC widens to cover the pointer, per
/// `docs/SPEC.md`.
/// # Panics
///
/// Panics if `priors` is not a valid table or if `container` fails [`validate`].
/// Use [`try_encode_priors`] when either may be malformed.
pub fn encode_priors(
    container: &Container,
    priors: &Priors,
    fast_start: bool,
    footer: bool,
) -> Vec<u8> {
    assert!(priors.is_valid(), "invalid prior table");
    if let Err(e) = validate(container) {
        panic!("invalid Container: {e}");
    }
    encode_core(container, true, Some(priors), fast_start, footer)
}

/// Fallible form of [`encode_priors`].
pub fn try_encode_priors(
    container: &Container,
    priors: &Priors,
    fast_start: bool,
    footer: bool,
) -> Result<Vec<u8>, String> {
    if !priors.is_valid() {
        return Err("invalid prior table".into());
    }
    validate(container)?;
    Ok(encode_core(
        container,
        true,
        Some(priors),
        fast_start,
        footer,
    ))
}

/// Context orders the archival search is allowed to try at this sample rate.
///
/// Measured, not assumed:
///
/// - k=17 was never the unique winner on any fixture — it is always bracketed
///   by 16 and 18 — so it is not tried. Dropping it removes two of six encodes
///   (the static and adapting passes) for at most 0.1% on short files.
/// - k=18 is the knee at DSD64 and DSD128. Climbing to 19/20 there buys 0.55%
///   on a loud DSD128 master while costing a third more encode time and a table
///   twice as large, so those rates stop at 18.
/// - From DSD256 up the knee moves to 20 (it had not turned over even at
///   DSD1024). 19 is not tried: it is bracketed by 18 and 20 and never won by
///   more than 0.15%, so it costs an encode without buying a decision.
///
/// DSD256 is 256 × 44.1 kHz = 11,289,600 Hz.
pub(crate) fn auto_k_candidates(sample_rate_hz: u32) -> &'static [u8] {
    const DSD256: u32 = 2_822_400 * 4;
    if sample_rate_hz >= DSD256 {
        &[16, 18, 20]
    } else {
        &[16, 18]
    }
}

/// Candidate search for an archival encode: the raw and k=8 baselines plus the
/// context orders `auto_k_candidates` allows, each in static and adapting mode.
/// The winner is the smallest **file**, table included, compared against the
/// smaller of the raw and k=8 containers. The third return value is the k=8
/// baseline length, kept for reporting and the existing integration test.
///
/// Deterministic tie-break: the baseline wins ties; smaller k first, static
/// before adapting.
pub fn archive(
    container: &Container,
    fast_start: bool,
    footer: bool,
) -> (Vec<u8>, Option<Priors>, usize) {
    archive_mode(container, fast_start, footer, None)
}

/// `archive` with an optional pinned prior mode. `None` scores static and adapt
/// for every candidate k, which is what auto-k has always done; `Some(m)` scores
/// only that mode, so `--static` narrows the search instead of being ignored.
pub fn archive_mode(
    container: &Container,
    fast_start: bool,
    footer: bool,
    forced_mode: Option<u8>,
) -> (Vec<u8>, Option<Priors>, usize) {
    if let Err(e) = validate(container) {
        panic!("invalid Container: {e}");
    }
    let raw = encode_core(container, false, None, fast_start, footer);
    let k8 = encode_core(container, true, None, fast_start, footer);
    let k8_len = k8.len();
    // The floor is the best no-table encode. Starting from the k=8 file alone
    // would let a prior table win even when it is larger than the raw file.
    let (mut best, mut best_p) = if raw.len() <= k8_len {
        (raw, None)
    } else {
        (k8, None)
    };
    // Candidate cost is the payload plus the *cheaper* of the two storage forms
    // for its table: the search must see a deflated 1 MiB table at its real
    // price, or k=20 loses to k=18 on the table alone.
    let mut best_total = best.len();
    let mut pick: Option<(u8, u8, bool)> = None;
    // Kept so a winner that stays raw does not have to be encoded a second time.
    let mut best_candidate: Option<(Vec<u8>, Priors)> = None;
    for &k in auto_k_candidates(container.sb.sample_rate_hz) {
        let chunks: Vec<&[u8]> = container
            .frames
            .iter()
            .flat_map(|f| f.payload.iter().map(|p| p.as_slice()))
            .collect();
        let table = train_table(&chunks, k as u32, container.sb.bit_order == 0);
        let defl_len = 4 + crate::codec::pack_priors_table(&table, k as u32).len();
        let raw_len = 4 + table.len();
        for mode in [0u8, 1u8] {
            if forced_mode.map(|f| f != mode).unwrap_or(false) {
                continue;
            }
            let p = Priors {
                k,
                mode,
                table: table.clone(),
                deflated: false,
            };
            let bytes = encode_core(container, true, Some(&p), fast_start, footer);
            let payload_part = bytes.len() - raw_len;
            // Deflating costs an extra pass over the file (the winner has to be
            // re-encoded with the compressed table). On a long DSD64 track the
            // table is a fraction of a percent, so require the saving to be at
            // least 0.1% of the file before taking it; on a short high-rate
            // master it is a percent and this is a pure win.
            let use_defl = defl_len < raw_len && (raw_len - defl_len) * 1000 >= bytes.len();
            let total = payload_part + if use_defl { defl_len } else { raw_len };
            if total < best_total {
                best_total = total;
                pick = Some((k, mode, use_defl));
                best_candidate = Some((bytes, p));
            }
        }
    }
    // Encode the winner once more in its chosen storage form: the table bytes
    // and the container minor version are the only things that differ.
    if let Some((k, mode, deflated)) = pick {
        if deflated {
            let chunks: Vec<&[u8]> = container
                .frames
                .iter()
                .flat_map(|f| f.payload.iter().map(|p| p.as_slice()))
                .collect();
            let table = train_table(&chunks, k as u32, container.sb.bit_order == 0);
            let p = Priors {
                k,
                mode,
                table,
                deflated: true,
            };
            best = encode_core(container, true, Some(&p), fast_start, footer);
            best_p = Some(p);
        } else if let Some((bytes, p)) = best_candidate {
            best = bytes;
            best_p = Some(p);
        }
    }
    (best, best_p, k8_len)
}

/// Frames encoded per parallel batch. Big enough to amortise thread start-up,
/// small enough that a batch of DSD1024 payloads stays bounded (64 frames x
/// 11.6 KiB x 2 channels ~ 1.5 MiB).
const STREAM_BATCH: usize = 64;

fn score_batch(
    batch: &[Vec<Vec<u8>>],
    tables: &[(u8, Vec<u8>)],
    forced_mode: Option<u8>,
    wide: bool,
    ch: usize,
    _jobs: usize,
    lsb: bool,
) -> (u64, u64, Vec<u64>) {
    let mut raw_body = 0u64;
    let mut k8_body = 0u64;
    for payload in batch {
        for c in 0..ch {
            raw_body += payload[c].len() as u64;
            let walk = crate::codec::reorder_bits(&payload[c], lsb);
            k8_body += crate::codec::pack_payload_w(&walk, wide).len() as u64;
        }
    }
    let mut cand_body = vec![0u64; tables.len() * 2];
    let mut scratch = Vec::new();
    for payload in batch {
        let walk: Vec<Vec<u8>> = (0..ch)
            .map(|c| crate::codec::reorder_bits(&payload[c], lsb))
            .collect();
        for (ti, (k, table)) in tables.iter().enumerate() {
            for m in 0..2u8 {
                if forced_mode.map(|f| f != m).unwrap_or(false) {
                    continue;
                }
                for c in 0..ch {
                    let n = if m == 1 {
                        crate::codec::pack_payload_priors_adapt_w_scratch(
                            &walk[c],
                            *k as u32,
                            table,
                            wide,
                            &mut scratch,
                        )
                        .len()
                    } else {
                        crate::codec::pack_payload_priors_static_w(&walk[c], *k as u32, table, wide)
                            .len()
                    };
                    cand_body[ti * 2 + m as usize] += n as u64;
                }
            }
        }
    }
    (raw_body, k8_body, cand_body)
}

/// The hasher runs inline on the writer thread in the public core.
enum HashSink<'a> {
    Inline(&'a mut crate::canonical::AudioHasher),
}

impl HashSink<'_> {
    fn push_frame(&mut self, payload: &[Vec<u8>]) {
        match self {
            HashSink::Inline(h) => h.push_frame(payload),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_frame_batch(
    batch: &mut Vec<Frame>,
    sb: &Superblock,
    priors: Option<&Priors>,
    compress: bool,
    wide: bool,
    _jobs: usize,
    verify: bool,
    out: &mut std::io::BufWriter<std::fs::File>,
    offsets: &mut Vec<u64>,
    pos: &mut u64,
    hash_sink: Option<HashSink<'_>>,
    config: &EncodeConfig,
) -> Result<(), String> {
    use std::io::Write;
    let ch = sb.channels as usize;
    let lsb = sb.bit_order == 0;
    let timing = phase::on();
    let check =
        |bytes: &[u8], f: &Frame, scratch: &mut Frame, hcrc: &mut Vec<u8>| -> Result<(), String> {
            let tv = if phase::on() {
                Some(std::time::Instant::now())
            } else {
                None
            };
            let r = crate::frame::decode_frame_image_into(bytes, sb, priors, hcrc, scratch);
            if let Some(t0) = tv {
                phase::since(phase::VERIFY, t0);
            }
            r.map_err(|e| format!("frame {}: written image does not decode: {}", f.index, e))?;
            if scratch.index != f.index || scratch.payload != f.payload {
                return Err(format!("frame {} does not round-trip", f.index));
            }
            Ok(())
        };
    let mut scratch = Frame {
        index: 0,
        entry_disparity: vec![0; ch],
        payload: vec![Vec::new(); ch],
    };
    let mut hcrc = Vec::new();
    let mut fscratch = FrameScratch::new();
    let mut fbody = Vec::new();
    for f in batch.iter() {
        let et = if timing {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let bytes = frame_bytes_with(
            sb,
            f,
            priors,
            compress,
            wide,
            lsb,
            config,
            &mut fscratch,
            &mut fbody,
        );
        if verify {
            check(&bytes, f, &mut scratch, &mut hcrc)?;
        }
        if let Some(t0) = et {
            phase::since(phase::ENCODE, t0);
        }
        let wt = if timing {
            Some(std::time::Instant::now())
        } else {
            None
        };
        offsets.push(*pos);
        out.write_all(&bytes).map_err(|e| e.to_string())?;
        *pos += bytes.len() as u64;
        if let Some(t0) = wt {
            phase::since(phase::WRITE, t0);
        }
    }
    if let Some(mut sink) = hash_sink {
        let td = if phase::on() {
            Some(std::time::Instant::now())
        } else {
            None
        };
        for f in batch.drain(..) {
            sink.push_frame(&f.payload);
        }
        if let Some(t0) = td {
            phase::since(phase::DRAIN, t0);
        }
    } else {
        batch.clear();
    }
    Ok(())
}

// ---------------------------------------------------------------- phase timing
/// Internal phase accounting for the streaming writer. It is compiled in but
/// disabled; there is no process-global switch in the public API.
pub mod phase {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    pub const FILL: usize = 0;
    pub const HASH: usize = 1;
    pub const ENCODE: usize = 2;
    pub const WRITE: usize = 3;
    pub const POST: usize = 4;
    pub const FIT: usize = 5;
    pub const K8: usize = 6;
    pub const FIRPACK: usize = 7;
    pub const VERIFY: usize = 8;
    pub const DRAIN: usize = 9;
    pub const FIT_LPC: usize = 10;
    pub const FIT_PRED: usize = 11;
    pub const FIT_COUNT: usize = 12;
    pub const N: usize = 13;
    /// Sub-phases: reported, but already inside FILL/ENCODE, so excluded from
    /// the accounted total to keep the rows additive.
    const SUBSET: [usize; 8] = [HASH, FIT, K8, FIRPACK, VERIFY, FIT_LPC, FIT_PRED, FIT_COUNT];
    const NAMES: [&str; N] = [
        "fill (read+hash+disp)",
        "  of which hasher",
        "encode+verify",
        "write",
        "post (index/sb/chunk)",
        "  of which fit",
        "  of which k8 pack",
        "  of which fir pack",
        "  of which verify decode",
        "hash handoff",
        "  of which fit lpc",
        "  of which fit predict",
        "  of which fit count",
    ];

    /// Frame-tag wins (raw / k8 / fir), printed with the phase dump.
    static WINS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
    pub fn win(i: usize) {
        if on() {
            WINS[i].fetch_add(1, Ordering::Relaxed);
        }
    }

    static NS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

    /// Phase accounting is an internal profiling facility, not a public knob.
    pub fn on() -> bool {
        false
    }

    pub fn add(i: usize, d: Duration) {
        if on() {
            NS[i].fetch_add(d.as_nanos() as u64, Ordering::Relaxed);
        }
    }

    pub fn since(i: usize, t: Instant) {
        if on() {
            add(i, t.elapsed());
        }
    }

    pub fn dump(total: Duration) {
        if !on() {
            return;
        }
        let sum: u64 = (0..N)
            .filter(|&i| !SUBSET.contains(&i))
            .map(|i| NS[i].load(Ordering::Relaxed))
            .sum();
        let wall = total.as_nanos() as u64;
        eprintln!("phase timing (ms, wall {}):", wall as f64 / 1e6);
        for i in 0..N {
            let ns = NS[i].load(Ordering::Relaxed);
            eprintln!(
                "  {:<24} {:>10.1}  {:>5.1}%",
                NAMES[i],
                ns as f64 / 1e6,
                100.0 * ns as f64 / wall.max(1) as f64
            );
        }
        let misc = wall.saturating_sub(sum);
        eprintln!(
            "  {:<24} {:>10.1}  {:>5.1}%",
            "unaccounted",
            misc as f64 / 1e6,
            100.0 * misc as f64 / wall.max(1) as f64
        );
        eprintln!(
            "  frame tags: raw {}, k8 {}, fir {}",
            WINS[0].load(Ordering::Relaxed),
            WINS[1].load(Ordering::Relaxed),
            WINS[2].load(Ordering::Relaxed)
        );
    }
}

/// One-pass streaming FIR v2: read a bounded batch, encode it in parallel,
/// write it in order. No table pass and no PRIO block, so memory is the batch
/// plus one frame per worker rather than 4.5x the payload.
pub fn archive_streaming_fir(
    dsf_path: &str,
    out_path: &str,
    jobs: usize,
    verify: bool,
    frame_bytes: usize,
    with_hash: bool,
) -> Result<StreamReport, String> {
    archive_streaming_fir_config(
        dsf_path,
        out_path,
        jobs,
        verify,
        frame_bytes,
        with_hash,
        &EncodeConfig::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn archive_streaming_fir_config(
    dsf_path: &str,
    out_path: &str,
    jobs: usize,
    verify: bool,
    frame_bytes: usize,
    with_hash: bool,
    config: &EncodeConfig,
) -> Result<StreamReport, String> {
    if frame_bytes == 0 || !frame_bytes.is_multiple_of(4096) || frame_bytes > 65_536 {
        return Err(format!(
            "frame size {frame_bytes} is not a multiple of 4096 in 4096..=65536"
        ));
    }
    let t_start = std::time::Instant::now();
    use std::io::{Seek, SeekFrom, Write};

    let mut src = crate::dsf::DsfStream::open(dsf_path)?;
    let ch = src.channels;
    let rate = src.rate;
    let pb = frame_bytes;
    let wide = pb > 0xFFFF;
    let default_layout = crate::dsf::default_channel_type(ch).unwrap_or(0) as u8;
    let channel_layout = if crate::dsf::channel_type_matches(src.channel_type, ch)
        && src.channel_type as u8 != default_layout
    {
        src.channel_type as u8
    } else {
        0
    };

    let f = std::fs::File::create(out_path).map_err(|e| format!("{out_path}: {e}"))?;
    let mut out = std::io::BufWriter::new(f);
    out.write_all(&[0u8; SUPERBLOCK_LEN])
        .map_err(|e| e.to_string())?;
    let mut pos = SUPERBLOCK_LEN as u64;

    let sb_template = Superblock {
        version_major: VERSION_MAJOR,
        version_minor: VERSION_MINOR,
        flags: if wide {
            FLAG_PAYLOAD_CODEC | FLAG_FIR | FLAG_BLOB_LEN32
        } else {
            FLAG_PAYLOAD_CODEC | FLAG_FIR
        },
        sample_rate_hz: rate,
        channels: ch as u8,
        channel_layout,
        bit_order: src.bit_order,
        tier: 0,
        payload_bytes: pb as u32,
        frame_count: 0,
        total_bits_per_channel: 0,
        index_offset: 0,
        context_k: 0,
    };

    let mut offsets: Vec<u64> = Vec::new();
    let mut disp = vec![0i32; ch];
    let mut frames: u64 = 0;
    // Fixed byte budget rather than a fixed frame count: a 64 KiB frame at the
    // old 64-frame batch would hold 8 MB of payload per channel before the
    // encoder touches it.
    // 2 MiB per batch, but never fewer than two frames per worker. The old
    // 256 KiB budget held 8 frames at 16 KiB; `per = div_ceil(8, 6) = 2` then
    // split that into four chunks, so `--jobs 6` ran four threads. Measured:
    // encode 37.15 s against the 35.0 s four threads predict.
    let batch_cap = config.batch_cap.unwrap_or_else(|| {
        (2 * 1024 * 1024 / (pb * ch))
            .clamp(1, STREAM_BATCH)
            .max(jobs.max(1) * 2)
    });
    // Hash on its own thread. The fold is serial over the stream and was 9.1%
    // of the wall clock at --jobs 6, running while five workers idled. The
    // reader hands it a copy (32 KiB per frame, ~45 ms over a 500 MB file).
    // The queue must hold a whole batch: with capacity 8 the drain waited for
    // the hasher once per send and cost 1.2 s on a 187 MB file (7.8% of wall).
    //
    // The public core always hashes inline on the writer thread. Measured on a DSD64 file
    // (119 MB, 6 jobs, three runs each): thread 2.73 s against 3.04 s inline,
    // byte-identical. Inline hashes after the write, so it stalls the next
    // batch's fill instead of overlapping the previous batch's encode.
    let hash_bits = src.bits_per_channel;
    let hash_order = src.bit_order;
    let mut inline_hasher = Some(crate::canonical::AudioHasher::new(
        hash_bits, ch, hash_order,
    ));
    let mut batch: Vec<Frame> = Vec::with_capacity(batch_cap);
    let mut idx = 0u32;
    let phase_on = phase::on();
    let mut fill_t = std::time::Instant::now();
    while let Some(payload) = src.next_frame(pb)? {
        let fr = Frame {
            index: idx,
            entry_disparity: disp.clone(),
            payload,
        };
        for c in 0..ch {
            disp[c] = disp[c].wrapping_add(disparity(&fr.payload[c]));
        }
        idx = idx.wrapping_add(1);
        frames += 1;
        batch.push(fr);
        if batch.len() == batch_cap {
            if phase_on {
                phase::add(phase::FILL, fill_t.elapsed());
            }
            let sink = inline_hasher.as_mut().map(HashSink::Inline);
            write_frame_batch(
                &mut batch,
                &sb_template,
                None,
                true,
                wide,
                jobs,
                verify,
                &mut out,
                &mut offsets,
                &mut pos,
                sink,
                config,
            )?;
            if phase_on {
                fill_t = std::time::Instant::now();
            }
        }
    }
    if phase_on {
        phase::add(phase::FILL, fill_t.elapsed());
    }
    if !batch.is_empty() {
        let sink = inline_hasher.as_mut().map(HashSink::Inline);
        write_frame_batch(
            &mut batch,
            &sb_template,
            None,
            true,
            wide,
            jobs,
            verify,
            &mut out,
            &mut offsets,
            &mut pos,
            sink,
            config,
        )?;
    }
    if frames == 0 {
        return Err("DSF file holds no frames".into());
    }

    let post_t = std::time::Instant::now();
    let index_offset = pos;
    for o in &offsets {
        out.write_all(&o.to_le_bytes()).map_err(|e| e.to_string())?;
        pos += 8;
    }

    let total_bits = src.bits_per_channel;
    let mut sb = vec![0u8; SUPERBLOCK_LEN];
    sb[0..4].copy_from_slice(MAGIC);
    sb[4..6].copy_from_slice(&VERSION_MAJOR.to_le_bytes());
    sb[6..8].copy_from_slice(&VERSION_MINOR.to_le_bytes());
    let fir_flags = if wide {
        FLAG_PAYLOAD_CODEC | FLAG_FIR | FLAG_BLOB_LEN32
    } else {
        FLAG_PAYLOAD_CODEC | FLAG_FIR
    };
    sb[8..12].copy_from_slice(&fir_flags.to_le_bytes());
    sb[12..16].copy_from_slice(&rate.to_le_bytes());
    sb[16] = ch as u8;
    sb[17] = src.bit_order;
    sb[18] = 0;
    sb[19] = channel_layout;
    sb[20..24].copy_from_slice(&(pb as u32).to_le_bytes());
    sb[24..32].copy_from_slice(&frames.to_le_bytes());
    sb[32..40].copy_from_slice(&total_bits.to_le_bytes());
    sb[40..48].copy_from_slice(&index_offset.to_le_bytes());
    let sbc = superblock_crc(&sb);
    sb[48..52].copy_from_slice(&sbc.to_le_bytes());

    out.flush().map_err(|e| e.to_string())?;
    let mut fh = out.into_inner().map_err(|e| e.to_string())?;
    fh.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    fh.write_all(&sb).map_err(|e| e.to_string())?;
    fh.flush().map_err(|e| e.to_string())?;

    let digest = inline_hasher
        .take()
        .ok_or_else(|| "no hasher configured".to_string())?
        .finish();
    if with_hash {
        attach_chunk_file(
            out_path,
            *crate::canonical::HASH_FOURCC,
            &crate::canonical::chunk_body(&digest),
        )?;
    }
    phase::since(phase::POST, post_t);
    phase::dump(t_start.elapsed());
    let bytes = std::fs::metadata(out_path).map(|m| m.len()).unwrap_or(pos);

    Ok(StreamReport {
        frames,
        bytes,
        k: 0,
        mode: 0,
        deflated: false,
        baseline: false,
        passes: 1,
        verified: verify,
    })
}

/// What a streaming encode did, for the CLI to print and tests to assert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamReport {
    pub frames: u64,
    pub bytes: u64,
    pub k: u8,
    pub mode: u8,
    pub deflated: bool,
    /// True when no table won and the file is the k=8 or raw baseline.
    pub baseline: bool,
    /// Passes over the source: 3 for the auto-k search (counts, score, write),
    /// 2 when k is pinned (counts, write). A pinned k still scores, because the
    /// min(raw, k=8) cap needs the k=8 size.
    pub passes: u8,
    /// True when every written frame was decoded back and compared as it was
    /// written. Costs one frame of memory, not one file.
    pub verified: bool,
}

/// Live encoder: the same FIR framing as `archive_streaming_fir`,
/// but fed one frame at a time from a ring buffer instead of a DSF file.
///
/// The caller supplies payloads in the container's `bit_order` (0 = DSF's
/// LSB-first byte order) and pads the final frame; `finish` hashes only the
/// true bits, writes the index and superblock, then attaches `HASH` and any
/// caller chunks (a private patch chunk). Everything here runs on the writer thread.
pub struct FirWriter {
    path: String,
    out: std::io::BufWriter<std::fs::File>,
    sb: Superblock,
    pb: usize,
    wide: bool,
    offsets: Vec<u64>,
    pos: u64,
    frames: u64,
    disp: Vec<i32>,
    hasher: crate::canonical::AudioHasher,
    bytes_per_ch: u64,
    config: EncodeConfig,
    layout: u8,
}

impl FirWriter {
    pub fn create(
        path: &str,
        rate: u32,
        channels: usize,
        bit_order: u8,
        frame_bytes: usize,
    ) -> Result<Self, String> {
        use std::io::Write;
        if channels == 0 || channels > 8 {
            return Err(format!("channels {channels} is outside 1..=8"));
        }
        if frame_bytes == 0 || !frame_bytes.is_multiple_of(4096) || frame_bytes > 65536 {
            return Err(format!(
                "frame size {frame_bytes} is not a multiple of 4096 in 4096..=65536"
            ));
        }
        let f = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
        let mut out = std::io::BufWriter::new(f);
        out.write_all(&[0u8; SUPERBLOCK_LEN])
            .map_err(|e| e.to_string())?;
        let sb = Superblock {
            version_major: VERSION_MAJOR,
            version_minor: VERSION_MINOR,
            flags: if frame_bytes.saturating_add(FIR_CHANNEL_PREFIX) > u16::MAX as usize {
                FLAG_PAYLOAD_CODEC | FLAG_FIR | FLAG_BLOB_LEN32
            } else {
                FLAG_PAYLOAD_CODEC | FLAG_FIR
            },
            sample_rate_hz: rate,
            channels: channels as u8,
            channel_layout: 0,
            bit_order,
            tier: 0,
            payload_bytes: frame_bytes as u32,
            frame_count: 0,
            total_bits_per_channel: 0,
            index_offset: 0,
            context_k: 0,
        };
        Ok(FirWriter {
            path: path.to_string(),
            out,
            sb,
            pb: frame_bytes,
            wide: frame_bytes.saturating_add(FIR_CHANNEL_PREFIX) > u16::MAX as usize,
            offsets: Vec::new(),
            pos: SUPERBLOCK_LEN as u64,
            frames: 0,
            disp: vec![0; channels],
            hasher: crate::canonical::AudioHasher::new(u64::MAX, channels, bit_order),
            bytes_per_ch: 0,
            config: EncodeConfig::default(),
            layout: 0,
        })
    }

    /// Record the source speaker layout in the superblock. Without this a DSDIFF
    /// multichannel source lost its layout on the way into the container.
    pub fn with_layout(mut self, layout: u8) -> Self {
        self.layout = layout;
        self
    }

    /// Apply explicit encoder tuning before pushing frames.
    pub fn with_config(mut self, config: EncodeConfig) -> Self {
        self.config = config;
        self
    }

    /// One complete frame: exactly `payload_bytes` per channel.
    pub fn push_frame(&mut self, payload: &[Vec<u8>]) -> Result<(), String> {
        let ch = self.sb.channels as usize;
        if payload.len() != ch || payload.iter().any(|p| p.len() != self.pb) {
            return Err(format!(
                "frame payload must be {ch} channels x {} bytes",
                self.pb
            ));
        }
        if self.frames >= u32::MAX as u64 {
            return Err("frame count overflow".into());
        }
        self.hasher.push_frame(payload);
        let fr = Frame {
            index: self.frames as u32,
            entry_disparity: self.disp.clone(),
            payload: payload.to_vec(),
        };
        for c in 0..ch {
            self.disp[c] = self.disp[c].wrapping_add(disparity(&fr.payload[c]));
        }
        let mut batch = vec![fr];
        write_frame_batch(
            &mut batch,
            &self.sb,
            None,
            true,
            self.wide,
            1,
            false,
            &mut self.out,
            &mut self.offsets,
            &mut self.pos,
            None,
            &self.config,
        )?;
        self.frames += 1;
        self.bytes_per_ch += self.pb as u64;
        Ok(())
    }

    /// Close the file. `last` is the padded final frame plus the true bits per
    /// channel before padding; without it the stream ended on a frame boundary.
    pub fn finish(
        mut self,
        last: Option<(&[Vec<u8>], u64)>,
        chunks: &[([u8; 4], &[u8])],
    ) -> Result<StreamReport, String> {
        use std::io::{Seek, SeekFrom, Write};
        let ch = self.sb.channels as usize;
        let mut total_bits = self.bytes_per_ch * 8;
        if let Some((payload, bits)) = last {
            if payload.len() != ch || payload.iter().any(|p| p.len() != self.pb) {
                return Err(format!(
                    "tail payload must be {ch} channels x {} bytes",
                    self.pb
                ));
            }
            if bits == 0 || bits > (self.pb as u64) * 8 {
                return Err(format!(
                    "tail bit count {bits} is outside 1..={}",
                    self.pb * 8
                ));
            }
            if self.frames >= u32::MAX as u64 {
                return Err("frame count overflow".into());
            }
            self.hasher.push_last_frame(payload, bits);
            let fr = Frame {
                index: self.frames as u32,
                entry_disparity: self.disp.clone(),
                payload: payload.to_vec(),
            };
            let mut batch = vec![fr];
            write_frame_batch(
                &mut batch,
                &self.sb,
                None,
                true,
                self.wide,
                1,
                false,
                &mut self.out,
                &mut self.offsets,
                &mut self.pos,
                None,
                &self.config,
            )?;
            self.frames += 1;
            total_bits = self.bytes_per_ch * 8 + bits;
        }
        if self.frames == 0 {
            return Err("the recording is empty".into());
        }

        let index_offset = self.pos;
        for o in &self.offsets {
            self.out
                .write_all(&o.to_le_bytes())
                .map_err(|e| e.to_string())?;
            self.pos += 8;
        }
        let mut sb = vec![0u8; SUPERBLOCK_LEN];
        sb[0..4].copy_from_slice(MAGIC);
        sb[4..6].copy_from_slice(&VERSION_MAJOR.to_le_bytes());
        sb[6..8].copy_from_slice(&VERSION_MINOR.to_le_bytes());
        let fir_flags = if self.wide {
            FLAG_PAYLOAD_CODEC | FLAG_FIR | FLAG_BLOB_LEN32
        } else {
            FLAG_PAYLOAD_CODEC | FLAG_FIR
        };
        sb[8..12].copy_from_slice(&fir_flags.to_le_bytes());
        sb[12..16].copy_from_slice(&self.sb.sample_rate_hz.to_le_bytes());
        sb[16] = ch as u8;
        sb[17] = self.sb.bit_order;
        sb[18] = 0;
        sb[19] = self.layout;
        sb[20..24].copy_from_slice(&(self.pb as u32).to_le_bytes());
        sb[24..32].copy_from_slice(&self.frames.to_le_bytes());
        sb[32..40].copy_from_slice(&total_bits.to_le_bytes());
        sb[40..48].copy_from_slice(&index_offset.to_le_bytes());
        let crc = superblock_crc(&sb);
        sb[48..52].copy_from_slice(&crc.to_le_bytes());

        self.out.flush().map_err(|e| e.to_string())?;
        let mut fh = self.out.into_inner().map_err(|e| e.to_string())?;
        fh.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        fh.write_all(&sb).map_err(|e| e.to_string())?;
        fh.flush().map_err(|e| e.to_string())?;

        let digest = self.hasher.finish();
        attach_chunk_file(
            &self.path,
            *crate::canonical::HASH_FOURCC,
            &crate::canonical::chunk_body(&digest),
        )?;
        for (fourcc, body) in chunks {
            if !body.is_empty() {
                attach_chunk_file(&self.path, *fourcc, body)?;
            }
        }
        let bytes = std::fs::metadata(&self.path)
            .map(|m| m.len())
            .unwrap_or(self.pos);
        Ok(StreamReport {
            frames: self.frames,
            bytes,
            k: 0,
            mode: 0,
            deflated: false,
            baseline: false,
            passes: 1,
            verified: false,
        })
    }
}

/// Streaming writer for the uncompressed (LDSA-RAW) profile.
///
/// Writes the same superblock and frame layout as the in-memory encoder with
/// compression off: `PAYLOAD_CODEC` clear, no index, no `HASH` chunk. Memory
/// stays bounded to one frame plus the source reader's block buffer.
pub struct RawWriter {
    path: String,
    out: std::io::BufWriter<std::fs::File>,
    sb: Superblock,
    pb: usize,
    wide: bool,
    offsets: Vec<u64>,
    pos: u64,
    frames: u64,
    disp: Vec<i32>,
    bytes_per_ch: u64,
}

impl RawWriter {
    pub fn create(
        path: &str,
        rate: u32,
        channels: usize,
        channel_layout: u8,
        bit_order: u8,
        frame_bytes: usize,
    ) -> Result<Self, String> {
        use std::io::Write;
        if channels == 0 || channels > 8 {
            return Err(format!("channels {channels} is outside 1..=8"));
        }
        if frame_bytes == 0 || !frame_bytes.is_multiple_of(4096) || frame_bytes > 65536 {
            return Err(format!(
                "frame size {frame_bytes} is not a multiple of 4096 in 4096..=65536"
            ));
        }
        let f = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
        let mut out = std::io::BufWriter::new(f);
        out.write_all(&[0u8; SUPERBLOCK_LEN])
            .map_err(|e| e.to_string())?;
        let sb = Superblock {
            version_major: VERSION_MAJOR,
            // The writer always stamps the revision it writes. Picking an older
            // revision just because a layout byte is present produced a file
            // whose CRC span disagreed with the rest of this build's output.
            version_minor: VERSION_MINOR,
            flags: 0,
            sample_rate_hz: rate,
            channels: channels as u8,
            channel_layout,
            bit_order,
            tier: 0,
            payload_bytes: frame_bytes as u32,
            frame_count: 0,
            total_bits_per_channel: 0,
            index_offset: 0,
            context_k: 0,
        };
        Ok(RawWriter {
            path: path.to_string(),
            out,
            sb,
            pb: frame_bytes,
            wide: frame_bytes > 0xFFFF,
            offsets: Vec::new(),
            pos: SUPERBLOCK_LEN as u64,
            frames: 0,
            disp: vec![0; channels],
            bytes_per_ch: 0,
        })
    }

    /// One complete frame: exactly `payload_bytes` per channel.
    pub fn push_frame(&mut self, payload: &[Vec<u8>]) -> Result<(), String> {
        let ch = self.sb.channels as usize;
        if payload.len() != ch || payload.iter().any(|p| p.len() != self.pb) {
            return Err(format!(
                "frame payload must be {ch} channels x {} bytes",
                self.pb
            ));
        }
        if self.frames >= u32::MAX as u64 {
            return Err("frame count overflow".into());
        }
        let fr = Frame {
            index: self.frames as u32,
            entry_disparity: self.disp.clone(),
            payload: payload.to_vec(),
        };
        for c in 0..ch {
            self.disp[c] = self.disp[c].wrapping_add(disparity(&fr.payload[c]));
        }
        let mut batch = vec![fr];
        write_frame_batch(
            &mut batch,
            &self.sb,
            None,
            false,
            self.wide,
            1,
            false,
            &mut self.out,
            &mut self.offsets,
            &mut self.pos,
            None,
            &EncodeConfig::default(),
        )?;
        // This writer never emits an index, so retaining the offsets made memory
        // grow with file length. Keep the allocation, drop the entries.
        self.offsets.clear();
        self.frames += 1;
        self.bytes_per_ch += self.pb as u64;
        Ok(())
    }

    /// Close the file. `last` is the padded final frame plus the true bits per
    /// channel before padding; without it the stream ended on a frame boundary.
    /// Returns `(bytes, frames)`.
    pub fn finish(self, last: Option<(&[Vec<u8>], u64)>) -> Result<(u64, u64), String> {
        self.finish_at(last, None, None)
    }

    /// As [`RawWriter::finish`], and attach a canonical `HASH` chunk when a
    /// digest is supplied. `convert` uses this so a raw archive is still
    /// self-describing; the minimal conformance vector stays HASH-free.
    pub fn finish_with_hash(
        self,
        last: Option<(&[Vec<u8>], u64)>,
        expected: Option<&[u8; 32]>,
    ) -> Result<(u64, u64), String> {
        self.finish_at(last, expected, None)
    }

    /// Close the file with an explicit canonical bit count.
    ///
    /// `total_bits` overrides the writer's own accounting. A caller that has
    /// already hashed the source (the streaming DSF/DFF paths) must pass it:
    /// otherwise the header records the padded frame capacity instead of the
    /// true master length, and the `HASH` chunk covers bytes that are not audio.
    pub fn finish_at(
        mut self,
        last: Option<(&[Vec<u8>], u64)>,
        expected: Option<&[u8; 32]>,
        total_override: Option<u64>,
    ) -> Result<(u64, u64), String> {
        use std::io::{Seek, SeekFrom, Write};
        let ch = self.sb.channels as usize;
        let mut total_bits = total_override.unwrap_or(self.bytes_per_ch * 8);
        if let Some((payload, bits)) = last {
            if payload.len() != ch || payload.iter().any(|p| p.len() != self.pb) {
                return Err(format!(
                    "tail payload must be {ch} channels x {} bytes",
                    self.pb
                ));
            }
            if bits == 0 || bits > (self.pb as u64) * 8 {
                return Err(format!(
                    "tail bit count {bits} is outside 1..={}",
                    self.pb * 8
                ));
            }
            if self.frames >= u32::MAX as u64 {
                return Err("frame count overflow".into());
            }
            let fr = Frame {
                index: self.frames as u32,
                entry_disparity: self.disp.clone(),
                payload: payload.to_vec(),
            };
            let mut batch = vec![fr];
            write_frame_batch(
                &mut batch,
                &self.sb,
                None,
                false,
                self.wide,
                1,
                false,
                &mut self.out,
                &mut self.offsets,
                &mut self.pos,
                None,
                &EncodeConfig::default(),
            )?;
            self.frames += 1;
            if total_override.is_none() {
                total_bits = self.bytes_per_ch * 8 + bits;
            }
        }
        if self.frames == 0 {
            return Err("the recording is empty".into());
        }
        let capacity = self.frames * self.pb as u64 * 8;
        if total_bits > capacity {
            return Err(format!(
                "total_bits_per_channel {total_bits} exceeds the {capacity} bits the frames hold"
            ));
        }

        let mut sb = vec![0u8; SUPERBLOCK_LEN];
        sb[0..4].copy_from_slice(MAGIC);
        sb[4..6].copy_from_slice(&VERSION_MAJOR.to_le_bytes());
        sb[6..8].copy_from_slice(&self.sb.version_minor.to_le_bytes());
        sb[8..12].copy_from_slice(&0u32.to_le_bytes());
        sb[12..16].copy_from_slice(&self.sb.sample_rate_hz.to_le_bytes());
        sb[16] = ch as u8;
        sb[17] = self.sb.bit_order;
        sb[18] = 0;
        sb[19] = self.sb.channel_layout;
        sb[20..24].copy_from_slice(&(self.pb as u32).to_le_bytes());
        sb[24..32].copy_from_slice(&self.frames.to_le_bytes());
        sb[32..40].copy_from_slice(&total_bits.to_le_bytes());
        sb[40..48].copy_from_slice(&0u64.to_le_bytes());
        let crc = superblock_crc(&sb);
        sb[48..52].copy_from_slice(&crc.to_le_bytes());

        self.out.flush().map_err(|e| e.to_string())?;
        let mut fh = self.out.into_inner().map_err(|e| e.to_string())?;
        fh.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        fh.write_all(&sb).map_err(|e| e.to_string())?;
        fh.flush().map_err(|e| e.to_string())?;
        if let Some(digest) = expected {
            attach_chunk_file(
                &self.path,
                *crate::canonical::HASH_FOURCC,
                &crate::canonical::chunk_body(digest),
            )?;
        }
        let bytes = std::fs::metadata(&self.path)
            .map(|m| m.len())
            .unwrap_or(self.pos);
        Ok((bytes, self.frames))
    }
}

/// Read one extension chunk from a file on disk without loading the frames.
pub fn read_chunk_file(path: &str, fourcc: [u8; 4]) -> Result<Option<Vec<u8>>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut head = [0u8; SUPERBLOCK_LEN];
    f.read_exact(&mut head)
        .map_err(|e| format!("{path}: {e}"))?;
    let sb = decode_header(&head)?;
    if sb.flags & FLAG_EXTENSIONS == 0 {
        return Ok(None);
    }
    let at = u64::from_le_bytes(head[52..60].try_into().unwrap());
    if at < SUPERBLOCK_LEN as u64 || at > len {
        return Err(format!("extension pointer {at} is outside the file"));
    }
    // Bound the read before allocating: `at` comes from the file and a crafted
    // pointer on a multi-gigabyte sparse file used to pull the whole thing into
    // RAM before `each_chunk` could reject it.
    let footer = sb.flags & FLAG_FOOTER != 0;
    let tail = len.saturating_sub(at);
    let limit = 12u64 + EXT_MAX as u64 + if footer { FOOTER_LEN as u64 } else { 0 };
    if tail > limit {
        return Err(format!(
            "extension block is {tail} bytes; the spec caps it at {limit}"
        ));
    }
    f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    let mut block = Vec::new();
    // `take` also defends against the file growing while it is being read.
    (&mut f)
        .take(limit)
        .read_to_end(&mut block)
        .map_err(|e| e.to_string())?;
    for (fc, body) in each_chunk(&block, footer)? {
        if fc == fourcc {
            return Ok(Some(body.to_vec()));
        }
    }
    Ok(None)
}

/// Encode a DSF file to LDSA without ever holding the file in memory.
///
/// Three streaming passes over the source, never re-reading once per candidate:
///
/// 1. accumulate context counts at the largest candidate k only;
/// 2. encode every frame under every candidate in that one pass, accumulating
///    sizes to pick the winner (the same decision `archive` makes, with the same
///    tie-breaks);
/// 3. write the winner.
///
/// The tables for smaller k come from folding the largest one, which is exact:
/// a k-bit context is the parent of the two (k+1)-bit contexts that extend it.
///
/// Byte-identical to `archive` for the same input; `tests/streaming.rs` asserts
/// that for fixed k, auto k, and a deflated table.
pub fn archive_streaming(dsf_path: &str, out_path: &str) -> Result<StreamReport, String> {
    archive_streaming_jobs(dsf_path, out_path, default_jobs())
}

/// Threads a streaming encode may use. The public core is single-threaded and
/// always returns 1; this is a scalar reference implementation.
pub fn default_jobs() -> usize {
    1
}

pub fn archive_streaming_jobs(
    dsf_path: &str,
    out_path: &str,
    jobs: usize,
) -> Result<StreamReport, String> {
    archive_streaming_opts(dsf_path, out_path, None, None, jobs, false)
}

/// Streaming encode with an optional pinned context order and/or mode, which is
/// what the CLI's `archive --k/--mode` needs: a pinned k skips the scoring pass,
/// a pinned mode only narrows the search.
pub fn archive_streaming_with(
    dsf_path: &str,
    out_path: &str,
    k: Option<u8>,
    mode: Option<u8>,
    jobs: usize,
    verify: bool,
) -> Result<StreamReport, String> {
    archive_streaming_opts(dsf_path, out_path, k, mode, jobs, verify)
}

/// Streaming encode with an explicit context order, for tests and for callers
/// that want to pin the format. `None` runs the same rate-aware search
/// `archive` does.
pub fn archive_streaming_k(
    dsf_path: &str,
    out_path: &str,
    k: u8,
    mode: u8,
) -> Result<StreamReport, String> {
    archive_streaming_k_jobs(dsf_path, out_path, k, mode, default_jobs())
}

pub fn archive_streaming_k_jobs(
    dsf_path: &str,
    out_path: &str,
    k: u8,
    mode: u8,
    jobs: usize,
) -> Result<StreamReport, String> {
    archive_streaming_opts(dsf_path, out_path, Some(k), Some(mode), jobs, false)
}

fn archive_streaming_opts(
    dsf_path: &str,
    out_path: &str,
    forced_k: Option<u8>,
    forced_mode: Option<u8>,
    jobs: usize,
    verify: bool,
) -> Result<StreamReport, String> {
    if let Some(k) = forced_k {
        if !(8..=20).contains(&k) {
            return Err(format!("k={k} is outside the supported 8..=20 range"));
        }
    }
    if let Some(m) = forced_mode {
        if m > 1 {
            return Err(format!("mode={m} is not 0 or 1"));
        }
    }
    use std::io::{Seek, SeekFrom, Write};

    let mut src = crate::dsf::DsfStream::open(dsf_path)?;
    let ch = src.channels;
    let rate = src.rate;
    let pb = 4096usize;
    let wide = pb > 0xFFFF;

    let default_layout = crate::dsf::default_channel_type(ch).unwrap_or(0) as u8;
    let channel_layout = if crate::dsf::channel_type_matches(src.channel_type, ch)
        && src.channel_type as u8 != default_layout
    {
        src.channel_type as u8
    } else {
        0
    };

    // Match in-memory `archive_k` exactly: a pinned k means adapt unless the
    // caller also pinned a mode (mode.unwrap_or(1)). Without this, `--k 18`
    // scores both modes, picks static where static wins, and stops being
    // byte-identical to the in-memory file of the same arguments.
    let forced_mode = match forced_k {
        Some(_) => Some(forced_mode.unwrap_or(1)),
        None => forced_mode,
    };
    let candidates_vec: Vec<u8> = match forced_k {
        Some(k) => vec![k],
        None => auto_k_candidates(rate).to_vec(),
    };
    let candidates: &[u8] = &candidates_vec;
    let k_max = *candidates.iter().max().unwrap();

    // ---- pass 1: counts at k_max only
    let n = 1usize << k_max;
    let (mut c0, mut c1) = (vec![0u64; n], vec![0u64; n]);
    let mut frames: u64 = 0;
    let lsb = src.bit_order == 0;
    while let Some(payload) = src.next_frame(pb)? {
        for p in &payload {
            let walk = crate::codec::reorder_bits(p, lsb);
            crate::codec::count_chunk(&mut c0, &mut c1, &walk, k_max as u32);
        }
        frames += 1;
    }
    if frames == 0 {
        return Err("DSF file holds no frames".into());
    }
    let total_bits = src.bits_per_channel;
    // ---- tables for every candidate, folding down from k_max
    let mut tables: Vec<(u8, Vec<u8>)> = Vec::new();
    let (mut c0k, mut c1k) = (c0, c1);
    for k in (8..=k_max).rev() {
        if candidates.contains(&k) {
            tables.push((k, crate::codec::priors_from_counts(&c0k, &c1k)));
        }
        if k > 8 {
            crate::codec::fold_counts_in_place(&mut c0k);
            crate::codec::fold_counts_in_place(&mut c1k);
        }
    }
    drop((c0k, c1k));

    // ---- pass 2: score every candidate in one pass
    let hl = header_len(ch);
    let table_len = |t: &[u8]| 4 + t.len();
    let mut best: Option<(u8, u8, bool, u64)> = None; // k, mode, deflated, size
    let mut raw_body: u64 = 0;
    let mut k8_body: u64 = 0;
    {
        // Even a pinned k runs this pass. A fixed-k file still has to beat
        // min(raw, k=8), and the k=8 size can only be known by coding it: when
        // the pass was skipped, `--k 18` wrote 295,133 bytes on a fixture where
        // the in-memory encoder wrote 350,980 (the candidate lost to the
        // baseline and it refused the table). That broke byte-identity and the
        // zero-expansion cap, so the pass stays and the shortcut is gone.
        let mut src2 = crate::dsf::DsfStream::open(dsf_path)?;
        let mut cand_body: Vec<u64> = vec![0; tables.len() * 2];
        let mut batch: Vec<Vec<Vec<u8>>> = Vec::with_capacity(STREAM_BATCH);
        while let Some(payload) = src2.next_frame(pb)? {
            batch.push(payload);
            if batch.len() == STREAM_BATCH {
                let (r, k, c) = score_batch(&batch, &tables, forced_mode, wide, ch, jobs, lsb);
                raw_body += r;
                k8_body += k;
                for (a, b) in cand_body.iter_mut().zip(c) {
                    *a += b;
                }
                batch.clear();
            }
        }
        if !batch.is_empty() {
            let (r, k, c) = score_batch(&batch, &tables, forced_mode, wide, ch, jobs, lsb);
            raw_body += r;
            k8_body += k;
            for (a, b) in cand_body.iter_mut().zip(c) {
                *a += b;
            }
        }
        let frame_overhead = frames * hl as u64;
        let index = frames * 8;
        // The raw baseline is an uncompressed container: no index, no blobs.
        // The k=8 baseline is compressed, so it pays the index. Comparing them
        // against candidates with the wrong framing would pick the wrong file.
        let base_raw = SUPERBLOCK_LEN as u64 + raw_body + frame_overhead;
        let base_k8 = SUPERBLOCK_LEN as u64 + k8_body + frame_overhead + index;
        let base_total = base_raw.min(base_k8);
        for (ti, (k, table)) in tables.iter().enumerate() {
            let raw_len = table_len(table) as u64;
            let defl_len = 4 + crate::codec::pack_priors_table(table, *k as u32).len() as u64;
            for m in 0..2u8 {
                if forced_mode.map(|f| f != m).unwrap_or(false) {
                    continue;
                }
                let body = cand_body[ti * 2 + m as usize];
                // A pinned k matches in-memory `archive_k`, which never prices or
                // writes a deflated table; only the auto search does.
                let payload_part = SUPERBLOCK_LEN as u64 + body + frame_overhead + index;
                let use_defl = forced_k.is_none()
                    && defl_len < raw_len
                    && (raw_len - defl_len) * 1000 >= payload_part + raw_len + 24;
                let total = payload_part + if use_defl { defl_len } else { raw_len } + 24;
                if base_total > total && best.map(|b| total < b.3).unwrap_or(true) {
                    best = Some((*k, m, use_defl, total));
                }
            }
        }
        // A candidate only wins if it beats the baseline, exactly as `archive`.
        if let Some(b) = best {
            if b.3 >= base_total {
                best = None;
            }
        }
    }

    // ---- pass 3: write
    let (k_used, mode_used, deflated) = match best {
        Some((k, m, d, _)) => (k, m, d),
        None => (0u8, 0u8, false),
    };
    let chosen: Option<Priors> = best.map(|(k, m, d, _)| Priors {
        k,
        mode: m,
        table: tables
            .iter()
            .find(|(tk, _)| *tk == k)
            .map(|(_, t)| t.clone())
            .expect("chosen table"),
        deflated: d,
    });
    let compress = chosen.is_some() || k8_body + (frames * 8) < raw_body;

    // Public wire revision 1: every feature below is part of the baseline.
    let mut minor = VERSION_MINOR;
    if chosen.as_ref().map(|p| p.deflated).unwrap_or(false) {
        minor = minor.max(TABLE_DEFLATE_MIN_MINOR);
    }
    if compress && src.bit_order == 0 {
        // Only coded frames depend on bit order; a verbatim frame is stored as
        // its source bytes; the current reader honours the field for coded frames.
        minor = minor.max(BIT_ORDER_MIN_MINOR);
    }
    let ctx_k = if chosen.is_some() { k_used } else { 0 };
    if ctx_k != 0 {
        minor = minor.max(CONTEXT_K_MIN_MINOR);
    }
    let mut flags = 0u32;
    if compress {
        flags |= FLAG_PAYLOAD_CODEC;
    }
    if wide && compress {
        flags |= FLAG_BLOB_LEN32;
    }
    if chosen.is_some() {
        flags |= FLAG_EXTENSIONS | FLAG_PRIORS;
    }

    let mut out = std::io::BufWriter::new(
        std::fs::File::create(out_path).map_err(|e| format!("{out_path}: {e}"))?,
    );
    out.write_all(&[0u8; SUPERBLOCK_LEN])
        .map_err(|e| e.to_string())?;

    let mut writer = crate::dsf::DsfStream::open(dsf_path)?;
    let mut offsets: Vec<u64> = Vec::with_capacity(frames as usize);
    let mut disp = vec![0i32; ch];
    let mut pos = SUPERBLOCK_LEN as u64;
    let mut idx = 0u32;
    let sb_template = Superblock {
        version_major: VERSION_MAJOR,
        version_minor: minor,
        flags,
        sample_rate_hz: rate,
        channels: ch as u8,
        channel_layout,
        bit_order: writer.bit_order,
        tier: 0,
        payload_bytes: pb as u32,
        frame_count: frames,
        total_bits_per_channel: total_bits,
        index_offset: 0,
        context_k: ctx_k,
    };
    let jobs = jobs.max(1);
    let mut batch: Vec<Frame> = Vec::with_capacity(STREAM_BATCH);
    while let Some(payload) = writer.next_frame(pb)? {
        let f = Frame {
            index: idx,
            entry_disparity: disp.clone(),
            payload,
        };
        for c in 0..ch {
            disp[c] = disp[c].wrapping_add(disparity(&f.payload[c]));
        }
        idx = idx.wrapping_add(1);
        batch.push(f);
        if batch.len() == STREAM_BATCH {
            write_frame_batch(
                &mut batch,
                &sb_template,
                chosen.as_ref(),
                compress,
                wide,
                jobs,
                verify,
                &mut out,
                &mut offsets,
                &mut pos,
                None,
                &EncodeConfig::default(),
            )?;
        }
    }
    if !batch.is_empty() {
        write_frame_batch(
            &mut batch,
            &sb_template,
            chosen.as_ref(),
            compress,
            wide,
            jobs,
            verify,
            &mut out,
            &mut offsets,
            &mut pos,
            None,
            &EncodeConfig::default(),
        )?;
    }

    let index_offset = if compress { pos } else { 0 };
    if compress {
        for o in &offsets {
            out.write_all(&o.to_le_bytes()).map_err(|e| e.to_string())?;
            pos += 8;
        }
    }
    let mut ext_start = 0u64;
    if let Some(p) = &chosen {
        ext_start = pos;
        let block = extension_block(p);
        out.write_all(&block).map_err(|e| e.to_string())?;
        pos += block.len() as u64;
    }

    // ---- superblock, now that every offset is known
    let mut sb = vec![0u8; SUPERBLOCK_LEN];
    sb[0..4].copy_from_slice(MAGIC);
    sb[4..6].copy_from_slice(&VERSION_MAJOR.to_le_bytes());
    sb[6..8].copy_from_slice(&minor.to_le_bytes());
    sb[8..12].copy_from_slice(&flags.to_le_bytes());
    sb[12..16].copy_from_slice(&rate.to_le_bytes());
    sb[16] = ch as u8;
    sb[17] = writer.bit_order;
    sb[18] = 0;
    sb[19] = channel_layout;
    sb[20..24].copy_from_slice(&(pb as u32).to_le_bytes());
    sb[24..32].copy_from_slice(&frames.to_le_bytes());
    sb[32..40].copy_from_slice(&total_bits.to_le_bytes());
    sb[40..48].copy_from_slice(&index_offset.to_le_bytes());
    sb[52..60].copy_from_slice(&ext_start.to_le_bytes());
    sb[63] = ctx_k;
    let sbc = superblock_crc(&sb);
    sb[48..52].copy_from_slice(&sbc.to_le_bytes());

    out.flush().map_err(|e| e.to_string())?;
    let mut f = out.into_inner().map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    f.write_all(&sb).map_err(|e| e.to_string())?;
    f.flush().map_err(|e| e.to_string())?;

    Ok(StreamReport {
        frames,
        bytes: pos,
        k: k_used,
        mode: mode_used,
        deflated,
        baseline: chosen.is_none(),
        passes: 3,
        verified: verify,
    })
}

/// Encode with explicit priors, bypassing the candidate search and the
/// baseline comparison. For tests and for tools that need a specific table.
///
/// Panics if `container` fails [`validate`], for the same reason
/// [`encode_fir_with_config`] does.
pub fn encode_with_priors(container: &Container, priors: &Priors) -> Vec<u8> {
    if let Err(e) = validate(container) {
        panic!("invalid Container: {e}");
    }
    encode_core(container, true, Some(priors), false, false)
}

/// Encode with an explicit k/mode, but honor the container-level 0% expansion
/// cap: the table is charged against the smaller of the raw and k=8 files. If
/// it does not pay for itself, the table is dropped and the baseline returned.
pub fn archive_k(
    container: &Container,
    k: u8,
    mode: u8,
    fast_start: bool,
    footer: bool,
) -> (Vec<u8>, Option<Priors>) {
    if let Err(e) = validate(container) {
        panic!("invalid Container: {e}");
    }
    assert!((8..=20).contains(&k), "k {k} outside 8..=20");
    assert!(mode <= 1, "prior mode must be 0 or 1");
    let raw = encode_core(container, false, None, fast_start, footer);
    let k8 = encode_core(container, true, None, fast_start, footer);
    let base = if raw.len() <= k8.len() { raw } else { k8 };
    let chunks: Vec<&[u8]> = container
        .frames
        .iter()
        .flat_map(|f| f.payload.iter().map(|p| p.as_slice()))
        .collect();
    let table = train_table(&chunks, k as u32, container.sb.bit_order == 0);
    let p = Priors {
        k,
        mode,
        table,
        deflated: false,
    };
    let with = encode_core(container, true, Some(&p), fast_start, footer);
    if with.len() < base.len() {
        (with, Some(p))
    } else {
        (base, None)
    }
}

/// Train a table over chunks in the order the model will actually walk them.
fn train_table(chunks: &[&[u8]], k: u32, lsb: bool) -> Vec<u8> {
    if !lsb {
        return crate::codec::train_priors_u8(chunks, k);
    }
    let re: Vec<Vec<u8>> = chunks
        .iter()
        .map(|c| crate::codec::reorder_bits(c, true))
        .collect();
    let refs: Vec<&[u8]> = re.iter().map(|v| v.as_slice()).collect();
    crate::codec::train_priors_u8(&refs, k)
}

/// Reusable per-worker encode scratch: one worst-case coder buffer, allocated
/// once and first-touched once, then reused for every channel of every frame.
pub(crate) struct FrameScratch {
    blob: Vec<u8>,
}

impl FrameScratch {
    pub(crate) fn new() -> Self {
        FrameScratch { blob: Vec::new() }
    }

    fn buffer(&mut self, cap: usize) -> &mut [u8] {
        if self.blob.len() < cap {
            self.blob.resize(cap, 0);
        }
        &mut self.blob[..cap]
    }
}

/// Body for a FIR-mode frame: per channel `[tag u8][len u16 LE][data]`, where
/// the encoder picks the smallest of verbatim (0), k=8 (1) or FIR v2 (2) for
/// that channel. Tag 2's data is the 82-byte model followed by the residual
/// stream.
pub(crate) fn fir_frame_body(
    f: &Frame,
    sb: &Superblock,
    wide: bool,
    lsb: bool,
    config: &EncodeConfig,
) -> Vec<u8> {
    let mut scratch = FrameScratch::new();
    let mut all = Vec::new();
    fir_frame_body_into(f, sb, wide, lsb, config, &mut scratch, &mut all);
    all
}

/// The body builder behind [`fir_frame_body`], writing into caller-owned
/// buffers. `all` is cleared and filled with `[tag][len][data]` per channel.
pub(crate) fn fir_frame_body_into(
    f: &Frame,
    sb: &Superblock,
    wide: bool,
    lsb: bool,
    config: &EncodeConfig,
    scratch: &mut FrameScratch,
    all: &mut Vec<u8>,
) {
    let ch = sb.channels as usize;
    all.clear();
    let timing = phase::on();
    for c in 0..ch {
        let walk = crate::codec::reorder_bits(&f.payload[c], lsb);
        let tf = if timing {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let empirical = config.empirical_sigma;
        let model = if empirical {
            let m = crate::fir::fit_cached(&walk);
            if let Some(t0) = tf {
                phase::since(phase::FIT, t0);
            }
            m
        } else {
            let m = crate::fir::fit_sampled(&walk, config.probs_stride.max(1));
            if let Some(t0) = tf {
                phase::since(phase::FIT, t0);
            }
            m
        };
        // Encode into the reused buffer; only a coder overrun allocates.
        let cap = walk.len() + walk.len() / 4 + 64;
        let packed = {
            let buf = scratch.buffer(cap);
            if empirical {
                crate::fir::pack_cached_into(&walk, &model, buf)
            } else {
                crate::fir::pack_into(&walk, &model, buf)
            }
        };
        // `cap` is 1.25x the payload; a coder that overruns it cannot beat the
        // raw tag, so the old second full encode was pure waste. Mark the FIR
        // candidate as an automatic loss instead.
        let (packed_n, fir_len) = match packed {
            Some(n) => (Some(n), crate::fir::MODEL_LEN + n),
            None => (None, usize::MAX),
        };
        let raw_len = f.payload[c].len();
        // k8 only matters when FIR is already weak. It is always evaluated
        // here: the public core is scalar and has no parallel batch knob.
        let need_k8 = config.always_k8 || fir_len.saturating_mul(100) > raw_len.saturating_mul(92);
        let k8 = if need_k8 {
            let tk = if timing {
                Some(std::time::Instant::now())
            } else {
                None
            };
            let v = crate::codec::pack_payload_w(&walk, wide);
            if let Some(t0) = tk {
                phase::since(phase::K8, t0);
            }
            v
        } else {
            Vec::new()
        };
        let k8_len = if need_k8 { k8.len() } else { usize::MAX };
        if raw_len <= k8_len && raw_len <= fir_len {
            phase::win(0);
            all.push(0);
            push_channel_len(all, raw_len, wide);
            all.extend_from_slice(&f.payload[c]);
        } else if k8_len <= fir_len {
            phase::win(1);
            all.push(1);
            push_channel_len(all, k8.len(), wide);
            all.extend_from_slice(&k8);
        } else {
            phase::win(2);
            all.push(2);
            push_channel_len(all, fir_len, wide);
            all.extend_from_slice(&model.to_bytes());
            all.extend_from_slice(
                &scratch.blob[..packed_n.expect("FIR cannot win after an overrun")],
            );
        }
    }
}

/// Write a FIR channel length prefix of the width the frame declares.
///
/// `wide` is forced whenever `payload_bytes` can reach `u16::MAX`, and every
/// channel payload is exactly `payload_bytes` (enforced by [`validate`]), so
/// the checked conversion below cannot narrow. It is kept checked so that a
/// future caller which bypasses validation fails loudly instead of writing the
/// zero length that made 65,536-byte frames undecodable.
#[inline]
pub fn push_channel_len(out: &mut Vec<u8>, len: usize, wide: bool) {
    if wide {
        let v = u32::try_from(len).expect("fir channel length exceeds u32");
        out.extend_from_slice(&v.to_le_bytes());
    } else {
        let v = u16::try_from(len)
            .expect("FLAG_BLOB_LEN32 must be set when a channel length exceeds u16");
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Frame header plus stored body, exactly as the container stores one frame.
///
/// Shared by the in-memory encoder and the streaming writer: two copies of this
/// would drift, and a frame is the unit both paths must agree on byte for byte.
pub(crate) fn frame_bytes(
    sb: &Superblock,
    f: &Frame,
    priors: Option<&Priors>,
    compress: bool,
    wide: bool,
    lsb: bool,
    config: &EncodeConfig,
) -> Vec<u8> {
    let ch = sb.channels as usize;
    let pb = sb.payload_bytes as usize;
    let mut all = Vec::with_capacity(pb * ch);
    if sb.flags & FLAG_FIR != 0 {
        all = fir_frame_body(f, sb, wide, lsb, config);
    } else if let Some(p) = priors {
        for c in 0..ch {
            let payload = crate::codec::reorder_bits(&f.payload[c], lsb);
            all.extend_from_slice(&p.pack_payload(&payload, wide));
        }
    } else if compress {
        for c in 0..ch {
            let payload = crate::codec::reorder_bits(&f.payload[c], lsb);
            all.extend_from_slice(&crate::codec::pack_payload_w(&payload, wide));
        }
    } else {
        for c in 0..ch {
            all.extend_from_slice(&f.payload[c]);
        }
    }
    let stored = if sb.flags & FLAG_FIR != 0 || compress || priors.is_some() {
        all.len() as u32
    } else {
        sb.payload_bytes
    };
    assemble_frame(sb, f, &all, stored)
}

/// [`frame_bytes`] with caller-owned scratch. The FIR body is built into `body`
/// and only the framed image is allocated.
#[allow(clippy::too_many_arguments)]
pub(crate) fn frame_bytes_with(
    sb: &Superblock,
    f: &Frame,
    priors: Option<&Priors>,
    compress: bool,
    wide: bool,
    lsb: bool,
    config: &EncodeConfig,
    scratch: &mut FrameScratch,
    body: &mut Vec<u8>,
) -> Vec<u8> {
    if sb.flags & FLAG_FIR != 0 {
        fir_frame_body_into(f, sb, wide, lsb, config, scratch, body);
        return assemble_frame(sb, f, body, body.len() as u32);
    }
    frame_bytes(sb, f, priors, compress, wide, lsb, config)
}

/// Assemble one frame image around a prepared stored body.
///
/// This is the public framing primitive for an encoder that already owns the
/// body (for example, a FIR implementation). It validates the shape, writes the
/// length, payload CRC and header CRC, and returns the exact bytes the container
/// stores. It does not interpret the body or call back into the caller.
pub fn frame_image(sb: &Superblock, f: &Frame, body: &[u8]) -> Result<Vec<u8>, String> {
    let ch = sb.channels as usize;
    if ch == 0 || ch > 8 {
        return Err(format!("frame_image: channels {ch} is outside 1..=8"));
    }
    if sb.payload_bytes == 0 {
        return Err("frame_image: payload_bytes is zero".into());
    }
    if f.entry_disparity.len() < ch {
        return Err(format!(
            "frame_image: {} disparity entries for {ch} channels",
            f.entry_disparity.len()
        ));
    }
    if body.is_empty() {
        return Err("frame_image: stored body is empty".into());
    }
    if body.len() > u32::MAX as usize {
        return Err(format!(
            "frame_image: body length {} exceeds u32",
            body.len()
        ));
    }
    let compressed = sb.flags & FLAG_PAYLOAD_CODEC != 0;
    if !compressed && body.len() != sb.payload_bytes as usize * ch {
        return Err(format!(
            "frame_image: raw body is {} bytes, expected {}",
            body.len(),
            sb.payload_bytes as usize * ch
        ));
    }
    let stored = if compressed {
        body.len() as u32
    } else {
        sb.payload_bytes
    };
    Ok(assemble_frame(sb, f, body, stored))
}

fn assemble_frame(sb: &Superblock, f: &Frame, body: &[u8], stored: u32) -> Vec<u8> {
    let ch = sb.channels as usize;
    let hl = header_len(ch);
    let mut h = vec![0u8; hl];
    h[0..4].copy_from_slice(FRAME_SYNC);
    h[4..8].copy_from_slice(&f.index.to_le_bytes());
    h[8..12].copy_from_slice(&stored.to_le_bytes());
    h[12..16].copy_from_slice(&crc32c_fast(body).to_le_bytes());
    for c in 0..ch {
        h[20 + 4 * c..24 + 4 * c].copy_from_slice(&f.entry_disparity[c].to_le_bytes());
    }
    let mut hc_src = h[0..16].to_vec();
    hc_src.extend_from_slice(&h[20..20 + 4 * ch]);
    let hc = crc32c_fast(&hc_src);
    h[16..20].copy_from_slice(&hc.to_le_bytes());
    h.extend_from_slice(body);
    h
}

fn encode_core(
    container: &Container,
    compress: bool,
    priors: Option<&Priors>,
    fast_start: bool,
    footer: bool,
) -> Vec<u8> {
    encode_core_mode(
        container,
        compress,
        priors,
        fast_start,
        footer,
        false,
        &EncodeConfig::default(),
    )
}

/// Whole-file FIR v2 using the default [`EncodeConfig`].
pub fn encode_fir(container: &Container, fast_start: bool, footer: bool) -> Vec<u8> {
    encode_fir_with_config(container, fast_start, footer, &EncodeConfig::default())
}

/// Whole-file FIR v2 with explicit encoder tuning.
///
/// Panics if `container` fails [`validate`]: the return type is infallible, and
/// a container whose frame indices or layout are inconsistent would otherwise
/// be encoded into an archive this crate refuses to decode.
pub fn encode_fir_with_config(
    container: &Container,
    fast_start: bool,
    footer: bool,
    config: &EncodeConfig,
) -> Vec<u8> {
    if let Err(e) = validate(container) {
        panic!("invalid Container: {e}");
    }
    encode_core_mode(container, true, None, fast_start, footer, true, config)
}

#[allow(clippy::too_many_arguments)]
fn encode_core_mode(
    container: &Container,
    compress: bool,
    priors: Option<&Priors>,
    fast_start: bool,
    footer: bool,
    fir: bool,
    config: &EncodeConfig,
) -> Vec<u8> {
    let compress = compress || priors.is_some();
    let ch = container.sb.channels as usize;
    let hl = header_len(ch);
    let pb = container.sb.payload_bytes as usize;
    // The per-channel prefix is `[tag u8][len]` inside a FIR body and `[len]`
    // inside a k=8 blob, so a channel needs `1 + 2 + payload_bytes` bytes at
    // most. A 65,536-byte DSD1024 frame cannot describe that in a u16, and
    // claiming otherwise silently truncated the length to zero. Widen the
    // prefix and say so in FLAG_BLOB_LEN32.
    let wide = compress && pb.saturating_add(FIR_CHANNEL_PREFIX) > u16::MAX as usize;
    let mut out = Vec::with_capacity(SUPERBLOCK_LEN + container.frames.len() * (hl + pb * ch));
    let mut body_area: Vec<u8> = Vec::new();
    let mut offsets: Vec<u64> = Vec::new();

    // ---- superblock
    let mut sb = vec![0u8; SUPERBLOCK_LEN];
    sb[0..4].copy_from_slice(MAGIC);
    sb[4..6].copy_from_slice(&container.sb.version_major.to_le_bytes());
    // The revision describes THIS file, not its source.
    // Wire revision 1: every feature below is part of the baseline.
    let mut minor = VERSION_MINOR;
    if priors.map(|p| p.deflated).unwrap_or(false) {
        // A deflated table is part of revision 1; stamp it explicitly.
        minor = minor.max(TABLE_DEFLATE_MIN_MINOR);
    }
    if compress && container.sb.bit_order == 0 {
        // Only coded frames depend on bit order; a verbatim frame stores its
        // source bytes.
        minor = minor.max(BIT_ORDER_MIN_MINOR);
    }
    if fir {
        // FIR frame bodies are a new layout: tag, length then either raw bytes,
        // a k=8 blob or a model plus residual stream.
        minor = minor.max(VERSION_MINOR);
    }
    let ctx_k = priors.map(|p| p.k).unwrap_or(0);
    if ctx_k != 0 {
        minor = minor.max(CONTEXT_K_MIN_MINOR);
    }
    sb[6..8].copy_from_slice(&minor.to_le_bytes());
    // The flags describe THIS file, not its source. Start from zero: a
    // re-encode must never inherit FOOTER, BLOB_LEN32, EXTENSIONS, PRIORS or
    // an unknown future bit from the decoded input.
    let fast_start = fast_start && compress;
    let mut flags = 0u32;
    if compress {
        flags |= FLAG_PAYLOAD_CODEC;
    }
    if fir {
        // FIR implies the codec flag: every frame body is tagged and coded.
        flags |= FLAG_PAYLOAD_CODEC | FLAG_FIR;
    }
    if fast_start {
        flags |= FLAG_FAST_START;
    }
    if footer {
        flags |= FLAG_FOOTER;
    }
    if wide && compress {
        // Only compressed frames carry blobs; an uncompressed file has no
        // length prefix to widen and must not claim one.
        flags |= FLAG_BLOB_LEN32;
    }
    if priors.is_some() {
        flags |= FLAG_EXTENSIONS | FLAG_PRIORS;
    }
    sb[8..12].copy_from_slice(&flags.to_le_bytes());
    sb[12..16].copy_from_slice(&container.sb.sample_rate_hz.to_le_bytes());
    sb[16] = container.sb.channels;
    sb[17] = container.sb.bit_order;
    sb[18] = container.sb.tier;
    sb[19] = container.sb.channel_layout;
    sb[20..24].copy_from_slice(&container.sb.payload_bytes.to_le_bytes());
    sb[24..32].copy_from_slice(&(container.frames.len() as u64).to_le_bytes());
    sb[32..40].copy_from_slice(&container.sb.total_bits_per_channel.to_le_bytes());
    sb[40..48].copy_from_slice(&0u64.to_le_bytes()); // patched below if compressing
    sb[63] = ctx_k;
    let sbc = superblock_crc(&sb);
    sb[48..52].copy_from_slice(&sbc.to_le_bytes());
    out.extend_from_slice(&sb);

    // ---- frames
    //
    // This loop is serial. Threading it across frames was tried and measured
    // flat (29.1 -> 29.3 MB/s): the cost is the per-frame Vec allocation and
    // the memory traffic, not the ALU, so the allocator just serialises.
    for f in &container.frames {
        offsets.push((out.len() + body_area.len()) as u64);
        let mut sb_for_frames = container.sb.clone();
        // The frame body is built for THIS file's mode, not the source's. A
        // decoded FIR container re-encoded as RAW used to keep FLAG_FIR here and
        // emit tagged bodies under a superblock that said "uncompressed".
        sb_for_frames.flags = flags;
        body_area.extend_from_slice(&frame_bytes(
            &sb_for_frames,
            f,
            priors,
            compress,
            wide,
            container.sb.bit_order == 0,
            config,
        ));
    }

    // the superblock is written first but must carry the index offset, so the
    // body is assembled separately and the header patched in place
    let index_offset = if compress && !fast_start {
        let at = (out.len() + body_area.len()) as u64;
        for o in &offsets {
            body_area.extend_from_slice(&o.to_le_bytes());
        }
        at
    } else if compress {
        // Reserve the table right after the superblock, then shift every frame
        // offset past it. Known length, so the reservation is exact.
        let index_len = (offsets.len() * 8) as u64;
        let at = SUPERBLOCK_LEN as u64;
        let mut table = Vec::with_capacity(offsets.len() * 8);
        for o in &offsets {
            table.extend_from_slice(&(o + index_len).to_le_bytes());
        }
        out.extend_from_slice(&table);
        at
    } else {
        0
    };
    if compress {
        // the index offset is only known once the body is assembled
        out[40..48].copy_from_slice(&index_offset.to_le_bytes());
    }
    out.extend_from_slice(&body_area);
    if let Some(p) = priors {
        // Trailing block: it moves nothing, so `FAST_START` still promises
        // frames at offset 64. The cost is one seek at open.
        let at = out.len() as u64;
        let block = extension_block(p);
        out.extend_from_slice(&block);
        let flags =
            u32::from_le_bytes(out[8..12].try_into().unwrap()) | FLAG_EXTENSIONS | FLAG_PRIORS;
        out[8..12].copy_from_slice(&flags.to_le_bytes());
        out[52..60].copy_from_slice(&at.to_le_bytes());
    }
    if compress {
        // Revision 1 hashes the two spans either side of the CRC field, which is
        // how the pointer gets covered without the CRC hashing itself.
        let sbc = superblock_crc(&out[0..SUPERBLOCK_LEN]);
        out[48..52].copy_from_slice(&sbc.to_le_bytes());
    }
    if footer {
        let mut f = Vec::with_capacity(FOOTER_LEN);
        f.extend_from_slice(FOOTER_MAGIC);
        f.extend_from_slice(&(container.frames.len() as u64).to_le_bytes());
        f.extend_from_slice(&container.sb.total_bits_per_channel.to_le_bytes());
        f.extend_from_slice(&crc64(&out[SUPERBLOCK_LEN..]).to_le_bytes());
        f.extend_from_slice(&[0u8; 4]); // reserved
        out.extend_from_slice(&f);
    }
    out
}

/// `EXTB` + u32 count + CRC-32C over the chunk area + the chunks themselves.
fn extension_block(p: &Priors) -> Vec<u8> {
    let payload = p.pack();
    let mut chunks = Vec::with_capacity(12 + payload.len());
    chunks.extend_from_slice(PRIO_FOURCC);
    chunks.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    chunks.extend_from_slice(&payload);
    let mut out = Vec::with_capacity(12 + chunks.len());
    out.extend_from_slice(EXT_MAGIC);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&crc32c_fast(&chunks).to_le_bytes());
    out.extend_from_slice(&chunks);
    out
}

/// Absolute extension pointer, converted without allowing a u64::MAX to wrap
/// into a small `usize` index.
pub(crate) fn sb_extension_offset(bytes: &[u8]) -> Result<usize, String> {
    if bytes.len() < SUPERBLOCK_LEN {
        return Err("file shorter than its superblock".into());
    }
    let at = u64::from_le_bytes(bytes[52..60].try_into().unwrap());
    usize::try_from(at).map_err(|_| format!("extension pointer {} does not fit usize", at))
}

/// The ID3v2 tag carried from a DSF source, as an extension chunk.
pub const META_FOURCC: &[u8; 4] = b"ID3 ";

/// Sanity cap on the number of chunks in one extension block. The spec caps the
/// block by size; a small count cap keeps a 16 MiB block from being walked as
/// millions of empty chunks by a reader that only bounds the byte length.
pub const MAX_EXT_CHUNKS: usize = 64;

/// The canonical extension-block walk. `each_chunk`, `parse_extension` and the
/// CLI's streaming reader all go through this: they differ only in where the
/// bytes come from, never in what they accept.
///
/// Enforced here, once:
/// * `EXTB` magic, `count <= MAX_EXT_CHUNKS`, `area <= EXT_MAX`;
/// * CRC-32C over the whole chunk area, footer excluded;
/// * no duplicate FOURCC, no chunk running past the area;
/// * no unaccounted bytes after the last chunk — the spec makes them a
///   structural error, and skipping the check is how a file with trailing
///   garbage passed one parser and failed another.
pub fn each_chunk<'a>(
    block: &'a [u8],
    has_footer: bool,
) -> Result<Vec<([u8; 4], &'a [u8])>, String> {
    if block.len() < 12 {
        return Err("extension block shorter than its header".into());
    }
    if &block[0..4] != EXT_MAGIC {
        return Err("extension block does not start with EXTB".into());
    }
    let count = u32::from_le_bytes(block[4..8].try_into().unwrap()) as usize;
    if count > MAX_EXT_CHUNKS {
        return Err(format!(
            "extension block claims {count} chunks; the cap is {MAX_EXT_CHUNKS}"
        ));
    }
    let crc = u32::from_le_bytes(block[8..12].try_into().unwrap());
    let end = if has_footer {
        block
            .len()
            .checked_sub(FOOTER_LEN)
            .ok_or("file shorter than its footer")?
    } else {
        block.len()
    };
    if end < 12 {
        return Err("extension block is shorter than its header".into());
    }
    let area = &block[12..end];
    if area.len() > EXT_MAX {
        return Err(format!(
            "extension block is {} bytes; the spec caps it at {EXT_MAX}",
            area.len()
        ));
    }
    if crc32c_fast(area) != crc {
        return Err("extension block CRC mismatch".into());
    }
    let mut out: Vec<([u8; 4], &'a [u8])> = Vec::with_capacity(count);
    let mut pos = 0usize;
    for _ in 0..count {
        if pos.checked_add(12).map(|n| n > area.len()).unwrap_or(true) {
            return Err("extension chunk header past the block".into());
        }
        let fourcc: [u8; 4] = area[pos..pos + 4].try_into().unwrap();
        let len = u64::from_le_bytes(area[pos + 4..pos + 12].try_into().unwrap());
        let start = pos + 12;
        let body_end = usize::try_from(len)
            .ok()
            .and_then(|n| start.checked_add(n))
            .filter(|n| *n <= area.len())
            .ok_or("extension chunk runs past the block")?;
        if out.iter().any(|(seen, _)| *seen == fourcc) {
            return Err(format!("duplicate extension chunk {fourcc:?}"));
        }
        out.push((fourcc, &area[start..body_end]));
        pos = body_end;
    }
    if pos != area.len() {
        return Err(format!(
            "{} unaccounted bytes after the last extension chunk",
            area.len() - pos
        ));
    }
    Ok(out)
}

/// The ID3v2 tag stored in an archive, if any.
pub fn read_metadata(bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let sb = decode_header(bytes)?;
    if sb.flags & FLAG_EXTENSIONS == 0 {
        return Ok(None);
    }
    let at = sb_extension_offset(bytes)?;
    if at < SUPERBLOCK_LEN || at > bytes.len() {
        return Err(format!("extension pointer {at} is outside the file"));
    }
    let chunks = each_chunk(&bytes[at..], sb.flags & FLAG_FOOTER != 0)?;
    Ok(chunks
        .into_iter()
        .find(|(f, _)| f == META_FOURCC)
        .map(|(_, body)| body.to_vec()))
}

/// The `ID3 ` chunk out of an extension block already in memory. Streaming
/// readers use this so they never have to hold the whole archive to find a tag.
pub fn metadata_in_block(block: &[u8], has_footer: bool) -> Result<Option<Vec<u8>>, String> {
    Ok(each_chunk(block, has_footer)?
        .into_iter()
        .find(|(f, _)| f == META_FOURCC)
        .map(|(_, body)| body.to_vec()))
}

/// Attach (or replace) the `ID3 ` chunk, rewriting the extension block and the
/// superblock in place. The block lives after the index, so frames, index and
/// frame CRCs are untouched: only the superblock pointer, the EXTENSIONS bit and
/// the superblock CRC change. `fast_start` and footer layouts are refused rather
/// than half-handled — nothing in the default path produces them.
pub fn attach_chunk(bytes: &mut Vec<u8>, fourcc: [u8; 4], body: &[u8]) -> Result<(), String> {
    if body.is_empty() {
        return Ok(());
    }
    let sb = decode_header(bytes)?;
    if sb.flags & FLAG_FAST_START != 0 || sb.flags & FLAG_FOOTER != 0 {
        return Err("attaching a tag to a fast-start or footer layout is not supported".into());
    }
    let (start, mut chunks): (usize, Vec<([u8; 4], Vec<u8>)>) = if sb.flags & FLAG_EXTENSIONS != 0 {
        let at = sb_extension_offset(bytes)?;
        if at < SUPERBLOCK_LEN || at > bytes.len() {
            return Err(format!("extension pointer {at} is outside the file"));
        }
        let parsed = each_chunk(&bytes[at..], false)?;
        (
            at,
            parsed.into_iter().map(|(f, b)| (f, b.to_vec())).collect(),
        )
    } else {
        (bytes.len(), Vec::new())
    };
    chunks.retain(|(f, _)| f != &fourcc);
    if chunks.len() + 1 > MAX_EXT_CHUNKS {
        return Err(format!(
            "cannot attach {fourcc:?}: the block already holds {} chunks (cap {MAX_EXT_CHUNKS})",
            chunks.len()
        ));
    }
    chunks.push((fourcc, body.to_vec()));

    if fourcc == *PRIO_FOURCC && sb.flags & FLAG_FIR != 0 {
        // A FIR body already carries its own per-frame model; FLAG_FIR and
        // FLAG_PRIORS are mutually exclusive on read, so writing both here
        // would produce an archive this crate refuses to decode.
        return Err("cannot attach PRIO to a FLAG_FIR archive".into());
    }
    if fourcc == *PRIO_FOURCC && sb.flags & FLAG_PAYLOAD_CODEC == 0 {
        // A PRIO table only means something to a coded payload.
        return Err("cannot attach PRIO to an uncompressed archive".into());
    }
    let mut area = Vec::new();
    for (f, body) in &chunks {
        area.extend_from_slice(f);
        area.extend_from_slice(&(body.len() as u64).to_le_bytes());
        area.extend_from_slice(body);
    }
    if area.len() > EXT_MAX {
        return Err(format!(
            "metadata is {} bytes, past the {EXT_MAX}-byte extension cap",
            body.len()
        ));
    }
    let mut block = Vec::with_capacity(12 + area.len());
    block.extend_from_slice(EXT_MAGIC);
    block.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
    block.extend_from_slice(&crc32c_fast(&area).to_le_bytes());
    block.extend_from_slice(&area);

    bytes.truncate(start);
    bytes.extend_from_slice(&block);

    bytes[52..60].copy_from_slice(&(start as u64).to_le_bytes());
    let mut flags = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) | FLAG_EXTENSIONS;
    if fourcc == *PRIO_FOURCC {
        flags |= FLAG_PRIORS;
    }
    bytes[8..12].copy_from_slice(&flags.to_le_bytes());
    let crc = superblock_crc(&bytes[..SUPERBLOCK_LEN]);
    bytes[48..52].copy_from_slice(&crc.to_le_bytes());
    Ok(())
}

/// Replace (or add) the `ID3 ` chunk: the DSF tag passthrough.
pub fn attach_metadata(bytes: &mut Vec<u8>, tag: &[u8]) -> Result<(), String> {
    attach_chunk(bytes, *META_FOURCC, tag)
}

/// Where an extension chunk's body comes from. A `FileRange` lets a tag be
/// copied into a container — or into an unpacked DSF — without ever holding the
/// whole block: the body is streamed 64 KiB at a time.
#[derive(Clone, Debug, Default)]
pub enum TagSource {
    #[default]
    Empty,
    Slice(Vec<u8>),
    FileRange {
        path: std::path::PathBuf,
        offset: u64,
        len: u64,
    },
}

impl TagSource {
    pub fn len(&self) -> u64 {
        match self {
            TagSource::Empty => 0,
            TagSource::Slice(v) => v.len() as u64,
            TagSource::FileRange { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Copy the body into `w`, updating `crc` over exactly those bytes.
    pub fn write_to<W: std::io::Write>(&self, w: &mut W, crc: &mut u32) -> std::io::Result<()> {
        match self {
            TagSource::Empty => Ok(()),
            TagSource::Slice(v) => {
                *crc = crc32c_update(*crc, v);
                w.write_all(v)
            }
            TagSource::FileRange { path, offset, len } => {
                use std::io::{Read, Seek, SeekFrom};
                let mut f = std::fs::File::open(path)?;
                f.seek(SeekFrom::Start(*offset))?;
                let mut left = *len;
                let mut buf = vec![0u8; 64 * 1024];
                while left > 0 {
                    let want = (left as usize).min(buf.len());
                    f.read_exact(&mut buf[..want])?;
                    *crc = crc32c_update(*crc, &buf[..want]);
                    w.write_all(&buf[..want])?;
                    left -= want as u64;
                }
                Ok(())
            }
        }
    }
}

/// `attach_metadata` for a file on disk: reads only the superblock and the
/// existing extension block, so a multi-hundred-megabyte archive is not pulled
/// through memory to append a tag. The new body is streamed from `body`, so a
/// 10 MB artwork block costs one 64 KiB buffer here, not 10 MB.
pub fn attach_chunk_file_source(
    path: &str,
    fourcc: [u8; 4],
    body: TagSource,
) -> Result<(), String> {
    if body.is_empty() {
        return Ok(());
    }
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("{path}: {e}"))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut head = [0u8; SUPERBLOCK_LEN];
    f.read_exact(&mut head)
        .map_err(|e| format!("{path}: {e}"))?;
    let sb = decode_header(&head)?;
    if sb.flags & FLAG_FAST_START != 0 || sb.flags & FLAG_FOOTER != 0 {
        return Err("attaching a tag to a fast-start or footer layout is not supported".into());
    }
    if fourcc == *PRIO_FOURCC && sb.flags & FLAG_FIR != 0 {
        return Err("cannot attach PRIO to a FLAG_FIR archive".into());
    }
    if fourcc == *PRIO_FOURCC && sb.flags & FLAG_PAYLOAD_CODEC == 0 {
        return Err("cannot attach PRIO to an uncompressed archive".into());
    }
    let start_u64 = if sb.flags & FLAG_EXTENSIONS != 0 {
        let at = u64::from_le_bytes(head[52..60].try_into().unwrap());
        if at < SUPERBLOCK_LEN as u64 || at > len {
            return Err(format!("extension pointer {at} is outside the file"));
        }
        at
    } else {
        len
    };
    let start = usize::try_from(start_u64)
        .map_err(|_| format!("extension offset {start_u64} does not fit this platform"))?;
    // Bound the read the same way every other EXTB reader does; `start` is a
    // file field and must not decide an allocation on its own.
    if (len - start as u64) > 12 + EXT_MAX as u64 {
        return Err(format!(
            "existing extension block is {} bytes, past the {EXT_MAX}-byte cap",
            len - start as u64
        ));
    }
    let mut block = Vec::new();
    f.seek(SeekFrom::Start(start as u64))
        .map_err(|e| e.to_string())?;
    (&mut f)
        .take(12 + EXT_MAX as u64)
        .read_to_end(&mut block)
        .map_err(|e| e.to_string())?;
    let existing: Vec<([u8; 4], &[u8])> = if sb.flags & FLAG_EXTENSIONS != 0 {
        each_chunk(&block, false)?
    } else {
        Vec::new()
    };
    let mut area_len: u64 = 12u64
        .checked_add(body.len())
        .ok_or("extension body length overflows")?;
    for (fc, b) in &existing {
        if fc != &fourcc {
            area_len = area_len
                .checked_add(12)
                .and_then(|n| n.checked_add(b.len() as u64))
                .ok_or("extension block length overflows")?;
        }
    }
    if area_len > EXT_MAX as u64 {
        return Err(format!(
            "metadata is {} bytes, past the {EXT_MAX}-byte extension cap",
            body.len()
        ));
    }
    let count = existing.iter().filter(|(fc, _)| *fc != fourcc).count() + 1;
    if count > MAX_EXT_CHUNKS {
        return Err(format!(
            "cannot attach {fourcc:?}: the block would hold {count} chunks (cap {MAX_EXT_CHUNKS})"
        ));
    }

    // Materialise the replacement block *before* touching the file.
    //
    // This used to call `set_len(start)` first and stream each body straight
    // into the file. Any error after that point -- ENOSPC, a bad tag range, a
    // short read from the artwork source -- left the archive with no extension
    // block at all, and a PRIO-coded archive without its table cannot be
    // decoded. The block is capped at EXT_MAX, so building it in memory is a
    // bounded cost and not a second copy of the archive.
    let mut newblock: Vec<u8> = Vec::with_capacity(12 + area_len as usize);
    newblock.extend_from_slice(&[0u8; 12]); // header patched once the CRC is known
    let mut crc = 0xFFFF_FFFFu32;
    for (fc, b) in &existing {
        if fc == &fourcc {
            continue;
        }
        let mut h = [0u8; 12];
        h[0..4].copy_from_slice(fc);
        h[4..12].copy_from_slice(&(b.len() as u64).to_le_bytes());
        crc = crc32c_update(crc, &h);
        newblock.extend_from_slice(&h);
        crc = crc32c_update(crc, b);
        newblock.extend_from_slice(b);
    }
    let mut h = [0u8; 12];
    h[0..4].copy_from_slice(&fourcc);
    h[4..12].copy_from_slice(&body.len().to_le_bytes());
    crc = crc32c_update(crc, &h);
    newblock.extend_from_slice(&h);
    body.write_to(&mut newblock, &mut crc)
        .map_err(|e| e.to_string())?;
    newblock[0..4].copy_from_slice(EXT_MAGIC);
    newblock[4..8].copy_from_slice(&(count as u32).to_le_bytes());
    newblock[8..12].copy_from_slice(&(!crc).to_le_bytes());
    if newblock.len() as u64 != 12 + area_len {
        return Err(format!(
            "extension block rebuilt to {} bytes, expected {}",
            newblock.len(),
            12 + area_len
        ));
    }

    f.set_len(start_u64).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(start_u64))
        .map_err(|e| e.to_string())?;
    if let Err(e) = f.write_all(&newblock) {
        // A short write here used to destroy the old extension block and leave
        // the archive without its PRIO table. The old block is still in
        // `block`; put it back and restore the original length.
        let _ = f.set_len(start_u64);
        let _ = f.seek(SeekFrom::Start(start_u64));
        let _ = f.write_all(&block);
        let _ = f.set_len(len);
        let _ = f.sync_all();
        return Err(e.to_string());
    }

    let mut sb_bytes = [0u8; SUPERBLOCK_LEN];
    sb_bytes.copy_from_slice(&head);
    sb_bytes[52..60].copy_from_slice(&start_u64.to_le_bytes());
    let mut flags = u32::from_le_bytes(sb_bytes[8..12].try_into().unwrap()) | FLAG_EXTENSIONS;
    if fourcc == *PRIO_FOURCC {
        flags |= FLAG_PRIORS;
    }
    sb_bytes[8..12].copy_from_slice(&flags.to_le_bytes());
    let crc = superblock_crc(&sb_bytes);
    sb_bytes[48..52].copy_from_slice(&crc.to_le_bytes());
    f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    f.write_all(&sb_bytes).map_err(|e| e.to_string())?;
    f.flush().map_err(|e| e.to_string())?;
    // The superblock now points at the new block; make that durable before the
    // caller uses the file.
    f.sync_all().map_err(|e| e.to_string())?;
    Ok(())
}

/// `attach_chunk_file_source` with an in-memory body.
pub fn attach_chunk_file(path: &str, fourcc: [u8; 4], body: &[u8]) -> Result<(), String> {
    attach_chunk_file_source(path, fourcc, TagSource::Slice(body.to_vec()))
}

/// Replace (or add) the `ID3 ` chunk on a file already on disk.
pub fn attach_metadata_file(path: &str, tag: &[u8]) -> Result<(), String> {
    attach_chunk_file(path, *META_FOURCC, tag)
}

/// Replace (or add) the `ID3 ` chunk, streaming it from a file range.
pub fn attach_metadata_file_source(path: &str, tag: TagSource) -> Result<(), String> {
    attach_chunk_file_source(path, *META_FOURCC, tag)
}

/// Read and validate the extension block, if the file has one.
///
/// Unknown FOURCCs are skipped (forward compatibility); a duplicate `PRIO` is
/// an error; a `PRIO` whose flag disagrees with its presence is an error in
/// both directions. Nothing here falls back silently: a table the writer used
/// but the reader ignores decodes to noise that still passes the frame CRC.
pub fn read_extension(bytes: &[u8], sb: &Superblock) -> Result<Option<Priors>, String> {
    if sb.flags & FLAG_PRIORS != 0 && sb.flags & FLAG_EXTENSIONS == 0 {
        return Err("PRIORS flag set without EXTENSIONS".into());
    }
    if sb.flags & FLAG_EXTENSIONS == 0 {
        return Ok(None);
    }
    if bytes.len() < SUPERBLOCK_LEN {
        return Err("file shorter than its superblock".into());
    }
    let at = sb_extension_offset(bytes)?;
    if at < SUPERBLOCK_LEN || at.checked_add(12).map(|n| n > bytes.len()).unwrap_or(true) {
        return Err(format!("extension pointer {} is outside the file", at));
    }
    let prio = parse_extension(&bytes[at..], sb.flags & FLAG_FOOTER != 0)?;
    if prio.as_ref().map(|p| p.deflated).unwrap_or(false)
        && sb.version_minor < TABLE_DEFLATE_MIN_MINOR
    {
        return Err(format!(
            "deflated PRIO table on revision {}, but it is part of revision {}",
            sb.version_minor, TABLE_DEFLATE_MIN_MINOR
        ));
    }
    match (sb.flags & FLAG_PRIORS != 0, prio) {
        (true, Some(p)) => {
            if sb.context_k != 0 && sb.context_k != p.k {
                return Err(format!(
                    "context_k {} disagrees with PRIO.k {}",
                    sb.context_k, p.k
                ));
            }
            Ok(Some(p))
        }
        (true, None) => Err("PRIORS flag set but the block has no PRIO chunk".into()),
        (false, Some(_)) => Err("PRIO chunk present but the PRIORS flag is clear".into()),
        (false, None) => {
            if sb.context_k > 8 {
                return Err(format!(
                    "context_k {} with no PRIO table; only k=8 is implicit",
                    sb.context_k
                ));
            }
            Ok(None)
        }
    }
}

/// Parse an `EXTB` block that starts at `block[0]`, through end of file.
///
/// Split out from [`read_extension`] so a streaming reader can seek to the
/// pointer and read only the tail instead of the whole track.
pub fn parse_extension(block: &[u8], has_footer: bool) -> Result<Option<Priors>, String> {
    let mut prio: Option<Priors> = None;
    for (fourcc, body) in each_chunk(block, has_footer)? {
        if fourcc == *PRIO_FOURCC {
            prio = Some(Priors::unpack(body)?);
        }
    }
    Ok(prio)
}

/// Frame raw planar 1-bit audio into LDSA without a `.dsf` in the way.
///
/// `planar` is one byte buffer per channel, all the same length. `payload_bytes`
/// is the per-channel frame size and must be a multiple of 512 so every frame
/// stays a whole number of DSF blocks. The tail of the last frame is padded
/// with 0x69, the DC-neutral idle pattern.
///
/// This is the entry point for captures that never came from a DSF: an
/// isolated-sensor or logic-analyser dump at any rate the superblock can hold.
pub fn from_planar(
    planar: &[Vec<u8>],
    rate: u32,
    payload_bytes: usize,
    bit_order: u8,
) -> Container {
    assert!(!planar.is_empty(), "no channels");
    let ch = planar.len();
    let len = planar[0].len();
    assert!(
        planar.iter().all(|p| p.len() == len),
        "channels have different lengths"
    );
    assert!(
        payload_bytes >= 512 && payload_bytes.is_multiple_of(512),
        "frame size must be a positive multiple of 512"
    );
    let mut frames = Vec::new();
    let mut disp = vec![0i32; ch];
    let mut off = 0usize;
    let mut idx = 0u32;
    loop {
        let mut payload = Vec::with_capacity(ch);
        let mut any = false;
        for c in 0..ch {
            let s = off.min(len);
            let e = (off + payload_bytes).min(len);
            if s < e {
                any = true;
            }
            let mut v = planar[c][s..e].to_vec();
            v.resize(payload_bytes, 0x69);
            payload.push(v);
        }
        if !any {
            break;
        }
        frames.push(Frame {
            index: idx,
            entry_disparity: disp.clone(),
            payload,
        });
        for c in 0..ch {
            disp[c] = disp[c].wrapping_add(disparity(&frames.last().unwrap().payload[c]));
        }
        idx += 1;
        off += payload_bytes;
    }
    Container {
        sb: Superblock {
            version_major: VERSION_MAJOR,
            version_minor: VERSION_MINOR,
            flags: 0,
            sample_rate_hz: rate,
            channels: ch as u8,
            channel_layout: 0,
            bit_order,
            tier: 0,
            payload_bytes: payload_bytes as u32,
            frame_count: frames.len() as u64,
            total_bits_per_channel: (len as u64) * 8,
            index_offset: 0,
            context_k: 0,
        },
        frames,
    }
}

// ---------------------------------------------------------------- decode
/// Validate the optional `LEND` footer. Returns Ok(None) for files without
/// one, Ok(Some(digest)) when it matches, Err when it does not.
pub fn verify_footer(bytes: &[u8], sb: &Superblock) -> Result<Option<u64>, String> {
    if sb.flags & FLAG_FOOTER == 0 {
        return Ok(None);
    }
    if bytes.len() < SUPERBLOCK_LEN + FOOTER_LEN {
        return Err("footer flag set but the file is too short".into());
    }
    let at = bytes.len() - FOOTER_LEN;
    let f = &bytes[at..];
    if &f[0..4] != FOOTER_MAGIC {
        return Err("footer magic missing".into());
    }
    let frames = u64::from_le_bytes(f[4..12].try_into().unwrap());
    let bits = u64::from_le_bytes(f[12..20].try_into().unwrap());
    let digest = u64::from_le_bytes(f[20..28].try_into().unwrap());
    if f[28..32] != [0u8; 4] {
        return Err("footer reserved bytes 28..32 are not zero".into());
    }
    if frames != sb.frame_count {
        return Err(format!(
            "footer says {} frames, header says {}",
            frames, sb.frame_count
        ));
    }
    if bits != sb.total_bits_per_channel {
        return Err("footer disagrees with the header about stream length".into());
    }
    let got = crc64(&bytes[SUPERBLOCK_LEN..at]);
    if got != digest {
        return Err(format!(
            "stream digest mismatch: {:#018x} != {:#018x}",
            digest, got
        ));
    }
    Ok(Some(digest))
}

pub fn decode(bytes: &[u8]) -> Result<Container, String> {
    let sb = decode_header(bytes)?;
    verify_footer(bytes, &sb)?;
    let priors = read_extension(bytes, &sb)?;
    if priors.is_some() && sb.flags & FLAG_PAYLOAD_CODEC == 0 {
        return Err("PRIO table on an uncompressed file".into());
    }
    let layout = FrameLayout::from_slice(bytes, &sb).map_err(|e| e.to_string())?;
    let mut reader = FrameReader::new(Cursor::new(bytes), sb.clone(), priors, layout)
        .map_err(|e| e.to_string())?;
    let mut frames = Vec::new();
    while let Some(r) = reader.next() {
        frames.push(r.map_err(|e| e.to_string())?);
    }
    Ok(Container { sb, frames })
}

/// Like [`decode`], but a frame that fails its header/payload CRC comes back as
/// `None` instead of aborting the file. A player conceals those; an editor
/// should refuse them. Layout errors remain fatal.
pub fn decode_frames(bytes: &[u8]) -> Result<(Superblock, Vec<Option<Frame>>), String> {
    let sb = decode_header(bytes)?;
    verify_footer(bytes, &sb)?;
    let priors = read_extension(bytes, &sb)?;
    if priors.is_some() && sb.flags & FLAG_PAYLOAD_CODEC == 0 {
        return Err("PRIO table on an uncompressed file".into());
    }
    let layout = FrameLayout::from_slice(bytes, &sb).map_err(|e| e.to_string())?;
    let mut reader = FrameReader::new(Cursor::new(bytes), sb.clone(), priors, layout)
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    while let Some(r) = reader.next() {
        match r {
            Ok(f) => out.push(Some(f)),
            Err(_) => out.push(None),
        }
    }
    Ok((sb, out))
}

/// Decode one frame by index, O(1) through the layout index. This is the
/// random-access entry point a player needs: it costs one frame of memory and
/// never walks its neighbours.
pub fn decode_frame_at(bytes: &[u8], sb: &Superblock, idx: u64) -> Result<Vec<Vec<u8>>, String> {
    let layout = FrameLayout::from_slice(bytes, sb).map_err(|e| e.to_string())?;
    let start = layout.offset(idx).ok_or("frame outside the index")?;
    let start = usize::try_from(start).map_err(|_| "frame offset does not fit this platform")?;
    // The end of the last frame is the end of the frame area, not the index
    // offset: a RAW or FAST_START file has no trailing index, so using
    // index_offset made the final frame of every such file look invalid.
    let end = if idx + 1 < sb.frame_count {
        layout.offset(idx + 1).ok_or("frame outside the index")?
    } else {
        layout.frame_end()
    };
    let end = usize::try_from(end).map_err(|_| "frame end does not fit this platform")?;
    if start >= end || end > bytes.len() {
        return Err(format!("frame {idx} has a bad extent"));
    }
    let priors = read_extension(bytes, sb)?;
    let mut hcrc = Vec::new();
    let mut out = Frame {
        index: idx as u32,
        entry_disparity: vec![0; sb.channels as usize],
        payload: Vec::new(),
    };
    crate::frame::decode_frame_image_into(
        &bytes[start..end],
        sb,
        priors.as_ref(),
        &mut hcrc,
        &mut out,
    )?;
    if u64::from(out.index) != idx {
        return Err(format!(
            "frame {idx} header says index {}; refusing to return another frame",
            out.index
        ));
    }
    Ok(out.payload)
}

/// Parse and verify only the superblock.
pub fn decode_header(bytes: &[u8]) -> Result<Superblock, String> {
    if bytes.len() < SUPERBLOCK_LEN || &bytes[0..4] != MAGIC {
        return Err("not an LDSA file".into());
    }
    let want = u32::from_le_bytes(bytes[48..52].try_into().unwrap());
    if superblock_crc(&bytes[0..SUPERBLOCK_LEN]) != want {
        return Err("superblock CRC mismatch".into());
    }
    let sb = Superblock {
        version_major: u16::from_le_bytes(bytes[4..6].try_into().unwrap()),
        version_minor: u16::from_le_bytes(bytes[6..8].try_into().unwrap()),
        flags: u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
        sample_rate_hz: u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
        channels: bytes[16],
        channel_layout: bytes[19],
        bit_order: bytes[17],
        tier: bytes[18],
        payload_bytes: u32::from_le_bytes(bytes[20..24].try_into().unwrap()),
        frame_count: u64::from_le_bytes(bytes[24..32].try_into().unwrap()),
        total_bits_per_channel: u64::from_le_bytes(bytes[32..40].try_into().unwrap()),
        index_offset: u64::from_le_bytes(bytes[40..48].try_into().unwrap()),
        context_k: bytes[63],
    };
    validate_superblock_fields(&sb, bytes)?;
    Ok(sb)
}

/// The one strict gate every reader should use. A CRC only says the header was
/// not damaged; it does not say the header is sane.
fn validate_superblock_fields(sb: &Superblock, bytes: &[u8]) -> Result<(), String> {
    if sb.flags & FLAG_FIR != 0 && sb.version_minor < FIR_MIN_MINOR {
        // A FIR body is a distinct layout; any other revision is refused.
        return Err(format!(
            "FIR frames under wire revision {}; FIR is part of revision {}",
            sb.version_minor, FIR_MIN_MINOR
        ));
    }
    if sb.context_k != 0 && !(8..=20).contains(&sb.context_k) {
        return Err(format!(
            "context_k {} outside the supported 0 / 8..=20 range",
            sb.context_k
        ));
    }
    if sb.context_k != 0 && sb.flags & FLAG_PRIORS == 0 {
        // Without a PRIO table the coder is always k=8. A file with no PRIO
        // table must record 0; accepting 8 here let a RAW or FIR file claim a
        // coder depth it does not contain.
        return Err(format!(
            "context_k {} without a PRIO table; the unrecorded form is 0",
            sb.context_k
        ));
    }
    if sb.context_k != 0 && sb.version_minor < CONTEXT_K_MIN_MINOR {
        return Err(format!(
            "context_k {} on revision {}; it is part of revision {}",
            sb.context_k, sb.version_minor, CONTEXT_K_MIN_MINOR
        ));
    }
    if sb.version_major != VERSION_MAJOR {
        return Err(format!("unsupported major version {}", sb.version_major));
    }
    if !(MIN_READ_MINOR..=VERSION_MAX_MINOR).contains(&sb.version_minor) {
        return Err(format!(
            "wire revision {} is not supported; this build reads revisions {}..={}",
            sb.version_minor, MIN_READ_MINOR, VERSION_MAX_MINOR
        ));
    }
    if sb.tier != 0 {
        return Err(format!("tier {} not implemented", sb.tier));
    }
    if sb.flags & !KNOWN_FLAGS != 0 {
        return Err(format!(
            "unknown flag bits {:#x}: refusing rather than mis-decoding",
            sb.flags & !KNOWN_FLAGS
        ));
    }
    if sb.channels == 0 {
        return Err("superblock says zero channels".into());
    }
    // Caps that keep a header from demanding an allocation the file cannot
    // justify. The spec caps `payload_bytes` at 65,536 (an 11.6 ms DSD1024
    // frame); a one-byte compressed frame could otherwise ask for gigabytes
    // here. The widest speaker layout is six channels, and eight leaves room
    // for 7.1.
    if sb.payload_bytes > 65_536 {
        return Err(format!(
            "payload_bytes {} exceeds the 65,536 maximum",
            sb.payload_bytes
        ));
    }
    if sb.channels > 8 {
        return Err(format!(
            "{} channels exceeds the 8 this format allows",
            sb.channels
        ));
    }
    if sb.payload_bytes == 0 {
        return Err("superblock says zero payload_bytes".into());
    }
    if sb.sample_rate_hz == 0 {
        return Err("superblock says a zero sample rate".into());
    }
    if sb.bit_order > 1 {
        return Err(format!("bit_order {} is not 0 or 1", sb.bit_order));
    }
    if sb.channel_layout > 7 {
        return Err(format!(
            "channel_layout {} is not a known layout",
            sb.channel_layout
        ));
    }
    if !channel_layout_matches(sb.channel_layout, sb.channels) {
        return Err(format!(
            "channel_layout {} does not match {} channels",
            sb.channel_layout, sb.channels
        ));
    }
    if sb.channel_layout != 0 && sb.version_minor < LAYOUT_MIN_MINOR {
        return Err(format!(
            "channel layout on revision {}, but it is part of revision {}",
            sb.version_minor, LAYOUT_MIN_MINOR
        ));
    }
    // Bytes 60..63 are reserved and must stay zero. Revision 2 covers them with
    // the superblock CRC; revision 1 does not, so this check is what stops a
    // protected field from hiding in the uncovered tail.
    if bytes[60..63] != [0, 0, 0] {
        return Err("reserved bytes 60..63 are not zero".into());
    }
    let compressed = sb.flags & FLAG_PAYLOAD_CODEC != 0;
    let wide = sb.flags & FLAG_BLOB_LEN32 != 0;
    let fast = sb.flags & FLAG_FAST_START != 0;
    let fir = sb.flags & FLAG_FIR != 0;
    let priors = sb.flags & FLAG_PRIORS != 0;
    let ext = sb.flags & FLAG_EXTENSIONS != 0;
    if wide && !compressed {
        return Err("BLOB_LEN32 on an uncompressed file".into());
    }
    if fast && !compressed {
        return Err("FAST_START on an uncompressed file (there is no index)".into());
    }
    // Mutually exclusive modes. Accepting these combinations made a file whose
    // meaning depended on which reader looked at it: decode() takes the FIR
    // branch while a reader checking only FLAG_PAYLOAD_CODEC sees a k=8 file.
    if fir && !compressed {
        return Err("FLAG_FIR set on an uncompressed file".into());
    }
    if fir && priors {
        return Err(
            "FLAG_FIR and FLAG_PRIORS are mutually exclusive: a FIR frame carries its own model"
                .into(),
        );
    }
    if priors && !ext {
        return Err("FLAG_PRIORS set without FLAG_EXTENSIONS".into());
    }
    if priors && !compressed {
        // A PRIO table on an uncompressed file used to pass decode_header()
        // and only fail in decode(). The header gate is the one every caller
        // uses, so the check belongs here.
        return Err("FLAG_PRIORS set on an uncompressed file".into());
    }
    // The extension pointer and its flag must agree. A nonzero pointer on a
    // file that claims no extensions is how an unauthenticated payload gets
    // smuggled past a reader that trusts the flags.
    let extension_offset = u64::from_le_bytes(bytes[52..60].try_into().unwrap());
    if ext && extension_offset == 0 {
        return Err("FLAG_EXTENSIONS set with a zero extension pointer".into());
    }
    if !ext && extension_offset != 0 {
        return Err(format!(
            "extension pointer {extension_offset} on a file without FLAG_EXTENSIONS"
        ));
    }
    if extension_offset != 0 && extension_offset < SUPERBLOCK_LEN as u64 {
        return Err(format!(
            "extension pointer {extension_offset} is inside the superblock"
        ));
    }
    if fast && sb.index_offset != SUPERBLOCK_LEN as u64 {
        return Err(format!(
            "FAST_START says the index is at 64, but index_offset is {}",
            sb.index_offset
        ));
    }
    if sb.flags & FLAG_EXTENSIONS != 0 && sb.version_minor < EXT_MIN_MINOR {
        return Err(format!(
            "extension block on revision {}, but it is part of revision {}",
            sb.version_minor, EXT_MIN_MINOR
        ));
    }
    if sb.flags & FLAG_PAYLOAD_CODEC != 0 && sb.version_minor < CODED_MIN_MINOR {
        return Err(format!(
            "coded frames on wire revision {}, but the codec is part of revision {}",
            sb.version_minor, CODED_MIN_MINOR
        ));
    }
    if compressed {
        if sb.index_offset == 0 {
            return Err("compressed file without an index".into());
        }
    } else if sb.index_offset != 0 {
        return Err("uncompressed file carries an index_offset".into());
    }
    let capacity = sb
        .frame_count
        .checked_mul(sb.payload_bytes as u64)
        .and_then(|v| v.checked_mul(8))
        .ok_or("frame capacity overflows u64")?;
    if sb.total_bits_per_channel > capacity {
        return Err(format!(
            "total_bits_per_channel {} exceeds the {} bits the frames hold",
            sb.total_bits_per_channel, capacity
        ));
    }
    if sb.frame_count == 0 && sb.total_bits_per_channel != 0 {
        return Err("zero frames but nonzero total_bits_per_channel".into());
    }
    Ok(())
}

/// Mean of the ±1 stream over a byte slice, i.e. 2·density − 1.
pub fn density(payload: &[u8]) -> f64 {
    if payload.is_empty() {
        return 0.0;
    }
    let mut ones = 0u64;
    for &b in payload {
        ones += b.count_ones() as u64;
    }
    2.0 * (ones as f64 / (payload.len() as f64 * 8.0)) - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_crc_matches_slice_by_8() {
        // Every length through three cache lines, plus a long buffer: the
        // prefix/suffix handling is where a hardware CRC usually goes wrong.
        let mut seed = 0x1234_5678u32;
        for len in 0..300usize {
            let mut buf = vec![0u8; len];
            for b in buf.iter_mut() {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *b = (seed >> 24) as u8;
            }
            assert_eq!(crc32c_fast(&buf), crc32c(&buf), "len {len}");
        }
        let big: Vec<u8> = (0..1_000_003).map(|i| (i * 31) as u8).collect();
        assert_eq!(crc32c_fast(&big), crc32c(&big));
        assert_eq!(crc32c_fast(b"123456789"), 0xE306_9283);
        assert_eq!(crc32c_fast(b""), 0);
    }

    #[test]
    #[ignore = "throughput probe; run with --ignored"]
    fn crc_throughput() {
        use std::time::Instant;
        let data: Vec<u8> = (0..64 * 1024 * 1024).map(|i| (i * 7) as u8).collect();
        for (name, f) in [
            ("slice-by-8", crc32c as fn(&[u8]) -> u32),
            ("sse4.2", crc32c_fast as fn(&[u8]) -> u32),
        ] {
            let t = Instant::now();
            let v = f(&data);
            let dt = t.elapsed().as_secs_f64();
            println!(
                "{name:>10}: {:.0} MB/s  (crc {v:08x})",
                data.len() as f64 / dt / 1e6
            );
        }
    }

    #[test]
    fn crc32c_known_vectors() {
        // "123456789" -> 0xE3069283 per RFC 3720 appendix.
        assert_eq!(crc32c_fast(b"123456789"), 0xE306_9283);
        assert_eq!(crc32c_fast(b""), 0);
    }

    #[test]
    fn round_trip_is_byte_identical() {
        let ch = 2;
        let pb = 512;
        let frames: Vec<Frame> = (0..4)
            .map(|i| Frame {
                index: i,
                entry_disparity: vec![0; ch],
                payload: (0..ch)
                    .map(|c| {
                        (0..pb)
                            .map(|k| (i as usize * 7 + c * 3 + k) as u8)
                            .collect()
                    })
                    .collect(),
            })
            .collect();
        let l = Container {
            sb: Superblock {
                version_major: VERSION_MAJOR,
                version_minor: VERSION_MINOR,
                flags: 0,
                sample_rate_hz: 2_822_400,
                channels: ch as u8,
                channel_layout: 0,
                bit_order: 0,
                tier: 0,
                payload_bytes: pb as u32,
                frame_count: frames.len() as u64,
                total_bits_per_channel: (4 * pb * 8) as u64,
                index_offset: 0,
                context_k: 0,
            },
            frames,
        };
        let enc = encode(&l);
        let dec = decode(&enc).expect("decode");
        assert_eq!(encode(&dec), enc, "re-encode differs");
        assert_eq!(dec.frames.len(), 4);
        for (a, b) in l.frames.iter().zip(dec.frames.iter()) {
            assert_eq!(a.payload, b.payload);
        }
    }

    #[test]
    fn auto_k_search_is_rate_aware() {
        // Below DSD256 the measured knee is 18, so the
        // search must not spend encodes on 19/20 there.
        for rate in [2_822_400u32, 5_644_800] {
            assert_eq!(
                auto_k_candidates(rate),
                &[16u8, 18],
                "rate {rate} should stop at k=18 and skip 17"
            );
        }
        // DSD256 and above: 19 and 20 are allowed, and 17 is dropped because it
        // was never the unique winner there.
        for rate in [11_289_600u32, 22_579_200, 45_158_400] {
            assert_eq!(
                auto_k_candidates(rate),
                &[16u8, 18, 20],
                "rate {rate} should reach k=20 without 19"
            );
        }
        // The boundary itself is inclusive.
        assert_eq!(auto_k_candidates(11_289_600), &[16u8, 18, 20]);
        assert_eq!(auto_k_candidates(11_289_599), &[16u8, 18]);
    }

    /// A compressed fixture whose payload a prior table actually helps, so the
    /// deflated-table paths have something real to carry.
    fn structured_container(frames: usize, pb: usize, ch: usize, rate: u32) -> Container {
        let fr: Vec<Frame> = (0..frames)
            .map(|i| Frame {
                index: i as u32,
                entry_disparity: vec![0; ch],
                payload: (0..ch)
                    .map(|c| {
                        (0..pb)
                            .map(|k| if (i + k + c) % 7 == 0 { 0xFF } else { 0x00 })
                            .collect()
                    })
                    .collect(),
            })
            .collect();
        Container {
            sb: Superblock {
                version_major: VERSION_MAJOR,
                version_minor: VERSION_MINOR,
                flags: 0,
                sample_rate_hz: rate,
                channels: ch as u8,
                channel_layout: 0,
                bit_order: 0,
                tier: 0,
                payload_bytes: pb as u32,
                frame_count: fr.len() as u64,
                total_bits_per_channel: (frames * pb * 8) as u64,
                index_offset: 0,
                context_k: 0,
            },
            frames: fr,
        }
    }

    #[test]
    fn frame_image_matches_the_internal_raw_and_fir_images() {
        let l = structured_container(2, 4096, 2, 2_822_400);
        let f = &l.frames[0];
        let raw_body: Vec<u8> = f.payload.concat();
        let mut raw_sb = l.sb.clone();
        raw_sb.flags = 0;
        let internal = frame_bytes(
            &raw_sb,
            f,
            None,
            false,
            false,
            true,
            &EncodeConfig::default(),
        );
        assert_eq!(frame_image(&raw_sb, f, &raw_body).unwrap(), internal);

        let mut fir_sb = l.sb.clone();
        fir_sb.flags = FLAG_PAYLOAD_CODEC | FLAG_FIR;
        let body = fir_frame_body(f, &fir_sb, false, true, &EncodeConfig::default());
        let image = frame_image(&fir_sb, f, &body).expect("fir image");
        let mut scratch = Frame {
            index: 0,
            entry_disparity: vec![0; 2],
            payload: vec![Vec::new(); 2],
        };
        crate::frame::decode_frame_image_into(&image, &fir_sb, None, &mut Vec::new(), &mut scratch)
            .expect("fir image decodes");
        assert_eq!(scratch.payload, f.payload);
    }

    #[test]
    fn fir_config_round_trips_and_stride_changes_bytes() {
        let l = structured_container(4, 4096, 2, 2_822_400);
        let mut a = EncodeConfig::default();
        let b = EncodeConfig {
            probs_stride: 1,
            ..EncodeConfig::default()
        };
        let ea = encode_fir_with_config(&l, false, false, &a);
        let eb = encode_fir_with_config(&l, false, false, &b);
        assert_ne!(ea, eb, "the sampled-fit stride must be observable");
        for bytes in [ea, eb] {
            let dec = decode(&bytes).expect("decode config");
            for (x, y) in l.frames.iter().zip(dec.frames.iter()) {
                assert_eq!(x.payload, y.payload);
            }
        }
        a.empirical_sigma = true;
        let ec = encode_fir_with_config(&l, false, false, &a);
        assert!(decode(&ec).is_ok());
    }

    #[test]
    fn try_encode_returns_err_instead_of_panicking() {
        let mut c = structured_container(1, 4096, 2, 2_822_400);
        c.sb.total_bits_per_channel = c.sb.total_bits_per_channel.saturating_add(1);
        assert!(try_encode(&c).is_err());
    }

    #[test]
    fn deflated_priors_round_trip_and_stamp_the_current_wire() {
        let l = structured_container(48, 4096, 2, 2_822_400);
        // A table with structure — a ramp, like a real one where P(0) varies
        // smoothly with the context. A uniform table is correctly not worth
        // deflating, so testing with one would prove nothing.
        let table: Vec<u8> = (0..(1usize << 16))
            .map(|i| ((i % 200) + 20) as u8)
            .collect();
        let raw = Priors {
            k: 16,
            mode: 1,
            table: table.clone(),
            deflated: false,
        };
        let defl = Priors {
            k: 16,
            mode: 1,
            table: table.clone(),
            deflated: true,
        };

        let raw_bytes = encode_core(&l, true, Some(&raw), false, false);
        let defl_bytes = encode_core(&l, true, Some(&defl), false, false);

        assert!(
            defl_bytes.len() + 4096 < raw_bytes.len(),
            "deflated table should save most of 64 KiB: {} vs {}",
            defl_bytes.len(),
            raw_bytes.len()
        );
        assert!(
            u16::from_le_bytes([defl_bytes[6], defl_bytes[7]]) >= TABLE_DEFLATE_MIN_MINOR,
            "a deflated table must stamp the current revision"
        );

        let dec = decode(&defl_bytes).expect("decode deflated");
        let priors = read_extension(&defl_bytes, &dec.sb)
            .expect("extension")
            .expect("priors present");
        assert!(priors.deflated, "reader must report the storage form");
        assert_eq!(priors.k, 16);
        assert_eq!(priors.table, table, "expanded table must match");
        for (a, b) in l.frames.iter().zip(dec.frames.iter()) {
            assert_eq!(a.payload, b.payload);
        }
    }

    #[test]
    fn corrupt_deflated_priors_is_an_error_not_a_panic() {
        // A v2 body with a table stream that cannot decode must return an error.
        let body = [2u8, 16, 1, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        let err = Priors::unpack(&body).expect_err("corrupt v2 accepted");
        assert!(!err.is_empty());
    }

    #[test]
    fn archive_caps_incompressible_prbs() {
        // 87 frames x 2 channels x 4096 bytes of the 31-bit PRBS the
        // a raw PRBS stream generated by an external tool. A large prior table can
        // shave a few KB off the frames but costs 256 KiB; the container-level
        // cap must reject it and fall back to the no-table baseline.
        let ch = 2usize;
        let pb = 4096usize;
        let total = 87 * ch * pb;
        let mut state = 0x1234_5678u32;
        let mut bytes = Vec::with_capacity(total);
        let mut acc = 0u8;
        let mut nbits = 0u8;
        while bytes.len() < total {
            let b1 = (state >> 30) & 1;
            let b2 = (state >> 27) & 1;
            let fb = b1 ^ b2;
            state = ((state << 1) | fb) & 0x7FFF_FFFF;
            acc = (acc << 1) | fb as u8;
            nbits += 1;
            if nbits == 8 {
                bytes.push(acc);
                acc = 0;
                nbits = 0;
            }
        }
        let mut frames = Vec::new();
        let mut pos = 0usize;
        for i in 0..87u32 {
            let payload: Vec<Vec<u8>> = (0..ch)
                .map(|_| {
                    let p = bytes[pos..pos + pb].to_vec();
                    pos += pb;
                    p
                })
                .collect();
            frames.push(Frame {
                index: i,
                entry_disparity: vec![0; ch],
                payload,
            });
        }
        let l = Container {
            sb: Superblock {
                version_major: VERSION_MAJOR,
                version_minor: VERSION_MINOR,
                flags: 0,
                sample_rate_hz: 2_822_400,
                channels: ch as u8,
                channel_layout: 0,
                bit_order: 0,
                tier: 0,
                payload_bytes: pb as u32,
                frame_count: frames.len() as u64,
                total_bits_per_channel: (frames.len() * pb * 8) as u64,
                index_offset: 0,
                context_k: 0,
            },
            frames,
        };
        let raw = encode_with(&l, false);
        let k8 = encode_with(&l, true);
        let floor = raw.len().min(k8.len());
        let (bytes, priors, k8_len) = archive(&l, false, false);
        assert_eq!(k8_len, k8.len(), "third value is the k=8 baseline");
        assert!(
            bytes.len() <= raw.len(),
            "archive {} > raw {}",
            bytes.len(),
            raw.len()
        );
        assert!(
            bytes.len() <= floor,
            "archive {} > floor {}",
            bytes.len(),
            floor
        );
        assert!(priors.is_none(), "a prior table won on incompressible data");
        let back = decode(&bytes).expect("decode archive");
        assert_eq!(back.frames.len(), l.frames.len());
        for (a, b) in back.frames.iter().zip(l.frames.iter()) {
            assert_eq!(a.payload, b.payload);
        }
        let (k18, p18) = archive_k(&l, 18, 1, false, false);
        assert!(
            k18.len() <= raw.len(),
            "k=18 {} > raw {}",
            k18.len(),
            raw.len()
        );
        assert!(p18.is_none(), "k=18 table should be dropped");
    }

    #[test]
    fn corrupted_superblock_is_rejected() {
        let l = Container {
            sb: Superblock {
                version_major: 0,
                version_minor: VERSION_MINOR,
                flags: 0,
                sample_rate_hz: 2_822_400,
                channels: 2,
                channel_layout: 0,
                bit_order: 0,
                tier: 0,
                payload_bytes: 64,
                frame_count: 0,
                total_bits_per_channel: 0,
                index_offset: 0,
                context_k: 0,
            },
            frames: vec![],
        };
        let mut enc = encode(&l);
        enc[12] ^= 0xFF; // sample rate
        assert!(decode(&enc).is_err());
    }

    #[test]
    fn decompressing_clears_the_codec_flag_and_index() {
        let pb = 512usize;
        let len = pb * 4;
        let a: Vec<u8> = (0..len).map(|i| (i * 37 % 251) as u8).collect();
        let b: Vec<u8> = (0..len).map(|i| (i * 91 % 253) as u8).collect();
        let l = from_planar(&[a, b], 2_822_400, pb, 0);
        let packed = encode_with(&l, true);
        assert_eq!(packed[8] & 1, 1, "codec flag set on the packed file");
        let dec = decode(&packed).expect("decode packed");
        let raw = encode_with(&dec, false);
        assert_eq!(raw[8] & 1, 0, "codec flag must be cleared");
        assert_eq!(u64::from_le_bytes(raw[40..48].try_into().unwrap()), 0);
        let back = decode(&raw).expect("decode raw");
        assert_eq!(back.frames.len(), l.frames.len());
        for (x, y) in l.frames.iter().zip(back.frames.iter()) {
            assert_eq!(x.payload, y.payload);
        }
    }

    #[test]
    fn capture_round_trips_arbitrary_bitstreams() {
        // 2 channels, 2.5 frames of unrelated bytes, including a short tail
        let pb = 512usize;
        let len = pb * 5 / 2;
        let ch0: Vec<u8> = (0..len).map(|i| (i * 37 % 251) as u8).collect();
        let ch1: Vec<u8> = (0..len).map(|i| (i * 91 % 253) as u8).collect();
        let l = from_planar(&[ch0.clone(), ch1.clone()], 22_579_200, pb, 1);
        assert_eq!(l.frames.len(), 3);
        assert_eq!(l.sb.total_bits_per_channel, (len as u64) * 8);
        let enc = encode(&l);
        let back = decode(&enc).expect("decode");
        assert_eq!(back.frames.len(), l.frames.len());
        for (a, b) in l.frames.iter().zip(back.frames.iter()) {
            assert_eq!(a.payload, b.payload);
        }
        // the tail frame is 0x69-padded, and nothing before it moved
        assert_eq!(&back.frames[0].payload[0][..], &ch0[..pb]);
        assert!(back.frames[2].payload[0][pb / 2..]
            .iter()
            .all(|&b| b == 0x69));
    }

    #[test]
    fn fir_writer_streams_a_hash_and_a_patch_chunk() {
        let dir = std::env::temp_dir().join(format!("container-firw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("live.ldsa");
        let p = path.to_str().unwrap();
        let pb = 4096usize;
        let mut w = FirWriter::create(p, 2_822_400, 2, 0, pb).unwrap();
        let mut frames = Vec::new();
        for f in 0..3u32 {
            let a: Vec<u8> = (0..pb)
                .map(|i| ((i as u32 * 37 + f * 11) % 251) as u8)
                .collect();
            let b: Vec<u8> = (0..pb)
                .map(|i| ((i as u32 * 91 + f * 7) % 253) as u8)
                .collect();
            w.push_frame(&[a.clone(), b.clone()]).unwrap();
            frames.push((a, b));
        }
        let mut ta = vec![0x96u8; 17];
        ta.resize(pb, 0x69);
        let mut tb = vec![0x69u8; 17];
        tb.resize(pb, 0x96);
        let patch = br#"{"schema_version":1,"kind":"private-patch"}"#;
        let rep = w
            .finish(
                Some((&[ta.clone(), tb.clone()], 17 * 8)),
                &[(*b"PRIV", &patch[..])],
            )
            .unwrap();
        assert_eq!(rep.frames, 4);

        let bytes = std::fs::read(&path).unwrap();
        let l = decode(&bytes).unwrap();
        assert_eq!(l.sb.version_minor, VERSION_MINOR);
        assert_eq!(l.sb.frame_count, 4);
        assert_eq!(l.sb.total_bits_per_channel, (3 * pb as u64 + 17) * 8);
        assert_eq!(l.frames[3].payload[0][..17], ta[..17]);
        assert_eq!(l.frames[3].payload[1][..17], tb[..17]);
        assert!(l.frames[3].payload[0][17..].iter().all(|&x| x == 0x69));

        let got = crate::canonical::read_hash(&bytes).unwrap().unwrap();
        let mut h = crate::canonical::AudioHasher::new((3 * pb as u64 + 17) * 8, 2, 0);
        for (a, b) in &frames {
            h.push_frame(&[a.clone(), b.clone()]);
        }
        h.push_frame(&[ta, tb]);
        assert_eq!(got, h.finish());

        assert_eq!(read_chunk_file(p, *b"PRIV").unwrap().unwrap(), patch);
        assert!(read_chunk_file(p, *b"NOPE").unwrap().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn disparity_counts_ones_minus_zeros() {
        assert_eq!(disparity(&[0xFF]), 8);
        assert_eq!(disparity(&[0x00]), -8);
        assert_eq!(disparity(&[0x69, 0x96]), 0);
    }

    #[test]
    fn header_length_follows_the_align_rule() {
        assert_eq!(header_len(1), 32); // 24 -> 32
        assert_eq!(header_len(2), 32); // 28 -> 32
        assert_eq!(header_len(3), 32); // 32 -> 32
        assert_eq!(header_len(4), 64); // 36 -> 64
        assert_eq!(header_len(8), 64); // 52 -> 64
    }
}

#[cfg(test)]
mod tag_stream_tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    fn archive() -> PathBuf {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors/base.dsf");
        let n = N.fetch_add(1, Ordering::SeqCst);
        let out = std::env::temp_dir().join(format!("ldsa-tag-{}-{n}.ldsa", std::process::id()));
        archive_streaming_fir_config(
            src.to_str().unwrap(),
            out.to_str().unwrap(),
            1,
            true,
            4096,
            true,
            &EncodeConfig::default(),
        )
        .unwrap();
        out
    }

    fn tag(len: usize, mul: usize) -> Vec<u8> {
        (0..len)
            .map(|i| (i.wrapping_mul(mul) & 0xFF) as u8)
            .collect()
    }

    #[test]
    fn file_range_attach_equals_slice_attach() {
        let body = tag(3 << 20, 31);
        let a = archive();
        let b = archive();
        attach_metadata_file(a.to_str().unwrap(), &body).unwrap();
        let src = b.with_extension("tag");
        std::fs::write(&src, &body).unwrap();
        attach_metadata_file_source(
            b.to_str().unwrap(),
            TagSource::FileRange {
                path: src.clone(),
                offset: 0,
                len: body.len() as u64,
            },
        )
        .unwrap();
        assert_eq!(
            std::fs::read(&a).unwrap(),
            std::fs::read(&b).unwrap(),
            "file-range attach differs from slice attach"
        );
        let _ = std::fs::remove_file(a);
        let _ = std::fs::remove_file(b);
        let _ = std::fs::remove_file(src);
    }

    #[test]
    fn attach_replaces_an_existing_tag() {
        let out = archive();
        let first = tag(1 << 20, 7);
        attach_metadata_file(out.to_str().unwrap(), &first).unwrap();
        let second = tag(2 << 20, 13);
        attach_metadata_file_source(out.to_str().unwrap(), TagSource::Slice(second.clone()))
            .unwrap();
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(read_metadata(&bytes).unwrap().unwrap(), second);
        let _ = std::fs::remove_file(out);
    }

    #[test]
    fn oversize_tag_is_refused_not_dropped() {
        let out = archive();
        let big = tag(EXT_MAX + 1, 3);
        let err = attach_metadata_file(out.to_str().unwrap(), &big).unwrap_err();
        assert!(err.contains("extension cap"), "unexpected error: {err}");
        let bytes = std::fs::read(&out).unwrap();
        assert!(
            read_metadata(&bytes).unwrap().is_none(),
            "cap refusal left a tag"
        );
        let _ = std::fs::remove_file(out);
    }

    #[test]
    fn raw_writer_does_not_accumulate_offsets() {
        let out = std::env::temp_dir().join(format!("ldsa-rw-{}.ldsa", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let mut w = RawWriter::create(out.to_str().unwrap(), 2_822_400, 2, 0, 0, 4096).unwrap();
        for _ in 0..8 {
            w.push_frame(&[vec![0u8; 4096], vec![0u8; 4096]]).unwrap();
            // The writer never emits an index; retaining one entry per frame
            // made memory grow with file length.
            assert!(w.offsets.is_empty(), "offsets grew to {}", w.offsets.len());
        }
        w.finish(None).unwrap();
        let _ = std::fs::remove_file(out);
    }
}
