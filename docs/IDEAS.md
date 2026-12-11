# LDSA — ideas worth keeping

Speculative, not planned. Each entry says what it would buy, what it costs, and
how it would be measured. Nothing here is a commitment; anything that gets built
moves into `BENCHMARKS.md` or `ARCHITECTURE.md` with numbers.

Ordering is by expected value per hour, not by ambition.

---

## 2026-12-11 — predictor/feature sweep (the second proposal)

Seven structural ideas from a second review. Each one was fitted per frame and
scored on the same sampled frames as the current model (in-sample, like the
encoder), then the one that looked good was re-checked with core's real packer
so the number is bytes, not a cost model. Three files: the worst quiet DSD64
loser (12.7% behind WavPack `-h`), a dense DSD64 file (34% ahead), and a quiet
DSD128 loser (10.3% behind).

| variant | quiet DSD64 | dense DSD64 | DSD128 |
|---|---|---|---|
| **no diagonal loading (λ=1e-6)** | **−8.32%** | **−1.54%** | **−1.98%** |
| **clipped-i8 scale search** | **−6.14%** | **−1.54%** | **−1.71%** |
| nl 16 bins × 64 contexts, holdout | −3.69% | +2.22% | −1.77% |
| i16 weights | +0.35% | +0.41% | +0.31% |
| FIR + 4 leaky integrators (ARMA) | +0.83% | +0.72% | +0.19% |
| 2× / 4× sub-frame models | +0.38 / +1.44% | −0.87 / −0.34% | +0.44 / +1.33% |
| logistic (IRLS) weight refit | +4.57% | +11.49% | — |
| 12-bit probabilities (`p12`) | −0.03% | −0.05% | −0.01% |

The first two rows are end-to-end `ldsa pack` bytes and 32 KiB harness bytes
respectively; the rest are 32 KiB cost-model figures.

### Keep: drop the 1.001 diagonal loading (wire rev 2, free)

`lpc_full` multiplies `r[0]` by 1.001 before Levinson "to keep the solve well
behaved". Measured against the real packer, that loading is the single most
expensive line in the encoder:

- worst quiet DSD64 loser: **−8.32%** end-to-end (`ldsa pack`, 20.5 s both
  builds), dense DSD64 **−1.54%**, DSD128 loser **−1.98%**;
- 16-file size-stratified sample per category: **DSD64 −3.45%** (ratio 2.140 vs
  WavPack 1.949 → 9.8% smaller, was 5.7%), **DSD128 −1.99%** (1.781 vs 1.763 —
  the category flips from a 0.98% loss to a 1.01% win);
- public 10-file set (DSD64–DSD256): **−3.58%** aggregate; the six DSD256
  NoqueStudio files alone lose 3.0–5.6%, so the +2.6% DSD256 gap flips too;
- λ=1e-6 and λ=0 are within 0.1 pp of each other; 1e-4 already gives back 1%,
  1e-3 (today) gives back 8%, 1e-2 costs +8–13%. The value was never the
  problem: 1e-3 is roughly 1000× the conditioning the data needs;
- safety: 123 tests pass, clippy clean; synthetic silence is byte-identical and
  alternating 0x55/0xAA is smaller; audit and round-trip are byte-identical;
  max|a| stays 2.4–5.7 on sampled frames; `e <= 1e-12` still guards the
  recursion;
- encode and decode speed unchanged; zero decoder change; 82-byte model
  unchanged.

Why it works: the model is fitted and transmitted per frame, so in-sample fit
is the objective. Loading `r[0]` by 0.1% biases the solve away from the least-
squares optimum along exactly the near-null directions a 5th-order shaper
creates — the ones carrying the modulator's long-horizon state.

### Superseded: clipped-i8 scale search

The first measured win, but it does not stack with the un-loaded solve:
λ=1e-6 + ×1.25 clip gives **−4.2%** on the quiet file where λ=1e-6 alone gives
−8.1%, and **+0.6%** on the dense file where λ=1e-6 alone gives −2.8%. The clip
search was compensating for the loaded fit crushing the tap tail; once the fit
is un-loaded it is redundant. Grid past 1.5 is dead too: no frame in 78 ever
picked ×2.0 or above, and forced it costs +12% to +80%.

### Dead, with numbers

**Diagonal loading as a *tuning* knob.** λ=0, 1e-6 and 1e-5 are within 0.1 pp of
each other; only removing the 1e-3 baseline matters. Tuning the value is not a
lever on its own.

**Selector stride (only relevant if the clip search is revived).** Scoring every
64th bit keeps 99.7% of the full-frame oracle gain (24/26, 21/26, 23/26 frame
matches) at 1/8 of the sampled count; 8×1024-bit contiguous chunks are worse
(15–24/26). The sampling was never the expensive part — the five prediction
passes were.

**`bin_scale` multiplier.** c=1.25 or 1.75 gives −0.14 to −0.24% on its own, and
the per-frame (λ,c) grid adds ~0.1–0.3 pp on top of λ alone. Free to try per
frame (bin_scale is already transmitted), small enough to fold in rather than
schedule.

**FIR + leaky integrators (the headline Rev 3 idea).** Four multi-timescale
integrators (`>>4/6/8/10`) fitted to the i8 LPC residual, i16 integrator taps,
integer states: **+0.19% to +0.83%**. A joint 68×68 normal-equation solve is
ill-conditioned (the integrators are near-collinear with each other and with the
FIR DC sum) and produced predictions 2× worse; the two-stage residual fit is the
generous version and it still loses. WavPack's cascade is not reproducible as a
cheap additive term on top of this FIR.

**i16 weights.** 32767-scale taps, same frame: **+0.3–0.4%** — the bin scale
(`u16`) loses resolution at 256× the prediction range. Whatever quantisation
noise i8 has, it is not the DSD256 gap, and the +64 bytes of header are not
earned.

**Logistic (IRLS) weight refinement.** Warm-started from LPC, two Newton steps
on sign log-loss, re-quantized to i8: **+4.6%** quiet, **+11.5%** dense. The
coder is scored on bin-conditional probabilities that are counted in-sample
anyway; a better global sign classifier is not a better bin partition.

**Sub-frame models.** 2 or 4 models per 64 KiB frame, each fitted on its own
segment: −0.9% on dense DSD64 but +0.4% to +1.4% elsewhere, and it needs a wire
tag. Noise, not a lever.

**12-bit probabilities / logit-spaced `p8` LUT.** The 99.61% ceiling is real but
it is hit on almost nothing: **−0.01% to −0.05%**. Silence is not a meaningful
share of any real file.

### Still open: nonlinear window-0 table

The 16-bin × 64-context upper bound is the only other row that shows real
upside, and only on quiet material: **−3.7% / −4.3%** holdout on the quiet
DSD64 file, −1.8% on DSD128, +2.1% (overfit) on dense DSD64. It needs a wire
tag and its cheap version (a 64-entry `nl[hist & 63]` plus DC bias folded into
`lut[0]`) is strictly weaker than the 1024-state table that produced those
numbers, so the honest expectation is a fraction of them. Worth a proper
alternating fit before any Rev 3 decision, not before.

Harness: `scratch/tagtest/src/bin/{upgrades,packtest2,ridge,ridgepack}.rs` and
`scratch/cat_test.py` (outside the repo).

---

## 2026-12-11 — evaluation of a third-party optimisation proposal

A review proposed ~15 changes. Every one was checked against the 0.14.1 tree and,
where it claimed a density win, measured on real frames. Results below; the
scratch harness lives outside the repo and the source corpus is private, so only
relative figures are recorded here.

### Measured, and dead

**Tag 1 (`k=8`) on quiet frames.** The gate
`fir_len * 100 > raw_len * 92` is real (`container.rs:91`,
`format.rs:2513`), so Tag 1 is only tried when FIR is weak. But on the files
where LDSA actually loses to WavPack (`-h`), the k-coder loses to FIR by
**14–23%**, and `k=10/11/12` are no better — **6 wins in 1,880 channel-frames**,
all marginal. Enabling Tag 1 unconditionally is density-neutral (the encoder
takes the minimum) and costs a second full pass. It is not a density fix.

**A 128-tap tag for DSD128+.** Fitting 128 taps per frame and coding the same
16-bin model: **−0.5%** on the worst DSD64 loser, **−1.5%** on a DSD128 loser,
**−2.8%** on a dense DSD64 file. 192/256 taps are worse than 128. The file that
needs help most gains least, so the "64 taps is too short at higher rates"
theory does not survive contact with the data.

**More probability bins.** Same predictions resolved into more static bins:
32 bins **−0.2%**, 64 bins ~0.0%, 256 bins **+1.2%** (header cost dominates).
The 16-bin piecewise-constant model is not the bottleneck.

**Prime sampling stride.** The whole stride-16 sampling error, measured against
a full pass, is ~0.5%. Any stride change is bounded by that, not by 7–12%.

**A generic adaptive predictor (NLMS).** 64-tap NLMS on the ±1 bit stream,
reset per frame, no transmitted weights: **+32% to +71%** versus the static
in-sample LPC, depending on step size (best μ=0.1, 0.542 vs 0.410 bits/bit).
The static per-frame fit is already a strong baseline; "make the predictor
adaptive" is not a shortcut to WavPack `-h`. Only the specific filter structure
is worth porting.

**Intra-frame adaptive probabilities.** Same predictions, the transmitted priors
as the starting point, `bump()` after every bit: shift 8 gains **0.07–0.40%**,
shift 6 is ±0.5%, shift 4 (the k-coder's own rate) **costs 3.6–4.6%**; 64 bins
with adaptation is no better. WavPack's per-bit-updated 256-entry table is not
where its 10–14% lives either.

### Landed in 0.15.0 (wire rev 2, bytes unchanged)

**Persistent encode pipeline.** The per-batch `thread::scope` and the payload
clone for the hasher are gone; one worker pool runs the whole file with a
bounded job window, an ordered writer and an `Arc` payload. Measured +45%
encode at 6t on a DSD64 stereo track (68.7 → 99.5 MB/s), +35% on DSD128, +21% on
six-channel.

**Two-channel lockstep decode, in `ldsa-core`.** Not the seam-plus-`ldsa-fast`
shape: the decoder lives in the permissive crate, so lockstep went in there and
the fast crate, the CLI and the player all inherit it. Measured 12.7 → 19.8 MB/s
at 1t and 70.7 → 107.1 MB/s at 6t (DSD64), 12.7 → 19.2 at 1t (DSD128). This is
above WavPack `-h` at 1t for the first time.

**Word-wise `pack_bits`.** `u64::from_be_bytes(..).reverse_bits()` replaced 64
branchy bit tests per word; branch misprediction on random DSD bits made this a
larger share of encode than expected.

**DSF bit order fused into decode, DFF zero-copy.** The `walks_lsb` pass is gone
on the paired path (it measured 0.1%, so this is tidiness); DFF sources skip a
64 KiB copy per channel.

### Still open (wire rev 2)

**Reusable `reorder_bits` scratch** for DSF sources: two 64 KiB allocations per
frame, now below measurement noise.

**`probs` rounding** (`fir.rs` `p11 / 8` truncation): ~0.01–0.1%, but it changes
the encoded bytes and every golden fixture. Do it in a release that is already
changing output, not in a throughput patch.


### What WavPack `-h` actually does

Not a 10-bit Markov table. `src/unpack_dsd.c` has two modes: **mode 1 (default)**
is a byte-symbol range coder with a transmitted 256-symbol table per context
(≤ 2^5 contexts); **mode 3 (`-h`)** is a cascade of six adaptive filters at
20-bit precision (`filter1..filter6`, adaptive `factor`, per-sample updates)
whose output indexes a **256-entry probability table updated on every bit**
(`UP`/`DOWN`, `DECAY 8`). LDSA's model is a static 64-tap FIR with 8-bit weights
and 16 static bins. The measured behaviour is consistent with the difference
being in the predictor, not the entropy model.

### Worth a spike, not a tag yet

**Port the WavPack filter cascade as an offline cost model** (BSD-3, ~60 lines),
run it over the losing subset, and see whether it reproduces the 10–14% gap.
With adaptive probabilities and a generic NLMS both measured at ~0, the cascade
can be costed with static probs and everything above the FIR baseline is
attributable to the predictor. **Spiked 2026-12-11: the FIR-plus-integrators
half is dead (+0.2 to +0.8%), so the cascade row is the only one left in this
shape.** If the cascade reproduces the gap, the Rev 3 decision is a
cost/benefit: a per-frame "try both, keep the smaller" tag pays a second coding
pass on every frame, while an unconditional tag on a rate class (DSD128+) costs
nothing per frame but gives up FIR's dense-material edge; the hybrid is the
third option. If it does not reproduce it, the gap is probably intrinsic to
these PCM-sourced transfers and the right move is to document the crossover and
ship.

**Cross-channel prediction (M/S-like).** Channels are independent per frame;
baseband is correlated even when the noise is not. 4–8 coarse cross-channel
terms, or coding one channel against a decimated reference, is worth 0.5–2% on
correlated material and keeps random access.

**6-window byte LUT (11+11+11+11+10+10).** 20 KiB, 6 loads + 5 adds per bit
instead of 8 + 7. Bounded upside on decode; measure against the current 4 KiB
LUT, including the per-frame build cost, before believing it.

### Not worth it on this host

AVX-512 VNNI and ARMv8.2 dot-product kernels: real on those targets, irrelevant
to the i5-9500 numbers the project publishes. The `w^T R w` symmetry trick and
the `ByteLut::new` inside `pack_fused_*` are each ~0.02% of a frame — below the
noise floor of any measurement here.
