# LDSA benchmarks

No benchmark results are published in this repository. Throughput and density
depend on the host, storage, corpus, compiler and WavPack version, and any
number committed here goes stale as soon as the code or the machine changes.

## Reproducing

`benchmarks/sweep.sh` runs the sweep against a local DSD corpus and writes a
CSV of size, wall time, CPU and peak RSS per configuration. See
`benchmarks/README.md` for invocation and options.

## Method

- **Warm.** Each file is read once, whole, through a 4 MiB buffer immediately
  before its timed encode. The timed read then hits the page cache, so
  throughput measures the codec, not cold storage I/O. Warming is per file,
  never corpus-wide. `sync()` runs after the child is reaped and is never
  inside the timed window.
- **Throughput** = uncompressed source bytes / summed encode wall time
  (MB = 10^6 bytes). Per-stratum MB/s is the ratio of the column totals, not a
  mean of per-file rates.
- **Wall** is the child's wall time from `wait4` (spawn cost included); **CPU%**
  is `(user + sys) / wall`.
- 64 KiB frames (the default), one file at a time.
- LDSA scalar: `ldsa pack`. Accelerated: the separate `ldsa-fast` crate
  (GPL-3.0-only plus a commercial option), at `--threads 1` and `--threads N`.
- WavPack, when used for comparison: `/usr/bin/wavpack` with
  `-h -y -q -o <out>`. `sweep.sh` records WavPack's default threading; add
  `--threads=1` by hand for a single-thread comparison.
- **Tier 1** is pack -> unpack -> byte compare. The sweep reports the encode
  pass and the unpack+compare pass separately; the end-to-end wall time is
  their sum. **Tier 2** is encode only, then compared byte-for-byte against the
  tier-1 container.

## Integrity

- Every tier-2 encode is compared byte-for-byte with the tier-1 container.
  Scalar and accelerated outputs are required to be identical; the parity test
  enforces that.
- Tier 1 may report `padding_normalized`: DSF pads each channel's final block
  to 4,096 B with zeros, while the LDSA container stores only
  `total_bits_per_channel` and cannot carry the unused tail. The writer emits
  the specification's zero padding, so a source that fills that tail with
  non-zero junk unpacks with identical audio and different padding bytes.
  `padding_parity()` accepts that case only when the audio region is identical
  and the output padding is all zero.

## Caveats

- Results are host- and corpus-specific; do not compare numbers from different
  machines or corpora.
- Hardware DAC playback is not measured by the sweep.
