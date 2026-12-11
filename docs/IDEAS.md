# LDSA — ideas worth keeping

Speculative, not planned. Each entry says what it would buy, what it costs, and
how it would be measured. Nothing here is a commitment; anything that gets built
moves into `BENCHMARKS.md` or `ARCHITECTURE.md` with numbers.

Ordering is by expected value per hour, not by ambition.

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
attributable to the predictor. Add one row for **FIR plus one or two leaky
integrator terms** — the cheap version of "long memory" — before committing to a
full cascade. If the cascade reproduces the gap, the Rev 3 decision is a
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
