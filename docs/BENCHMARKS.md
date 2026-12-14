# LDSA benchmarks

**Reference runs: 2026-12-11/12 and 2026-12-14 — LDSA `0.18.0` vs WavPack 5.8.1 `-h`**

This page publishes aggregate results across a private DSD library (**179 valid
WavPack-matched files**, 56.36 GB), a reproducible **10-file public DSD64–DSD256
corpus** (2.21 GB) pinned by SHA-256, and `0.18.0` decode/audit & Mini-25
measurements. The private corpus is not distributable, so track and album names
and per-file rows are withheld.

**Archive byte stability (`0.16.0` = `0.17.0` = `0.18.0`):** Wire revision 2 and
the encoder have not changed since `0.16.0`, so every density figure here is
identical across all three versions. The 179-file library throughput table was
re-measured on `0.18.0` on 2026-12-14; `0.17.0` numbers survive only in the
historical baseline section.

---

## Host and tools

- **CPU / OS:** Intel Core i5-9500 (**6 cores / 6 threads**, no SHA-NI), 10 GiB
  RAM, Linux 7.0.14.
- **LDSA:** `0.18.0` for the 179-file library (re-measured 2026-12-14), the
  Mini-25 full-op sweep (25 files / 8.09 GB) and the alternating A/B
  decode/audit runs; `0.17.0` for the 10-file public matrix and the historical
  baseline. Multi-threaded rows use `ldsa-fast`.
- **WavPack:** `5.8.1`, `-h` (maximum DSD compression mode; `-hh` maps to `-h`
  on DSD).
- **Protocol:** One file at a time, page-cache warmed (each source read once
  through a 4 MiB buffer before timing), identical thread counts on both tools,
  whole-file wall time (`wait4`), `MB = 10^6` bytes, 64 KiB LDSA frames, default
  `--stride 16`.

---

## 1. Full 179-file library sweep (56.358 GB · `179/179` exit 0)

One row per valid library file that WavPack 5.8.1 also accepts (excluding one
truncated source rejected by both tools and deduplicating 4 byte-identical path
copies from the 183-path historical baseline). Mix of DSD64 and DSD128, stereo
and six-channel. WavPack rows come from the matched reference sweep on the same
host and binary.

### Throughput (56.358 GB · 179 files · 0.18.0 re-measured 2026-12-14)

| Operation | Threads | LDSA | WavPack `-h` | **LDSA speedup** |
|---|---:|---:|---:|---:|
| **Encode** | 1 | **20.98 MB/s** | 13.31 MB/s | **1.58×** |
| **Encode** | 6 | **98.72 MB/s** | 40.69 MB/s | **2.43×** |
| **Verify** (encode + read-back)\* | 6 | **52.72 MB/s** (`179/179`) | 21.45 MB/s (`175/179`) | **2.46×** |
| **Audit** (decode + canonical SHA-256) | 6 | **121.92 MB/s** | 46.69 MB/s | **2.61×** |
| **Unpack** | 6 | **137.01 MB/s** | 48.51 MB/s | **2.82×** |

### Whole-library & category density vs WavPack 5.8.1 `-h`

| Category | Scope | Size delta vs WavPack `-h` | Notes |
|---|---|---:|---|
| **DSD64 (SACD)** | Full library DSD64 | **−8.47%** | Largest rate advantage |
| **Six-channel** | Full library 5.1 DSD64 | **−6.24%** | Multi-channel DSD64 |
| **All 179 files** | **56.358 GB total** | **−3.54%** | `1.8887×` vs `1.8219×` (`+3.67%` higher ratio; ~1.10 GB saved) |
| **DSD128** | Full library DSD128 | **−0.91%** | Whole DSD128 category flipped ahead of WavPack `-h` |

**Verified ingest:** LDSA passes **179/179** (`--verify`); WavPack `-v` passes
175/179 and aborts on 4 files with non-zero final-block DSF padding.

**Round-trip fidelity:** restore is byte-exact on 179 of the 183 files on disk.
The four failures are four distinct tracks, not the four byte-identical duplicate
copies that make 183 paths resolve to the 179 tracks above. In each case the DSF
data chunk carries roughly 1,996 bytes more than `sample_count` declares, with
non-zero content in that overshoot; LDSA encodes exactly the audio the header
specifies, so the overshoot is not preserved. `ldsa` and `ldsa-fast` produce
identical output on those files, so this is defined behaviour on malformed input
rather than a decode defect.

---

## 2. `0.18.0` Mini-25 & A/B decode / audit measurements

### `0.18.0` Mini-25 sweep (25 stress-weighted files · 8.093 GB · 125 rows · exit 0)

Archive bytes are 100% identical to `0.17.0` (`0/25` size mismatches, `2.2038×`
overall):

| Operation (`0.17.0` → `0.18.0`) | Threads | `0.17.0` | `0.18.0` | **Delta** |
|---|---:|---:|---:|---:|
| **Encode** | 1 | 20.40 MB/s | 21.34 MB/s | +4.6% (run variance) |
| **Encode** | 6 | 97.40 MB/s | 99.41 MB/s | +2.1% (run variance) |
| **Verify** | 6 | 51.46 MB/s | **53.54 MB/s** | **+4.0%** |
| **Audit** | 6 | 110.95 MB/s | **124.81 MB/s** | **+12.5%** |
| **Unpack** | 6 | 122.42 MB/s | **136.15 MB/s** | **+11.2%** |

24/25 unpacks are byte-identical to raw DSF; the single difference is the known
448-bit non-zero DSF final-block padding case (all padding bytes normalized to
zero, audio payload exact, `--verify` passes).

### `0.18.0` alternating A/B decode & audit runs

Same i5-9500 host (`0.17.0` release binaries vs `0.18.0`, medians of 3 for
6-thread rows). Six-channel rows use a 559,742,976-byte 5.1 DSD64 payload;
stereo audit uses a 96 MB DSD64 archive; reference stereo unpack uses a
136.0 MB DSD64 track (medians of 5).

| Operation | `0.17.0` | `0.18.0` | **Delta** |
|---|---:|---:|---:|
| **Unpack 6ch, 6 threads** | 4.902 s · 114.2 MB/s | **4.285 s · 130.6 MB/s** | **+14.4%** |
| **Unpack 6ch, 1 thread** | 25.963 s · 21.6 MB/s | **23.135 s · 24.2 MB/s** | **+12.2%** |
| **Audit 6ch, 6 threads** | 5.311 s · 105.4 MB/s | **4.625 s · 121.0 MB/s** | **+14.8%** |
| **Audit stereo, 6 threads** | 0.878 s · 109.4 MB/s | **0.776 s · 123.6 MB/s** | **+13.1%** |
| **Audit stereo, 1 thread** | 4.115 s · 23.3 MB/s | **3.652 s · 26.3 MB/s** | **+12.7%** |
| **Audit stereo, core scalar (`ldsa`)** | 5.196 s | **5.020 s** | **+3.4%** |

**Reference DSD64 stereo unpack (`0.17.0` / `0.18.0` vs WavPack 5.8.1):**
- **6 threads:** **140.0 MB/s** (peak 151 MB/s) vs WavPack 45.4 MB/s (**3.08×**)
- **1 thread (pure scalar, 0 SIMD):** **27.7 MB/s** vs `wvunpack --threads=1` 16.2 MB/s (**1.71×**)

Decoded outputs are `cmp`-identical across 1t, 6t, and scalar core; a 6-channel
`.dff` archive audits to the exact same canonical SHA-256 as its `.dsf` twin and
unpacks back to `.dsf` byte-for-byte.

---

## 3. 10-file public corpus

This second matrix uses ten freely downloadable reference files (2.214 GB,
DSD64–DSD256). The files are **not redistributed here**; source URLs and SHA-256
hashes pin the exact bytes measured. Download terms are the sources' own.

### Source files

| label | rate | provenance | bytes | SHA-256 |
|---|---|---|---:|---|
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
  <https://soundliaison.com/blogs/stories/pure-dsd256>
- **Decaud** CC0 public-domain samples:
  <https://www.decaud.io/dsd.html>

### Throughput (fresh `0.17.0` both tools · `0.18.0` encode identical, audit faster)

| Operation | 6t LDSA | 6t WavPack | **6t speedup** | 1t LDSA | 1t WavPack | **1t speedup** |
|---|---:|---:|---:|---:|---:|---:|
| **Encode** | **94.45 MB/s** | 45.70 MB/s | **2.07×** | **20.22 MB/s** | 13.82 MB/s | **1.46×** |
| **Verify (matched 4)\*** | **51.40 MB/s** | 23.10 MB/s | **2.23×** | **10.81 MB/s** | 7.24 MB/s | **1.49×** |
| **Audit** (decode + hash) | **109.23 MB/s** | 48.83 MB/s | **2.24×** | **23.35 MB/s** | 15.13 MB/s | **1.54×** |
| **Unpack** | **125.88 MB/s** | 49.11 MB/s | **2.56×** | **23.47 MB/s** | 15.26 MB/s | **1.54×** |

\*WavPack `-v` aborts on the 6 Noque DSD256 files because their final DSF block
has non-zero tail padding (`4/10` pass); LDSA verifies all **10/10** at
**51.40 MB/s** (6t). Unpack byte equality is `4/10` raw-file identical for both
tools (the 6 Noque files differ only in unused final-block padding; LDSA and
`wvunpack` decoded outputs match each other and the audio payload identically).

#### Density (`0.16` / `0.17` / `0.18` encoder)

- **Aggregate (all 10 files, 2.214 GB):** **−1.03%** smaller (`2.1176×` vs
  WavPack `2.0959×`, down from `+2.67%` in `0.15.0`).
- **Studio DSD256 (7/7 studio files — 6 NoqueStudio + Sound Liaison):**
  **−1.63%** smaller than WavPack `-h` (all 7 win individually).
- **Synthetic PCM → DSD trio (`Decaud`, 3 `sox-dsd` files, 465.8 MB):** **`+0.90%`**
  (sole category where WavPack `-h` leads).

---

## 4. Historical `0.14.1` baseline (pre-conditioning / pre-pipeline)

Kept for historical comparison against the `0.14.1` 183-path sweep (57,945.1 MB;
88 DSD64, 95 DSD128; 174 stereo, 9 six-channel):
- **Density (`0.14.1`):** All `1.8521×` vs `1.8274×` (`−1.34%`); DSD64
  `2.0662×` vs `1.9487×` (`−5.69%`); DSD128 `1.7456×` vs `1.7628×` (`+0.98%`);
  Six-channel `2.0439×` vs `2.0037×` (`−1.97%`).
- **Throughput (`0.14.1`, 6t):** Encode `63.64` vs `40.68 MB/s` (`1.56×`),
  Verify `32.08` vs `21.12` (`1.52×`), Audit `64.80` vs `46.75` (`1.39×`),
  Unpack `69.70` vs `48.47` (`1.44×`), Encode 1t `15.39` vs `13.32` (`1.16×`).
  Peak RSS: 15.1–19.5 MB (40.9 MB verify).

---

## Method & caveats

- Throughput is summed source bytes divided by summed wall time, not an average
  of per-file rates. Ratios are whole-file including container/tag overhead.
- Results are host-, corpus-, and tool-version-specific. Single-thread audit,
  unpack, and verify were not run over the 179-file library; they are measured
  in the 10-file public matrix and `0.18.0` A/B / Mini-25 runs.
- The ten public files are not independent performances (Decaud is one
  performance at three rates; Noque is three performances with two processing
  paths each). Source links may expire; the SHA-256 column is authoritative.
- Hardware DAC playback is not measured.