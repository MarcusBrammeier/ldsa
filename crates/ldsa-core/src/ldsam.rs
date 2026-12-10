//! LDSAM sidecar reader/writer (the public format surface).
//!
//! LDSAM is a small companion file that carries **LDSA-function metadata**
//! (processing/enhancement parameters and provenance) plus an integrity pointer
//! for an existing `.dsf` or `.ldsa`. It is deliberately not an audio container,
//! and it is not an album-metadata container: title/artist/artwork belong to the
//! audio container's ID3. The format and this reader/writer are FOSS core; an
//! application's library database (indexing, enhancement policy, application)
//! is application code. The reader is intentionally strict about its header CRC
//! and rejects duplicate chunks.

use crate::format::crc32c;

pub const LDSAM_HEADER_LEN: usize = 68;
/// Version 3 covers the chunk header (fourcc + length) in the per-chunk CRC.
/// Readers still accept version 2 (payload-only CRC) and version 1 (no chunk
/// CRC); writers emit version 3.
pub const LDSAM_VERSION: u16 = 3;
pub const LDSAM_VERSION_V2: u16 = 2;
pub const LDSAM_VERSION_LEGACY: u16 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ldsam {
    /// Canonical hash of the decoded audio bits (the same `HASH` value LDSA
    /// stores in a container).
    pub target_sha256: [u8; 32],
    pub target_bits_per_channel: u64,
    pub target_rate_hz: u32,
    pub target_channels: u8,
    pub chunks: Vec<([u8; 4], Vec<u8>)>,
}

impl Ldsam {
    pub fn new(
        target_sha256: [u8; 32],
        target_bits_per_channel: u64,
        target_rate_hz: u32,
        target_channels: u8,
    ) -> Self {
        Self {
            target_sha256,
            target_bits_per_channel,
            target_rate_hz,
            target_channels,
            chunks: Vec::new(),
        }
    }

    pub fn push_chunk(&mut self, fourcc: [u8; 4], body: Vec<u8>) {
        self.chunks.retain(|(f, _)| f != &fourcc);
        self.chunks.push((fourcc, body));
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; LDSAM_HEADER_LEN];
        out[0..4].copy_from_slice(b"LDSM");
        out[4..6].copy_from_slice(&LDSAM_VERSION.to_le_bytes());
        out[6..8].copy_from_slice(&0u16.to_le_bytes());
        out[8..12].copy_from_slice(&(LDSAM_HEADER_LEN as u32).to_le_bytes());
        out[12..16].copy_from_slice(&(self.chunks.len() as u32).to_le_bytes());
        out[16..48].copy_from_slice(&self.target_sha256);
        out[48..56].copy_from_slice(&self.target_bits_per_channel.to_le_bytes());
        out[56..60].copy_from_slice(&self.target_rate_hz.to_le_bytes());
        out[60] = self.target_channels;
        // 61..64 reserved zero
        let crc = crc32c(&out[..64]);
        out[64..68].copy_from_slice(&crc.to_le_bytes());
        for (fourcc, body) in &self.chunks {
            let len = (body.len() as u64).to_le_bytes();
            out.extend_from_slice(fourcc);
            out.extend_from_slice(&len);
            let mut state = crate::format::crc32c_update(0xFFFF_FFFF, fourcc);
            state = crate::format::crc32c_update(state, &len);
            state = crate::format::crc32c_update(state, body);
            out.extend_from_slice(&(!state).to_le_bytes());
            out.extend_from_slice(body);
        }
        out
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < LDSAM_HEADER_LEN || &bytes[0..4] != b"LDSM" {
            return Err("not an LDSAM sidecar".into());
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != LDSAM_VERSION
            && version != LDSAM_VERSION_V2
            && version != LDSAM_VERSION_LEGACY
        {
            return Err(format!("LDSAM version {version} is not supported"));
        }
        let chunk_crc = version >= LDSAM_VERSION_V2;
        let flags = u16::from_le_bytes([bytes[6], bytes[7]]);
        if flags != 0 {
            return Err(format!("LDSAM flags {flags} are not supported"));
        }
        let header_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        if header_len != LDSAM_HEADER_LEN {
            return Err(format!(
                "LDSAM header_len {header_len} is not {LDSAM_HEADER_LEN}"
            ));
        }
        let wanted_crc = u32::from_le_bytes(bytes[64..68].try_into().unwrap());
        if crc32c(&bytes[..64]) != wanted_crc {
            return Err("LDSAM header CRC mismatch".into());
        }
        if bytes[61..64] != [0, 0, 0] {
            return Err("LDSAM reserved bytes are not zero".into());
        }
        let count = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        if count > 4096 {
            return Err(format!("LDSAM claims {count} chunks"));
        }
        let mut target_sha256 = [0u8; 32];
        target_sha256.copy_from_slice(&bytes[16..48]);
        let target_bits_per_channel = u64::from_le_bytes(bytes[48..56].try_into().unwrap());
        let target_rate_hz = u32::from_le_bytes(bytes[56..60].try_into().unwrap());
        let target_channels = bytes[60];
        if target_channels == 0 || target_channels > 8 {
            return Err(format!(
                "LDSAM target_channels {target_channels} is invalid"
            ));
        }

        let mut chunks: Vec<([u8; 4], Vec<u8>)> = Vec::with_capacity(count);
        let mut pos = LDSAM_HEADER_LEN;
        for _ in 0..count {
            let prefix = if chunk_crc { 16 } else { 12 };
            if pos + prefix > bytes.len() {
                return Err("LDSAM chunk header runs past the file".into());
            }
            let fourcc: [u8; 4] = bytes[pos..pos + 4].try_into().unwrap();
            let len = u64::from_le_bytes(bytes[pos + 4..pos + 12].try_into().unwrap());
            let len =
                usize::try_from(len).map_err(|_| "LDSAM chunk length overflows".to_string())?;
            let (wanted_chunk_crc, start) = if chunk_crc {
                (
                    Some(u32::from_le_bytes(
                        bytes[pos + 12..pos + 16].try_into().unwrap(),
                    )),
                    pos + 16,
                )
            } else {
                (None, pos + 12)
            };
            let end = start
                .checked_add(len)
                .filter(|&n| n <= bytes.len())
                .ok_or("LDSAM chunk runs past the file")?;
            if chunks.iter().any(|(f, _)| f == &fourcc) {
                return Err(format!(
                    "duplicate LDSAM chunk {}",
                    String::from_utf8_lossy(&fourcc)
                ));
            }
            if let Some(want) = wanted_chunk_crc {
                let got = if version >= LDSAM_VERSION {
                    // Cover fourcc + len + payload, excluding the CRC field.
                    let mut state =
                        crate::format::crc32c_update(0xFFFF_FFFF, &bytes[pos..pos + 12]);
                    state = crate::format::crc32c_update(state, &bytes[start..end]);
                    !state
                } else {
                    crc32c(&bytes[start..end])
                };
                if got != want {
                    return Err(format!(
                        "LDSAM chunk {} CRC mismatch",
                        String::from_utf8_lossy(&fourcc)
                    ));
                }
            }
            chunks.push((fourcc, bytes[start..end].to_vec()));
            pos = end;
        }
        if pos != bytes.len() {
            return Err("trailing bytes after the last LDSAM chunk".into());
        }
        Ok(Self {
            target_sha256,
            target_bits_per_channel,
            target_rate_hz,
            target_channels,
            chunks,
        })
    }

    pub fn chunk(&self, fourcc: &[u8; 4]) -> Option<&[u8]> {
        self.chunks
            .iter()
            .find(|(f, _)| f == fourcc)
            .map(|(_, b)| b.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_header_and_chunks() {
        let mut l = Ldsam::new([7u8; 32], 12345, 2_822_400, 2);
        l.push_chunk(*b"PROC", br#"{"gain_db":-3.0}"#.to_vec());
        l.push_chunk(*b"ORIG", br#"{"origin":"native_1bit"}"#.to_vec());
        let bytes = l.to_bytes();
        let back = Ldsam::parse(&bytes).expect("parse");
        assert_eq!(back, l);
        assert_eq!(back.chunk(b"PROC"), Some(&br#"{"gain_db":-3.0}"#[..]));
    }

    #[test]
    fn rejects_crc_and_duplicates() {
        let mut l = Ldsam::new([1u8; 32], 1, 1, 2);
        l.push_chunk(*b"TAGS", b"a".to_vec());
        let mut bytes = l.to_bytes();
        bytes[64] ^= 1;
        assert!(Ldsam::parse(&bytes).unwrap_err().contains("CRC"));

        let mut l = Ldsam::new([1u8; 32], 1, 1, 2);
        l.push_chunk(*b"TAGS", b"a".to_vec());
        let mut bytes = l.to_bytes();
        // Append a duplicate TAGS chunk (version 3 framing) and fix the count.
        let len = 1u64.to_le_bytes();
        bytes.extend_from_slice(b"TAGS");
        bytes.extend_from_slice(&len);
        let mut state = crate::format::crc32c_update(0xFFFF_FFFF, b"TAGS");
        state = crate::format::crc32c_update(state, &len);
        state = crate::format::crc32c_update(state, b"b");
        bytes.extend_from_slice(&(!state).to_le_bytes());
        bytes.push(b'b');
        bytes[12..16].copy_from_slice(&2u32.to_le_bytes());
        let crc = crc32c(&bytes[..64]);
        bytes[64..68].copy_from_slice(&crc.to_le_bytes());
        assert!(Ldsam::parse(&bytes).unwrap_err().contains("duplicate"));
    }

    #[test]
    fn detects_a_flipped_fourcc() {
        let mut l = Ldsam::new([2u8; 32], 1, 2_822_400, 2);
        l.push_chunk(*b"PROC", br#"{"gain_db":-3.0}"#.to_vec());
        let mut bytes = l.to_bytes();
        let at = LDSAM_HEADER_LEN;
        bytes[at] = b'N';
        let e = Ldsam::parse(&bytes).unwrap_err();
        assert!(e.contains("CRC mismatch"), "got: {e}");
    }

    #[test]
    fn reads_a_version_two_sidecar_with_a_body_only_crc() {
        let mut b = vec![0u8; LDSAM_HEADER_LEN];
        b[0..4].copy_from_slice(b"LDSM");
        b[4..6].copy_from_slice(&LDSAM_VERSION_V2.to_le_bytes());
        b[8..12].copy_from_slice(&(LDSAM_HEADER_LEN as u32).to_le_bytes());
        b[12..16].copy_from_slice(&1u32.to_le_bytes());
        b[16..48].copy_from_slice(&[3u8; 32]);
        b[48..56].copy_from_slice(&100u64.to_le_bytes());
        b[56..60].copy_from_slice(&2_822_400u32.to_le_bytes());
        b[60] = 2;
        let crc = crc32c(&b[..64]);
        b[64..68].copy_from_slice(&crc.to_le_bytes());
        b.extend_from_slice(b"TAGS");
        b.extend_from_slice(&3u64.to_le_bytes());
        b.extend_from_slice(&crc32c(b"old").to_le_bytes());
        b.extend_from_slice(b"old");
        let l = Ldsam::parse(&b).expect("version 2 sidecar");
        assert_eq!(l.chunk(b"TAGS"), Some(&b"old"[..]));
    }

    #[test]
    fn rejects_a_corrupted_chunk_body() {
        let mut l = Ldsam::new([2u8; 32], 1, 2_822_400, 2);
        l.push_chunk(*b"TAGS", b"artist=reference".to_vec());
        let mut bytes = l.to_bytes();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let e = Ldsam::parse(&bytes).unwrap_err();
        assert!(e.contains("chunk TAGS CRC mismatch"), "got: {e}");
    }

    #[test]
    fn reads_a_version_one_sidecar_without_a_chunk_crc() {
        let mut b = vec![0u8; LDSAM_HEADER_LEN];
        b[0..4].copy_from_slice(b"LDSM");
        b[4..6].copy_from_slice(&LDSAM_VERSION_LEGACY.to_le_bytes());
        b[8..12].copy_from_slice(&(LDSAM_HEADER_LEN as u32).to_le_bytes());
        b[12..16].copy_from_slice(&1u32.to_le_bytes());
        b[16..48].copy_from_slice(&[3u8; 32]);
        b[48..56].copy_from_slice(&100u64.to_le_bytes());
        b[56..60].copy_from_slice(&2_822_400u32.to_le_bytes());
        b[60] = 2;
        let crc = crc32c(&b[..64]);
        b[64..68].copy_from_slice(&crc.to_le_bytes());
        b.extend_from_slice(b"TAGS");
        b.extend_from_slice(&3u64.to_le_bytes());
        b.extend_from_slice(b"old");
        let l = Ldsam::parse(&b).expect("version 1 sidecar");
        assert_eq!(l.chunk(b"TAGS"), Some(&b"old"[..]));
    }
}
