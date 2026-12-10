# LDSA benchmarks

**Reference run: 2026-12-10 · LDSA 0.14.1 · WavPack 5.8.1**

This page publishes the aggregate result of a reference sweep over a private
DSD library. The corpus is not distributable, so per-file rows and track names
are withheld. Only aggregate density, throughput and integrity are shown.

## Corpus

- **183 valid `.dsf` files**, **57,945.1 MB** (58.0 GB) of DSD audio.
- **88 DSD64**, **95 DSD128**.
- **174 stereo**, **9 six-channel**.
- One additional file was truncated and is excluded by the reader; it is not
  part of the 183.
- Private commercial library. No track or album names are published here.

## Host and tools

- Intel Core i5-9500, **6 cores / 6 threads**, 10 GiB RAM, Linux 7.0.14.
- LDSA **0.14.1** (`ldsa-fast` for the multi-threaded rows).
- WavPack **5.8.1**, `-h` (the maximum DSD compression mode; `-hh` maps to
  `-h` on DSD).
- One file at a time. Multi-thread rows use exactly **6 threads** for both
  tools. Whole-file wall time, source bytes, MB = 10^6 bytes.

## Density

Ratio is source bytes / encoded bytes. The last column is
`(LDSA − WavPack) / WavPack`; **negative = LDSA is smaller**, positive =
WavPack is smaller.

| group | files | source MB | LDSA MB | LDSA ratio | WavPack MB | WavPack ratio | LDSA vs WavPack |
|---|---:|---:|---:|---:|---:|---:|---:|
| **All** | **183** | **57,945.1** | **31,285.9** | **1.8521×** | **31,709.6** | **1.8274×** | **−1.34%** |
| DSD64 | 88 | 21,476.9 | 10,394.5 | 2.0662× | 11,021.4 | 1.9487× | −5.69% |
| DSD128 | 95 | 36,468.3 | 20,891.4 | 1.7456× | 20,688.2 | 1.7628× | +0.98% |
| Stereo | 174 | 51,998.8 | 28,376.6 | 1.8325× | 28,741.9 | 1.8092× | −1.27% |
| Six-channel | 9 | 5,946.3 | 2,909.3 | 2.0439× | 2,967.7 | 2.0037× | −1.97% |

Overall LDSA is **1.34% smaller** than WavPack (424 MB), with a clear DSD64
advantage (5.69%, 627 MB) and a small DSD128 loss to WavPack (0.98%, 203 MB).
Six-channel DSD64 favours LDSA by 1.97% (58 MB).

## Speed

| operation | threads | LDSA MB/s | WavPack MB/s | LDSA time | WavPack time | LDSA speedup |
|---|---:|---:|---:|---:|---:|---:|
| Encode | 1 | 15.39 | 13.32 | 62.8 min | 72.5 min | 1.16× |
| Encode | 6 | 63.64 | 40.68 | 15.2 min | 23.7 min | **1.56×** |
| Verify (encode + read-back) | 6 | 32.08 | 21.12\* | 30.1 min | 45.0 min | **1.52×** |
| Audit (decode + hash) | 6 | 64.80 | 46.75 | 14.9 min | 20.7 min | 1.39× |
| Unpack | 6 | 69.70 | 48.47 | 13.9 min | 19.9 min | 1.44× |

\* WavPack verify covers **179 of 183** files. It aborts on the four files
whose final DSF block has non-zero tail padding; LDSA verifies all **183/183**.
The WavPack verify aggregate is therefore over a smaller set.

CPU and memory: LDSA uses 483–587% CPU on the threaded rows and 15.1–19.5 MB
peak RSS (40.9 MB for verify, which holds source and decoded buffers for the
byte comparison). WavPack uses 367–409% CPU and 15.2–16.9 MB peak RSS.

## Integrity

- LDSA `--verify`: **183/183** pass.
- WavPack `-v`: **179/179** pass on the verifiable files; four aborted on
  non-zero DSF tail padding.
- Unpack byte equality: **179/183 for both tools**. The same four files differ
  only in the unused final-block padding; the audio bytes are identical.
- No decode error was observed in either tool.

## Method

- One file at a time; each source is read once through a 4 MiB buffer before
  its timed run so the timed read hits page cache. Throughput measures codec
  and framing, not cold storage.
- Throughput is the ratio of summed source bytes to summed wall time, not a
  mean of per-file rates. Wall time comes from `wait4`; CPU% is
  `(user + sys) / wall`.
- 64 KiB LDSA frames, default `--stride 16`. WavPack `-h` at the same thread
  count.
- Ratios are whole-file and include container/tag overhead where present.
- This is a single run per configuration; no repeats or A/A control.

## Caveats

- Results are host-, corpus- and tool-version-specific. Do not compare them
  with numbers from another machine or corpus.
- The corpus is private; per-file results are withheld. A reproducible public
  DSD corpus and full per-file results are planned separately.
- Single-thread audit, unpack and verify were not run over the full library;
  those rows are covered by the smaller public-corpus matrix.
- Hardware DAC playback is not measured.
