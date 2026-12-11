//! FIR v2 frame codec: per-frame linear prediction with an integer-only
//! prediction path and a static per-frame probability table.
//!
//! Wire model (what a frame carries), per channel:
//!
//! ```text
//! weights  64 x i8      prediction taps, w[0] applies to the most recent bit
//! scale    u16 LE       bin multiplier, used as (|pred| * scale) >> 16
//! probs    16 x u8      P(residual == 0) per bin, stored as the top 8 bits of
//!                       the 11-bit coder probability (decoded as p8 * 8)
//! ```
//!
//! Conventions, fixed:
//! * a payload bit 0 means +1 and bit 1 means -1;
//! * `predicted_bit = 0 if pred >= 0 else 1`, so a tie predicts bit 0;
//! * `residual = bit ^ predicted_bit`, so residual 0 means the prediction held;
//! * the history register starts at 0x5555_5555_5555_5555 (alternating signs,
//!   zero DC) and carries nothing across frames;
//! * `scale` is the multiplier. |pred| <= 64 * 128 = 8192 and scale <= 65535,
//!   so |pred| * scale <= 536,870,912 and fits u32 with no overflow, no division
//!   and no divide-by-zero;
//! * every probability byte must be in 1..=255 on decode: 0 would collapse the
//!   coder interval to zero width.

use crate::codec::{RangeDecoder, RangeEncoder};

pub const TAPS: usize = 64;
pub const BINS: usize = 16;
pub const WINDOWS: usize = TAPS / 8;
pub const HIST_INIT: u64 = 0x5555_5555_5555_5555;
/// Bytes a model occupies on the wire: 64 weights + 2 scale + 16 probs.
pub const MODEL_LEN: usize = TAPS + 2 + BINS;

/// A frame's serialized model. 82 bytes per channel.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FirModel {
    pub weights: [i8; TAPS],
    pub bin_scale: u16,
    pub probs: [u8; BINS],
}

impl FirModel {
    /// The 82 bytes as they go on the wire.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(TAPS + 2 + BINS);
        v.extend(self.weights.iter().map(|&w| w as u8));
        v.extend_from_slice(&self.bin_scale.to_le_bytes());
        v.extend_from_slice(&self.probs);
        v
    }

    /// Parse and validate. Hostile input must not reach the coder.
    pub fn from_bytes(b: &[u8]) -> Result<Self, String> {
        if b.len() != TAPS + 2 + BINS {
            return Err(format!(
                "fir model is {} bytes, expected {}",
                b.len(),
                TAPS + 2 + BINS
            ));
        }
        let mut weights = [0i8; TAPS];
        for i in 0..TAPS {
            weights[i] = b[i] as i8;
        }
        let bin_scale = u16::from_le_bytes([b[TAPS], b[TAPS + 1]]);
        if bin_scale == 0 {
            return Err("fir model has a zero bin scale".into());
        }
        let mut probs = [0u8; BINS];
        for i in 0..BINS {
            let p = b[TAPS + 2 + i];
            if p == 0 {
                // p8 = 0 would decode to a zero-width interval.
                return Err("fir model has a zero probability byte".into());
            }
            probs[i] = p;
        }
        Ok(FirModel {
            weights,
            bin_scale,
            probs,
        })
    }

    #[inline(always)]
    fn p11(&self, bin: usize) -> u32 {
        // p8 in 1..=255 -> 8..=2040, strictly inside the coder's (0, 2048).
        // `probs` is a public field, so clamp here rather than trusting every
        // caller to have gone through `unpack`.
        (self.probs[bin].max(1) as u32) << 3
    }

    /// [`p11`] for every bin, so a decode loop pays the clamp once per model
    /// instead of once per bit.
    #[inline(always)]
    fn p11_table(&self) -> [u32; BINS] {
        let mut t = [0u32; BINS];
        for (i, &p) in self.probs.iter().enumerate() {
            t[i] = (p.max(1) as u32) << 3;
        }
        t
    }
}

/// Byte-LUT: 8 windows x 256 entries of i16 partial sums (4 KiB), built by
/// bit-doubling. Per bit the prediction is 8 lookups + 7 adds.
pub struct ByteLut {
    lut: [i16; WINDOWS * 256],
}

impl ByteLut {
    pub fn new(w: &[i8; TAPS]) -> Self {
        let mut lut = [0i16; WINDOWS * 256];
        for win in 0..WINDOWS {
            let base = win * 256;
            // Doubling: entry b is the sum for the bits of b, built from the
            // highest bit down so each step adds one weight.
            // Entry b is sum_i s_i * w_i with s_i = +1 for a zero bit and -1 for
            // a one, so the empty byte is +sum(w) and each set bit subtracts 2w.
            lut[base] = w[win * 8..win * 8 + 8].iter().map(|&v| v as i16).sum();
            for bit in 0..8 {
                let step = 1usize << bit;
                let wv = w[win * 8 + bit] as i16;
                for b in 0..step {
                    lut[base + step + b] = lut[base + b] - 2 * wv;
                }
            }
        }
        ByteLut { lut }
    }

    /// `hist` bit i is the bit i steps back; bit 0 is the most recent.
    ///
    /// Written as a balanced add tree, not a left-to-right `s += ..` chain:
    /// this prediction is the loop-carried critical path of the decoder, and
    /// the tree is three dependent adds instead of seven. Each window's
    /// partial sum is at most 8 * 127, so the i16 entries are exact and the
    /// i32 total cannot overflow.
    #[inline(always)]
    pub fn predict(&self, hist: u64) -> i32 {
        let l = &self.lut;
        let w = |i: usize| l[i * 256 + ((hist >> (8 * i)) & 0xFF) as usize] as i32;
        ((w(0) + w(1)) + (w(2) + w(3))) + ((w(4) + w(5)) + (w(6) + w(7)))
    }
}

#[inline(always)]
fn bin_of(pred: i32, scale: u16) -> usize {
    // Guaranteed overflow-free: |pred| <= 8192, scale <= 65535.
    (((pred.unsigned_abs() * scale as u32) >> 16) as usize).min(BINS - 1)
}

/// `ByteLut` with every partial sum pre-multiplied by the frame's `bin_scale`.
///
/// Decode's bin is `(|pred| * scale) >> 16`. Folding `scale` into the table
/// entries makes that a shift, so the per-bit multiply leaves the loop-carried
/// critical path. The entries are `i32` instead of `i16` (8 KiB per channel
/// instead of 4 KiB) but still fit L1 alongside a second channel's table.
///
/// Exactness: each window entry is `scale * sum(s_i * w_i)`, computed without
/// rounding, and `sum of scaled windows` is `scale * pred` as an integer, so
/// `bin` is bit-identical to `bin_of(pred, scale)`. The largest possible value
/// is `65535 * 8192 = 536,862,720`, well inside `i32`.
struct ScaledLut {
    lut: [i32; WINDOWS * 256],
}

impl ScaledLut {
    fn new(w: &[i8; TAPS], scale: u16) -> Self {
        // A hand-built `FirModel` can carry `bin_scale = 0` even though
        // `FirModel::from_bytes` rejects it on the wire. `bin_of(pred, 0)` is
        // always bin 0 and still uses the sign of `pred`, so a zero scale must
        // not erase the sign here: `scale * pred` would collapse to 0 and
        // decode every bit against bit 0. One is the identity for the bin
        // shift because |pred| <= 8192 < 2^16, exactly like `probs.max(1)`.
        let scale = scale.max(1) as i32;
        let mut lut = [0i32; WINDOWS * 256];
        for win in 0..WINDOWS {
            let base = win * 256;
            lut[base] = w[win * 8..win * 8 + 8]
                .iter()
                .map(|&v| v as i32)
                .sum::<i32>()
                * scale;
            for bit in 0..8 {
                let step = 1usize << bit;
                let wv = w[win * 8 + bit] as i32 * scale;
                for b in 0..step {
                    lut[base + step + b] = lut[base + b] - 2 * wv;
                }
            }
        }
        ScaledLut { lut }
    }

    /// `hist` bit i is the bit i steps back; bit 0 is the most recent.
    #[inline(always)]
    fn predict(&self, hist: u64) -> i32 {
        let l = &self.lut;
        let w = |i: usize| l[i * 256 + ((hist >> (8 * i)) & 0xFF) as usize];
        ((w(0) + w(1)) + (w(2) + w(3))) + ((w(4) + w(5)) + (w(6) + w(7)))
    }

    #[inline(always)]
    fn bin(&self, pred_scaled: i32) -> usize {
        ((pred_scaled.unsigned_abs() >> 16) as usize).min(BINS - 1)
    }
}

#[inline(always)]
pub fn predicted_bit(pred: i32) -> u32 {
    if pred >= 0 {
        0
    } else {
        1
    }
}

/// Pack the payload's bits, MSB-first inside each byte, into `u64` words whose
/// bit `i` is the sequence's bit `i` (LSB-first inside the word).
///
/// This is the layout `lpc` used internally; producing it once lets the
/// autocorrelation, the prediction pass and the two encoder passes all read the
/// same buffer instead of materialising a byte-per-bit `Vec` each.
pub fn pack_bits(payload: &[u8]) -> Vec<u64> {
    let mut w = vec![0u64; (payload.len() * 8).div_ceil(64)];
    pack_bits_into(payload, &mut w);
    w
}

/// [`pack_bits`] into a caller-owned word buffer.
///
/// Eight payload bytes are exactly one word, so the bit walk collapses to a
/// big-endian load and a 64-bit reverse: 64 bit tests become two instructions
/// per word.
pub fn pack_bits_into(payload: &[u8], w: &mut [u64]) {
    let mut k = 0usize;
    let mut it = payload.chunks_exact(8);
    for chunk in &mut it {
        let v = u64::from_be_bytes(chunk.try_into().unwrap()).reverse_bits();
        if let Some(dst) = w.get_mut(k) {
            *dst = v;
        }
        k += 1;
    }
    let rem = it.remainder();
    if !rem.is_empty() {
        let mut v = 0u64;
        for (j, &b) in rem.iter().enumerate() {
            v |= (b as u64) << (56 - 8 * j);
        }
        if let Some(dst) = w.get_mut(k) {
            *dst = v.reverse_bits();
        }
    }
}

#[inline(always)]
pub fn bit_at(words: &[u64], i: usize) -> u32 {
    ((words[i >> 6] >> (i & 63)) & 1) as u32
}

/// Reusable scratch for `fit`, one per worker thread. A frame's fit used to
/// allocate a bit-per-byte `Vec`, an `f32` copy of the same bits and an `i32`
/// prediction per bit: ~1 MB of scratch per channel per 16 KB frame. Nothing in
/// here crosses a frame boundary, so a thread-local arena is enough.
#[derive(Default)]
struct FitScratch {
    words: Vec<u64>,
    preds: Vec<i16>,
    /// Signed quantized bin per bit: `+|bin|+1` for a zero prediction,
    /// `-(|bin|+1)` for a one. Stored by `fit` so the encoder does not have to
    /// redo the eight LUT lookups per bit in `pack`.
    bins: Vec<i8>,
    /// One byte per bit, built only by the AVX2 predict path: `vpmaddubsw`
    /// multiplies bytes, so the packed words have to be unpacked first.
    bits8: Vec<u8>,
}

thread_local! {
    static FIT_SCRATCH: std::cell::RefCell<FitScratch> = std::cell::RefCell::new(FitScratch::default());
}

/// Levinson-Durbin with 0.1% diagonal loading, on a +/-1 sequence.
///
/// The autocorrelation is computed with POPCNT over packed words rather than one
/// multiply per bit: for +/-1 samples, sum(x_t * x_{t-d}) = n - 2 * popcount of
/// the bits differing at distance d. That sum is an exact integer, and the float
/// path accumulated the same integer exactly (|sum| <= 32768 < 2^53), so the
/// coefficients - and therefore the encoded bytes - are unchanged.
pub fn lpc(words: &[u64], n: usize, p: usize) -> Vec<f64> {
    lpc_full(words, n, p).0
}

/// Pairs counted for lag `d` over `words`, with bits at or past `valid` masked
/// off. Split out so the popcount can be dispatched: at the default x86-64
/// baseline `count_ones()` lowers to the software fallback, and this loop is
/// 31% of a one-core encode.
#[inline(always)]
fn count_pairs_generic(words: &[u64], d: usize, valid: usize) -> u64 {
    let q = d / 64;
    let s = d % 64;
    let mut count = 0u64;
    for i in 0..words.len() {
        let base = i * 64;
        if base >= valid {
            break;
        }
        let keep = (valid - base).min(64);
        let mask = if keep == 64 {
            u64::MAX
        } else {
            (1u64 << keep) - 1
        };
        // Bit p of (words >> d) is b_{p+d}. `d` is a bit offset, so it spans
        // whole words: shifting a u64 by d >= 64 is a panic in debug and a
        // masked shift in release, which silently corrupted every lag above 64.
        let src = i + q;
        let shifted = if src >= words.len() {
            0
        } else if s == 0 {
            words[src]
        } else {
            (words[src] >> s)
                | if src + 1 < words.len() {
                    words[src + 1] << (64 - s)
                } else {
                    0
                }
        };
        count += ((words[i] ^ shifted) & mask).count_ones() as u64;
    }
    count
}

/// Which popcount the process resolved to. The public core is scalar-only, so
/// this is always 0; the reference path is scalar.
pub fn lpc_popcount_mode() -> u8 {
    0
}

#[inline(always)]
fn count_pairs(words: &[u64], d: usize, valid: usize) -> u64 {
    count_pairs_generic(words, d, valid)
}

/// `lpc` plus the normalised autocorrelation it built, so a caller can compute
/// `w^T R w` without another pass over the bits.
pub(crate) fn lpc_full(words: &[u64], n: usize, p: usize) -> (Vec<f64>, Vec<f64>) {
    if n <= p + 1 {
        return (vec![0.0; p], vec![0.0; p + 1]);
    }
    let mut r = vec![0.0f64; p + 1];
    r[0] = 1.0; // n / n
    for d in 1..=p {
        // Bit p of (w >> d) is b_{p+d}, so a word XOR counts pairs (p, p+d); the
        // valid range is p in [0, n-d).
        let valid = n - d;
        let count = count_pairs(words, d, valid);
        // The sum runs over the valid pairs, not over n.
        let terms = valid as f64;
        r[d] = (terms - 2.0 * count as f64) / terms;
    }
    if r[0] <= 1e-12 {
        return (vec![0.0; p], r);
    }
    // Diagonal loading: a 5th-order noise shaper puts near-nulls in R. A 1e-6
    // floor keeps the recursion off an exact zero without biasing the solve;
    // 1e-3 measured at -8% on the quiet DSD64 loser and about -2% on the DSD128
    // and DSD256 categories (docs/IDEAS.md, 2026-12-11) because it shaded the
    // near-null directions that carry the modulator's long-horizon state.
    r[0] *= 1.000001;
    let mut a = vec![0.0f64; p + 1];
    let mut e = r[0];
    for i in 1..=p {
        let mut acc = r[i];
        for j in 1..i {
            acc += a[j] * r[i - j];
        }
        let k = -acc / e;
        let prev = a.clone();
        a[i] = k;
        for j in 1..i {
            a[j] = prev[j] + k * prev[i - j];
        }
        e *= 1.0 - k * k;
        if e <= 1e-12 {
            break;
        }
    }
    let a: Vec<f64> = a[1..].iter().map(|v| -v).collect();
    (a, r)
}

/// The two bin histograms the model is built from.
pub(crate) type Counts = ([u32; BINS], [u32; BINS]);

/// Predict, bin, cache the signed bin and count the residual, branchlessly: the
/// counter update is masked rather than jumped on, which is worth 1.5x on its
/// own because the residual is close to a coin flip.
#[inline(always)]
fn predict_bins_scalar(
    words: &[u64],
    n: usize,
    lut: &ByteLut,
    scale: u16,
    bins: &mut [i8],
) -> Counts {
    let mut c0 = [0u32; BINS];
    let mut c1 = [0u32; BINS];
    let mut hist = HIST_INIT;
    for t in 0..n {
        let pred = lut.predict(hist);
        let bin = bin_of(pred, scale);
        let code = (bin as i8) + 1;
        bins[t] = if pred >= 0 { code } else { -code };
        let bit = bit_at(words, t);
        let same = (bit ^ predicted_bit(pred)) ^ 1;
        c0[bin] += same;
        c1[bin] += 1 - same;
        hist = (hist << 1) | bit as u64;
    }
    (c0, c1)
}

// Bits per tile. The byte-per-bit plane for a 64 KiB frame is 512 KiB, which
// does not fit the 256 KiB L2 of this host, so writing the whole plane and then
// walking it back costs more than the dot product itself. A 4 KiB tile plus the
// 64-byte history halo is written and read while still in L1.

/// The 64-bit history at `t`: bit `j` is the bit `j` steps back, which is
/// `reverse_bits` of the packed window starting at `t - TAPS`.
#[inline(always)]
fn hist_at(words: &[u64], t: usize) -> u64 {
    let i = t - TAPS;
    let w = i >> 6;
    let sh = i & 63;
    let mut x = words[w] >> sh;
    if sh != 0 {
        if let Some(&next) = words.get(w + 1) {
            x |= next << (64 - sh);
        }
    }
    x.reverse_bits()
}

/// Strided histogram: predict and count every `stride`-th bit, and never write
/// the bin plane. The caller must then encode with `pack_fused`.
///
/// The history is read straight out of the packed words instead of walking every
/// bit to shift it in; that walk was 1086 ms on a DSD64 file and dominated the pass.
fn predict_bins_sampled(
    words: &[u64],
    n: usize,
    lut: &ByteLut,
    scale: u16,
    stride: usize,
) -> Counts {
    let mut c0 = [0u32; BINS];
    let mut c1 = [0u32; BINS];
    let mut t = TAPS;
    while t < n {
        let pred = lut.predict(hist_at(words, t));
        let bin = bin_of(pred, scale);
        let bit = bit_at(words, t);
        let same = (bit ^ predicted_bit(pred)) ^ 1;
        c0[bin] += same;
        c1[bin] += 1 - same;
        // A caller may pass a stride that cannot be added without wrapping.
        t = t.saturating_add(stride);
    }
    (c0, c1)
}

/// Dispatch: the public core has one path, the branchless byte-LUT loop. The
/// this is the scalar predictor.
#[allow(clippy::too_many_arguments)]
fn predict_bins(
    payload: &[u8],
    words: &[u64],
    n: usize,
    lut: &ByteLut,
    weights: &[i8; TAPS],
    scale: u16,
    bins: &mut [i8],
    bits8: &mut Vec<u8>,
    stride: usize,
) -> Counts {
    let _ = (payload, weights, bits8);
    if stride > 1 {
        return predict_bins_sampled(words, n, lut, scale, stride);
    }
    predict_bins_scalar(words, n, lut, scale, bins)
}

/// Fused encode entry point. The public core has only the two-pass `pack`; the
/// this is the scalar fused path.
pub fn pack_fused(payload: &[u8], m: &FirModel) -> Vec<u8> {
    pack(payload, m)
}

/// Fit a model to one frame's payload bytes. Encoder-side only: this is the one
/// place floating point is allowed, and nothing it computes crosses the wire
/// except the quantized model.
pub fn fit(payload: &[u8]) -> FirModel {
    FIT_SCRATCH.with(|s| fit_into(payload, &mut s.borrow_mut(), 1, true))
}

/// Fit without filling the bin plane, estimating the 16 probabilities from every
/// `stride`-th bit. Pair with `pack_fused`, which recomputes the predictions.
pub fn fit_sampled(payload: &[u8], stride: usize) -> FirModel {
    // A caller-supplied stride may exceed the next power of two that fits in a
    // usize; `next_power_of_two` would panic there. Any stride >= the payload
    // samples the same first bit, so the saturating fallback is equivalent.
    let stride = stride
        .max(1)
        .checked_next_power_of_two()
        .unwrap_or(usize::MAX);
    FIT_SCRATCH.with(|s| fit_into(payload, &mut s.borrow_mut(), stride, false))
}

fn fit_into(payload: &[u8], s: &mut FitScratch, stride: usize, empirical: bool) -> FirModel {
    let n = payload.len() * 8;
    s.words.clear();
    s.words.resize(n.div_ceil(64), 0);
    pack_bits_into(payload, &mut s.words);
    let tl = if crate::format::phase::on() {
        Some(std::time::Instant::now())
    } else {
        None
    };
    let (a, r) = lpc_full(&s.words, n, TAPS);
    if let Some(t0) = tl {
        crate::format::phase::since(crate::format::phase::FIT_LPC, t0);
    }
    let max_abs = a.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let qmax = 127.0f64;
    let mut weights = [0i8; TAPS];
    if max_abs > 1e-12 {
        for (i, v) in a.iter().enumerate() {
            weights[i] = ((v / max_abs) * qmax).round().clamp(-qmax, qmax) as i8;
        }
    }

    if !empirical {
        // sigma from w^T R w instead of the actual predictions: one pass then
        // predicts, bins, counts and caches the bins, with no i16 prediction
        // array and no 131k-element mean_sq.
        let mut var = 0.0f64;
        for i in 0..TAPS {
            for j in 0..TAPS {
                var += (weights[i] as f64) * (weights[j] as f64) * r[i.abs_diff(j)];
            }
        }
        let sigma = var.max(1.0).sqrt();
        let step = (2.5 * sigma).max(1.0);
        let bin_scale = (BINS as f64 * 65536.0 / step)
            .max(1.0)
            .round()
            .clamp(1.0, 65535.0) as u16;
        let lut = ByteLut::new(&weights);
        s.bins.clear();
        // `predict_bins` returns early for stride > 1 without touching the bin
        // plane, so filling 512 KiB there was pure waste.
        if stride == 1 {
            s.bins.resize(n, 0);
        }
        let tp = if crate::format::phase::on() {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let (c0, c1) = predict_bins(
            payload,
            &s.words,
            n,
            &lut,
            &weights,
            bin_scale,
            &mut s.bins,
            &mut s.bits8,
            stride,
        );
        if let Some(t0) = tp {
            crate::format::phase::since(crate::format::phase::FIT_PRED, t0);
        }
        let mut probs = [0u8; BINS];
        for b in 0..BINS {
            let a0 = c0[b] as f64 + 1.0;
            let a1 = c1[b] as f64 + 1.0;
            let p11 = (2048.0 * a0 / (a0 + a1)).round().clamp(8.0, 2040.0);
            probs[b] = (p11 / 8.0).round().clamp(1.0, 255.0) as u8;
        }
        return FirModel {
            weights,
            bin_scale,
            probs,
        };
    }
    // Two passes: predictions, then the spread that scales the bins.
    let lut = ByteLut::new(&weights);
    let mut hist = HIST_INIT;
    let tp = if crate::format::phase::on() {
        Some(std::time::Instant::now())
    } else {
        None
    };
    s.preds.clear();
    s.preds.reserve(n);
    for t in 0..n {
        s.preds.push(lut.predict(hist) as i16);
        hist = (hist << 1) | bit_at(&s.words, t) as u64;
    }
    if let Some(t0) = tp {
        crate::format::phase::since(crate::format::phase::FIT_PRED, t0);
    }
    let nf = n.max(1) as f64;
    let mean_sq: f64 = s
        .preds
        .iter()
        .map(|&p| (p as f64) * (p as f64))
        .sum::<f64>()
        / nf;
    // `preds` are integer sums of +/-i8 weights, so the spread must be measured in
    // those same units: bin = |pred| / (2.5 sigma) * BINS becomes
    // (|pred| * num) >> 16 with num = BINS * 65536 / (2.5 sigma).
    let step_i = (2.5 * mean_sq.sqrt()).max(1.0);
    let num = (BINS as f64 * 65536.0 / step_i).max(1.0);
    let bin_scale = num.round().clamp(1.0, 65535.0) as u16;

    // Residual counts per bin with the exact integer path the decoder will run.
    let tc = if crate::format::phase::on() {
        Some(std::time::Instant::now())
    } else {
        None
    };
    let mut c0 = [0u32; BINS];
    let mut c1 = [0u32; BINS];
    s.bins.clear();
    s.bins.resize(n, 0);
    for (t, &pred16) in s.preds.iter().enumerate() {
        let pred = pred16 as i32;
        let bin = bin_of(pred, bin_scale);
        let code = (bin as i8) + 1;
        s.bins[t] = if pred >= 0 { code } else { -code };
        let same = (bit_at(&s.words, t) ^ predicted_bit(pred)) ^ 1;
        c0[bin] += same;
        c1[bin] += 1 - same;
    }
    if let Some(t0) = tc {
        crate::format::phase::since(crate::format::phase::FIT_COUNT, t0);
    }
    let mut probs = [0u8; BINS];
    for b in 0..BINS {
        let a0 = c0[b] as f64 + 1.0;
        let a1 = c1[b] as f64 + 1.0;
        let p11 = (2048.0 * a0 / (a0 + a1)).round().clamp(8.0, 2040.0);
        probs[b] = (p11 / 8.0).round().clamp(1.0, 255.0) as u8;
    }

    FirModel {
        weights,
        bin_scale,
        probs,
    }
}

/// Fit and leave the signed bin codes in this thread's scratch, so `pack_cached`
/// can skip the LUT pass. Must be followed by `pack_cached` on the same thread;
/// it is a cache, not a public API.
pub(crate) fn fit_cached(payload: &[u8]) -> FirModel {
    FIT_SCRATCH.with(|s| fit_into(payload, &mut s.borrow_mut(), 1, true))
}

/// Encode with the bins left by `fit_cached` into a caller-owned buffer: `None`
/// means the buffer was too small.
pub(crate) fn pack_cached_into(payload: &[u8], m: &FirModel, out: &mut [u8]) -> Option<usize> {
    FIT_SCRATCH.with(|s| {
        let s = s.borrow();
        assert_eq!(
            s.bins.len(),
            payload.len() * 8,
            "pack_cached without fit_cached"
        );
        crate::codec::encode_fir_into(payload, &s.bins, &m.probs, out)
    })
}

/// Code one frame with a pre-fitted model.
pub fn pack(payload: &[u8], m: &FirModel) -> Vec<u8> {
    let lut = ByteLut::new(&m.weights);
    let words = pack_bits(payload);
    let n = payload.len() * 8;
    let mut e = RangeEncoder::new();
    let mut hist = HIST_INIT;
    for t in 0..n {
        let pred = lut.predict(hist);
        let bin = bin_of(pred, m.bin_scale);
        let bit = bit_at(&words, t);
        let residual = bit ^ predicted_bit(pred);
        e.encode(m.p11(bin), residual);
        hist = (hist << 1) | bit as u64;
    }
    e.finish()
}

/// Code one frame into a caller-owned buffer, returning the stream length, or
/// `None` if `out` was too small.
///
/// This is the same coding loop as [`pack`] with the output in memory the
/// caller already owns. The streaming writer keeps one buffer per batch instead
/// of allocating and first-touching ~1.25x the payload for every channel of
/// every frame; that allocation (not the memset) is what the old `set_len`
/// shortcut was buying, and this gets it back without uninitialised memory.
pub fn pack_into(payload: &[u8], m: &FirModel, out: &mut [u8]) -> Option<usize> {
    let lut = ByteLut::new(&m.weights);
    let words = pack_bits(payload);
    let n = payload.len() * 8;
    let mut st = crate::codec::RcState::new(out);
    let mut hist = HIST_INIT;
    for t in 0..n {
        let pred = lut.predict(hist);
        let bin = bin_of(pred, m.bin_scale);
        let bit = bit_at(&words, t);
        let residual = bit ^ predicted_bit(pred);
        st.encode(m.p11(bin), residual);
        hist = (hist << 1) | bit as u64;
    }
    st.finish()
}

/// Decode one frame into a caller-owned buffer. `payload_len` is the exact
/// number of bytes to reproduce.
///
/// The old decoder built a byte-per-bit `Vec` (8x the payload) and then packed
/// it with a second pass; this writes each finished byte straight into `out`.
pub fn unpack_into(
    blob: &[u8],
    payload_len: usize,
    m: &FirModel,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let lut = ScaledLut::new(&m.weights, m.bin_scale);
    let p11 = m.p11_table();
    let mut d = RangeDecoder::new(blob);
    let mut hist = HIST_INIT;
    out.clear();
    out.resize(payload_len, 0);
    for byte in out.iter_mut() {
        let mut acc = 0u8;
        for _ in 0..8 {
            let pred = lut.predict(hist);
            let residual = d.decode(p11[lut.bin(pred)]);
            let bit = residual ^ (pred < 0) as u32;
            acc = (acc << 1) | bit as u8;
            hist = (hist << 1) | bit as u64;
        }
        *byte = acc;
    }
    Ok(())
}

/// Decode two independent channel payloads in one loop.
///
/// Channels inside a frame share nothing — separate model, separate range
/// decoder, separate history — so interleaving them lets an out-of-order core
/// overlap two `predict -> range decode -> history update` chains instead of
/// stalling on one. `lsb` builds each byte in DSF order directly, which is the
/// same bytes `reverse_bits` would produce in a second pass.
#[allow(clippy::too_many_arguments)]
pub fn unpack_pair_into(
    blob0: &[u8],
    blob1: &[u8],
    payload_len: usize,
    m0: &FirModel,
    m1: &FirModel,
    out0: &mut Vec<u8>,
    out1: &mut Vec<u8>,
    lsb: bool,
) -> Result<(), String> {
    let lut0 = ScaledLut::new(&m0.weights, m0.bin_scale);
    let lut1 = ScaledLut::new(&m1.weights, m1.bin_scale);
    let p110 = m0.p11_table();
    let p111 = m1.p11_table();
    let mut d0 = RangeDecoder::new(blob0);
    let mut d1 = RangeDecoder::new(blob1);
    let mut h0 = HIST_INIT;
    let mut h1 = HIST_INIT;
    out0.clear();
    out0.resize(payload_len, 0);
    out1.clear();
    out1.resize(payload_len, 0);
    for (b0, b1) in out0.iter_mut().zip(out1.iter_mut()) {
        let mut a0 = 0u8;
        let mut a1 = 0u8;
        for _ in 0..8 {
            let p0 = lut0.predict(h0);
            let p1 = lut1.predict(h1);
            let r0 = d0.decode(p110[lut0.bin(p0)]);
            let r1 = d1.decode(p111[lut1.bin(p1)]);
            let bit0 = r0 ^ (p0 < 0) as u32;
            let bit1 = r1 ^ (p1 < 0) as u32;
            if lsb {
                a0 = (a0 >> 1) | ((bit0 as u8) << 7);
                a1 = (a1 >> 1) | ((bit1 as u8) << 7);
            } else {
                a0 = (a0 << 1) | bit0 as u8;
                a1 = (a1 << 1) | bit1 as u8;
            }
            h0 = (h0 << 1) | bit0 as u64;
            h1 = (h1 << 1) | bit1 as u64;
        }
        *b0 = a0;
        *b1 = a1;
    }
    Ok(())
}

/// Decode four independent channel payloads in one loop.
///
/// This is [`unpack_pair_into`] extended across a frame boundary: two
/// consecutive stereo frames carry four independent tag-2 chains, and a
/// worker that has both images can overlap all four instead of running two
/// pair loops back to back. The chains share nothing — separate model,
/// separate range decoder, separate history — so the output is bit-identical
/// to decoding the two frames sequentially.
///
/// Measured on an i5-9500: the four-way loop is ~27% faster than two pair
/// loops once [`ScaledLut`] and the 64-bit refill are in, and only ~7% faster
/// without them (two chains alone nearly saturate the issue width).
#[allow(clippy::too_many_arguments)]
pub fn unpack_quad_into(
    blobs: [&[u8]; 4],
    payload_len: usize,
    models: [&FirModel; 4],
    outs: [&mut Vec<u8>; 4],
    lsb: bool,
) -> Result<(), String> {
    let l0 = ScaledLut::new(&models[0].weights, models[0].bin_scale);
    let l1 = ScaledLut::new(&models[1].weights, models[1].bin_scale);
    let l2 = ScaledLut::new(&models[2].weights, models[2].bin_scale);
    let l3 = ScaledLut::new(&models[3].weights, models[3].bin_scale);
    let p0 = models[0].p11_table();
    let p1 = models[1].p11_table();
    let p2 = models[2].p11_table();
    let p3 = models[3].p11_table();
    let mut d0 = RangeDecoder::new(blobs[0]);
    let mut d1 = RangeDecoder::new(blobs[1]);
    let mut d2 = RangeDecoder::new(blobs[2]);
    let mut d3 = RangeDecoder::new(blobs[3]);
    let mut h0 = HIST_INIT;
    let mut h1 = HIST_INIT;
    let mut h2 = HIST_INIT;
    let mut h3 = HIST_INIT;
    let [o0, o1, o2, o3] = outs;
    for o in [&mut *o0, &mut *o1, &mut *o2, &mut *o3] {
        o.clear();
        o.resize(payload_len, 0);
    }
    for i in 0..payload_len {
        let mut a0 = 0u8;
        let mut a1 = 0u8;
        let mut a2 = 0u8;
        let mut a3 = 0u8;
        for _ in 0..8 {
            let x0 = l0.predict(h0);
            let x1 = l1.predict(h1);
            let x2 = l2.predict(h2);
            let x3 = l3.predict(h3);
            let r0 = d0.decode(p0[l0.bin(x0)]);
            let r1 = d1.decode(p1[l1.bin(x1)]);
            let r2 = d2.decode(p2[l2.bin(x2)]);
            let r3 = d3.decode(p3[l3.bin(x3)]);
            let t0 = r0 ^ (x0 < 0) as u32;
            let t1 = r1 ^ (x1 < 0) as u32;
            let t2 = r2 ^ (x2 < 0) as u32;
            let t3 = r3 ^ (x3 < 0) as u32;
            if lsb {
                a0 = (a0 >> 1) | ((t0 as u8) << 7);
                a1 = (a1 >> 1) | ((t1 as u8) << 7);
                a2 = (a2 >> 1) | ((t2 as u8) << 7);
                a3 = (a3 >> 1) | ((t3 as u8) << 7);
            } else {
                a0 = (a0 << 1) | t0 as u8;
                a1 = (a1 << 1) | t1 as u8;
                a2 = (a2 << 1) | t2 as u8;
                a3 = (a3 << 1) | t3 as u8;
            }
            h0 = (h0 << 1) | t0 as u64;
            h1 = (h1 << 1) | t1 as u64;
            h2 = (h2 << 1) | t2 as u64;
            h3 = (h3 << 1) | t3 as u64;
        }
        o0[i] = a0;
        o1[i] = a1;
        o2[i] = a2;
        o3[i] = a3;
    }
    Ok(())
}

/// Allocating form, kept for tests.
pub fn unpack(blob: &[u8], payload_len: usize, m: &FirModel) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    unpack_into(blob, payload_len, m, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod popcount_tests {
    use super::*;

    fn words_for(n: usize, seed: u64) -> Vec<u64> {
        let mut s = seed;
        (0..n.div_ceil(64))
            .map(|_| {
                s = s
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                s
            })
            .collect()
    }

    /// The scalar count is the only public path; it must still agree with the
    /// generic reference for every lag, including n values that are not a
    /// multiple of 64 (the masked tail) and lags that cross a word boundary.
    #[test]
    fn popcount_matches_the_generic_reference() {
        for &n in &[1usize, 63, 64, 65, 127, 128, 129, 1000, 4096, 8191] {
            let words = words_for(n, n as u64 * 7919);
            for d in 1..=64usize {
                if n <= d + 1 {
                    continue;
                }
                let valid = n - d;
                assert_eq!(
                    count_pairs(&words, d, valid),
                    count_pairs_generic(&words, d, valid)
                );
            }
        }
    }

    #[test]
    fn the_public_core_is_scalar() {
        assert_eq!(lpc_popcount_mode(), 0);
    }
}

#[cfg(test)]
mod pred_parity_tests {
    use super::*;

    fn pack_words(payload: &[u8]) -> Vec<u64> {
        let n = payload.len() * 8;
        let mut words = vec![0u64; n.div_ceil(64)];
        let mut i = 0usize;
        for &byte in payload {
            for sh in (0..8).rev() {
                if (byte >> sh) & 1 != 0 {
                    words[i >> 6] |= 1u64 << (i & 63);
                }
                i += 1;
            }
        }
        words
    }

    /// Payload lengths that exercise every tail case: shorter than TAPS, exactly
    /// TAPS, TAPS+1, and 0..7 past a multiple of 8.
    #[allow(dead_code)]
    fn lengths() -> Vec<usize> {
        let mut v: Vec<usize> = (1..=40).map(|n| n * 8).collect();
        for extra in 0..8 {
            for base in [64usize, 72, 96, 128, 256, 4096, 8192] {
                v.push(base + extra);
            }
        }
        v.push(8 * 65536);
        v.sort_unstable();
        v.dedup();
        v
    }

    fn payload(nbits: usize, seed: u64) -> Vec<u8> {
        let mut s = seed | 1;
        let mut v = Vec::with_capacity(nbits.div_ceil(8));
        for _ in 0..nbits.div_ceil(8) {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            v.push((s >> 24) as u8);
        }
        v
    }

    fn weight_sets() -> Vec<[i8; TAPS]> {
        let mut all_pos = [127i8; TAPS];
        let mut all_neg = [-127i8; TAPS];
        let mut alt = [0i8; TAPS];
        let mut alt2 = [0i8; TAPS];
        let mut extremes = [0i8; TAPS];
        for i in 0..TAPS {
            alt[i] = if i % 2 == 0 { 127 } else { -127 };
            alt2[i] = if (i / 4) % 2 == 0 { -127 } else { 127 };
            // Only the outermost taps carry weight: the case where the dot
            // product's first and last lane dominate.
            extremes[i] = if !(4..TAPS - 4).contains(&i) { 127 } else { 0 };
        }
        // Keep the first three alive as separate values for the assertion below.
        all_pos[0] = 126;
        all_neg[0] = -126;
        vec![all_pos, all_neg, alt, alt2, extremes]
    }

    /// `hist_at` must reproduce the incrementally shifted history exactly, since
    /// the sampled histogram reads it directly instead of walking every bit.
    #[test]
    fn sampled_history_matches_the_walk() {
        for nbits in (1..=40).map(|n| n * 8).chain([65, 71, 129, 1000, 8192]) {
            let bytes = payload(nbits, 0x5EED ^ nbits as u64);
            let words = pack_words(&bytes);
            let mut hist = HIST_INIT;
            for t in 0..nbits {
                if t >= TAPS {
                    assert_eq!(hist_at(&words, t), hist, "t={t} of {nbits}");
                }
                hist = (hist << 1) | bit_at(&words, t) as u64;
            }
        }
    }

    /// A hand-built model can carry `bin_scale = 0` even though the wire format
    /// rejects it. `bin_of(pred, 0)` is always bin 0 but still uses the sign of
    /// `pred`, so all three decoders must reproduce `pack`, which uses the
    /// unscaled prediction's sign.
    #[test]
    fn zero_bin_scale_round_trips_through_all_three_decoders() {
        let m = FirModel {
            weights: weight_sets()[3],
            bin_scale: 0,
            probs: core::array::from_fn(|i| (9 + i * 13) as u8),
        };
        let payloads: Vec<Vec<u8>> = (0..4).map(|k| payload(8192, 0xABCD ^ k as u64)).collect();
        let blobs: Vec<Vec<u8>> = payloads.iter().map(|p| pack(p, &m)).collect();

        for (p, b) in payloads.iter().zip(&blobs) {
            assert_eq!(unpack(b, p.len(), &m).unwrap(), *p);
        }
        let b = |k: usize| blobs[k].as_slice();
        let mut out0 = Vec::new();
        let mut out1 = Vec::new();
        unpack_pair_into(
            b(0),
            b(1),
            payloads[0].len(),
            &m,
            &m,
            &mut out0,
            &mut out1,
            false,
        )
        .unwrap();
        assert_eq!(out0, payloads[0]);
        assert_eq!(out1, payloads[1]);

        let mut outs: [Vec<u8>; 4] = std::array::from_fn(|_| Vec::new());
        let (l, r) = outs.split_at_mut(2);
        let (a0, a1) = l.split_at_mut(1);
        let (b0, b1) = r.split_at_mut(1);
        unpack_quad_into(
            [b(0), b(1), b(2), b(3)],
            payloads[0].len(),
            [&m, &m, &m, &m],
            [&mut a0[0], &mut a1[0], &mut b0[0], &mut b1[0]],
            false,
        )
        .unwrap();
        for k in 0..4 {
            assert_eq!(outs[k], payloads[k], "quad channel {k}");
        }
    }

    /// The scalar predictor and the public dispatcher must agree.
    #[test]
    fn dispatcher_matches_the_scalar_reference() {
        let weights = weight_sets()[2];
        let nbits = 8192 + 3;
        let bytes = payload(nbits, 7);
        let words = pack_words(&bytes);
        let lut = ByteLut::new(&weights);
        let mut bins_ref = vec![0i8; nbits];
        let c_ref = predict_bins_scalar(&words, nbits, &lut, 4096, &mut bins_ref);
        let mut bins = vec![0i8; nbits];
        let mut bits8 = Vec::new();
        let c = predict_bins(
            &bytes, &words, nbits, &lut, &weights, 4096, &mut bins, &mut bits8, 1,
        );
        assert_eq!(bins_ref, bins);
        assert_eq!(c_ref, c);
    }
}
