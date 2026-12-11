# ldsa-core

The reference container and scalar codec for **LDSA** (Leviathan Delta-Sigma
Audio) — a container and codec for 1-bit delta-sigma audio.

This crate is the wire format's single implementation: superblock and frame
reader, range coder, FIR codec, DSF and DSDIFF adapters, LDSAM sidecar,
canonical SHA-256 `HASH`, CRC-32C. It is deliberately scalar and
single-threaded, and it has **no dependencies outside the Rust standard
library**.

Licensed **MIT OR Apache-2.0**. An accelerated encoder and threaded reader are
published separately as [`ldsa-fast`](https://github.com/MarcusBrammeier/ldsa-fast)
(**GPL-3.0-only**, with a commercial option for closed-source embedding); it
depends on this crate and never the reverse, its output is byte-identical, and
reading never requires it. The core stays permissively licensed and complete.

- Specification, conformance vectors and benchmarks:
  <https://github.com/MarcusBrammeier/ldsa>
- Benchmark reference and public 10-file matrix:
  <https://github.com/MarcusBrammeier/ldsa/blob/main/docs/BENCHMARKS.md>
- Command line: <https://github.com/MarcusBrammeier/ldsa/tree/main/crates/ldsa-cli>

Status: 0.17.0, wire revision 2, not frozen. Every wire change bumps
the revision; an existing revision is never reinterpreted.
