# LDSA benchmarks

**Reference runs: 2026-12-10 (LDSA 0.14.1, 183-file library sweep), 2026-12-11
(LDSA 0.15.0, 10-file public matrix) and 2026-12-11 (LDSA 0.16.0, density
re-runs) · WavPack 5.8.1**

This page publishes the aggregate result of a reference sweep over a private
DSD library, plus a separate 10-file public corpus. The private corpus is not
distributable, so its per-file rows and track names are withheld. Only aggregate
density, throughput and integrity are shown for it.

0.16.0 changes encoder output (smaller; wire revision 2 and the decoder are
unchanged), so the library density table below is the 0.14.1/0.15.0 baseline.
The 0.16.0 section gives the measured re-runs: the 10-file public set, a
25-file stress sample, and 16-file per-category samples. The full 183-file
0.16.0 sweep is pending.

## 0.16.0 — encoder density change

One encoder-side change: `r[0] *= 1.001` → `1.000001` in the Levinson fit, plus
`p11 / 8` rounded instead of truncated. Wire revision 2, decoder unchanged,
speed unchanged (3.03 s vs 3.13 s at 6t on a 136 MB file; 553–566% CPU).

| Corpus | Source | 0.15.0 → 0.16.0 | LDSA smaller than WavPack `-h` |
|---|---:|---:|---:|
| 10-file public set (DSD64–DSD256) | 2.21 GB | **−3.60%** | **1.03%** (was 2.67% bigger) |
| 183-library DSD64 sample (16 files, size-stratified) | 1.68 GB | **−3.45%** | **8.9%** (was 5.7%) |
| 183-library DSD128 sample (16 files, size-stratified) | 3.27 GB | **−1.99%** | **1.0%** (was 1.0% bigger) |
| 25-file stress sample (DSD64/128, 2× 6ch) | 8.09 GB | **−4.16%** | **6.7%** (was 2.7%) |

Per-file spread in the stress sample: quiet DSD64 −6.7 to −9.5%, dense DSD64
−0.6 to −2.6%, quiet DSD128 −1.7 to −2.0%, DSD128 rock −5.9 to −6.8%,
six-channel −3.7 to −5.4%. Every one of the 35 measured files got smaller.
The remaining defeat is quiet DSD128: the worst track is still 9.2% behind
WavPack (was 11.4%).

## Corpus

- **183 valid `.dsf` files**, **57,945.1 MB** (58.0 GB) of DSD audio.
- **88 DSD64**, **95 DSD128**.
- **174 stereo**, **9 six-channel**.
- One additional file was truncated and is excluded by the reader; it is not
  part of the 183.
- Private commercial library. No track or album names are published here.

## Host and tools

- Intel Core i5-9500, **6 cores / 6 threads**, 10 GiB RAM, Linux 7.0.14.
- LDSA **0.14.1** for the 183-file library rows and **0.15.0** for the 10-file
  public matrix (`ldsa-fast` for the multi-threaded rows).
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

## Speed — 183-file library sweep (0.14.1 baseline; 0.15.0 re-run pending)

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
- **Mixed timestamps:** every 183-file row on this page is the 2026-12-10
  0.14.1 sweep — same WavPack binary, same host, same corpus — and the 0.16.0
  re-run is still pending. The 10-file matrix was measured end to end on
  2026-12-11; its 0.16.0 encoder output is 3.60% smaller than 0.15.0.

## Caveats

- Results are host-, corpus- and tool-version-specific. Do not compare them
  with numbers from another machine or corpus.
- The private corpus is not distributable; its per-file results are withheld.
  The 10-file public corpus below is reproducible from the listed sources and
  hashes but is not redistributed here.
- Single-thread audit, unpack and verify were not run over the full library;
  those rows are covered by the 10-file public matrix below.
- Hardware DAC playback is not measured.

## 10-file public corpus

This second matrix uses ten freely downloadable reference files, not the private
library. The files are **not redistributed here**; source URLs and SHA-256
hashes pin the exact bytes used. Download terms are the sources' own.

### Source files

| label | rate | provenance | bytes | SHA-256 |
|---|---|---:|---:|---|
| Noque 01 | DSD256 | DSD tracking, DXD mix | 312,676,444 | `23f90da5eb8bea48d9ba6b8c1ab424ae21e581a7ca6d0675fbce56c042d93a5e` |
| Noque 02 | DSD256 | DSD tracking, HQPlayer DSD mix | 313,372,764 | `64a58d26b3e6bfab18c437d52b260ef61b758f019595f8fda1f2cff01936b0f2` |
| Noque 03 | DSD256 | DSD tracking, DXD mix | 196,333,660 | `b4bde4f6fd860952084e2597427fb1223f474b7dd42ba3498bb436ca5aea6044` |
| Noque 04 | DSD256 | DSD tracking, HQPlayer DSD mix | 196,333,660 | `e4f8d196275ca5b985b8ba54fdc7e6805c7e3059adfc932999ef5d3a57d59b2e` |
| Noque 05 | DSD256 | DSD tracking, DXD mix | 205,525,084 | `4751c3c08a59030d937771448b869ad2263284961375c338130f277a307d7c77` |
| Noque 06 | DSD256 | DSD tracking, HQPlayer DSD mix | 205,099,100 | `c9981658f047a138a45307c3cc673566137a2e5b8a5c3afb65d6236b3939d79e` |
| Decaud DSD64 | DSD64 | 24/96 PCM → DSD (sox-dsd) | 66,628,959 | `bd3fbb4db97c7f8f7e9f4f780da34421c5ccaaf5a6a49182c62f4371db43234e` |
| Decaud DSD128 | DSD128 | 24/96 PCM → DSD (sox-dsd) | 133,098,848 | `d89bc0e2053204968cc816a48f4974719a43627586cec81f02f2d85bda686f9c` |
| Decaud DSD256 | DSD256 | 24/96 PCM → DSD (sox-dsd) | 266,030,432 | `60d55bd8f503c2d07b8b4377067546bff44472149b9030c3c9bdff879636bc46` |
| Sound Liaison | DSD256 | Pure DSD256, one microphone | 318,789,557 | `a4e0904c59292e519575556676c5331f640c64d22efc02f6fa23e67b87a01d45` |

Sources (downloaded 2026-12-09/10):

- **Noque Studio / Eudora** free sample:
  <https://positive-feedback.com/media/NoqueStudio_dsd256-dxdtodsd256-sample-files_2023-02-04.zip>
- **Sound Liaison** Pure DSD256 sample:
  <https://soundliaison.com/blogs/stories/pure-dsd256> (the WeTransfer link may
  expire; the SHA-256 above pins the file that was measured)
- **Decaud** CC0 public-domain samples:
  <https://www.decaud.io/dsd.html>

The DXD-processed Noque files are DSD256 tracking mixed in DXD (352.8 kHz PCM);
the HQPlayer-processed files are mixed in the DSD domain. Decaud is PCM-sourced
DSD; Sound Liaison is Pure DSD256. Only the Noque HQPlayer group and Sound
Liaison are native-DSD material.

### Density

Ratios are whole-file source/encoded. **WavPack smaller by** is
`(LDSA − WavPack) / LDSA`; positive means WavPack is smaller.

| group | files | source MB | LDSA ratio | WavPack ratio | WavPack smaller by (% of LDSA) |
|---|---:|---:|---:|---:|---:|
| Noque DXD | 3 | 714.5 | 2.273× | 2.349× | 3.27% |
| Noque HQPlayer | 3 | 714.8 | 1.888× | 1.935× | 2.40% |
| Decaud PCM→DSD | 3 | 465.8 | 1.823× | 1.848× | 1.35% |
| Sound Liaison | 1 | 318.8 | 2.343× | 2.439× | 3.94% |
| **All** | **10** | **2,213.9** | **2.041×** | **2.096×** | **2.60%** |

WavPack is 2.60% smaller on this public set (LDSA is 2.67% larger). The public
set is DSD256-heavy and deliberately includes processed and PCM-sourced files;
it does not replace the rate-stratified result from the private library.

**0.16.0 re-run on the same 10 files:** LDSA **2.118×** vs WavPack 2.096×,
i.e. LDSA is **1.03% smaller** (0.16.0 output is 3.60% smaller than 0.15.0).
The per-group rows above are the 0.15.0 encoder.

### Speed, 0.15.0 (10-file public matrix)

| operation | LDSA files | WavPack files | LDSA MB/s | WavPack MB/s | LDSA speedup |
|---|---:|---:|---:|---:|---:|
| Encode | 10 | 10 | 96.76 | 45.63 | 2.12× |
| Verify (encode + read-back) | 10 | 4 | 48.10 | 22.59 | — |
| Verify, matched 4-file subset | 4 | 4 | 48.21 | 22.59 | 2.13× |
| Audit (decode + hash) | 10 | 10 | 96.92 | 48.98 | 1.98× |
| Unpack | 10 | 10 | 105.79 | 49.84 | 2.12× |

At 1 thread, encode is 20.20 vs 13.80 MB/s (LDSA 1.46× faster) and decode is
faster too: audit 19.25 vs 15.11 and unpack 19.36 vs 15.25 MB/s. On the four
files where both tools verify at 1 thread, LDSA is 9.87 vs 7.25 MB/s (1.36×).

WavPack verify covers only 4 of 10 files. It aborts on the six Noque files
because their final DSF block has non-zero tail padding; LDSA verifies all 10.
LDSA verifies all ten files at `48.10` MB/s (6t); `48.21 / 22.59` is the matched
4-file comparison, not a ratio of the 10-file totals.

### Integrity

- LDSA verify: **10/10**.
- WavPack verify: **4/4** on the files it can verify; six Noque files abort on
  tail padding.
- Unpack byte equality: **4/10 for both tools**. The six Noque files differ
  only in unused final-block padding; LDSA and `wvunpack` outputs are identical
  to each other and the audio payload is identical.
- CPU/RSS at 6t: LDSA 520–594%, 9–16 MB; WavPack 363–426%, 9 MB.

### Method and caveats

- One file at a time; 6 threads pinned for both tools; source read once before
  its timed run; whole-file wall time; MB = 10^6 bytes.
- Single run per configuration; no repeats.
- The ten files are not independent performances: Decaud is one performance at
  three rates, and the Noque files are three performances with two processing
  paths each. Aggregate percentages weight files by their bytes.
- Source links may expire; the SHA-256 column is the authoritative identity of
  the measured bytes.
