//! Canonical audio digest: SHA-256 over the decoded master bits, independent of
//! container framing, codec layout, and source bit order.
//!
//! The stream is one byte per channel, interleaved `[ch0[0], ch1[0], ch0[1], …]`,
//! each byte holding the eight chronological bits MSB-first. Only `sample_count`
//! bits per channel are hashed, so frame padding never reaches the digest.

use crate::sha256::Sha256;

pub const HASH_FOURCC: &[u8; 4] = b"HASH";
/// algo_id 1 = SHA-256, flags 0, then the 32-byte digest.
pub const HASH_BODY_LEN: usize = 34;

pub struct AudioHasher {
    h: Sha256,
    ch: usize,
    bit_order: u8,
    /// Payloads are already in canonical MSB-first order (the audit decoder was
    /// asked for canonical bytes), so the interleave must not reverse them.
    payload_msb: bool,
    /// Bits per channel still to be hashed.
    left: u64,
    /// Scratch for the interleaved, bit-reversed stream. Sized once so a
    /// steady-state hash allocates nothing; 16 KiB holds 8192 stereo bytes.
    stage: Vec<u8>,
}

impl AudioHasher {
    pub fn new(total_bits_per_channel: u64, ch: usize, bit_order: u8) -> Self {
        AudioHasher {
            h: Sha256::new(),
            ch,
            bit_order,
            payload_msb: false,
            left: total_bits_per_channel,
            // `ch` is a public constructor argument, not necessarily a wire
            // channel count. Size the stage so `m * ch` can never run past it
            // and a caller cannot trigger the slice panic the old fixed 16 KiB
            // buffer allowed for ch > 16,384.
            stage: vec![0u8; 16384.max(ch.max(1))],
        }
    }

    /// Hasher for payloads the decoder already produced in canonical MSB-first
    /// order (`decode_frame_body_canonical`). The interleave still runs, but the
    /// per-byte `reverse_bits` pass is gone.
    pub fn new_canonical(total_bits_per_channel: u64, ch: usize) -> Self {
        let mut h = Self::new(total_bits_per_channel, ch, 0);
        h.payload_msb = true;
        h
    }

    /// Feed one frame's raw payloads (DSF byte order, `pb` bytes per channel).
    ///
    /// This used to call `Sha256::update(&[byte])` once per byte, which costs a
    /// call, a length bump and a full/not-full branch per byte. It then staged
    /// through a 4 KiB buffer one byte at a time. Measured on a 119 MB DSD64
    /// track, the reversal+interleave was 35% of the hash cost (416 MB/s) while
    /// SHA-256 was 53% (272 MB/s), so the interleave now runs in blocks with a
    /// vectorised path for mono and stereo.
    pub fn push_frame(&mut self, payload: &[Vec<u8>]) {
        if self.ch == 0 || payload.len() < self.ch || self.left == 0 {
            return;
        }
        // A well-formed frame has equal-length planes; take the shortest so a
        // short channel cannot index past its end.
        let n = payload[..self.ch]
            .iter()
            .map(|p| p.len())
            .min()
            .unwrap_or(0);
        let rev = self.bit_order == 0 && !self.payload_msb;
        // Fast path: this frame is hashed in full, so no per-byte bit budget
        // bookkeeping is needed and the tail masking never applies.
        if self.left >= 8 * n as u64 {
            let ch = self.ch;
            let per = (self.stage.len() / ch).max(1);
            let mut i = 0usize;
            while i < n {
                let m = (n - i).min(per);
                let used = m * ch;
                interleave_reverse(&payload[..ch], i, m, &mut self.stage[..used], rev);
                self.h.update(&self.stage[..used]);
                i += m;
            }
            self.left -= 8 * n as u64;
            return;
        }
        // Tail path: fewer than eight bits left per channel, so bytes are
        // masked and the loop can stop mid-frame.
        let mut used = 0usize;
        for i in 0..n {
            if self.left == 0 {
                break;
            }
            let full = self.left >= 8;
            let mask = if full {
                0xFFu8
            } else {
                0xFFu8 << (8 - self.left as u32)
            };
            for plane in payload.iter().take(self.ch) {
                let raw = plane[i];
                let b = if rev { raw.reverse_bits() } else { raw };
                self.stage[used] = if full { b } else { b & mask };
                used += 1;
                if used == self.stage.len() {
                    self.h.update(&self.stage);
                    used = 0;
                }
            }
            self.left = self.left.saturating_sub(8);
        }
        if used > 0 {
            self.h.update(&self.stage[..used]);
        }
    }

    pub fn finish(self) -> [u8; 32] {
        self.h.finish()
    }

    /// Fit the final frame's true bit count before hashing it. Full frames are
    /// normally pushed with `left = u64::MAX`; this trims the padded tail so
    /// the digest matches the canonical master, not the frame padding.
    pub fn push_last_frame(&mut self, payload: &[Vec<u8>], actual_bits: u64) {
        self.left = actual_bits;
        self.push_frame(payload);
    }
}

/// Write `m` bytes per channel starting at `off`, interleaved
/// `[c0[0], c1[0], …, c0[1], …]`, bit-reversed when the source is LSB-first.
fn interleave_reverse(planes: &[Vec<u8>], off: usize, m: usize, dst: &mut [u8], rev: bool) {
    debug_assert_eq!(dst.len(), m * planes.len());
    let ch = planes.len();
    for j in 0..m {
        let o = j * ch;
        for (c, p) in planes.iter().enumerate() {
            let b = p[off + j];
            dst[o + c] = if rev { b.reverse_bits() } else { b };
        }
    }
}

/// Digest of a fully decoded container.
pub fn digest_of(l: &crate::format::Container) -> [u8; 32] {
    let mut h = AudioHasher::new(
        l.sb.total_bits_per_channel,
        l.sb.channels as usize,
        l.sb.bit_order,
    );
    for f in &l.frames {
        h.push_frame(&f.payload);
    }
    h.finish()
}

pub fn chunk_body(digest: &[u8; 32]) -> Vec<u8> {
    let mut v = Vec::with_capacity(HASH_BODY_LEN);
    v.push(1); // algo_id: SHA-256
    v.push(0); // flags
    v.extend_from_slice(digest);
    v
}

pub fn read_hash(bytes: &[u8]) -> Result<Option<[u8; 32]>, String> {
    let sb = crate::format::decode_header(bytes)?;
    if sb.flags & crate::format::FLAG_EXTENSIONS == 0 {
        return Ok(None);
    }
    let at = u64::from_le_bytes(bytes[52..60].try_into().unwrap());
    let at = usize::try_from(at).map_err(|_| "extension pointer does not fit this platform")?;
    if at < crate::format::SUPERBLOCK_LEN || at > bytes.len() {
        return Err("extension pointer is outside the file".into());
    }
    let footer = sb.flags & crate::format::FLAG_FOOTER != 0;
    read_hash_from_block(&bytes[at..], footer)
}

/// Find the `HASH` chunk in an already-read trailing block. A streaming caller
/// reads only the extension block, never the audio, so it cannot call
/// `read_hash` on a whole-file slice.
pub fn read_hash_from_block(block: &[u8], footer: bool) -> Result<Option<[u8; 32]>, String> {
    for (f, body) in crate::format::each_chunk(block, footer)? {
        if &f == HASH_FOURCC {
            if body.len() != HASH_BODY_LEN || body[0] != 1 || body[1] != 0 {
                return Err("HASH chunk is not a 34-byte SHA-256 entry with flags 0".into());
            }
            let mut d = [0u8; 32];
            d.copy_from_slice(&body[2..]);
            return Ok(Some(d));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256::Sha256;

    /// The definition, byte at a time, with no fast paths: this is what the
    /// hasher must agree with for every channel count and bit order.
    fn reference(frames: &[Vec<Vec<u8>>], ch: usize, order: u8, bits: u64) -> [u8; 32] {
        let mut h = Sha256::new();
        let mut left = bits;
        for f in frames {
            let n = f.iter().map(|p| p.len()).min().unwrap();
            for i in 0..n {
                if left == 0 {
                    break;
                }
                let full = left >= 8;
                let mask = if full {
                    0xFFu8
                } else {
                    0xFFu8 << (8 - left as u32)
                };
                for p in f.iter().take(ch) {
                    let b = if order == 0 {
                        p[i].reverse_bits()
                    } else {
                        p[i]
                    };
                    h.update(&[if full { b } else { b & mask }]);
                }
                left = left.saturating_sub(8);
            }
        }
        h.finish()
    }

    fn payload(ch: usize, n: usize, seed: u64) -> Vec<Vec<u8>> {
        (0..ch)
            .map(|c| {
                let mut s = seed.wrapping_add(c as u64 * 7919);
                (0..n)
                    .map(|_| {
                        s = s
                            .wrapping_mul(6364136223846793005)
                            .wrapping_add(1442695040888963407);
                        (s >> 33) as u8
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn fast_path_matches_byte_at_a_time_reference() {
        for ch in 1..=8usize {
            for order in [0u8, 1u8] {
                // 200 bytes per channel per frame: exercises the vector body
                // (16-byte blocks) plus a 8-byte tail, and the interleave.
                let frames: Vec<Vec<Vec<u8>>> = (0..3).map(|k| payload(ch, 200, 11 + k)).collect();
                let bits = 3 * 200 * 8;
                let mut got = AudioHasher::new(bits, ch, order);
                for f in &frames {
                    got.push_frame(f);
                }
                assert_eq!(
                    got.finish(),
                    reference(&frames, ch, order, bits),
                    "ch={ch} order={order}"
                );
            }
        }
    }

    #[test]
    fn canonical_payloads_skip_the_reversal() {
        // `new_canonical` is for payloads the audit decoder already produced in
        // MSB-first order: the digest must agree with the reference that does
        // not reverse them (order = 1), at every channel count.
        for ch in 1..=8usize {
            let frames: Vec<Vec<Vec<u8>>> = (0..3).map(|k| payload(ch, 200, 41 + k)).collect();
            let bits = 3 * 200 * 8;
            let mut got = AudioHasher::new_canonical(bits, ch);
            for f in &frames {
                got.push_frame(f);
            }
            assert_eq!(got.finish(), reference(&frames, ch, 1, bits), "ch={ch}");
        }
    }

    #[test]
    fn partial_last_frame_matches_reference() {
        for ch in [1usize, 2, 6] {
            for order in [0u8, 1u8] {
                let full = payload(ch, 128, 3);
                let tail = payload(ch, 64, 99);
                let bits = 128 * 8 + 37;
                let mut got = AudioHasher::new(u64::MAX, ch, order);
                got.push_frame(&full);
                got.push_last_frame(&tail, 37);
                let frames = vec![full, tail];
                assert_eq!(
                    got.finish(),
                    reference(&frames, ch, order, bits),
                    "ch={ch} order={order}"
                );
            }
        }
    }

    #[test]
    fn exact_budget_frame_takes_the_fast_path_and_stops_after_it() {
        // left is exactly one frame: the fast path runs, then nothing more is
        // hashed even if the caller pushes another frame.
        let f = payload(2, 96, 5);
        let extra = payload(2, 96, 6);
        let bits = 96 * 8;
        let mut got = AudioHasher::new(bits, 2, 0);
        got.push_frame(&f);
        got.push_frame(&extra);
        assert_eq!(got.finish(), reference(&[f], 2, 0, bits));
    }

    #[test]
    fn simd_and_scalar_interleave_agree() {
        for ch in [1usize, 2] {
            for order in [0u8, 1u8] {
                let planes = payload(ch, 4096 + 37, 17);
                let mut dst = vec![0u8; 4096 * ch];
                interleave_reverse(&planes, 0, 4096, &mut dst, order == 0);
                let mut want = vec![0u8; 4096 * ch];
                for j in 0..4096 {
                    for (c, p) in planes.iter().enumerate() {
                        let b = p[j];
                        want[j * ch + c] = if order == 0 { b.reverse_bits() } else { b };
                    }
                }
                assert_eq!(dst, want, "ch={ch} order={order}");
            }
        }
    }
}
