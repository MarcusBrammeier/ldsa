//! Minimal DSDIFF (`.dff`) ingest.
//!
//! DSDIFF stores the same 1-bit DSD samples as DSF but in a different wrapper:
//! a `FRM8` form containing `PROP` (`SND `) metadata and one `DSD ` audio
//! chunk. The audio bytes are channel-interleaved and MSB-first; DSF is
//! block-planar and (for 1-bit) LSB-first. This adapter deinterleaves the DSD
//! chunk and records `bit_order = 1`, so the rest of the codec walks it in the
//! same chronological order as a DSF source.
//!
//! Deliberately not supported: DST-compressed DSDIFF, unknown compression
//! types, and files with a chunk length of `u64::MAX` (streaming/unknown size).
//! Those return an explicit error rather than guessing.

use std::fs;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};

use crate::dsf::{default_channel_type, from_dsf, Dsf};
use crate::format::{Container, TagSource};

/// Parse a DSDIFF file into the same planar model used by the DSF adapter.
pub fn parse_dff(bytes: &[u8]) -> Result<Dsf, String> {
    if bytes.len() < 16 || &bytes[0..4] != b"FRM8" {
        return Err("not a DSDIFF file".into());
    }
    let form_size = be_u64(&bytes[4..12]).ok_or("truncated FRM8 size")?;
    if form_size > (bytes.len() - 12) as u64 {
        return Err("FRM8 size runs past the file".into());
    }
    if &bytes[12..16] != b"DSD " {
        return Err("FRM8 form type is not DSD ".into());
    }

    let mut rate: Option<u32> = None;
    let mut channels: Option<usize> = None;
    let mut compression: Option<[u8; 4]> = None;
    let mut data: Option<&[u8]> = None;

    let mut pos = 16usize;
    let form_size =
        usize::try_from(form_size).map_err(|_| "DSDIFF form size does not fit this platform")?;
    let end = 12usize
        .checked_add(form_size)
        .ok_or("DSDIFF form size overflows")?;
    while pos + 12 <= end {
        let id = &bytes[pos..pos + 4];
        let size = be_u64(&bytes[pos + 4..pos + 12]).ok_or("truncated chunk size")?;
        if size == u64::MAX {
            return Err("DSDIFF chunk with unknown size is not supported".into());
        }
        let size =
            usize::try_from(size).map_err(|_| "DSDIFF chunk size does not fit this platform")?;
        let body_start = pos + 12;
        let body_end = body_start
            .checked_add(size)
            .ok_or("DSDIFF chunk size overflows")?;
        if body_end > end || body_end > bytes.len() {
            return Err("DSDIFF chunk runs past the form".into());
        }
        let body = &bytes[body_start..body_end];
        match id {
            b"PROP" => {
                if body.len() < 4 || &body[0..4] != b"SND " {
                    return Err("PROP is not a SND property chunk".into());
                }
                parse_snd_props(&body[4..], &mut rate, &mut channels, &mut compression)?;
            }
            b"DSD " if data.is_none() => data = Some(body),
            _ => {}
        }
        // Chunks are padded to an even byte boundary; the size excludes pad.
        pos = body_end + (size & 1);
    }

    let rate = rate.ok_or("DSDIFF has no FS sample-rate chunk")?;
    if rate == 0 {
        return Err("DSDIFF sample rate is zero".into());
    }
    let channels = channels.ok_or("DSDIFF has no CHNL chunk")?;
    if !(1..=6).contains(&channels) {
        return Err(format!("DSDIFF channel count {channels} is outside 1..=6"));
    }
    let comp = compression.ok_or("DSDIFF has no CMPR chunk")?;
    if &comp != b"DSD " {
        return Err(format!(
            "DSDIFF compression {:?} is not uncompressed DSD",
            String::from_utf8_lossy(&comp)
        ));
    }
    let data = data.ok_or("DSDIFF has no DSD audio chunk")?;
    if data.len() % channels != 0 {
        return Err(format!(
            "DSDIFF DSD data length {} is not a multiple of {} channels",
            data.len(),
            channels
        ));
    }
    if data.is_empty() {
        return Err("DSDIFF has an empty DSD chunk".into());
    }

    // DSDIFF is byte-interleaved: L R L R ... (and so on for >2 channels).
    let mut planar = vec![Vec::with_capacity(data.len() / channels); channels];
    for (i, &b) in data.iter().enumerate() {
        planar[i % channels].push(b);
    }
    let bits_per_channel = (data.len() / channels) as u64 * 8;
    let channel_type = default_channel_type(channels).unwrap_or(0);
    Ok(Dsf {
        rate,
        channels,
        bits_per_channel,
        channel_type,
        // DSDIFF DSD is MSB-first. The container records that; unpack emits a
        // normal DSF with the bit order converted by the DSF writer.
        bit_order: 1,
        planar,
    })
}

fn parse_snd_props(
    body: &[u8],
    rate: &mut Option<u32>,
    channels: &mut Option<usize>,
    compression: &mut Option<[u8; 4]>,
) -> Result<(), String> {
    let mut pos = 0usize;
    while pos + 12 <= body.len() {
        let id = &body[pos..pos + 4];
        let size = be_u64(&body[pos + 4..pos + 12]).ok_or("truncated SND chunk size")?;
        if size == u64::MAX {
            return Err("DSDIFF SND chunk with unknown size".into());
        }
        let size =
            usize::try_from(size).map_err(|_| "SND chunk size does not fit this platform")?;
        let start = pos + 12;
        let end = start.checked_add(size).ok_or("SND chunk size overflows")?;
        if end > body.len() {
            return Err("SND chunk runs past PROP".into());
        }
        let p = &body[start..end];
        match id {
            b"FS  " => {
                if p.len() != 4 {
                    return Err("FS chunk must be four bytes".into());
                }
                *rate = Some(u32::from_be_bytes(p.try_into().unwrap()));
            }
            b"CHNL" => {
                if p.len() < 2 {
                    return Err("CHNL chunk is truncated".into());
                }
                let n = u16::from_be_bytes([p[0], p[1]]) as usize;
                if p.len() != 2 + n * 4 {
                    return Err("CHNL channel-id table has the wrong length".into());
                }
                *channels = Some(n);
            }
            b"CMPR" => {
                if p.len() < 4 {
                    return Err("CMPR chunk is truncated".into());
                }
                *compression = Some(p[0..4].try_into().unwrap());
            }
            _ => {}
        }
        pos = end + (size & 1);
    }
    Ok(())
}

fn be_u64(b: &[u8]) -> Option<u64> {
    (b.len() >= 8).then(|| u64::from_be_bytes(b[..8].try_into().unwrap()))
}

pub fn read_dff(path: &str) -> Result<Dsf, String> {
    let bytes = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    parse_dff(&bytes)
}

pub fn from_dff(d: &Dsf, frame_bytes: usize) -> Container {
    from_dsf(d, frame_bytes)
}

// ---------------------------------------------------------------------------
// Streaming header + writer
// ---------------------------------------------------------------------------

/// A parsed DSDIFF header without the audio body.
#[derive(Clone, Debug, PartialEq)]
pub struct DffHeader {
    pub rate: u32,
    pub channels: usize,
    pub channel_type: u32,
    pub compression: [u8; 4],
    /// Absolute offset of the first audio byte.
    pub data_off: u64,
    /// Audio bytes in the `DSD ` chunk, interleaved across channels.
    pub data_len: u64,
}

impl DffHeader {
    pub fn bytes_per_channel(&self) -> u64 {
        self.data_len / self.channels as u64
    }

    pub fn total_bits_per_channel(&self) -> u64 {
        self.bytes_per_channel() * 8
    }
}

/// Bounded-memory reader over the `DSD ` audio chunk.
///
/// The header is parsed with seeks; only one `frame_bytes`-per-channel block is
/// ever held. The source is byte-interleaved and MSB-first, so `bit_order` is
/// always 1 and the frame planes are de-interleaved here.
pub struct DffStream {
    f: fs::File,
    pub rate: u32,
    pub channels: usize,
    pub bit_order: u8,
    pub bytes_per_channel: u64,
    pub total_bits_per_channel: u64,
    data_len: u64,
    read: u64,
}

impl DffStream {
    pub fn open(path: &str) -> Result<Self, String> {
        let mut f = fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let h = parse_header(&mut f)?;
        f.seek(SeekFrom::Start(h.data_off))
            .map_err(|e| format!("{path}: {e}"))?;
        Ok(Self {
            f,
            rate: h.rate,
            channels: h.channels,
            bit_order: 1,
            bytes_per_channel: h.bytes_per_channel(),
            total_bits_per_channel: h.total_bits_per_channel(),
            data_len: h.data_len,
            read: 0,
        })
    }

    /// Read the next `frame_bytes` per channel, de-interleaving the source.
    /// The final frame is padded to `frame_bytes` with `0x69`; callers use the
    /// true `total_bits_per_channel` to trim it.
    pub fn next_frame(&mut self, frame_bytes: usize) -> Result<Option<Vec<Vec<u8>>>, String> {
        if frame_bytes == 0 {
            return Err("frame size is zero".into());
        }
        if self.read >= self.data_len {
            return Ok(None);
        }
        let ch = self.channels;
        let consumed_per_ch = self.read / ch as u64;
        let remaining = self.bytes_per_channel - consumed_per_ch;
        let take = remaining.min(frame_bytes as u64) as usize;
        let mut inter = vec![0u8; take * ch];
        self.f
            .read_exact(&mut inter)
            .map_err(|e| format!("DSDIFF audio: {e}"))?;
        self.read += inter.len() as u64;
        let mut planes = vec![Vec::with_capacity(frame_bytes); ch];
        for (i, &b) in inter.iter().enumerate() {
            planes[i % ch].push(b);
        }
        if take < frame_bytes {
            for p in &mut planes {
                p.resize(frame_bytes, 0x69);
            }
        }
        Ok(Some(planes))
    }
}

/// Parse only the DSDIFF header, seeking over chunk bodies instead of reading
/// them. Opening a 1 GB `.dff` costs a handful of small reads, not a 1 GB
/// allocation — the property the player needs to start in a millisecond.
pub fn parse_header<R: Read + Seek>(r: &mut R) -> Result<DffHeader, String> {
    let mut h = [0u8; 16];
    r.read_exact(&mut h).map_err(|e| format!("DSDIFF: {e}"))?;
    if &h[0..4] != b"FRM8" {
        return Err("not a DSDIFF file".into());
    }
    let form_size = u64::from_be_bytes(h[4..12].try_into().unwrap());
    if form_size < 4 {
        return Err("DSDIFF form is too short".into());
    }
    if &h[12..16] != b"DSD " {
        return Err("FRM8 form type is not DSD ".into());
    }
    let end = form_size
        .checked_add(12)
        .ok_or("DSDIFF form size overflows")?;
    // Seeking past EOF succeeds on POSIX and on `Cursor`, so a 102-byte file
    // claiming a 100 MB DSD chunk used to parse cleanly. Compare the declared
    // form against the physical stream length before trusting either.
    let file_len = r
        .seek(SeekFrom::End(0))
        .map_err(|e| format!("DSDIFF: {e}"))?;
    r.seek(SeekFrom::Start(0))
        .map_err(|e| format!("DSDIFF: {e}"))?;
    if end > file_len {
        return Err(format!(
            "DSDIFF form claims {end} bytes but the file is {file_len}"
        ));
    }

    let mut rate: Option<u32> = None;
    let mut channels: Option<usize> = None;
    let mut compression: Option<[u8; 4]> = None;
    let mut data: Option<(u64, u64)> = None;

    let mut pos = 16u64;
    let mut buf = [0u8; 12];
    let mut chunks = 0usize;
    while pos + 12 <= end {
        chunks += 1;
        if chunks > MAX_DFF_CHUNKS {
            return Err("DSDIFF has implausibly many top-level chunks".into());
        }
        r.seek(SeekFrom::Start(pos))
            .map_err(|e| format!("DSDIFF: {e}"))?;
        r.read_exact(&mut buf).map_err(|e| format!("DSDIFF: {e}"))?;
        let id = &buf[0..4];
        let size = u64::from_be_bytes(buf[4..12].try_into().unwrap());
        if size == u64::MAX {
            return Err("DSDIFF chunk with unknown size is not supported".into());
        }
        let body = pos + 12;
        let body_end = body
            .checked_add(size)
            .ok_or("DSDIFF chunk size overflows")?;
        if body_end > end {
            return Err("DSDIFF chunk runs past the form".into());
        }
        match id {
            b"PROP" => {
                // Property chunks are tens of bytes. A hostile multi-gigabyte
                // one is refused rather than allocated.
                if size > (1 << 20) {
                    return Err("PROP chunk is implausibly large".into());
                }
                let mut b = vec![0u8; size as usize];
                r.read_exact(&mut b).map_err(|e| format!("DSDIFF: {e}"))?;
                if b.len() < 4 || &b[0..4] != b"SND " {
                    return Err("PROP is not a SND property chunk".into());
                }
                parse_snd_props(&b[4..], &mut rate, &mut channels, &mut compression)?;
            }
            b"DSD " if data.is_none() => {
                data = Some((body, size));
            }
            _ => {}
        }
        // Chunks are padded to an even byte boundary; the size excludes pad.
        pos = body_end + (size & 1);
    }

    let rate = rate.ok_or("DSDIFF has no FS sample-rate chunk")?;
    if rate == 0 {
        return Err("DSDIFF sample rate is zero".into());
    }
    let channels = channels.ok_or("DSDIFF has no CHNL chunk")?;
    if !(1..=6).contains(&channels) {
        return Err(format!("DSDIFF channel count {channels} is outside 1..=6"));
    }
    let comp = compression.ok_or("DSDIFF has no CMPR chunk")?;
    if &comp != b"DSD " {
        return Err(format!(
            "DSDIFF compression {:?} is not uncompressed DSD",
            String::from_utf8_lossy(&comp)
        ));
    }
    let (data_off, data_len) = data.ok_or("DSDIFF has no DSD audio chunk")?;
    if data_len == 0 {
        return Err("DSDIFF has an empty DSD chunk".into());
    }
    if data_len % channels as u64 != 0 {
        return Err(format!(
            "DSDIFF DSD data length {data_len} is not a multiple of {channels} channels"
        ));
    }
    Ok(DffHeader {
        rate,
        channels,
        channel_type: default_channel_type(channels).unwrap_or(0),
        compression: comp,
        data_off,
        data_len,
    })
}

fn push_chunk(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(body.len() as u64).to_be_bytes());
    out.extend_from_slice(body);
    if body.len() & 1 != 0 {
        out.push(0);
    }
}

/// A top-level chunk walk is O(chunks); without a cap a crafted file with
/// millions of zero-length chunks could spin a parser indefinitely.
const MAX_DFF_CHUNKS: usize = 4096;

/// Offset and length of the `ID3 ` chunk inside a DSDIFF form, without reading
/// the audio. DSDIFF tags live in a top-level chunk, unlike DSF's tail pointer.
pub fn tag_range(path: &str) -> Result<Option<(u64, u64)>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut h = [0u8; 16];
    f.read_exact(&mut h).map_err(|e| format!("DSDIFF: {e}"))?;
    if &h[0..4] != b"FRM8" {
        return Err("not a DSDIFF file".into());
    }
    let form_size = u64::from_be_bytes(h[4..12].try_into().unwrap());
    let end = form_size
        .checked_add(12)
        .ok_or("DSDIFF form size overflows")?;
    if end > len {
        return Err(format!(
            "DSDIFF form claims {end} bytes but the file is {len}"
        ));
    }
    let mut pos = 16u64;
    let mut buf = [0u8; 12];
    let mut chunks = 0usize;
    while pos + 12 <= end {
        chunks += 1;
        if chunks > MAX_DFF_CHUNKS {
            return Err("DSDIFF has implausibly many top-level chunks".into());
        }
        f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
        f.read_exact(&mut buf).map_err(|e| format!("DSDIFF: {e}"))?;
        let size = u64::from_be_bytes(buf[4..12].try_into().unwrap());
        if size == u64::MAX {
            return Err("DSDIFF chunk with unknown size is not supported".into());
        }
        let body = pos + 12;
        let body_end = body
            .checked_add(size)
            .ok_or("DSDIFF chunk size overflows")?;
        if body_end > end {
            return Err("DSDIFF chunk runs past the form".into());
        }
        if &buf[0..4] == b"ID3 " {
            return Ok(Some((body, size)));
        }
        pos = body_end + (size & 1);
    }
    Ok(None)
}

fn channel_ids(channels: usize) -> Vec<u8> {
    let mut ids = Vec::with_capacity(2 + channels * 4);
    ids.extend_from_slice(&(channels as u16).to_be_bytes());
    // DSDIFF channel identifiers are positional and must match the DSF layout
    // order (L, R, C, ...). The centre channel is `C` padded to four bytes;
    // `C000` is not a DSDIFF 1.5 identifier.
    let names: &[&[u8; 4]] = match channels {
        1 => &[b"C   "],
        2 => &[b"SLFT", b"SRGT"],
        3 => &[b"MLFT", b"MRGT", b"C   "],
        4 => &[b"MLFT", b"MRGT", b"SLFT", b"SRGT"],
        5 => &[b"MLFT", b"MRGT", b"C   ", b"SLFT", b"SRGT"],
        6 => &[b"MLFT", b"MRGT", b"C   ", b"LFE ", b"LS  ", b"RS  "],
        _ => &[],
    };
    for c in 0..channels {
        ids.extend_from_slice(names.get(c).copied().unwrap_or(b"C   "));
    }
    ids
}

/// Streaming DSDIFF writer: the header and the DSD chunk length are known from
/// the superblock, so audio can be written frame by frame without building the
/// whole interleaved body in memory.
pub struct DffWriter {
    w: BufWriter<fs::File>,
    channels: usize,
    bit_order: u8,
    total_bits: u64,
    written_bits: u64,
    audio_bytes: u64,
    written_audio: u64,
    tag: TagSource,
    tag_len: u64,
}

impl DffWriter {
    pub fn create(
        path: &str,
        rate: u32,
        channels: usize,
        bit_order: u8,
        total_bits_per_channel: u64,
    ) -> Result<Self, String> {
        Self::create_with_tag(
            path,
            rate,
            channels,
            bit_order,
            total_bits_per_channel,
            TagSource::Empty,
        )
    }

    /// As [`DffWriter::create`], plus a trailing `ID3 ` chunk copied from
    /// `tag`. The chunk is inside `FRM8`, where DSDIFF readers look for it.
    pub fn create_with_tag(
        path: &str,
        rate: u32,
        channels: usize,
        bit_order: u8,
        total_bits_per_channel: u64,
        tag: TagSource,
    ) -> Result<Self, String> {
        if !(1..=6).contains(&channels) {
            return Err(format!("cannot write a {channels}-channel DSDIFF"));
        }
        if rate == 0 {
            return Err("cannot write a DSDIFF at zero rate".into());
        }
        if bit_order > 1 {
            return Err(format!("DSDIFF bit order {bit_order} is not 0 or 1"));
        }
        if total_bits_per_channel == 0 {
            return Err("cannot write a DSDIFF with no audio".into());
        }
        // The writer streams the audio body, so the length stays u64 and is
        // not narrowed to usize (a >4 GiB channel is legal on 64-bit).
        let bpc = total_bits_per_channel.div_ceil(8);
        let audio_len = bpc
            .checked_mul(channels as u64)
            .ok_or("DSDIFF audio length overflows")?;
        let ch = channels;
        let mut form = Vec::new();
        form.extend_from_slice(b"DSD ");
        push_chunk(&mut form, b"FVER", &0x0105_0000u32.to_be_bytes());
        let mut prop = Vec::new();
        prop.extend_from_slice(b"SND ");
        push_chunk(&mut prop, b"FS  ", &rate.to_be_bytes());
        push_chunk(&mut prop, b"CHNL", &channel_ids(ch));
        let mut cmpr = Vec::new();
        cmpr.extend_from_slice(b"DSD ");
        cmpr.push(3);
        cmpr.extend_from_slice(b"DSD");
        push_chunk(&mut prop, b"CMPR", &cmpr);
        push_chunk(&mut form, b"PROP", &prop);
        // `form` now holds the form type and metadata; the DSD chunk header is
        // accounted for in `form_size` but written separately so its body can
        // stream.
        let tag_len = tag.len();
        let tag_bytes = if tag_len > 0 {
            12u64
                .checked_add(tag_len)
                .and_then(|n| n.checked_add(tag_len & 1))
                .ok_or("DSDIFF tag length overflows")?
        } else {
            0
        };
        let form_size = (form.len() as u64)
            .checked_add(12)
            .and_then(|n| n.checked_add(audio_len))
            .and_then(|n| n.checked_add(audio_len & 1))
            .and_then(|n| n.checked_add(tag_bytes))
            .ok_or("DSDIFF size overflows")?;
        let mut w = BufWriter::new(fs::File::create(path).map_err(|e| format!("{path}: {e}"))?);
        w.write_all(b"FRM8").map_err(|e| e.to_string())?;
        w.write_all(&form_size.to_be_bytes())
            .map_err(|e| e.to_string())?;
        w.write_all(&form).map_err(|e| e.to_string())?;
        w.write_all(b"DSD ").map_err(|e| e.to_string())?;
        w.write_all(&audio_len.to_be_bytes())
            .map_err(|e| e.to_string())?;
        Ok(Self {
            w,
            channels,
            bit_order,
            total_bits: total_bits_per_channel,
            written_bits: 0,
            audio_bytes: audio_len,
            written_audio: 0,
            tag,
            tag_len,
        })
    }

    /// Write one LDSA frame's per-channel payloads. The final frame may be
    /// shorter than `payload_bytes`; only the bytes that carry real bits are
    /// emitted, and their unused tail bits are masked exactly as `write_dff`
    /// does.
    pub fn push_frame(&mut self, payload: &[Vec<u8>]) -> Result<(), String> {
        if payload.len() != self.channels {
            return Err(format!(
                "DSDIFF frame has {} channels, expected {}",
                payload.len(),
                self.channels
            ));
        }
        let remaining = self.total_bits - self.written_bits;
        if remaining == 0 {
            return Err("DSDIFF frame after the final bit".into());
        }
        let take = usize::try_from(remaining.div_ceil(8))
            .unwrap_or(usize::MAX)
            .min(payload[0].len());
        if take == 0 {
            return Err("DSDIFF frame is empty".into());
        }
        let mut row = Vec::with_capacity(take * self.channels);
        for b in 0..take {
            let used = remaining.saturating_sub(b as u64 * 8);
            for plane in payload {
                if plane.len() < take {
                    return Err("DSDIFF frame channel is short".into());
                }
                let mut v = plane[b];
                if used < 8 {
                    v &= if self.bit_order == 1 {
                        0xFFu8 << (8 - used as u32)
                    } else {
                        (1u8 << used as u32) - 1
                    };
                }
                if self.bit_order == 0 {
                    v = v.reverse_bits();
                }
                row.push(v);
            }
        }
        self.w.write_all(&row).map_err(|e| e.to_string())?;
        self.written_bits += (take as u64 * 8).min(remaining);
        self.written_audio += row.len() as u64;
        Ok(())
    }

    pub fn finish(mut self) -> Result<(), String> {
        if self.written_bits != self.total_bits {
            return Err(format!(
                "DSDIFF ended after {} of {} bits",
                self.written_bits, self.total_bits
            ));
        }
        if self.written_audio != self.audio_bytes {
            return Err(format!(
                "DSDIFF wrote {} of {} audio bytes",
                self.written_audio, self.audio_bytes
            ));
        }
        if self.audio_bytes & 1 != 0 {
            self.w.write_all(&[0]).map_err(|e| e.to_string())?;
        }
        if self.tag_len > 0 {
            let tag = std::mem::replace(&mut self.tag, TagSource::Empty);
            self.w.write_all(b"ID3 ").map_err(|e| e.to_string())?;
            self.w
                .write_all(&self.tag_len.to_be_bytes())
                .map_err(|e| e.to_string())?;
            let mut unused_crc = 0u32;
            tag.write_to(&mut self.w, &mut unused_crc)
                .map_err(|e| e.to_string())?;
            if self.tag_len & 1 != 0 {
                self.w.write_all(&[0]).map_err(|e| e.to_string())?;
            }
        }
        self.w.flush().map_err(|e| e.to_string())
    }
}

/// Write a `.dff` (uncompressed DSDIFF). Input bytes are taken in their own
/// bit order and emitted MSB-first, which is what DSDIFF stores.
pub fn write_dff(path: &str, dsf: &Dsf) -> Result<(), String> {
    write_dff_with_meta(path, dsf, &[])
}

/// Write a `.dff` plus an `ID3 ` chunk, the DSDIFF tag the format allows.
pub fn write_dff_with_meta(path: &str, dsf: &Dsf, metadata: &[u8]) -> Result<(), String> {
    if !(1..=6).contains(&dsf.channels) {
        return Err(format!("cannot write a {}-channel DSDIFF", dsf.channels));
    }
    if dsf.rate == 0 {
        return Err("cannot write a DSDIFF at zero rate".into());
    }
    if dsf.bit_order > 1 {
        return Err(format!("DSDIFF bit order {} is not 0 or 1", dsf.bit_order));
    }
    if dsf.planar.len() != dsf.channels {
        return Err(format!(
            "DSDIFF has {} channels but {} planar buffers",
            dsf.channels,
            dsf.planar.len()
        ));
    }

    let bits = dsf.bits_per_channel;
    let bpc = usize::try_from(bits.div_ceil(8))
        .map_err(|_| "DSDIFF audio length does not fit this platform")?;
    let ch = dsf.channels;

    let mut audio = Vec::with_capacity(bpc * ch);
    for b in 0..bpc {
        let used = bits.saturating_sub(b as u64 * 8);
        for plane in &dsf.planar {
            let mut v = plane.get(b).copied().unwrap_or(0);
            if used < 8 {
                v &= if dsf.bit_order == 1 {
                    // MSB-first: unused samples are the low bits.
                    0xFFu8 << (8 - used as u32)
                } else {
                    // LSB-first: unused samples are the high bits.
                    (1u8 << used as u32) - 1
                };
            }
            if dsf.bit_order == 0 {
                // DSDIFF is MSB-first; reverse the bit order within the byte.
                v = v.reverse_bits();
            }
            audio.push(v);
        }
    }

    let mut prop = Vec::new();
    prop.extend_from_slice(b"SND ");
    push_chunk(&mut prop, b"FS  ", &dsf.rate.to_be_bytes());
    push_chunk(&mut prop, b"CHNL", &channel_ids(ch));
    let mut cmpr = Vec::new();
    cmpr.extend_from_slice(b"DSD ");
    cmpr.push(3);
    cmpr.extend_from_slice(b"DSD");
    push_chunk(&mut prop, b"CMPR", &cmpr);

    let mut form = Vec::new();
    form.extend_from_slice(b"DSD ");
    push_chunk(&mut form, b"FVER", &0x0105_0000u32.to_be_bytes());
    push_chunk(&mut form, b"PROP", &prop);
    push_chunk(&mut form, b"DSD ", &audio);
    if !metadata.is_empty() {
        push_chunk(&mut form, b"ID3 ", metadata);
    }

    let mut out = Vec::with_capacity(12 + form.len());
    out.extend_from_slice(b"FRM8");
    out.extend_from_slice(&(form.len() as u64).to_be_bytes());
    out.extend_from_slice(&form);
    fs::write(path, out).map_err(|e| format!("{path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn make_dff(channels: usize, audio: &[u8], extras: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut snd = Vec::new();
        snd.extend_from_slice(&chunk(b"FS  ", &2_822_400u32.to_be_bytes()));
        let mut chnl = Vec::new();
        chnl.extend_from_slice(&(channels as u16).to_be_bytes());
        for i in 0..channels {
            chnl.extend_from_slice(&[b'C', b'0', b'0', b'0' + i as u8]);
        }
        snd.extend_from_slice(&chunk(b"CHNL", &chnl));
        let mut cmpr = Vec::new();
        cmpr.extend_from_slice(b"DSD ");
        cmpr.push(3);
        cmpr.extend_from_slice(b"DSD");
        snd.extend_from_slice(&chunk(b"CMPR", &cmpr));
        let mut prop = Vec::new();
        prop.extend_from_slice(b"SND ");
        prop.extend_from_slice(&snd);
        let mut form = Vec::new();
        form.extend_from_slice(b"DSD ");
        form.extend_from_slice(&chunk(b"PROP", &prop));
        for (id, body) in extras {
            form.extend_from_slice(&chunk(id, body));
        }
        form.extend_from_slice(&chunk(b"DSD ", audio));
        let mut out = Vec::new();
        out.extend_from_slice(b"FRM8");
        out.extend_from_slice(&(form.len() as u64).to_be_bytes());
        out.extend_from_slice(&form);
        out
    }

    fn fixture() -> Vec<u8> {
        make_dff(2, &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66], &[])
    }

    #[test]
    fn parses_interleaved_dsd_and_marks_msb_first() {
        let d = parse_dff(&fixture()).expect("parse");
        assert_eq!(d.rate, 2_822_400);
        assert_eq!(d.channels, 2);
        assert_eq!(d.bit_order, 1);
        assert_eq!(d.planar[0], vec![0x11, 0x33, 0x55]);
        assert_eq!(d.planar[1], vec![0x22, 0x44, 0x66]);
        assert_eq!(d.bits_per_channel, 24);
    }

    #[test]
    fn odd_chunks_and_trailing_id3_are_skipped_with_padding() {
        let d = parse_dff(&make_dff(
            2,
            &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66],
            &[
                (b"COMM", b"abc"),          // odd body: one pad byte
                (b"ID3 ", b"\x04\x00\x00"), // unofficial trailing tag
            ],
        ))
        .expect("skip odd/unknown chunks");
        assert_eq!(d.planar[0], vec![0x11, 0x33, 0x55]);
        assert_eq!(d.planar[1], vec![0x22, 0x44, 0x66]);
    }

    #[test]
    fn six_channel_dsdiff_ingests_with_clear_layout() {
        let audio: Vec<u8> = (0..12).collect();
        let d = parse_dff(&make_dff(6, &audio, &[])).expect("6ch");
        assert_eq!(d.channels, 6);
        assert_eq!(d.channel_type, 7);
        assert_eq!(d.planar.len(), 6);
        assert_eq!(d.planar[5], vec![5, 11]);
    }
    #[test]
    fn rejects_dst_and_unknown_size() {
        let mut b = fixture();
        let cmpr = b.windows(4).position(|w| w == b"CMPR").unwrap();
        b[cmpr + 12..cmpr + 16].copy_from_slice(b"DST ");
        assert!(parse_dff(&b).unwrap_err().contains("not uncompressed"));
        let mut b = fixture();
        b[20..28].copy_from_slice(&u64::MAX.to_be_bytes());
        assert!(parse_dff(&b).unwrap_err().contains("unknown size"));
    }

    fn sample(bit_order: u8, channels: usize, bytes_per_ch: usize) -> Dsf {
        let planar = (0..channels)
            .map(|c| {
                (0..bytes_per_ch)
                    .map(|b| (b as u8).wrapping_mul(7).wrapping_add(c as u8 * 0x40))
                    .collect()
            })
            .collect();
        Dsf {
            rate: 2_822_400,
            channels,
            bits_per_channel: bytes_per_ch as u64 * 8,
            channel_type: if channels == 2 { 2 } else { 1 },
            bit_order,
            planar,
        }
    }

    fn tmp(name: &str) -> String {
        format!(
            "{}/ldsa-dff-{}-{name}",
            std::env::temp_dir().display(),
            std::process::id()
        )
    }

    #[test]
    fn write_then_read_round_trips_msb_first() {
        let d = sample(1, 2, 6);
        let p = tmp("rt.dff");
        write_dff(&p, &d).expect("write");
        let back = read_dff(&p).expect("read");
        let _ = std::fs::remove_file(&p);
        assert_eq!(back.rate, d.rate);
        assert_eq!(back.channels, 2);
        assert_eq!(back.bit_order, 1);
        assert_eq!(back.planar, d.planar);
        assert_eq!(back.bits_per_channel, 48);
    }

    #[test]
    fn lsb_first_input_is_reversed_once_on_write() {
        let mut d = sample(0, 1, 3);
        d.planar[0] = vec![0x01, 0x02, 0x03];
        let p = tmp("lsb.dff");
        write_dff(&p, &d).expect("write");
        let back = read_dff(&p).expect("read");
        let _ = std::fs::remove_file(&p);
        assert_eq!(back.planar[0], vec![0x80, 0x40, 0xC0]);
        assert_eq!(back.bit_order, 1);
    }

    #[test]
    fn streaming_header_matches_the_full_parse() {
        let d = sample(1, 2, 8192);
        let p = tmp("hdr.dff");
        write_dff(&p, &d).expect("write");
        let mut f = std::fs::File::open(&p).expect("open");
        let h = parse_header(&mut f).expect("header");
        let full = read_dff(&p).expect("full");
        let len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let _ = std::fs::remove_file(&p);
        assert_eq!(h.rate, full.rate);
        assert_eq!(h.channels, 2);
        assert_eq!(h.data_len, 8192 * 2);
        assert_eq!(h.bytes_per_channel(), 8192);
        assert_eq!(h.total_bits_per_channel(), 8192 * 8);
        assert_eq!(h.data_off + h.data_len, len);
    }

    #[test]
    fn streaming_frames_match_the_in_memory_container() {
        // 4096*3 + 777 bytes per channel: three full frames and a partial one,
        // so the padding and the tail-bit path are both exercised.
        let d = sample(1, 2, 4096 * 3 + 777);
        let p = tmp("stream.dff");
        write_dff(&p, &d).expect("write");
        let expect = from_dff(&d, 4096);
        let mut s = DffStream::open(&p).expect("open stream");
        assert_eq!(s.total_bits_per_channel, d.bits_per_channel);
        let mut got = Vec::new();
        while let Some(frame) = s.next_frame(4096).expect("frame") {
            got.push(frame);
        }
        let _ = std::fs::remove_file(&p);
        assert_eq!(got.len(), expect.frames.len());
        for (a, b) in got.iter().zip(expect.frames.iter()) {
            assert_eq!(a, &b.payload);
        }
    }

    #[test]
    fn streaming_writer_matches_the_in_memory_writer() {
        // A non-byte-multiple tail and LSB-first input exercise both the mask
        // and the bit reversal on the final frame.
        let mut d = sample(0, 2, 4096 * 2 + 777);
        d.bits_per_channel -= 3;
        let whole = tmp("whole.dff");
        let streamed = tmp("streamed.dff");
        write_dff(&whole, &d).expect("in-memory write");

        let mut w = DffWriter::create(
            &streamed,
            d.rate,
            d.channels,
            d.bit_order,
            d.bits_per_channel,
        )
        .expect("stream writer");
        let mut off = 0;
        while off < d.planar[0].len() {
            let take = (d.planar[0].len() - off).min(4096);
            let chunk: Vec<Vec<u8>> = d
                .planar
                .iter()
                .map(|p| p[off..off + take].to_vec())
                .collect();
            w.push_frame(&chunk).expect("push frame");
            off += take;
        }
        w.finish().expect("finish");

        let a = std::fs::read(&whole).expect("read whole");
        let b = std::fs::read(&streamed).expect("read streamed");
        let _ = std::fs::remove_file(&whole);
        let _ = std::fs::remove_file(&streamed);
        assert_eq!(a, b);
    }

    #[test]
    fn odd_mono_chunk_is_padded_but_not_eaten() {
        let mut d = sample(1, 1, 3);
        d.planar[0] = vec![0xA0, 0xB0, 0xC0];
        let p = tmp("odd.dff");
        write_dff(&p, &d).expect("write");
        let back = read_dff(&p).expect("read");
        let _ = std::fs::remove_file(&p);
        assert_eq!(back.planar[0], vec![0xA0, 0xB0, 0xC0]);
        assert_eq!(back.bits_per_channel, 24);
    }
}
