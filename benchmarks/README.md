# Benchmarks

`sweep.sh` is the reproducible encode sweep: one file at a time, each source
read once through the page cache immediately before the timed encode. It emits
CSV so local results can be rebuilt without hand timing.

```sh
benchmarks/sweep.sh /path/to/dsf-corpus benchmarks/results.csv
```

Set `LDSA`, `LDSA_FAST` and `THREADS` to point at other binaries or a different
thread count. The script does not verify output; run `ldsa audit` or
`ldsa-fast --verify` separately.

The CSV records output bytes and the compression ratio, and the temporary
encode lives in the output directory rather than `/tmp`. Timing falls back to
`python3` or `perl` when the platform's `date` has no `%N`, and file sizes use
`stat -f` on BSD/macOS. If `wavpack` is on `PATH`, a `-h` row is added (WavPack
maps `-hh` to `-h` on DSD, so only one row is meaningful).

The sanitized aggregate reference run is in `docs/BENCHMARKS.md`; per-file rows
are withheld because the private corpus is not distributable. That corpus has no
DSD256/DSD512 material; the separate 10-file public matrix covers DSD256.
Measure DSD512 and ARM64 on your own corpus; ARM64 numbers require an ARM64
host.
