# LDSA 0.17.0 — release notes

**Decode release.** Wire revision 2, the encoder and every archive byte are
unchanged; only the decoder got faster. Files written by 0.17.0 are
byte-identical to 0.16.0, and 0.16.0 archives decode byte-identically.

## What changed

- **`ScaledLut`: the frame's `bin_scale` is folded into the 8×256 byte-LUT.**
  Entries are pre-multiplied by `bin_scale`, so the per-bit bin is
  `(|sum| >> 16)` instead of `(|pred| * scale) >> 16`. Exact by integer
  distributivity (`|pred| ≤ 8192`, `scale ≤ 65535`, max `536.8M < i32::MAX`);
  the multiply leaves the loop-carried path.
- **The range decoder refills 8 bytes at a time** (`u64` window) instead of 4,
  halving `fill()` calls on the renormalisation path; `fill` is `#[cold]`.
- **Four-chain cross-frame decode.** `fir::unpack_quad_into` decodes two
  stereo frames (four independent tag-2 chains) in one loop, and
  `frame::decode_frame_image_pair_into` picks it up when both bodies are
  all-tag-2. `ldsa-fast` workers take a second already-queued job and use it;
  every other shape falls back to the existing single-frame decoder.
- **API:** new public `ldsa_core::fir::unpack_quad_into` and
  `ldsa_core::frame::decode_frame_image_pair_into`. A hand-built
  `FirModel { bin_scale: 0, .. }` now keeps the prediction sign (`ScaledLut`
  clamps to 1); the wire decoder already rejected zero.

## Measured on the reference host

Intel Core i5-9500 (6c/6t), 10 GiB RAM, Linux 7.0.14, warm page cache, 64 KiB
frames. DSD64 track: 136.0 MB source, 961 frames. DSD128 archive: 85.9 MB,
1,073 frames. Same binaries, same host, medians of 5.

| Operation | 0.16.1 | 0.17.0 | delta |
|---|---:|---:|---:|
| Unpack, 1 thread (DSD64) | 6.343 s · 21.4 MB/s | 4.907 s · **27.7 MB/s** | **−22.6%** |
| Unpack, 6 threads (DSD64) | 1.222 s · 111 MB/s | 0.972 s · **140 MB/s** | **−20.5%** (best 151) |
| Audit, 1 thread | 6.293 s | 4.906 s | −22.0% |
| Audit, 6 threads | 1.305 s | 1.105 s | −15.3% |
| Unpack, 1 thread (DSD128) | 7.283 s | 5.673 s | −22.1% |

WavPack 5.8.1 on the same DSD64 track, measured the same way (`wvunpack`,
single-threaded and multithreaded):

| Decoder | 1 thread | 6 threads |
|---|---:|---:|
| LDSA 0.17.0 | **27.7 MB/s** | **140 MB/s** |
| WavPack `-h` | 16.2 MB/s | 45.4 MB/s |
| Speedup | **1.71×** | **3.08×** |

Encode and density are unchanged from 0.16.0 (encoder output verified
byte-identical). The full 10-file public and 183-file library re-runs on 0.17.0
are in progress; the decode rows above are the interim reference.

## Compatibility and tests

- Wire revision 2; no format, model or coder change.
- 0.16.0 archives audit CLEAN and unpack byte-identically under 0.17.0.
- 126 core/CLI tests and 18 `ldsa-fast` tests pass; clippy clean.
- Decode is byte-identical across 1 thread, 6 threads, scalar `ldsa unpack`, and
  the two-frame paired path.

## Crates

`ldsa-core` 0.17.0 → `ldsa-cli` 0.17.0 → `ldsa-fast` 0.17.0 (fast depends on the
published core).
