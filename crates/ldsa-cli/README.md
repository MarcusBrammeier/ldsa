# ldsa-cli

The `ldsa` command for the **LDSA** container: `info`, `audit`, `convert`,
`pack`, `unpack`. Dependency-free, scalar, single-threaded, and byte-identical
to the reference core.

```sh
cargo install ldsa-cli
ldsa info   file.ldsa
ldsa audit  file.ldsa
ldsa pack   input.dsf output.ldsa
ldsa unpack output.ldsa back.dsf
ldsa unpack output.ldsa back.dff --dff
```

`audit` and `unpack` walk frames through the core's `FrameReader`; `audit`
feeds the canonical `HASH`, and `unpack` writes the source container. There is
no `--threads` option in this permissive CLI: the threaded reader lives in the
separate GPL-3.0 `ldsa-fast` product, and produces the same output and verdict.

`unpack --dff` uses a streaming DSDIFF writer (`ldsa_core::dff::DffWriter`), so
a large archive is never rebuilt as one in-memory `.dff`. `convert` writes the
canonical `HASH` of the source master; `pack` writes the FIR-coded container and
verifies its `HASH` before rename.

`cargo install ldsa-cli` installs the `ldsa` binary. A second binary, `genvec`,
regenerates the conformance vectors from a source DSF; it is part of the format's
reproducibility story, not a normal user tool, so it is behind the `genvec`
feature and is not installed by default:

```sh
cargo run -p ldsa-cli --features genvec --bin genvec -- <out-dir>
```

Licensed **MIT OR Apache-2.0**.

The fast encoder and threaded reader are the separate `ldsa-fast` binary
(GPL-3.0-only, commercial option): same bytes, faster encode and decode. The
sanitized reference benchmark and method are in
<https://github.com/MarcusBrammeier/ldsa/blob/main/docs/BENCHMARKS.md>; run the
harness in `benchmarks/` for local numbers.

- Specification, vectors and benchmarks:
  <https://github.com/MarcusBrammeier/ldsa>
