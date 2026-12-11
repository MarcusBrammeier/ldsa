# LDSA 0.15.0 — release notes

Minor release. **No wire change and no output change:** `.ldsa` stays at revision
2 and the encoder writes byte-identical archives to 0.14.1. Verified on all ten
files of the reproducible public corpus, plus a DSD64 six-channel track and a
DSD128 track; every archive written by 0.15 decodes in 0.14 and vice versa.

This release is throughput only. Density is untouched — a re-encode produces the
same file, byte for byte.

## Speed

Reference host: Intel Core i5-9500 (6c/6t, 10 GiB, Linux 7.0.14), 64 KiB frames,
page-cache warmed, exactly the same thread count for both tools, WavPack 5.8.1
`-h`. Fresh end-to-end run of the 10-file public corpus (2.21 GB,
DSD64–DSD256), single run per configuration.

| operation | 6t 0.15.0 | 6t WavPack | 6t speedup | 1t 0.15.0 | 1t WavPack | 1t speedup |
|---|---:|---:|---:|---:|---:|---:|
| encode | **96.76** | 45.63 | 2.12× | **20.20** | 13.80 | 1.46× |
| verify (matched 4) | **48.21** | 22.59 | 2.13× | **9.87** | 7.25 | 1.36× |
| audit (decode + hash) | **96.92** | 48.98 | 1.98× | **19.25** | 15.11 | 1.27× |
| unpack | **105.79** | 49.84 | 2.12× | **19.36** | 15.25 | 1.27× |

LDSA verifies **10/10** files at 48.10 MB/s (6t); WavPack `-v` aborts on the six
non-zero-padded DSF files (4/10). Single-thread decode now clears WavPack `-h`
(19.3–19.4 vs 15.1–15.3 MB/s).

The change against 0.14.1, same host and files (best of three):

| operation | before | after | change |
|---|---:|---:|---:|
| encode, 6t, DSD64 stereo 165 MB | 68.7 MB/s | **99.5 MB/s** | +45% |
| encode, 6t, DSD64 6-channel 560 MB | 62.8 MB/s | **76.0 MB/s** | +21% |
| encode, 6t, DSD128 stereo 219 MB | 66.3 MB/s | **89.4 MB/s** | +35% |
| audit, 1t, DSD64 | 12.8 MB/s | **19.7 MB/s** | +54% |
| unpack, 1t, DSD64 | 12.7 MB/s | **19.8 MB/s** | +56% |
| audit, 6t, DSD64 | 65.5 MB/s | **98.9 MB/s** | +51% |
| unpack, 6t, DSD64 | 70.7 MB/s | **107.1 MB/s** | +52% |

The 183-file library throughput rows in `docs/BENCHMARKS.md` remain the 0.14.1
baseline (63.64 MB/s encode / 64.80 audit / 69.70 unpack at 6t) and are labelled
as such; the full 0.15.0 re-run will replace them when it completes. Density is
byte-identical, so every published density ratio still holds.

## Changes

- **Two-channel lockstep FIR decode** (`ldsa-core`, `unpack_pair_into`). Channels
  inside a frame are independent, so a stereo frame now decodes both payloads in
  one loop: two histories, two LUTs and two range decoders, letting an
  out-of-order core overlap the two dependency chains instead of stalling on
  one. It lives in the permissive crate, so the reference CLI, players and
  `ldsa-fast` all inherit it; `ldsa-fast` gains the speed without a new seam.
  The paired path also builds each byte in DSF order directly, removing the
  post-decode `reverse_bits` walk.
- **Persistent encode pipeline** (`ldsa-fast`). The streaming encoder used to
  read a batch, clone every payload for the hash thread, spawn a fresh
  `thread::scope`, encode the batch, join, and only then write. Six-thread
  encode idled ~1 core per file (483% CPU against unpack's 587%). It now runs
  one worker pool for the whole file with a bounded job window, an ordered
  `BTreeMap` writer and an `Arc`-shared payload for the hasher. Byte order,
  frame order and progress callbacks are unchanged.
- **Word-wise `pack_bits`** in both crates. Eight payload bytes are one `u64`:
  a big-endian load and a 64-bit reverse replace 64 branchy bit tests. This was
  a larger share of encode than expected — branch misprediction on random DSD
  bits.
- **DFF zero-copy.** The encoder no longer copies a channel's payload when the
  source is already MSB-first.
- **Tests.** Eight new channel-pairing tests (mono, 3ch, 5ch, mixed-tag frames,
  and the pair kernel in both bit orders) pin the lockstep pairing rule.

## Not in this release

- `probs` rounding (`p11 / 8` truncation) — free density, but it changes the
  bytes the encoder writes and every golden fixture, for ~0.01–0.1%.
- Reusable `reorder_bits` scratch for DSF sources — two 64 KiB allocations per
  frame, now below measurement noise.
- Cross-channel prediction and any Wire Rev 3 work. See `docs/IDEAS.md`.
