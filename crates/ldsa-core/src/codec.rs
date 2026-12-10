//! Tier-0 payload compression: order-k context model + binary arithmetic coder.
//!
//! Measured on real DSD material (ambient, choral, orchestral and a DSD1024 sweep):
//! k=8 with a per-frame reset reaches 1.26x-2.04x while keeping every frame
//! independently decodable, which is the property that makes O(1) seeking and
//! single-frame concealment possible.
//!
//! Two facts drove the design, both measured rather than assumed:
//!
//! * k=14 or k=16 cannot converge inside a 32,768-bit frame - 65,536 contexts
//!   with half a bit of exposure each is worse than no model at all (1.075x vs
//!   1.258x for k=8).
//! * The range coder assigns its lower subrange to bit 0, so the model must
//!   store P(0). Storing P(1) produces a coder that expands.
//!
//! Every stored blob carries a 2-byte length. A blob as long as the raw payload
//! is verbatim: worst-case expansion is exactly zero, per frame.

pub const K: u32 = 8;
pub const CTX: usize = 1 << K;
pub const SHIFT: u32 = 4;

pub struct RangeEncoder {
    low: u64,
    range: u32,
    cache: u8,
    cache_size: u64,
    out: Vec<u8>,
}

impl RangeEncoder {
    pub fn new() -> Self {
        RangeEncoder {
            low: 0,
            range: 0xFFFF_FFFF,
            cache: 0,
            cache_size: 1,
            out: Vec::new(),
        }
    }

    #[inline(always)]
    fn shift_low(&mut self) {
        if (self.low >> 32) != 0 || self.low < 0xFF00_0000 {
            let carry = (self.low >> 32) as u8;
            let mut temp = self.cache;
            loop {
                self.out.push(temp.wrapping_add(carry));
                temp = 0xFF;
                self.cache_size -= 1;
                if self.cache_size == 0 {
                    break;
                }
            }
            self.cache = ((self.low >> 24) & 0xFF) as u8;
            self.cache_size = 1;
        } else {
            self.cache_size += 1;
        }
        self.low = (self.low << 8) & 0xFFFF_FFFF;
    }

    #[inline(always)]
    pub fn encode(&mut self, p0: u32, bit: u32) {
        // Mask arithmetic: at 50/50 predictability the branch mispredicts half
        // the time, which measured as 25% of encode time on dense material.
        let bound = (self.range >> 11) * p0;
        let m = bit.wrapping_neg();
        self.range = (bound & !m) | ((self.range - bound) & m);
        self.low += (bound as u64) & (m as u64);
        while self.range < (1 << 24) {
            self.range <<= 8;
            self.shift_low();
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift_low();
        }
        self.out
    }
}

impl Default for RangeEncoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Coder state for one frame: no allocation, no call in the hot path, output
/// goes into a caller-owned buffer. An overrun is recorded rather than grown,
/// so nothing on the stack has to be spilled for a possible realloc.
pub struct RcState<'a> {
    low: u64,
    range: u32,
    cache: u8,
    cache_size: u64,
    out: &'a mut [u8],
    len: usize,
    over: bool,
}

impl<'a> RcState<'a> {
    /// The buffer bounds are enforced by the slice itself; there is no pointer
    /// contract for a caller to uphold.
    #[inline(always)]
    pub fn new(out: &'a mut [u8]) -> Self {
        RcState {
            low: 0,
            range: 0xFFFF_FFFF,
            cache: 0,
            cache_size: 1,
            out,
            len: 0,
            over: false,
        }
    }

    #[inline(always)]
    fn put(&mut self, b: u8) {
        if self.len < self.out.len() {
            self.out[self.len] = b;
            self.len += 1;
        } else {
            self.over = true;
        }
    }

    #[inline(always)]
    fn shift_low(&mut self) {
        if (self.low >> 32) != 0 || self.low < 0xFF00_0000 {
            let carry = (self.low >> 32) as u8;
            let mut temp = self.cache;
            loop {
                self.put(temp.wrapping_add(carry));
                temp = 0xFF;
                self.cache_size -= 1;
                if self.cache_size == 0 {
                    break;
                }
            }
            self.cache = ((self.low >> 24) & 0xFF) as u8;
            self.cache_size = 1;
        } else {
            self.cache_size += 1;
        }
        self.low = (self.low << 8) & 0xFFFF_FFFF;
    }

    #[inline(always)]
    pub fn encode(&mut self, p0: u32, bit: u32) {
        let bound = (self.range >> 11) * p0;
        let m = bit.wrapping_neg();
        self.range = (bound & !m) | ((self.range - bound) & m);
        self.low += (bound as u64) & (m as u64);
        while self.range < (1 << 24) {
            self.range <<= 8;
            self.shift_low();
        }
    }

    /// Flush and return the stream length, or `None` if it overran.
    pub fn finish(mut self) -> Option<usize> {
        for _ in 0..5 {
            self.shift_low();
        }
        if self.over {
            None
        } else {
            Some(self.len)
        }
    }
}

/// FIR pack from the cached bin plane.
///
/// Returns the stream length, or `None` if it would have exceeded `out` (the
/// caller then falls back: a frame that codes past its raw size is stored
/// verbatim anyway, so the discarded stream costs nothing but a retry).
pub fn encode_fir_into(
    payload: &[u8],
    bins: &[i8],
    probs: &[u8; 16],
    out: &mut [u8],
) -> Option<usize> {
    // p8 = 0 collapses the coder interval to zero width and hangs the encoder.
    // `probs` is a public field of `FirModel`, so a caller can hand us a zero
    // even though `from_bytes` would have refused it. Clamp once here instead
    // of trusting every caller to have gone through `unpack`.
    let probs = probs.map(|p| p.max(1));
    let mut st = RcState::new(out);
    let mut t = 0usize;
    for &byte in payload {
        for sh in (0..8).rev() {
            let code = bins[t];
            let bin = (code.unsigned_abs() as usize) - 1;
            let pred_bit = (code < 0) as u32;
            let bit = ((byte >> sh) & 1) as u32;
            st.encode((probs[bin] as u32) << 3, bit ^ pred_bit);
            t += 1;
        }
    }
    st.finish()
}

pub struct RangeDecoder<'a> {
    range: u32,
    code: u32,
    data: &'a [u8],
    pos: usize,
    /// Four bytes read ahead, big-endian; `avail` of them remain unconsumed.
    /// One `next()` per renormalisation is a byte load plus a bounds check;
    /// refilling four at a time turns three of those into shifts. `pos` is the
    /// index of the first byte not yet in `buf` and may run past `data.len()`
    /// for the tail, which is exactly the zero padding the byte path produced.
    buf: u32,
    avail: u32,
}

impl<'a> RangeDecoder<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        let mut d = RangeDecoder {
            range: 0xFFFF_FFFF,
            code: 0,
            data,
            pos: 0,
            buf: 0,
            avail: 0,
        };
        // five bytes: the encoder's first emitted byte is the dummy cache
        for _ in 0..5 {
            d.code = (d.code << 8) | d.next() as u32;
        }
        d
    }

    #[inline(always)]
    fn next(&mut self) -> u8 {
        if self.avail == 0 {
            self.fill();
        }
        let b = (self.buf >> 24) as u8;
        self.buf <<= 8;
        self.avail -= 1;
        b
    }

    fn fill(&mut self) {
        let n = self.data.len();
        let p = self.pos;
        let w = if p + 4 <= n {
            u32::from_be_bytes(self.data[p..p + 4].try_into().unwrap())
        } else {
            let mut b = [0u8; 4];
            let m = if p < n { (n - p).min(4) } else { 0 };
            if m > 0 {
                b[..m].copy_from_slice(&self.data[p..p + m]);
            }
            u32::from_be_bytes(b)
        };
        self.buf = w;
        self.avail = 4;
        self.pos = p.saturating_add(4);
    }

    #[inline(always)]
    pub fn decode(&mut self, p0: u32) -> u32 {
        let bound = (self.range >> 11) * p0;
        let m = ((self.code >= bound) as u32).wrapping_neg();
        let bit = m & 1;
        self.range = (bound & !m) | ((self.range - bound) & m);
        self.code -= bound & m;
        while self.range < (1 << 24) {
            self.range <<= 8;
            self.code = (self.code << 8) | self.next() as u32;
        }
        bit
    }
}

/// Branchless probability update. `p` is P(0) in 16-bit fixed point.
#[inline(always)]
pub fn bump(p: u16, bit: u32) -> u16 {
    let p = p as u32;
    let m = bit.wrapping_neg();
    let up = p + ((65535 - p) >> SHIFT);
    let dn = p - (p >> SHIFT);
    ((up & !m) | (dn & m)) as u16
}

// Compress one channel's payload. Returns the stored blob: a 2-byte length
// followed by either the compressed stream or the verbatim bytes.

/// Reorder payload bytes so that a bit-at-a-time MSB-first walk sees them in
/// chronological order.
///
/// DSF stores bits LSB-first (bit 0 of a byte is the earliest sample); DFF stores
/// them MSB-first. The model only ever walks MSB-first, so for LSB-first sources
/// every byte is bit-reversed on the way in and on the way out. The transform is
/// its own inverse, which is what makes it safe to apply at the codec boundary
/// instead of teaching twenty functions about bit order.
pub fn reorder_bits(bytes: &[u8], lsb: bool) -> Vec<u8> {
    if !lsb {
        return bytes.to_vec();
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend(bytes.iter().map(|&b| b.reverse_bits()));
    out
}

pub fn pack_payload(payload: &[u8]) -> Vec<u8> {
    pack_payload_w(payload, false)
}

pub fn pack_payload_w(payload: &[u8], wide: bool) -> Vec<u8> {
    let mut e = RangeEncoder::new();
    let mut p = [32768u16; CTX];
    let mut ctx: u32 = 0;
    for &byte in payload {
        for sh in (0..8).rev() {
            let bit = ((byte >> sh) & 1) as u32;
            let p16 = p[ctx as usize] as u32;
            e.encode((p16 >> 5).clamp(1, 2047), bit);
            p[ctx as usize] = bump(p[ctx as usize], bit);
            ctx = ((ctx << 1) | bit) & (CTX as u32 - 1);
        }
    }
    let comp = e.finish();
    wrap_w(comp, payload, wide)
}

/// Reverse `pack_payload`. `expect` is the raw payload length from the
/// superblock; used to know how much to produce.
pub fn unpack_payload(blob: &[u8], expect: usize) -> Result<Vec<u8>, String> {
    unpack_payload_w(blob, expect, false)
}

pub fn unpack_payload_w(blob: &[u8], expect: usize, wide: bool) -> Result<Vec<u8>, String> {
    let (body, raw) = split_w(blob, expect, wide)?;
    if raw {
        return Ok(body.to_vec());
    }
    let mut d = RangeDecoder::new(body);
    let mut p = [32768u16; CTX];
    let mut ctx: u32 = 0;
    let mut out = vec![0u8; expect];
    for byte in out.iter_mut() {
        let mut acc = 0u8;
        for sh in (0..8).rev() {
            let p16 = p[ctx as usize] as u32;
            let bit = d.decode((p16 >> 5).clamp(1, 2047));
            acc |= (bit as u8) << sh;
            p[ctx as usize] = bump(p[ctx as usize], bit);
            ctx = ((ctx << 1) | bit) & (CTX as u32 - 1);
        }
        *byte = acc;
    }
    Ok(out)
}

/// Same coder with the table size chosen at runtime, so k=9/10/11 can be
/// measured on real material before anyone adds a wire-format flag for it.
///
/// Panics if the payload cannot be represented (65,536 bytes or more, or a k
/// outside 8..=20); use [`try_pack_payload_k`] when the size is not known to be
/// in range.
pub fn pack_payload_k(payload: &[u8], k: u32) -> Vec<u8> {
    try_pack_payload_k(payload, k).unwrap_or_else(|e| panic!("pack_payload_k: {e}"))
}

/// Fallible [`pack_payload_k`]. The stored length prefix is u16, so a 65,536-byte
/// payload cannot be represented; truncating it used to encode length 0 and
/// decode as 65,536 zero bytes.
pub fn try_pack_payload_k(payload: &[u8], k: u32) -> Result<Vec<u8>, String> {
    if !(8..=20).contains(&k) {
        return Err(format!("k={k} is outside 8..=20"));
    }
    if payload.len() > u16::MAX as usize {
        // The stored length prefix is u16; truncating it here used to encode a
        // 65,536-byte payload as length 0 and decode it as 65,536 zero bytes.
        return Err(format!(
            "payload of {} bytes does not fit a u16 length prefix",
            payload.len()
        ));
    }
    let mask = (1u32 << k) - 1;
    let mut e = RangeEncoder::new();
    let mut p = vec![32768u16; 1 << k];
    let mut ctx: u32 = 0;
    for &byte in payload {
        for sh in (0..8).rev() {
            let bit = ((byte >> sh) & 1) as u32;
            let p16 = p[ctx as usize] as u32;
            e.encode((p16 >> 5).clamp(1, 2047), bit);
            p[ctx as usize] = bump(p[ctx as usize], bit);
            ctx = ((ctx << 1) | bit) & mask;
        }
    }
    let comp = e.finish();
    let mut out = Vec::with_capacity(payload.len().min(comp.len()) + 2);
    if comp.len() < payload.len() {
        out.extend_from_slice(&(comp.len() as u16).to_le_bytes());
        out.extend_from_slice(&comp);
    } else {
        out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        out.extend_from_slice(payload);
    }
    Ok(out)
}

/// `unpack_payload`, writing into a buffer the caller owns.
///
/// The player decodes one frame every 11.6 ms on the audio thread, and
/// `unpack_payload` allocated a fresh `Vec` for every one of them. Resizing a
/// `Vec` that already has the capacity does not allocate, so a caller that
/// keeps its buffers costs nothing per frame.
pub fn unpack_payload_into(blob: &[u8], expect: usize, out: &mut Vec<u8>) -> Result<(), String> {
    unpack_payload_w_into(blob, expect, false, out)
}

/// Wide-aware `unpack_payload_into`: the player's scrub path and the DSF/DSD1024
/// path use this instead of assuming a u16 prefix.
pub fn unpack_payload_w_into(
    blob: &[u8],
    expect: usize,
    wide: bool,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let (body, raw) = split_w(blob, expect, wide)?;
    out.clear();
    if raw {
        out.extend_from_slice(body);
        return Ok(());
    }
    out.resize(expect, 0u8);
    let mut d = RangeDecoder::new(body);
    let mut p = [32768u16; CTX];
    let mut ctx: u32 = 0;
    for byte in out.iter_mut() {
        let mut acc = 0u8;
        for sh in (0..8).rev() {
            let p16 = p[ctx as usize] as u32;
            let bit = d.decode((p16 >> 5).clamp(1, 2047));
            p[ctx as usize] = bump(p[ctx as usize], bit);
            ctx = ((ctx << 1) | bit) & (CTX as u32 - 1);
            acc |= (bit as u8) << sh;
        }
        *byte = acc;
    }
    Ok(())
}

// ─────────────────────────────────────────── warm priors (archival profile)
//
// The v1.0 extension block carries one table of P(0) per context, trained on
// the whole track and quantised to one byte per entry. Measured net gains over
// k=8 are 10-33% depending on content; the table
// costs 1 << k bytes, which is why the encoder compares net size and not
// payload size.
//
// Two modes, both frame-independent:
//   static — the table is read-only. No copy, no update; a decoder can share
//            one table across parallel frames.
//   adapt  — every frame starts from a private copy of the table and updates
//            it as it codes. The measured gains came from this mode; because
//            the copy happens per call, "adapt" never couples frames.

/// Wrap a finished stream the way the shipping codec does, with the same
/// zero-expansion cap. `wide` selects a 32-bit length prefix, which is what a
/// DSD1024 frame needs: its 11.61 ms payload is 65,536 bytes per channel and a
/// u16 cannot describe it.
fn wrap_w(comp: Vec<u8>, payload: &[u8], wide: bool) -> Vec<u8> {
    let raw = comp.len() >= payload.len();
    let n = if raw { payload.len() } else { comp.len() };
    let hdr = if wide { 4 } else { 2 };
    if wide {
        assert!(n <= u32::MAX as usize, "payload too large for a u32 prefix");
    } else {
        assert!(n <= u16::MAX as usize, "payload needs a wide prefix");
    }
    let mut out = Vec::with_capacity(n + hdr);
    if wide {
        out.extend_from_slice(&(n as u32).to_le_bytes());
    } else {
        out.extend_from_slice(&(n as u16).to_le_bytes());
    }
    if raw {
        out.extend_from_slice(payload);
    } else {
        out.extend_from_slice(&comp);
    }
    out
}

#[inline(always)]
fn widen(p: u8) -> u16 {
    ((p as u16) << 8) | p as u16
}

/// P(0) per context, pooled over every frame of the track and quantised to u8.
///
/// Counting resets the context per chunk because that is how the coder will
/// use the table; Laplace smoothing (+8) keeps an unseen context neutral
/// instead of certain. The quantiser is the reference one, so the published
/// ratios apply unchanged.
/// Accumulate P(0)/P(1) counts for every k-bit context across `chunks`.
///
/// u64 counters, not u32: a silent passage makes one context carry nearly every
/// bit in the file, and a 4-minute DSD1024 master is 10.8 Gbit — well past
/// u32::MAX. Saturation there would silently skew the table.
pub fn count_contexts(chunks: &[&[u8]], k: u32) -> (Vec<u64>, Vec<u64>) {
    assert!((1..=20).contains(&k), "k out of range");
    let n = 1usize << k;
    let mut c0 = vec![0u64; n];
    let mut c1 = vec![0u64; n];
    for chunk in chunks {
        count_chunk(&mut c0, &mut c1, chunk, k);
    }
    (c0, c1)
}

/// Accumulate one chunk into existing counts. Each chunk starts from context 0,
/// which is what the frame-independent model requires and what makes a streaming
/// pass identical to a whole-file pass.
pub fn count_chunk(c0: &mut [u64], c1: &mut [u64], chunk: &[u8], k: u32) {
    let mask = (1u32 << k) - 1;
    let mut ctx = 0u32;
    for &byte in chunk.iter() {
        for sh in (0..8).rev() {
            let bit = ((byte >> sh) & 1) as u32;
            if bit == 0 {
                c0[ctx as usize] += 1;
            } else {
                c1[ctx as usize] += 1;
            }
            ctx = ((ctx << 1) | bit) & mask;
        }
    }
}

/// Turn context counts into the u8 table the coder consumes.
pub fn priors_from_counts(c0: &[u64], c1: &[u64]) -> Vec<u8> {
    assert_eq!(c0.len(), c1.len());
    let mut t = vec![0u8; c0.len()];
    for i in 0..c0.len() {
        let a = c0[i] as f64 + 8.0;
        let b = c1[i] as f64 + 8.0;
        let p = (65535.0 * a / (a + b)).round() as u32;
        t[i] = ((p * 255 / 65535).clamp(1, 254)) as u8;
    }
    t
}

/// Fold a k-bit count table down to (k-1) bits by summing sibling contexts.
///
/// The context index is accumulated as `ctx = ((ctx << 1) | bit) & mask`, so the
/// newest bit sits in the LSB and the oldest bit in the MSB. A (k-1)-order model
/// keeps the *most recent* bits, so folding must discard the oldest bit: index
/// `i` maps to `i mod 2^(k-1)` and parent `x` owns the children `x` and `x + n`
/// where `n = 2^(k-1)`. Summing the low bit instead (`2x` / `2x + 1`) keeps the
/// oldest bits and throws away the newest one — the single most predictive bit
/// in a one-bit sigma-delta stream.
///
/// Summing is exact, which is why one streaming pass at the largest candidate k
/// is enough to build every smaller table.
pub fn fold_counts(c0: &[u64], c1: &[u64]) -> (Vec<u64>, Vec<u64>) {
    let n = c0.len() / 2;
    let mut a = vec![0u64; n];
    let mut b = vec![0u64; n];
    for x in 0..n {
        a[x] = c0[x] + c0[x + n];
        b[x] = c1[x] + c1[x + n];
    }
    (a, b)
}

/// Fold counts to half their order **in place**, so a streaming pass never holds
/// two copies of a 16 MiB k=20 counter pair.
pub fn fold_counts_in_place(c: &mut Vec<u64>) {
    let n = c.len() / 2;
    for x in 0..n {
        // Reads `x` and `x + n`; never writes into the `x + n` half, so the
        // update is safe without a temporary buffer.
        c[x] += c[x + n];
    }
    c.truncate(n);
}

pub fn train_priors_u8(chunks: &[&[u8]], k: u32) -> Vec<u8> {
    assert!((8..=20).contains(&k), "k out of range");
    let (c0, c1) = count_contexts(chunks, k);
    priors_from_counts(&c0, &c1)
}

/// Deflate a prior table with the coder that consumes it, against a flat prior.
///
/// A table is data like any other, and `pack_payload_priors_static_w` already
/// falls back to a verbatim blob when coding does not pay, so this is safe for
/// a near-noise table (a loud modern master produces one) as well as for a
/// sparse one. The result is opaque: only `unpack_priors_table` reads it.
pub fn pack_priors_table(table: &[u8], k: u32) -> Vec<u8> {
    let flat = vec![128u8; 1usize << k];
    // The length prefix is chosen by the *expanded* size, not the compressed
    // one: the reader derives the same flag from `expect` and has to agree.
    let wide = (1usize << k) > u16::MAX as usize;
    // Adapting from a flat start: a static flat model cannot learn the table's
    // own structure and would store it verbatim every time.
    pack_payload_priors_adapt_w(table, k, &flat, wide)
}

/// Inverse of [`pack_priors_table`]. A corrupted blob is an error, never a
/// panic; the caller validates the expanded table with `Priors::is_valid`.
pub fn unpack_priors_table(blob: &[u8], expect: usize, k: u32) -> Result<Vec<u8>, String> {
    let flat = vec![128u8; 1usize << k];
    let wide = expect > u16::MAX as usize;
    unpack_payload_priors_adapt_w(blob, expect, k, &flat, wide)
}

/// Read-only table: the decoder performs no updates.
pub fn pack_payload_priors_static(payload: &[u8], k: u32, priors: &[u8]) -> Vec<u8> {
    pack_payload_priors_static_w(payload, k, priors, false)
}

pub fn pack_payload_priors_static_w(payload: &[u8], k: u32, priors: &[u8], wide: bool) -> Vec<u8> {
    let mask = (1u32 << k) - 1;
    assert_eq!(priors.len(), 1usize << k);
    let mut e = RangeEncoder::new();
    let mut ctx = 0u32;
    for &byte in payload {
        for sh in (0..8).rev() {
            let bit = ((byte >> sh) & 1) as u32;
            e.encode(
                ((widen(priors[ctx as usize]) as u32) >> 5).clamp(1, 2047),
                bit,
            );
            ctx = ((ctx << 1) | bit) & mask;
        }
    }
    wrap_w(e.finish(), payload, wide)
}

pub fn unpack_payload_priors_static(
    blob: &[u8],
    expect: usize,
    k: u32,
    priors: &[u8],
) -> Result<Vec<u8>, String> {
    unpack_payload_priors_static_w(blob, expect, k, priors, false)
}

pub fn unpack_payload_priors_static_w(
    blob: &[u8],
    expect: usize,
    k: u32,
    priors: &[u8],
    wide: bool,
) -> Result<Vec<u8>, String> {
    let (body, raw) = split_w(blob, expect, wide)?;
    if raw {
        return Ok(body.to_vec());
    }
    let mut out = vec![0u8; expect];
    unpack_priors_static_into(body, k, priors, &mut out)?;
    Ok(out)
}

/// Buffer-reuse form of the static-prior decoder.
pub fn unpack_payload_priors_static_w_into(
    blob: &[u8],
    expect: usize,
    k: u32,
    priors: &[u8],
    wide: bool,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let (body, raw) = split_w(blob, expect, wide)?;
    out.clear();
    if raw {
        out.extend_from_slice(body);
        return Ok(());
    }
    out.resize(expect, 0u8);
    unpack_priors_static_into(body, k, priors, out)
}

fn unpack_priors_static_into(
    body: &[u8],
    k: u32,
    priors: &[u8],
    out: &mut [u8],
) -> Result<(), String> {
    let mask = (1u32 << k) - 1;
    assert_eq!(priors.len(), 1usize << k);
    let mut d = RangeDecoder::new(body);
    let mut ctx = 0u32;
    for byte in out.iter_mut() {
        let mut acc = 0u8;
        for sh in (0..8).rev() {
            let bit = d.decode(((widen(priors[ctx as usize]) as u32) >> 5).clamp(1, 2047));
            acc |= (bit as u8) << sh;
            ctx = ((ctx << 1) | bit) & mask;
        }
        *byte = acc;
    }
    Ok(())
}

/// Per-frame private copy of the table, updated as it codes. Frame-independent
/// by construction: the copy is taken at entry and discarded at exit.
pub fn pack_payload_priors_adapt(payload: &[u8], k: u32, priors: &[u8]) -> Vec<u8> {
    pack_payload_priors_adapt_w(payload, k, priors, false)
}

pub fn pack_payload_priors_adapt_w(payload: &[u8], k: u32, priors: &[u8], wide: bool) -> Vec<u8> {
    let mut scratch = priors.to_vec();
    pack_payload_priors_adapt_w_scratch(payload, k, priors, wide, &mut scratch)
}

/// Same encoding, with the probability-table copy taken from `scratch`.
///
/// A worker encoding frame after frame must not allocate a fresh 256 KiB-1 MiB
/// table per frame; it keeps one `scratch` buffer and this refills it. The
/// caller guarantees `scratch` is scratch: its contents are overwritten.
pub fn pack_payload_priors_adapt_w_scratch(
    payload: &[u8],
    k: u32,
    priors: &[u8],
    wide: bool,
    scratch: &mut Vec<u8>,
) -> Vec<u8> {
    let mask = (1u32 << k) - 1;
    assert_eq!(priors.len(), 1usize << k);
    scratch.clear();
    scratch.extend_from_slice(priors);
    let p = scratch;
    let mut e = RangeEncoder::new();
    let mut ctx = 0u32;
    for &byte in payload {
        for sh in (0..8).rev() {
            let bit = ((byte >> sh) & 1) as u32;
            e.encode(((widen(p[ctx as usize]) as u32) >> 5).clamp(1, 2047), bit);
            p[ctx as usize] = (bump(widen(p[ctx as usize]), bit) >> 8) as u8;
            ctx = ((ctx << 1) | bit) & mask;
        }
    }
    wrap_w(e.finish(), payload, wide)
}

pub fn unpack_payload_priors_adapt(
    blob: &[u8],
    expect: usize,
    k: u32,
    priors: &[u8],
) -> Result<Vec<u8>, String> {
    unpack_payload_priors_adapt_w(blob, expect, k, priors, false)
}

pub fn unpack_payload_priors_adapt_w(
    blob: &[u8],
    expect: usize,
    k: u32,
    priors: &[u8],
    wide: bool,
) -> Result<Vec<u8>, String> {
    let (body, raw) = split_w(blob, expect, wide)?;
    if raw {
        return Ok(body.to_vec());
    }
    let mut out = vec![0u8; expect];
    unpack_priors_adapt_into(body, k, priors, &mut out)?;
    Ok(out)
}

/// Buffer-reuse form of the adapting-prior decoder.
pub fn unpack_payload_priors_adapt_w_into(
    blob: &[u8],
    expect: usize,
    k: u32,
    priors: &[u8],
    wide: bool,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let (body, raw) = split_w(blob, expect, wide)?;
    out.clear();
    if raw {
        out.extend_from_slice(body);
        return Ok(());
    }
    out.resize(expect, 0u8);
    unpack_priors_adapt_into(body, k, priors, out)
}

fn unpack_priors_adapt_into(
    body: &[u8],
    k: u32,
    priors: &[u8],
    out: &mut [u8],
) -> Result<(), String> {
    let mask = (1u32 << k) - 1;
    assert_eq!(priors.len(), 1usize << k);
    let mut p = priors.to_vec();
    let mut d = RangeDecoder::new(body);
    let mut ctx = 0u32;
    for byte in out.iter_mut() {
        let mut acc = 0u8;
        for sh in (0..8).rev() {
            let bit = d.decode(((widen(p[ctx as usize]) as u32) >> 5).clamp(1, 2047));
            acc |= (bit as u8) << sh;
            p[ctx as usize] = (bump(widen(p[ctx as usize]), bit) >> 8) as u8;
            ctx = ((ctx << 1) | bit) & mask;
        }
        *byte = acc;
    }
    Ok(())
}

/// Split a stored blob into `(body, is_verbatim)`.
fn split_w(blob: &[u8], expect: usize, wide: bool) -> Result<(&[u8], bool), String> {
    let hdr = if wide { 4 } else { 2 };
    if blob.len() < hdr {
        return Err("blob shorter than its length prefix".into());
    }
    let n = if wide {
        u32::from_le_bytes(blob[0..4].try_into().unwrap()) as usize
    } else {
        u16::from_le_bytes([blob[0], blob[1]]) as usize
    };
    if n == 0 && expect > 0 {
        return Err("blob length 0 cannot describe a non-empty payload".into());
    }
    if n > expect {
        return Err(format!("blob length {} exceeds payload {}", n, expect));
    }
    let body = &blob[hdr..];
    if n == expect {
        if body.len() < expect {
            return Err(format!(
                "raw payload truncated: {} of {}",
                body.len(),
                expect
            ));
        }
        return Ok((&body[..expect], true));
    }
    if n > body.len() {
        return Err(format!("coded payload truncated: {} of {}", body.len(), n));
    }
    Ok((&body[..n], false))
}

pub fn unpack_payload_k(blob: &[u8], expect: usize, k: u32) -> Result<Vec<u8>, String> {
    if !(8..=20).contains(&k) {
        return Err(format!("k={k} is outside 8..=20"));
    }
    if blob.len() < 2 {
        return Err("blob shorter than its length prefix".into());
    }
    let n = u16::from_le_bytes([blob[0], blob[1]]) as usize;
    if n == 0 {
        return Err(
            "blob stores a zero length; a 65,536-byte payload cannot be represented".into(),
        );
    }
    let body = &blob[2..];
    if n == expect {
        if body.len() < expect {
            return Err(format!(
                "raw payload truncated: {} of {}",
                body.len(),
                expect
            ));
        }
        return Ok(body[..expect].to_vec());
    }
    if n > body.len() {
        return Err("truncated".into());
    }
    let mask = (1u32 << k) - 1;
    let mut d = RangeDecoder::new(&body[..n]);
    let mut p = vec![32768u16; 1 << k];
    let mut ctx: u32 = 0;
    let mut out = vec![0u8; expect];
    for byte in out.iter_mut() {
        let mut acc = 0u8;
        for sh in (0..8).rev() {
            let p16 = p[ctx as usize] as u32;
            let bit = d.decode((p16 >> 5).clamp(1, 2047));
            acc |= (bit as u8) << sh;
            p[ctx as usize] = bump(p[ctx as usize], bit);
            ctx = ((ctx << 1) | bit) & mask;
        }
        *byte = acc;
    }
    Ok(out)
}

#[cfg(test)]
mod cost_tests {
    use super::*;

    /// A range coder must spend what its probabilities claim, within a flush.
    /// This is the meter's meter: if it cannot code a known i.i.d. source at
    /// H(p), no SNR or compression number taken through it means anything.
    #[test]
    fn coder_achieves_its_own_probabilities() {
        for &(p0, n) in &[
            (0.5f64, 200_000usize),
            (0.9, 200_000),
            (0.99, 200_000),
            (0.995, 200_000),
            (0.996, 200_000),
            (0.997, 200_000),
            (0.999, 200_000),
        ] {
            let p11 = ((p0 * 2048.0) as u32).clamp(8, 2040);
            let mut e = RangeEncoder::new();
            let mut s: u64 = 0x9e37_79b9_7f4a_7c15;
            let mut ones = 0usize;
            for _ in 0..n {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                let bit = ((s >> 33) as f64 / (1u64 << 31) as f64) >= p0;
                ones += bit as usize;
                e.encode(p11, bit as u32);
            }
            let bytes = e.finish().len() as f64;
            let emp = ones as f64 / n as f64;
            let h = -((1.0 - emp) * (1.0 - emp).log2() + emp * emp.log2());
            let ideal = n as f64 * h / 8.0;
            let over = 100.0 * (bytes / ideal - 1.0);
            println!("p0={p0}: {bytes} bytes vs ideal {ideal:.0} ({over:+.2}%)");
            // This test only printed before, so a coder regression could not
            // fail it. The p11 quantisation (2040/2048) costs real bits at
            // p0=0.999, so allow that row more headroom than the rest.
            let tolerance = if p0 >= 0.998 { 0.25 } else { 0.05 };
            assert!(
                bytes <= ideal * (1.0 + tolerance),
                "p0={p0}: {bytes} bytes vs ideal {ideal:.0} ({over:+.2}%)"
            );
        }
    }
}
