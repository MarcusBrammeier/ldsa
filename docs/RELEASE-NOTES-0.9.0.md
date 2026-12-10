# LDSA 0.9.0 — release notes

**Date:** 2026-12-08
**Wire:** revision 1, not frozen
**Licence:** core/CLI `MIT OR Apache-2.0`; `ldsa-fast` `GPL-3.0-only`
(commercial available); spec `CC BY 4.0`; vectors `CC0 1.0`

This is the first public release of **LDSA** (Leviathan Delta-Sigma Audio), a
container and reference codec for 1-bit delta-sigma audio. It frames a DSD
bitstream so it can be indexed, verified, edited and re-wrapped without
re-encoding the audio. It is not a PCM format and it is not a player.

This is a **0.9.0**, not a 1.0 wire freeze: the wire is revision 1 and can still
change, and every change bumps the revision. Existing revisions are never
reinterpreted.

## What ships

- `spec/SPEC.md` — the normative container and codec specification.
- `crates/ldsa-core` — scalar Rust reference: format, frame reader, k=8 codec,
  FIR codec, DSF and DSDIFF adapters, LDSAM sidecar reader/writer, canonical
  SHA-256 `HASH`, CRC-32C. No dependencies outside the Rust standard library.
- `crates/ldsa-cli` — the `ldsa` tool:
  - `info`, `audit`
  - `convert`, `pack`, `unpack`; `pack --raw` writes the LDSA-RAW profile
- `ldsa-fast` — accelerated encoder (`GPL-3.0-only`, published separately with
  its own commercial terms):
  AVX2 FIR kernels and a parallel streaming writer, with the `ldsa-fast`
  binary. Output is byte-identical to the scalar encoder.
- `tests/vectors` — reproducible conformance files, including a DSDIFF source
  and an LDSAM golden vector, plus `SHA256SUMS`.
- Prebuilt Linux x86_64 binaries in the release assets:
  - `ldsa-v0.9.0-x86_64-unknown-linux-gnu.tar.gz`
  - `ldsa-v0.9.0-x86_64-unknown-linux-musl.tar.gz` (static)
  - `SHA256SUMS`

Each tarball contains `ldsa`, the licence texts,
and `tests/vectors` so a download can audit a conformance file without cloning.

## Measured

Corpus: 184 DSF files scanned, **183 valid** — 13.98 h of DSD, 57,945 MB
uncompressed. 64 KiB frames. One truncated source is rejected as
`header_invalid` in every configuration.

| config | ratio | encode throughput | DSD64 stereo real time | peak RSS |
|---|---:|---:|---:|---:|
| `ldsa pack` (scalar, 1t) | 1.852× | 5.03 MB/s | 7.1× | 8 MB |
| `ldsa-fast` 1t | 1.852× | 15.51 MB/s | 22.0× | 10 MB |
| `ldsa-fast` 6t | 1.852× | 65.62 MB/s | 92.9× | 20 MB |
| WavPack 5.8.1 `-h` 1t | 1.828× | 13.28 MB/s | 18.8× | 15 MB |
| WavPack 5.8.1 `-h` mt | 1.827× | 36.79 MB/s | 52.1× | 17 MB |

- LDSA is **1.4 % smaller than WavPack 5.8.1 `-h`** overall: **7.5 % smaller**
  on DSD64 stereo, **2.0 % smaller** on DSD64 6-channel, **1.0 % larger** on
  DSD128 stereo.
- The `ldsa-fast` rows are the separate GPL-3.0 add-on, not part of the core
  tarball: 3.1× the scalar path at one thread and 13× at six, writing
  byte-identical output. Density is not a paid tier, only speed.
- Peak RSS stays under 21 MB including the add-on; the scalar core stays under
  9 MB.

The scalar numbers are the reference core. The accelerated add-on writes the
same container with a different kernel; density is identical, so the only thing
a commercial licence buys is speed and the right to link it into closed source.

The full table and method are in `docs/BENCHMARKS.md`.

## Scope and caveats

- Ingest is **DSF and DSDIFF**; DST-compressed DSDIFF is not implemented.
  DSF conversion (`convert`, `pack --raw`) streams with bounded memory; DSDIFF
  conversion still builds the container in memory.
- The wire is **revision 1**, not a frozen 1.0. Every change bumps the revision;
  existing revisions are never reinterpreted.
- LDSAM is specified and implemented by the public core; `base.ldsam` is the
  golden vector.
- The reference implementation is deliberately small: it does not include a
  player, GUI, or other end-user tools.
- The Linux binaries are x86_64 only.
- Public tuning is the `EncodeConfig` struct; the core has no process-global
  environment switches. `ldsa-fast` has three diagnostic switches that only
  A/B its kernels and never change the bytes written (the `ldsa-fast`
  repository README).

## Verifying a download

```sh
sha256sum -c SHA256SUMS
tar -xzf ldsa-v0.9.0-x86_64-unknown-linux-musl.tar.gz
cd ldsa-v0.9.0-x86_64-unknown-linux-musl
./ldsa audit tests/vectors/archive-k16.ldsa
```

The tarball carries the conformance vectors, so that `audit` runs without
cloning anything. `audit` reports `CLEAN`; files that carry a `HASH` chunk also
report `hash ok`.

## What I want from reviewers

1. Read the spec and tell me where it is ambiguous or wrong.
2. Run `ldsa audit` on the vectors and report any disagreement.
3. Try `ldsa pack`/`unpack` on your own DSF files and report round-trip
   failures with the file shape (rate, channels, tag size), not the audio.
4. Ignore formatting opinions for now; wire correctness and decode stability
   are the only things blocking 1.0.

Repo: <https://github.com/MarcusBrammeier/ldsa>
Tag: `v0.9.0`
