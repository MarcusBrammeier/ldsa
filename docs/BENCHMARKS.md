# LDSA core benchmarks — 0.9.0

Measured 2026-12-07/08 against release-mode binaries of the 0.9.0 codec
(2026-12-07 15:50). Host: six-core Intel Core i5-9500 @ 3.00 GHz, 10 GiB RAM,
Linux. Corpus: 184 DSF files scanned, **183 valid** — 13.98 h of DSD, 57,945 MB
uncompressed.

The 0.10.x line widens the 64 KiB FIR channel length from u16 to u32 (+2 B per
channel per frame, under 0.01% of a normal file) and fixes the revision-1
reader; the encoder's model and density are otherwise unchanged. The numbers
below are the 0.9.0 full-corpus sweep. A 0.10.0 parity/throughput check on a
16.78 MB fixture is in the v0.10.0 independent audit report.

The reproducible sweep is `benchmarks/sweep.sh` (see `benchmarks/README.md`).
0.13.0 has not been re-swept; the corpus has no DSD256/DSD512 material and this
host is x86-64, so those rows are absent rather than estimated.

One source is truncated: its DSF header declares 244,326,492 B of data and the
file is 64,745,616 B. It is rejected as `header_invalid` in every configuration
and accounts for all seven failed attempts in the measurements (the scalar pass
retried it once). The tables below count the 183 valid tracks; the 184th file is
the rejected one.

## Method

- **Warm.** Each file is read once, whole, through a 4 MiB buffer immediately
  before its timed encode (`warm()` in the sweep, `4 << 20` bytes). The timed
  read then hits the page cache, so throughput measures the codec, not cold
  storage I/O. Warming is per file, never corpus-wide: the corpus is 55 GiB and
  the host has 10 GiB of RAM. `sync()` runs after the child is reaped and is
  never inside the timed window.
- **Throughput** = uncompressed source bytes / summed encode wall time
  (MB = 10^6 bytes). Per-stratum MB/s is the ratio of the column totals, not a
  mean of per-file rates.
- **Wall** is the child's wall time from `wait4` (spawn cost included); **CPU%**
  is `(user + sys) / wall`.
- 64 KiB frames (the default), one file at a time.
- LDSA scalar: `ldsa pack`. LDSA accelerated: `ldsa-fast --threads 1` and
  `ldsa-fast --threads 6`.
- WavPack: `/usr/bin/wavpack`, **5.8.1**, with `-h -y -q -o <out>`; the
  one-thread column adds `--threads=1`, the multi-thread column uses WavPack's
  default threading.
- **Tier 1** is pack → unpack → byte compare. The table reports the encode pass
  and the unpack+compare pass separately; the end-to-end wall time is their sum
  (about 1,777 s for `ldsa-fast` 6t), not either row alone. **Tier 2** is
  encode only, then compared byte-for-byte against the tier-1 container.

The accelerated encoder is a separate crate (`ldsa-fast`, GPL-3.0-only plus a
commercial option); its results are included here for context and the full table
ships with it. Its output is required to be byte-identical to the scalar
reference; the parity test enforces that.

## Aggregate — 183 valid tracks

| config | tracks | ratio | throughput | wall s | CPU% | peak RSS |
|---|---:|---:|---:|---:|---:|---:|
| scalar `ldsa` 1t | 183 | 1.852× | 5.03 MB/s | 11,526 | 100% | 8 MB |
| `ldsa-fast` 1t | 183 | 1.852× | 15.51 MB/s | 3,737 | 108% | 10 MB |
| `ldsa-fast` 6t | 183 | 1.852× | 65.62 MB/s | 883 | 496% | 20 MB |
| WavPack `-h` 1t | 183 | 1.828× | 13.28 MB/s | 4,365 | 100% | 15 MB |
| WavPack `-h` mt | 183 | 1.827× | 36.79 MB/s | 1,575 | 322% | 17 MB |
| tier 1 unpack + compare (`ldsa-fast`), 6t | 183 | 1.852× | 64.82 MB/s decode | 894 | 493% | 20 MB |

<small>† 184 files were scanned; the 184th is truncated and is safely rejected in every configuration — 183 is the valid count, not a dropped row. `ldsa-fast` rows are the separate GPL-3.0 add-on, not part of the core tarball.</small>

Real-time reference: stereo DSD64 is 0.706 MB/s of payload, stereo DSD128
1.411 MB/s. The scalar encoder runs a DSD64 stereo stream at 7.1× real time.

## By rate

| subset | tracks | LDSA ratio | `ldsa-fast` 1t / 6t MB/s | WavPack 1t / mt MB/s |
|---|---:|---:|---:|---:|
| DSD128/stereo | 95 | 1.746× | 15.11 / 64.45 | 13.11 / 36.81 |
| DSD64/6ch | 9 | 2.044× | 15.98 / 64.10 | 13.34 / 35.78 |
| DSD64/stereo | 79 | 2.075× | 16.32 / 69.16 | 13.66 / 37.14 |

LDSA is 1.4% smaller than WavPack `-h` on the full corpus: **7.5% smaller** on
DSD64 stereo, **2.0% smaller** on DSD64 6-channel, and **1.0% larger** on
DSD128 stereo. These per-rate percentages come from the sweep's size columns;
the table above records throughput only, so they cannot be re-derived from it.

## By duration

| bucket | tracks | LDSA ratio | WavPack 1t | WavPack mt |
|---|---:|---:|---:|---:|
| <1 min | 3 | 2.827× | 2.862× | 2.860× |
| 1–5 min | 116 | 1.852× | 1.833× | 1.832× |
| 5–10 min | 64 | 1.863× | 1.832× | 1.830× |
| >10 min | 1 | 1.596× | 1.622× | 1.620× |

The `<1 min` and `>10 min` buckets contain 3 tracks and 1 track respectively;
read them as indicative. LDSA wins both bulk buckets (180 of 183 tracks) and
loses the two outliers.

## Speed and CPU

- `ldsa-fast` is 3.1× the scalar `ldsa pack` row at one thread (15.51 vs
  5.03 MB/s), but that row includes `pack`'s frame verification. Against the
  unverified scalar encoder it is 1.64× (15.51 vs 9.46 MB/s, same corpus). At
  six threads it is 13.0× the scalar row.
- Against WavPack: 1.17× at one thread (15.51 vs 13.28 MB/s) and 1.78× on six
  (65.62 vs 36.79 MB/s).
- The one-thread accelerated row reports **108% CPU** because `ldsa-fast` keeps
  a separate hash/writer helper thread alive alongside the encoder even at
  `--threads 1`; it is not a two-encoder run. In CPU-seconds it still beats
  WavPack 1t on every stratum: ~26.8 vs 28.5 (DSD128 stereo), ~42.7 vs 48.0
  (DSD64 6ch), ~12.7 vs 14.1 (DSD64 stereo).

## Integrity

- Every tier-2 encode is compared byte-for-byte with the tier-1 container:
  `ok_equal` on all 183 valid tracks at every configuration. Scalar and
  accelerated outputs are byte-identical, so all three LDSA rows share one
  ratio.
- Tier 1 finishes 179 `ok` + 4 `padding_normalized`, plus the rejected source.
  The four are not failures: DSF pads each channel's final block to 4,096 B
  with zeros, while the LDSA container stores only `total_bits_per_channel`
  and cannot carry the unused tail. The writer emits the specification's zero
  padding, so a source that fills that tail with non-zero junk unpacks with
  identical audio and different padding bytes. `padding_parity()` accepts that
  case only when the audio region is identical and the output padding is all
  zero.

## Not measured here

- Decode-only throughput: 64.82 MB/s at six threads (`ldsa-fast unpack` +
  compare) on this corpus. A separate one-worker measurement on four DSD64
  tracks (637 MB, 6-vCPU host) gives 12.69 MB/s for `audit` and 12.70 MB/s for
  `unpack`; six workers on the same tracks give 62.03 and 69.43 MB/s. Those two
  passes are not on this corpus and not on this host, so treat them as a
  scaling ratio (≈5×), not as corpus rows.
- Hardware DAC playback (the host has no audio device).
