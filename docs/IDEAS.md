# LDSA — ideas worth keeping

Speculative, not planned. Each entry says what it would buy, what it costs, and
how it would be measured. Nothing here is a commitment; anything that gets built
moves into `BENCHMARKS.md` or `ARCHITECTURE.md` with numbers.

Ordering is by expected value per hour, not by ambition.

---

## 2026-12-11 — decode-chain experiment for 0.17.0 (third proposal)

A third review proposed wire-safe speed and density work. Every claim below was
measured on the i5-9500 host, 0.16.1 binaries, the Supertramp DSD64 track
(136.0 MB, 961 frames) and the Pink Floyd DSD128 track (85.9 MB archive), unless
stated otherwise. Encoder output is byte-identical throughout.

### Committed on `perf/decode-chain` (local): decode, −20 to −23%

| change | file |
|---|---|
| `ScaledLut`: fold `bin_scale` into the 8×256 table (i32 entries), so the bin is `(|sum| >> 16)` with no per-bit multiply | `fir.rs` |
| `RangeDecoder` refills 8 bytes (`u64`) instead of 4, `#[cold]` fill | `codec.rs` |
| four-chain decoder `unpack_quad_into` + `decode_frame_image_pair_into`; `ldsa-fast` workers take a second queued frame and decode two stereo frames in one loop | `fir.rs`, `frame.rs`, `ldsa-fast/src/decode.rs` |

| measure | 0.16.1 | this tree | delta |
|---|---|---|---|
| unpack 1t (DSD64) | 6.343 s / 21.4 MB/s | 4.907 s / 27.7 MB/s | **−22.6%** |
| unpack 6t | 1.222 s / 111 MB/s | 0.972 s / 140 MB/s | **−20.5%** (best run 151 MB/s) |
| audit 1t | 6.293 s | 4.906 s | −22.0% |
| audit 6t | 1.305 s | 1.105 s | −15.3% |
| unpack 1t (DSD128) | 7.283 s | 5.673 s | −22.1% |
| unpack 6t (DSD128) | 1.317 s | 1.101 s | −16.4% |

Inner loop, 4×64 KiB payloads, 60 reps: shipped pair 16.97 MB/s; pair + scaled
LUT 19.15; pair + u64 refill 18.17; quad on the old byte LUT 18.71; pair with
both 20.24; quad with both 23.40 (**0.725 of the shipped loop**). Frame-level
probe on 400 real stereo frames: 0.80–0.82× the single-frame decoder.

The four-way loop is only worth it on top of the shorter chain. On the old
byte-LUT loop it was 0.907× a pair loop; with the scaled LUT and 64-bit refill
it is 0.725× two pair loops, because two chains alone no longer saturate the
issue ports.

API edge case: a hand-built `FirModel { bin_scale: 0, .. }` used to lose the
prediction's sign in the scaled table (`0 * pred` is 0). `ScaledLut` now clamps
the scale to 1 — the identity for the bin shift, since |pred| < 2^16 — so all
three decoders round-trip such a model exactly as `pack` encodes it. The wire
decoder already rejected 0 in `FirModel::from_bytes`; the new test exercises
`unpack`, `unpack_pair_into` and `unpack_quad_into`.

WavPack 5.8.1 on the same track, measured the same way: `wvunpack --threads=1`
**16.2 MB/s**, default multithreaded **45.4 MB/s**. So the new decoder is
**1.71×** WavPack single-threaded and **3.08×** at 6 threads.

### Dead, with numbers

**Balanced add tree in `ByteLut::predict`.** The review called the left-to-right
`s += ...` a 7-cycle chain. LLVM already reassociates the integer reduction:
rewriting it by hand changed nothing (6.343 s vs 6.312 s at 1t, inside noise).

**`bin_scale` trial and “R-aware” `i8` polishing.** Per-frame oracle over 7
pre-round scales × 5 multipliers, scoring with the real packed size: **−0.06%
to −0.11%** on three tracks. Multiplier alone −0.04 to −0.06%, scale alone
−0.05 to −0.08%. A greedy ±1 polish of 24 taps, with the packed size as the
oracle (49 full packs per frame, far too slow to ship), found **−0.113%** on the
dense DSD64 track. The ceiling is under 0.15%, so no cheap selector can pay for
itself; fold this into “no” rather than into 0.17.0. This also supersedes the
older `−0.14% to −0.24%` `bin_scale` line in the 2026-12-11 section.

**Double disk read in `plan_file`.** Measured `rchar` for `ldsa-fast audit` on a
71.0 MB archive: **1.00× the file size**, not 2×. Both the scalar `ldsa pack`
and `ldsa-fast` write `flags = 105` — no `FLAG_FOOTER` — so
`verify_footer_stream` returns before reading anything. The claim only applies
to archives written through the library `encode_*` API with `footer = true`.
Streaming the CRC into the dispatcher is not worth a contract change for a
shape the shipped encoders never produce.

**AVX2 shift-count setup inside the loop.** The review said
`count_pairs_avx2` recomputes `_mm_cvtsi32_si128` per iteration. Disassembly of
the release build shows both `vmovd` shift counts hoisted before the loop, and
LLVM uses `vpsrlvq`.

**The 58.3% fit share.** That figure came from timing `fit()` (stride 1,
empirical), which runs 14.6 MB/s; the streaming encoder calls
`fit_sampled(payload, 16)`, which runs 143–150 MB/s. Measured against
`pack_fused` on the same 64 KiB channels, the real split is **fit 14.2%, pack
85.8%** on both DSD64 and DSD128. There is also no `LDSA_PHASE` environment
variable in 0.16.x — `format::phase::on()` is hardcoded `false`. Inside
`fit_sampled` (~0.46 ms per channel), the LPC autocorrelation is ~0.22 ms and
the sampled prediction pass ~0.22 ms; `reverse_bits` is a fraction of the
latter, so deleting it entirely is ~1% of encode. A 4-lag / Harley-Seal
autocorrelation is bounded by LPC's 6.8% share. If encode becomes the target,
`pack_fused` is the only thing worth touching.

### Encode probe: the coder is the bigger half, but lockstep does not pay

A fourth proposal suggested tiling `pack_fused` into an AVX2 `(bin, residual)`
pass plus a two-channel `RcState` lockstep coder. The first half is real; the
second is not, on this CPU.

Copying the kernel and replacing `st.encode(...)` with `black_box` (30×64 KiB
channels, same models): `pack_fused` **24.2 MB/s**, kernel with coder **25.8
MB/s**, kernel without coder **58.8 MB/s** — so `RcState::encode` is **56% of
pack**, and predict/bin 44%. That clears the “coder ≥55%” gate.

But a coder-only lockstep benchmark — precomputed `(bin, residual)` streams,
two `RcState`s coded in a tight per-bit interleave in 4 KiB tiles — improves
throughput by only **1.02–1.06×** (median 1.05): 45 → 47.5 MB/s of coder
throughput. The coder is not latency-bound; two chains have nothing useful to
overlap. Applied perfectly, that is **~2–3% of encode** (104 → ~106 MB/s), not
the 120 MB/s the proposal needed. The L1-tiled front end would add a 512 KiB
per-frame store-and-reload on top of that, so it is a net loss as proposed.
Nothing here justifies holding 0.17.0; run the single sweep on 0.17.0.

### Not testable here

- **NEON / dot-product and `vcntq_u8`**: this host is x86-64. The code does
  fall back to the scalar path on ARM as claimed; the fix needs an ARM64 host.
- **SHA-NI / ARMv8 SHA2**: at 6t the decoder now produces ~140 MB/s and the
  software SHA-256 runs at ~272 MB/s, so the hasher is not the ceiling until
  roughly 10–12 cores. Worth revisiting when 16-core ARM is the target.

### Confirmed gaps, not measured as wins

- `ldsa-fast file.dff out.ldsa` fails with “not a DSF file”, and a directory
  argument fails too. Both are feature work, not speed work.
- Harnesses live outside the repo: `scratch/decodeprobe/src/bin/{frameprobe,
  densiprobe,encodeprobe}.rs` and `scratch/bench/bench.sh`.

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
  WavPack 1.949 → size 8.9% smaller, was 5.7%), **DSD128 −1.99%** (1.781 vs 1.763 —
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

**`probs` rounding.** Shipped in 0.16.0 (`p11 / 8` is rounded instead of
truncated, removing up to 7/2048 of downward bias).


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

---

## 0.18.0 probe: multichannel quads, canonical audit, DSDIFF input

Measured 2026-12-11 on the i5-9500 (6c/6t), 0.17.0 binaries in
`~/benchmarks/bin-017` against the working tree. One CPU-bound step at a time;
6-channel numbers use `4. Halo.dsf` (559,742,976 B of payload, DSD64 5.1).

### Four-chain multichannel decode

`frame.rs` now decodes four adjacent tag-2 channels with `unpack_quad_into`:
4ch whole, 8ch as two quads, 6ch as 4+2 (the last two keep the pair path).
Wire and encoder unchanged; 8-channel is covered by a synthetic vector because
the library has no 8ch file.

| op | old | new | delta |
|---|---:|---:|---:|
| unpack 6ch 1t | 25.963 s (21.6 MB/s) | 23.135 s (24.2 MB/s) | +12.2% |
| unpack 6ch 6t | 4.902 s (114.2 MB/s) | 4.285 s (130.6 MB/s) | +14.4% |
| audit 6ch 6t | 5.311 s (105.4 MB/s) | 4.625 s (121.0 MB/s) | +14.8% |

`cmp` of the 1t and 6t outputs against the 0.17.0 binary is byte-identical.
The 6t figures are medians of three alternating runs (old range 4.782–4.956,
new 4.281–4.292), so the gain is not cache order.

### Canonical audit (no hardware SHA)

`audit` hashes master bits, but the DSF decoder produced LSB-first bytes and
`AudioHasher` reversed every byte back. Both CLIs now ask for canonical
MSB-first bytes (`decode_frame_body_canonical`, `FrameReader::set_canonical`,
`AudioHasher::new_canonical`) and hash them directly.

| op | old | new | delta |
|---|---:|---:|---:|
| audit stereo 1t | 4.115 s (23.3 MB/s) | 3.652 s (26.3 MB/s) | +12.7% |
| audit stereo 6t | 0.877 s (109.4 MB/s) | 0.776 s (123.6 MB/s) | +13.0% |
| audit stereo, core scalar | 5.196 s | 5.020 s | +3.5% |

This is the whole fix on this host, which has no SHA-NI: removing one full
byte pass frees ~0.4 of the collector core. The software SHA wall (~272 MB/s)
is still above 6t decode (~130 MB/s), so hardware SHA is **not** a decode
ceiling here. **SHA-NI / ARMv8 SHA2 stay out of the public tree**: they are a
commercial-tier acceleration, not a feature of the open release. The AVX2
`W[i]` schedule fallback is likewise unnecessary at these rates.

### DSDIFF input and batch mode

`ldsa-fast` sniffs the source magic (`DSD ` / `FRM8`) instead of requiring a
`.dsf` name, so `.dff` takes the existing `DffStream` path; verify skips the
ID3 comparison (a DSDIFF source has no tag) and rejects a stray metadata
chunk. An archive encoded from a 6ch `.dff` audits to the same canonical
SHA-256 as the `.dsf` archive: `84735153bee3af37…0f4a29`.

A directory argument recurses over `.dsf`/`.dff`, mirrors relative paths into
the output directory, prints one line per file plus a total, and exits 1 if
any file fails. Encode output remains byte-identical to 0.17.0 (stereo
96 MB: 0.968 s, `cmp` clean).

### Bug found on the way: DFF archive -> DSF unpack

`DsfWriter` copied MSB-first payloads verbatim and wrote `bitsPerSample = 8`,
so `unpack x.ldsa out.dsf` from a DFF-sourced archive produced bit-reversed
audio in a non-standard DSF. Fixed: reverse into DSF order, mask a partial
tail from the low end, always write `bitsPerSample = 1`. A 6ch round trip
(DSF archive -> DFF -> archive -> DSF) now matches the original payload byte
for byte; this also fixes `ldsa unpack` in the core CLI.

### Still dead

Per-frame `bin_scale` trial scores −0.06…−0.11%; the ±1 tap polish oracle is
−0.113%; a balanced `ByteLut::predict` add tree measured no change. Not worth
a wire field or a pass. Cross-frame pairing of two 6ch frames into 4+4+4 is
left for later: the worker pairing is stereo-only today.

