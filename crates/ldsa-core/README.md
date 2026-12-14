# ldsa-core

The reference container and scalar codec for **LDSA** (*Leviathan Delta-Sigma
Audio*) — a lossless archival container and 64-tap integer FIR codec for 1-bit
delta-sigma audio (**DSD64–DSD1024**, stereo and multichannel up to 8 channels).

This crate is the wire format's single implementation: superblock and frame
reader (`ScaledLut`, 2-chain & 4-chain quad decode, canonical MSB-first audit),
binary range coder, 64-tap FIR codec, streaming DSF and DSDIFF adapters, LDSAM
v3 sidecar, canonical SHA-256 `HASH`, and CRC-32C. It is deliberately scalar and
single-threaded, zero-float and division-free on decode, and has **no
dependencies outside the Rust standard library**.

Licensed **MIT OR Apache-2.0**. An accelerated AVX2/NEON encoder and threaded
reader with `.dff`/batch support is published separately as
[`ldsa-fast`](https://github.com/MarcusBrammeier/ldsa-fast) (**GPL-3.0-only**,
with a commercial option for closed-source embedding); it depends on this crate
and never the reverse, its output is byte-identical, and reading never requires
it.

- Specification, conformance vectors, and benchmarks:
  <https://github.com/MarcusBrammeier/ldsa>
- Benchmark reference (179-file library + 10-file public matrix):
  <https://github.com/MarcusBrammeier/ldsa/blob/main/docs/BENCHMARKS.md>
- Command line: <https://github.com/MarcusBrammeier/ldsa/tree/main/crates/ldsa-cli>

Status: 0.18.0, wire revision 2, not frozen. Every wire change bumps
the revision; an existing revision is never reinterpreted.