//! The `.dsf` adapter: Sony's container in and out, and the bridge between it
//! and LDSA.
//!
//! This is the one audio-specific module in the crate. The frame and bridge
//! maths never look at it, so a non-audio transport (SDR, optical, a switching
//! stage) can use `format` directly and ignore this entirely.
//!
//! DSF details that matter and are easy to get wrong:
//!
//! * the data chunk size stops the audio before a trailing ID3v2 tag;
//! * `sample_count` is per channel and the final block is padded;
//! * unused sample data in a block is zero (0x00), not 0x69;
//! * bits-per-sample 1 is LSB-first, bits-per-sample 8 is MSB-first;
//! * `channel_type` is a layout, not just a count: quad and "4 channels" both
//!   have four channels, and 5.1 has six.

use std::fs;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};

use crate::format::{disparity, Container, Frame, Superblock, VERSION_MAJOR, VERSION_MINOR};

const DSF_BLOCK: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
pub struct Dsf {
    pub rate: u32,
    pub channels: usize,
    pub bits_per_channel: u64,
    /// DSF channel_type (1 mono, 2 stereo, 3 3ch, 4 quad, 5 4ch, 6 5ch, 7 5.1).
    pub channel_type: u32,
    /// 0 = bits-per-sample 1 (LSB-first); 1 = bits-per-sample 8 (MSB-first).
    pub bit_order: u8,
    pub planar: Vec<Vec<u8>>,
}

/// The default layout for a channel count when no source layout is available.
/// Four channels is genuinely ambiguous in DSF (quad vs 4-channel); this picks
/// quad. Callers that care should carry the source `channel_type`.
pub fn default_channel_type(channels: usize) -> Option<u32> {
    match channels {
        1 => Some(1),
        2 => Some(2),
        3 => Some(3),
        4 => Some(4),
        5 => Some(6),
        6 => Some(7),
        _ => None,
    }
}

pub(crate) fn channel_type_matches(channel_type: u32, channels: usize) -> bool {
    matches!(
        (channel_type, channels),
        (1, 1) | (2, 2) | (3, 3) | (4, 4) | (5, 4) | (6, 5) | (7, 6)
    )
}

pub fn read_dsf(path: &str) -> Result<Dsf, String> {
    let d = fs::read(path).map_err(|e| format!("{}: {}", path, e))?;
    parse_dsf(&d)
}

/// Parse a DSF from bytes. Kept separate from `read_dsf` so hostile-input tests
/// and fuzzers do not need a temporary file.
/// Parse a DSF file, keeping its ID3v2 tail (the bytes after the data chunk).
/// DSF points at that tag with `metadata_offset`; dropping it loses artwork and
/// track tags, which is exactly what a virtual `.dsf` must not do.
pub fn parse_dsf_with_meta(d: &[u8]) -> Result<(Dsf, Vec<u8>), String> {
    if d.len() < 92 || &d[0..4] != b"DSD " {
        return Err("not a DSF file".into());
    }
    // DSD chunk (28 bytes), fmt chunk at 28 (52 bytes), data chunk at 80.
    let dsd_size = u64::from_le_bytes(d[4..12].try_into().unwrap());
    if dsd_size != 28 {
        return Err(format!("DSD chunk size is {}, expected 28", dsd_size));
    }
    if &d[28..32] != b"fmt " {
        return Err("no fmt chunk".into());
    }
    let fmt_size = u64::from_le_bytes(d[32..40].try_into().unwrap());
    if fmt_size != 52 {
        return Err(format!("fmt chunk size is {}, expected 52", fmt_size));
    }
    let version = u32::from_le_bytes(d[40..44].try_into().unwrap());
    let format_id = u32::from_le_bytes(d[44..48].try_into().unwrap());
    let channel_type = u32::from_le_bytes(d[48..52].try_into().unwrap());
    let ch = u32::from_le_bytes(d[52..56].try_into().unwrap());
    let rate = u32::from_le_bytes(d[56..60].try_into().unwrap());
    let bits_per_sample = u32::from_le_bytes(d[60..64].try_into().unwrap());
    let bits = u64::from_le_bytes(d[64..72].try_into().unwrap());
    let block = u32::from_le_bytes(d[72..76].try_into().unwrap());
    let reserved = u32::from_le_bytes(d[76..80].try_into().unwrap());
    if version != 1 {
        return Err(format!("DSF version {} is not supported", version));
    }
    if format_id != 0 {
        return Err(format!("DSF format id {} is not DSD raw", format_id));
    }
    if bits_per_sample != 1 && bits_per_sample != 8 {
        return Err(format!(
            "DSF bits-per-sample {} is not 1 (LSB-first) or 8 (MSB-first)",
            bits_per_sample
        ));
    }
    let bit_order = if bits_per_sample == 1 { 0 } else { 1 };
    if reserved != 0 {
        return Err("DSF fmt reserved field is not zero".into());
    }
    if !(1..=6).contains(&ch) {
        return Err(format!("DSF channel count {} is outside 1..=6", ch));
    }
    let channels = ch as usize;
    if !channel_type_matches(channel_type, channels) {
        return Err(format!(
            "DSF channel_type {} does not match {} channels",
            channel_type, channels
        ));
    }
    if rate == 0 {
        return Err("DSF sample rate is zero".into());
    }
    if block == 0 || block > (1 << 20) {
        return Err(format!("DSF block size {} is invalid", block));
    }
    let block = block as usize;
    if &d[80..84] != b"data" {
        return Err("no data chunk".into());
    }
    let data_size = u64::from_le_bytes(d[84..92].try_into().unwrap());
    if data_size < 12 {
        return Err(format!(
            "DSF data chunk size {} is shorter than its header",
            data_size
        ));
    }
    let data_len = usize::try_from(data_size - 12).map_err(|_| "DSF data size overflows usize")?;
    let _data_end = 92usize
        .checked_add(data_len)
        .filter(|n| *n <= d.len())
        .ok_or("DSF data chunk runs past the end of the file")?;
    let per_block = block
        .checked_mul(channels)
        .ok_or("DSF block x channels overflows")?;
    if per_block == 0 || data_len % per_block != 0 {
        return Err(format!(
            "DSF data length {} is not a whole number of {}-byte blocks x {} channels",
            data_len, block, channels
        ));
    }
    let blocks = data_len / per_block;
    let expected_blocks = if bits == 0 {
        0
    } else {
        let block_bits = (block as u64)
            .checked_mul(8)
            .ok_or("DSF block size overflows")?;
        bits.div_ceil(block_bits)
    };
    if blocks as u64 != expected_blocks {
        return Err(format!(
            "DSF data holds {} blocks but sample_count needs {}",
            blocks, expected_blocks
        ));
    }
    let mut planar = vec![Vec::with_capacity(blocks * block); channels];
    let mut at = 92usize;
    for _ in 0..blocks {
        for (c, plane) in planar.iter_mut().enumerate() {
            let start = at + c * block;
            plane.extend_from_slice(&d[start..start + block]);
        }
        at += per_block;
    }
    let meta_offset = u64::from_le_bytes(d[20..28].try_into().unwrap());
    let metadata = if meta_offset == 0 {
        Vec::new()
    } else {
        let off = usize::try_from(meta_offset).map_err(|_| "DSF metadata offset overflows")?;
        // Match `read_metadata`/`tag_range`: the pointer must start inside the
        // file, not exactly at EOF (`off == d.len()` would be a zero-length
        // tag, which those readers reject as truncated/corrupt).
        if off < _data_end || off >= d.len() {
            return Err(format!("DSF metadata offset {off} is outside the file"));
        }
        d[off..].to_vec()
    };
    Ok((
        Dsf {
            rate,
            channels,
            bits_per_channel: bits,
            channel_type,
            bit_order,
            planar,
        },
        metadata,
    ))
}

/// End of the audio payload implied by the 92-byte DSF header.
///
/// A metadata pointer that lands before this points into the audio, not at a
/// tag. Accepting it copies the master into the archive as an "ID3v2" chunk,
/// which nearly doubles the file and can blow past `EXT_MAX`.
fn audio_end_of(head: &[u8; 92]) -> Result<u64, String> {
    if &head[0..4] != b"DSD " || &head[28..32] != b"fmt " || &head[80..84] != b"data" {
        return Err("not a DSF file".into());
    }
    let data_size = u64::from_le_bytes(head[84..92].try_into().unwrap());
    if data_size < 12 {
        return Err(format!(
            "DSF data chunk size {data_size} is shorter than its header"
        ));
    }
    Ok(80u64.saturating_add(data_size))
}

/// Read just the ID3v2 tail of a DSF file: the 28-byte header says where it
/// starts, so a tag can be carried into an archive without loading the audio.
pub fn read_metadata(path: &str) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut head = [0u8; 92];
    f.read_exact(&mut head)
        .map_err(|e| format!("{path}: {e}"))?;
    if &head[0..4] != b"DSD " {
        return Ok(Vec::new());
    }
    let off = u64::from_le_bytes(head[20..28].try_into().unwrap());
    if off == 0 {
        return Ok(Vec::new());
    }
    let data_end = audio_end_of(&head)?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    if off < data_end {
        return Err(format!(
            "{path}: DSF metadata offset {off} is inside the audio payload (ends at {data_end})"
        ));
    }
    if off >= size {
        return Err(format!(
            "{path}: DSF metadata offset {off} is at or past EOF {size}"
        ));
    }
    f.seek(SeekFrom::Start(off)).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    f.read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Offset and length of the ID3v2 tail, without reading a byte of it. This is
/// what lets a tag move from a DSF into a container, or back out, as a streamed
/// range rather than a buffer.
pub fn tag_range(path: &str) -> Result<Option<(u64, u64)>, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let len = f.metadata().map_err(|e| format!("{path}: {e}"))?.len();
    let mut head = [0u8; 92];
    f.read_exact(&mut head)
        .map_err(|e| format!("{path}: {e}"))?;
    if &head[0..4] != b"DSD " {
        return Ok(None);
    }
    let off = u64::from_le_bytes(head[20..28].try_into().unwrap());
    if off == 0 {
        return Ok(None);
    }
    // The pointer must clear the audio payload: `meta_offset = 1` used to be
    // accepted here while `parse_dsf_with_meta` rejected it, so the CLI would
    // copy the whole master in as "artwork".
    let data_end = audio_end_of(&head)?;
    if off < data_end {
        return Err(format!(
            "{path}: DSF metadata offset {off} is inside the audio payload (ends at {data_end})"
        ));
    }
    // A pointer at or past EOF means the file is truncated or the header is
    // corrupt. Treating it as "no tag" would silently drop metadata, so this
    // is an error — the same rule `read_dsf` and `read_metadata` apply.
    if off >= len {
        return Err(format!(
            "{path}: DSF metadata offset {off} is at or past EOF {len}"
        ));
    }
    Ok(Some((off, len - off)))
}

pub fn parse_dsf(d: &[u8]) -> Result<Dsf, String> {
    parse_dsf_with_meta(d).map(|(d, _)| d)
}

pub fn write_dsf(path: &str, dsf: &Dsf) -> Result<(), String> {
    write_dsf_with_meta(path, dsf, &[])
}

/// Write a DSF file plus an ID3v2 tail, with `metadata_offset` pointing at it.
/// `write_dsf` is this with an empty tail, so nothing that ignores tags changes.
pub fn write_dsf_with_meta(path: &str, dsf: &Dsf, metadata: &[u8]) -> Result<(), String> {
    if !(1..=6).contains(&dsf.channels) {
        return Err(format!("cannot write a {}-channel DSF", dsf.channels));
    }
    if dsf.rate == 0 {
        return Err("cannot write a DSF at zero rate".into());
    }
    if dsf.bit_order > 1 {
        return Err(format!("DSF bit order {} is not 0 or 1", dsf.bit_order));
    }
    if dsf.planar.len() != dsf.channels {
        return Err(format!(
            "DSF has {} channels but {} planar buffers",
            dsf.channels,
            dsf.planar.len()
        ));
    }
    let channel_type = if channel_type_matches(dsf.channel_type, dsf.channels) {
        dsf.channel_type
    } else {
        default_channel_type(dsf.channels)
            .ok_or_else(|| format!("no default DSF layout for {} channels", dsf.channels))?
    };
    let block = DSF_BLOCK;
    let bits = dsf.bits_per_channel;
    let block_bits = (block as u64) * 8;
    let blocks = if bits == 0 {
        0
    } else {
        bits.div_ceil(block_bits) as usize
    };
    let payload = blocks
        .checked_mul(block)
        .and_then(|n| n.checked_mul(dsf.channels))
        .ok_or("DSF payload size overflows")?;
    let mut out = Vec::with_capacity(92 + payload);

    let meta_off = if metadata.is_empty() { 0 } else { 92 + payload };
    out.extend_from_slice(b"DSD ");
    out.extend_from_slice(&28u64.to_le_bytes());
    out.extend_from_slice(&((92 + payload + metadata.len()) as u64).to_le_bytes());
    out.extend_from_slice(&(meta_off as u64).to_le_bytes());
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&52u64.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&channel_type.to_le_bytes());
    out.extend_from_slice(&(dsf.channels as u32).to_le_bytes());
    out.extend_from_slice(&dsf.rate.to_le_bytes());
    out.extend_from_slice(&if dsf.bit_order == 1 { 8u32 } else { 1u32 }.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(&(block as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&((12 + payload) as u64).to_le_bytes());

    for b in 0..blocks {
        for plane in &dsf.planar {
            let s = b * block;
            for k in 0..block {
                let bit_index = (s + k) as u64 * 8;
                let byte = if bit_index >= bits {
                    0u8 // DSF requires unused sample data to be zero
                } else {
                    let mut v = plane.get(s + k).copied().unwrap_or(0);
                    let used = bits.saturating_sub(bit_index);
                    if used < 8 {
                        v &= if dsf.bit_order == 1 {
                            // MSB-first: the unused samples are the low bits.
                            0xFFu8 << (8 - used as u32)
                        } else {
                            // LSB-first: the unused samples are the high bits.
                            (1u8 << used as u32) - 1
                        };
                    }
                    v
                };
                out.push(byte);
            }
        }
    }
    out.extend_from_slice(metadata);
    fs::write(path, out).map_err(|e| format!("{}: {}", path, e))
}

/// Streaming DSF writer: frames in, a valid DSF file out, with peak memory
/// bounded by one 4096-byte block per channel.
pub struct DsfWriter {
    out: BufWriter<File>,
    channels: usize,
    bit_order: u8,
    bits: u64,
    block: usize,
    blocks_written: u64,
    blocks_expected: u64,
    carry: Vec<Vec<u8>>,
    /// Where the trailing ID3v2 tag comes from. A file range is streamed at
    /// finish, so a 10 MB artwork block does not live in this struct.
    tag: crate::format::TagSource,
}

impl DsfWriter {
    pub fn create(
        path: &str,
        rate: u32,
        channels: usize,
        bit_order: u8,
        bits_per_channel: u64,
        channel_layout: u8,
        metadata: &[u8],
    ) -> Result<DsfWriter, String> {
        Self::create_with_tag(
            path,
            rate,
            channels,
            bit_order,
            bits_per_channel,
            channel_layout,
            crate::format::TagSource::Slice(metadata.to_vec()),
        )
    }

    /// [`DsfWriter::create`] with a tag that may be a streamed file range.
    pub fn create_with_tag(
        path: &str,
        rate: u32,
        channels: usize,
        bit_order: u8,
        bits_per_channel: u64,
        channel_layout: u8,
        tag: crate::format::TagSource,
    ) -> Result<DsfWriter, String> {
        if !(1..=6).contains(&channels) {
            return Err(format!("cannot write a {channels}-channel DSF"));
        }
        if rate == 0 {
            return Err("cannot write a DSF at zero rate".into());
        }
        if bit_order > 1 {
            return Err(format!("DSF bit order {bit_order} is not 0 or 1"));
        }
        let block = 4096usize;
        let block_bits = block as u64 * 8;
        let blocks_expected = if bits_per_channel == 0 {
            0
        } else {
            bits_per_channel.div_ceil(block_bits)
        };
        let payload = blocks_expected
            .checked_mul(block as u64)
            .and_then(|n| n.checked_mul(channels as u64))
            .ok_or("DSF payload size overflows")?;
        let meta_off = if tag.is_empty() { 0 } else { 92 + payload };
        let total = 92u64
            .checked_add(payload)
            .and_then(|n| n.checked_add(tag.len()))
            .ok_or("DSF file size overflows")?;
        let channel_type = if channel_type_matches(channel_layout as u32, channels) {
            channel_layout as u32
        } else {
            default_channel_type(channels)
                .ok_or_else(|| format!("no default DSF layout for {channels} channels"))?
        };
        let mut out = BufWriter::with_capacity(
            1 << 20,
            File::create(path).map_err(|e| format!("{path}: {e}"))?,
        );
        let mut h = Vec::with_capacity(92);
        h.extend_from_slice(b"DSD ");
        h.extend_from_slice(&28u64.to_le_bytes());
        h.extend_from_slice(&total.to_le_bytes());
        h.extend_from_slice(&meta_off.to_le_bytes());
        h.extend_from_slice(b"fmt ");
        h.extend_from_slice(&52u64.to_le_bytes());
        h.extend_from_slice(&1u32.to_le_bytes());
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(&channel_type.to_le_bytes());
        h.extend_from_slice(&(channels as u32).to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&1u32.to_le_bytes());
        h.extend_from_slice(&bits_per_channel.to_le_bytes());
        h.extend_from_slice(&(block as u32).to_le_bytes());
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&(12 + payload).to_le_bytes());
        out.write_all(&h).map_err(|e| e.to_string())?;
        Ok(DsfWriter {
            out,
            channels,
            bit_order,
            bits: bits_per_channel,
            block,
            blocks_written: 0,
            blocks_expected,
            carry: vec![Vec::new(); channels],
            tag,
        })
    }

    fn masked(&self, byte: u8, byte_index: u64) -> u8 {
        let bit = byte_index.saturating_mul(8);
        if bit >= self.bits {
            return 0;
        }
        let used = self.bits - bit;
        if used >= 8 {
            return byte;
        }
        byte & ((1u8 << used) - 1)
    }

    fn write_block(&mut self) -> Result<(), String> {
        // Every byte of this block is audio unless the block straddles the
        // final partial byte, so only that last block needs the per-byte mask.
        let start_bit = self.blocks_written * self.block as u64 * 8;
        let full = start_bit + self.block as u64 * 8 <= self.bits;
        for c in 0..self.channels {
            let mut block = vec![0u8; self.block];
            let take = self.carry[c].len().min(self.block);
            block[..take].copy_from_slice(&self.carry[c][..take]);
            self.carry[c].drain(..take);
            if !full {
                for (k, b) in block.iter_mut().enumerate() {
                    let byte_index = self.blocks_written * self.block as u64 + k as u64;
                    *b = self.masked(*b, byte_index);
                }
            }
            self.out.write_all(&block).map_err(|e| e.to_string())?;
        }
        self.blocks_written += 1;
        Ok(())
    }

    pub fn push_frame(&mut self, payload: &[Vec<u8>]) -> Result<(), String> {
        if payload.len() != self.channels {
            return Err(format!(
                "frame has {} channels, DSF writer has {}",
                payload.len(),
                self.channels
            ));
        }
        for (c, p) in payload.iter().enumerate() {
            if self.bit_order == 1 {
                // The archive's payloads follow the source DSDIFF's MSB-first
                // order; a DSF file is always LSB-first, so convert here.
                self.carry[c].extend(p.iter().map(|b| b.reverse_bits()));
            } else {
                self.carry[c].extend_from_slice(p);
            }
        }
        while self.carry.iter().all(|c| c.len() >= self.block)
            && self.blocks_written < self.blocks_expected
        {
            self.write_block()?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<(), String> {
        // Every byte of audio still owed must already be buffered. `write_block`
        // would otherwise fill a short carry with zeros, silently inventing
        // audio for a stream that ended early.
        //
        // The requirement is the remaining *audio* bytes, not the remaining
        // padded block capacity: a 512-byte capture is one 4 KiB DSF block, and
        // only 512 bytes of it carry audio. Both terms are clamped because
        // `push_frame` may already have flushed the final block (a 4096-byte
        // frame carrying a 1000-bit tail).
        let need = self
            .bits
            .div_ceil(8)
            .saturating_sub(self.blocks_written.saturating_mul(self.block as u64));
        for (c, carry) in self.carry.iter().enumerate() {
            if (carry.len() as u64) < need {
                return Err(format!(
                    "DSF writer is short on channel {c}: {} bytes buffered, {need} needed for the declared {}-bit length",
                    carry.len(),
                    self.bits
                ));
            }
        }
        while self.blocks_written < self.blocks_expected {
            self.write_block()?;
        }
        if !self.tag.is_empty() {
            let mut crc = 0u32;
            self.tag
                .write_to(&mut self.out, &mut crc)
                .map_err(|e| e.to_string())?;
        }
        self.out.flush().map_err(|e| e.to_string())
    }
}

/// Wrap a DSF stream in LDSA frames, byte-for-byte. `payload_bytes` defaults to
/// 4096 so one frame is one DSF block per channel at DSD64.
/// A DSF file read as a stream of 1-bit payloads, so a large master never has
/// to be held in memory.
///
/// The frames it yields are byte-for-byte the frames `from_dsf` builds from the
/// same file: the same 4096-byte slices, the same `0x69` padding on the last
/// frame, and the running disparity carried the same way. The equivalence test
/// in `tests/streaming.rs` holds the two to that.
pub struct DsfStream {
    reader: BufReader<File>,
    pub rate: u32,
    pub channels: usize,
    pub channel_type: u32,
    pub bit_order: u8,
    pub bits_per_channel: u64,
    block: usize,
    frames_left: u64,
    /// Per-channel carry: bytes read from blocks but not yet handed out.
    carry: Vec<Vec<u8>>,
    /// Set once the data chunk is exhausted for every channel.
    done: bool,
}

impl DsfStream {
    pub fn open(path: &str) -> Result<DsfStream, String> {
        let mut f = File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let mut head = [0u8; 92];
        f.read_exact(&mut head)
            .map_err(|_| format!("{path}: shorter than a DSF header"))?;
        // The same validation `parse_dsf` applies; kept in step by
        // `stream_header_matches_parse`.
        if &head[0..4] != b"DSD " {
            return Err("not a DSF file".into());
        }
        if u64::from_le_bytes(head[4..12].try_into().unwrap()) != 28 {
            return Err("DSD chunk size is not 28".into());
        }
        if &head[28..32] != b"fmt " {
            return Err("no fmt chunk".into());
        }
        if u64::from_le_bytes(head[32..40].try_into().unwrap()) != 52 {
            return Err("fmt chunk size is not 52".into());
        }
        if u32::from_le_bytes(head[40..44].try_into().unwrap()) != 1 {
            return Err("DSF version is not 1".into());
        }
        if u32::from_le_bytes(head[44..48].try_into().unwrap()) != 0 {
            return Err("DSF format id is not DSD raw".into());
        }
        let channel_type = u32::from_le_bytes(head[48..52].try_into().unwrap());
        let ch = u32::from_le_bytes(head[52..56].try_into().unwrap());
        let rate = u32::from_le_bytes(head[56..60].try_into().unwrap());
        let bits_per_sample = u32::from_le_bytes(head[60..64].try_into().unwrap());
        let bits = u64::from_le_bytes(head[64..72].try_into().unwrap());
        let block = u32::from_le_bytes(head[72..76].try_into().unwrap());
        if u32::from_le_bytes(head[76..80].try_into().unwrap()) != 0 {
            return Err("DSF fmt reserved field is not zero".into());
        }
        if !(1..=6).contains(&ch) {
            return Err(format!("DSF channel count {ch} is outside 1..=6"));
        }
        if bits_per_sample != 1 && bits_per_sample != 8 {
            return Err("DSF bits-per-sample is neither 1 nor 8".into());
        }
        if rate == 0 || block == 0 || block > (1 << 20) {
            return Err("DSF sample rate or block size is invalid".into());
        }
        let channels = ch as usize;
        if !channel_type_matches(channel_type, channels) {
            return Err(format!(
                "DSF channel_type {channel_type} does not match {channels} channels"
            ));
        }
        if &head[80..84] != b"data" {
            return Err("no data chunk".into());
        }
        let data_size = u64::from_le_bytes(head[84..92].try_into().unwrap());
        if data_size < 12 {
            return Err("DSF data chunk is shorter than its header".into());
        }
        // The header can declare far more audio than the file holds. Fail here
        // rather than reading until `read_exact` hits EOF mid-frame, so a
        // truncated master is a clean rejection, not a partial encode.
        let file_len = f.metadata().map_err(|e| e.to_string())?.len();
        let data_end = 80u64
            .checked_add(data_size)
            .ok_or("DSF data end overflows u64")?;
        if data_end > file_len {
            return Err(format!(
                "DSF data chunk ends at {data_end}, past EOF {file_len}"
            ));
        }
        let data_len = usize::try_from(data_size - 12).map_err(|_| "DSF data size overflows")?;
        let per_block = block as usize * channels;
        if data_len % per_block != 0 {
            return Err("DSF data is not a whole number of blocks".into());
        }
        let blocks = (data_len / per_block) as u64;
        let block_bits = block as u64 * 8;
        let expected_blocks = if bits == 0 {
            0
        } else {
            bits.div_ceil(block_bits)
        };
        if blocks != expected_blocks {
            return Err(format!(
                "DSF data holds {blocks} blocks but sample_count needs {expected_blocks}"
            ));
        }
        Ok(DsfStream {
            reader: BufReader::with_capacity(1 << 20, f),
            rate,
            channels,
            channel_type,
            bit_order: if bits_per_sample == 1 { 0 } else { 1 },
            bits_per_channel: bits,
            block: block as usize,
            frames_left: blocks,
            carry: vec![Vec::new(); channels],
            done: false,
        })
    }

    /// Next frame of `channels` x `payload_bytes`, or `None` at end of data.
    ///
    /// A short final frame is padded with the DSF-neutral `0x69`, exactly as
    /// `from_dsf` pads it.
    pub fn next_frame(&mut self, payload_bytes: usize) -> Result<Option<Vec<Vec<u8>>>, String> {
        if self.done {
            return Ok(None);
        }
        // Top up the carry until every channel has a full payload or the data
        // ends. One block feeds all channels at once, so blocks are read whole.
        while self.carry.iter().any(|c| c.len() < payload_bytes) && self.frames_left > 0 {
            let mut block = vec![0u8; self.block * self.channels];
            self.reader
                .read_exact(&mut block)
                .map_err(|e| format!("DSF data truncated: {e}"))?;
            for (c, carry) in self.carry.iter_mut().enumerate() {
                let at = c * self.block;
                carry.extend_from_slice(&block[at..at + self.block]);
            }
            self.frames_left -= 1;
        }
        if self.carry.iter().all(|c| c.is_empty()) {
            self.done = true;
            return Ok(None);
        }
        let mut payload = Vec::with_capacity(self.channels);
        for carry in self.carry.iter_mut() {
            let take = carry.len().min(payload_bytes);
            let mut v: Vec<u8> = carry.drain(..take).collect();
            v.resize(payload_bytes, 0x69);
            payload.push(v);
        }
        Ok(Some(payload))
    }
}

/// Stream a DSF file into an uncompressed LDSA container (LDSA-RAW).
///
/// Bounded memory: one frame plus the reader's 1 MiB block buffer. The channel
/// layout is stored only when the channel count cannot already imply it, the
/// same rule `from_dsf` applies, so streaming and in-memory output agree.
/// Returns `(bytes_written, frames)`.
pub fn write_raw_streaming(src: &str, out: &str, frame_bytes: usize) -> Result<(u64, u64), String> {
    write_raw_streaming_inner(src, out, frame_bytes, false)
}

/// Raw streaming writer that attaches the canonical `HASH` chunk. `convert`
/// uses this; the minimal `raw.ldsa` conformance vector stays HASH-free.
pub fn write_raw_streaming_hashed(
    src: &str,
    out: &str,
    frame_bytes: usize,
) -> Result<(u64, u64), String> {
    write_raw_streaming_inner(src, out, frame_bytes, true)
}

fn write_raw_streaming_inner(
    src: &str,
    out: &str,
    frame_bytes: usize,
    hashed: bool,
) -> Result<(u64, u64), String> {
    let mut stream = DsfStream::open(src)?;
    let ch = stream.channels;
    let default_layout = default_channel_type(ch).unwrap_or(0) as u8;
    let channel_layout = if channel_type_matches(stream.channel_type, ch)
        && stream.channel_type as u8 != default_layout
    {
        stream.channel_type as u8
    } else {
        0
    };
    let mut writer = crate::format::RawWriter::create(
        out,
        stream.rate,
        ch,
        channel_layout,
        stream.bit_order,
        frame_bytes,
    )?;
    let total_bits = stream.bits_per_channel;
    let mut hasher = crate::canonical::AudioHasher::new(total_bits, ch, stream.bit_order);
    let mut frames = 0u64;
    while let Some(frame) = stream.next_frame(frame_bytes)? {
        writer.push_frame(&frame)?;
        hasher.push_frame(&frame);
        frames += 1;
    }
    if frames == 0 {
        return Err("the recording is empty".into());
    }
    let digest = hasher.finish();
    // Pass the true bit count: the last frame is padded to `frame_bytes`, and
    // the writer must not record that padding as audio.
    if hashed {
        writer.finish_at(None, Some(&digest), Some(total_bits))
    } else {
        writer.finish_at(None, None, Some(total_bits))
    }
}

pub fn from_dsf(dsf: &Dsf, payload_bytes: usize) -> Container {
    let ch = dsf.channels;
    assert!((1..=255).contains(&ch), "DSF channel count out of range");
    assert!(payload_bytes > 0, "payload size must be positive");
    assert!(
        payload_bytes <= u32::MAX as usize,
        "payload size does not fit u32"
    );
    assert_eq!(dsf.planar.len(), ch, "planar buffers do not match channels");
    let total = dsf.bits_per_channel;
    // Only store a layout that the channel count cannot already imply. That
    // keeps ordinary mono/stereo/quad/5.1 DSF output byte-identical to the
    // pre-layout writer; the ambiguous 4ch (type 5) case is the one that
    // actually needs the byte.
    let default_layout = default_channel_type(ch).unwrap_or(0) as u8;
    let channel_layout =
        if channel_type_matches(dsf.channel_type, ch) && dsf.channel_type as u8 != default_layout {
            dsf.channel_type as u8
        } else {
            0
        };
    let mut frames = Vec::new();
    let mut off = 0usize;
    let mut idx = 0u32;
    let mut disp = vec![0i32; ch];
    loop {
        let mut payload = Vec::with_capacity(ch);
        let mut any = false;
        for c in 0..ch {
            let s = off.min(dsf.planar[c].len());
            let e = (off + payload_bytes).min(dsf.planar[c].len());
            if s < e {
                any = true;
            }
            let mut v = dsf.planar[c][s..e].to_vec();
            v.resize(payload_bytes, 0x69); // DC-neutral LDSA fill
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
        idx = idx.wrapping_add(1);
        off += payload_bytes;
    }
    let capacity = frames.len() as u64 * payload_bytes as u64 * 8;
    assert!(
        total <= capacity,
        "DSF sample count {} exceeds the {} bits its planar data holds",
        total,
        capacity
    );
    Container {
        sb: Superblock {
            version_major: VERSION_MAJOR,
            // Always write the current minor. `LAYOUT_MIN_MINOR` is the floor a
            // reader accepts for a non-zero layout, not the version a writer
            // should stamp; downgrading made a freshly written 4-channel file
            // claim to be revision 1.
            version_minor: VERSION_MINOR,
            flags: 0,
            sample_rate_hz: dsf.rate,
            channels: ch as u8,
            channel_layout,
            bit_order: dsf.bit_order,
            tier: 0,
            payload_bytes: payload_bytes as u32,
            frame_count: frames.len() as u64,
            total_bits_per_channel: total,
            index_offset: 0,
            context_k: 0,
        },
        frames,
    }
}

pub fn to_dsf(l: &Container) -> Dsf {
    let ch = l.sb.channels as usize;
    let mut planar = vec![Vec::new(); ch];
    for f in &l.frames {
        for c in 0..ch.min(f.payload.len()) {
            planar[c].extend_from_slice(&f.payload[c]);
        }
    }
    Dsf {
        rate: l.sb.sample_rate_hz,
        channels: ch,
        bits_per_channel: l.sb.total_bits_per_channel,
        channel_type: if channel_type_matches(l.sb.channel_layout as u32, ch) {
            l.sb.channel_layout as u32
        } else {
            default_channel_type(ch).unwrap_or(0)
        },
        bit_order: l.sb.bit_order,
        planar,
    }
}

#[cfg(test)]
mod writer_tests {
    use super::*;

    #[test]
    fn msb_payloads_are_converted_to_lsb_dsf_order() {
        // A DSDIFF-sourced archive carries MSB-first payloads. A DSF file is
        // always LSB-first, so the writer must reverse them (and must not lie
        // in `bitsPerSample` to signal the order).
        let p = std::env::temp_dir().join(format!("ldsa-writer-msb-{}.dsf", std::process::id()));
        let bits = 4096u64 * 8;
        let payload = vec![vec![0x2Du8; 4096], vec![0xA5u8; 4096]];
        let mut w =
            DsfWriter::create(p.to_str().unwrap(), 2_822_400, 2, 1, bits, 2, &[]).expect("create");
        w.push_frame(&payload).expect("push");
        w.finish().expect("finish");
        let d = read_dsf(p.to_str().unwrap()).expect("read");
        assert_eq!(d.bit_order, 0);
        assert_eq!(d.planar[0][0], 0x2Du8.reverse_bits());
        assert_eq!(d.planar[1][0], 0xA5u8.reverse_bits());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_partial_msb_byte_lands_in_the_low_bits() {
        let p = std::env::temp_dir().join(format!("ldsa-writer-tail-{}.dsf", std::process::id()));
        let bits = 4096u64 * 8 - 3; // five bits used in the last byte
        let mut last = vec![0u8; 4096];
        last[4095] = 0b1111_1000; // MSB-first: the used bits are at the top
        let payload = vec![last.clone(), last];
        let mut w =
            DsfWriter::create(p.to_str().unwrap(), 2_822_400, 2, 1, bits, 2, &[]).expect("create");
        w.push_frame(&payload).expect("push");
        w.finish().expect("finish");
        let d = read_dsf(p.to_str().unwrap()).expect("read");
        assert_eq!(d.planar[0][4095], 0b0001_1111);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn an_id3_tail_survives_a_dsf_round_trip() {
        let dsf = Dsf {
            rate: 2_822_400,
            channels: 2,
            bits_per_channel: 4096 * 8,
            channel_type: 2,
            bit_order: 0,
            planar: vec![vec![0xAA; 4096], vec![0x55; 4096]],
        };
        let tag = b"ID3\x04\x00\x00\x00\x00\x00\x0aTIT2fake-tag";
        let p = std::env::temp_dir().join(format!("container-id3-{}.dsf", std::process::id()));
        write_dsf_with_meta(p.to_str().unwrap(), &dsf, tag).expect("write");
        let bytes = std::fs::read(&p).expect("read");
        let (back, meta) = parse_dsf_with_meta(&bytes).expect("parse");
        assert_eq!(meta, tag);
        assert_eq!(back.planar, dsf.planar);
        let off = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
        assert_eq!(off as usize, bytes.len() - tag.len());
        let size = u64::from_le_bytes(bytes[12..20].try_into().unwrap());
        assert_eq!(size, bytes.len() as u64);

        // Without a tail the offset stays zero and the file is unchanged.
        let p2 =
            std::env::temp_dir().join(format!("container-id3-none-{}.dsf", std::process::id()));
        write_dsf(p2.to_str().unwrap(), &dsf).expect("write");
        let b2 = std::fs::read(&p2).expect("read");
        assert_eq!(u64::from_le_bytes(b2[20..28].try_into().unwrap()), 0);
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&p2);
    }
}

#[cfg(test)]
mod tag_range_tests {
    use super::*;
    use std::path::PathBuf;

    fn vector(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/vectors")
            .join(name)
    }

    #[test]
    fn a_zero_pointer_means_no_tag() {
        assert_eq!(
            tag_range(vector("base.dsf").to_str().unwrap()).unwrap(),
            None
        );
    }

    #[test]
    fn a_tag_is_reported_as_a_range() {
        let (off, len) = tag_range(vector("base-tagged.dsf").to_str().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!((off, len), (32860, 4010));
    }

    #[test]
    fn a_pointer_past_eof_is_an_error_not_an_empty_tag() {
        let d = read_dsf(vector("base.dsf").to_str().unwrap()).unwrap();
        let out = std::env::temp_dir().join(format!("ldsa-trunc-{}.dsf", std::process::id()));
        write_dsf_with_meta(out.to_str().unwrap(), &d, b"TAG").unwrap();
        let mut bytes = std::fs::read(&out).unwrap();
        let n = bytes.len() as u64;
        bytes[20..28].copy_from_slice(&(n + 4096).to_le_bytes());
        std::fs::write(&out, &bytes).unwrap();
        let got = tag_range(out.to_str().unwrap());
        let _ = std::fs::remove_file(&out);
        assert!(
            got.is_err(),
            "pointer past EOF must be rejected, got {got:?}"
        );
    }
}
