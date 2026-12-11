# LDSA 0.16.0 — release notes

Density release. **Wire revision 2 is unchanged and the decoder is untouched**;
the encoder now fits better weights, so `.ldsa` archives written by 0.16.0 are
smaller. Archives written by 0.15.0 still decode byte-identically, and 0.16.0
archives decode in 0.15.0.

## What changed

One line in the LPC fit: the diagonal loading on `r[0]` drops from `1.001` to
`1.000001`. The 0.1% loading was ~1000x the conditioning the data needs; on a
5th-order shaper's near-null directions it biased the solve away from the
least-squares optimum, which is exactly where the modulator's long-horizon
state lives. `p11 / 8` is also rounded instead of truncated now, removing a
systematic downward bias of up to 7/2048 in every transmitted probability.

Neither change touches the wire, the model layout or the decoder.

## Density

End-to-end `ldsa-fast encode`, 6 threads, page-cache warmed, WavPack 5.8.1 `-h`
on the same host. "Smaller than WavPack" is size-based.

| Corpus | Source | 0.15.0 → 0.16.0 | LDSA smaller than WavPack |
|---|---:|---:|---:|
| 10-file public set (DSD64–DSD256) | 2.21 GB | **−3.60%** | **1.03%** (was 2.67% bigger) |
| 183-library DSD64 sample (16 files) | 1.68 GB | **−3.45%** | **8.9%** (was 5.7%) |
| 183-library DSD128 sample (16 files) | 3.27 GB | **−1.99%** | **1.0%** (was 1.0% bigger) |
| 25-file stress sample (DSD64/128, 2× 6ch) | 8.09 GB | **−4.16%** | **6.7%** (was 2.7%) |

The public 10-file set was the release's weak spot: it was 2.67% larger than
WavPack `-h` and is now 1.03% smaller, with all seven studio DSD256 files
moving from 0.96–4.22% behind to 0.15–2.68% ahead (Sound Liaison Pure DSD256
goes from 4.10% behind to 1.79% ahead). The DSD128 category sample flips from
1.0% behind to 1.0% ahead.

Every one of the 35 measured files got smaller. The remaining defeat is quiet
DSD128 material: the worst track is still 9.2% behind WavPack (it was 11.4%).
The full 183-file re-run is pending and will replace the sample rows.

## Speed

Unchanged. Same host, 136 MB DSD64 file: 6t encode 3.03 s vs 3.13 s, 1t 14.80 vs
14.90 s; CPU 553–566%. No decode change: old archives audit and unpack
byte-identically, and the decoder is not in the diff.

## Tests

- 125 core/CLI tests (was 123), 18 in `ldsa-fast`.
- New `crates/ldsa-core/tests/pathological.rs`: silence, `FF`, `55`, `AA`, `33`,
  `0F`, `03` and PRBS through `fit`, `fit_sampled`, `pack` and `unpack`, plus a
  "degenerate streams must not expand" assertion.

## Not in this release

- The full 183-file 0.16.0 sweep (samples above are size-stratified, 16 per
  rate).
- The `bin_scale` multiplier trial (~0.1–0.3%) and any Wire Rev 3 work. See
  `docs/IDEAS.md`.
