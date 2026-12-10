# ldsa-cli

The `ldsa` command for the **LDSA** container: `info`, `audit`, `convert`,
`pack`, `unpack`. Dependency-free, scalar, and byte-identical to the reference
core.

```sh
cargo install ldsa-cli
ldsa info   file.ldsa
ldsa audit  file.ldsa --threads 6
ldsa pack   input.dsf output.ldsa
ldsa unpack output.ldsa back.dsf --threads 6
ldsa unpack output.ldsa back.dff --dff --threads 6
```

`audit` and `unpack` decode frames on N workers and feed one ordered consumer:
the canonical `HASH` for audit, the DSF writer for unpack. The output and the
verdict are identical to a single-threaded run; `--threads 1` forces that path.
On a 6-vCPU host a 895 MB container audits and unpacks about 5.5x faster than
the old whole-file implementation.

`unpack --dff` uses the same ordered pipeline and a streaming DSDIFF writer
(`ldsa_core::dff::DffWriter`), so a large archive is never rebuilt as one
in-memory `.dff`. `convert` writes the canonical `HASH` of the source master;
`pack` writes the FIR-coded container and verifies its `HASH` before rename.

`cargo install ldsa-cli` installs the `ldsa` binary. A second binary, `genvec`,
regenerates the conformance vectors from a source DSF; it is part of the format's
reproducibility story, not a normal user tool, so it is behind the `genvec`
feature and is not installed by default:

```sh
cargo run -p ldsa-cli --features genvec --bin genvec -- <out-dir>
```

Licensed **MIT OR Apache-2.0**.

The fast encoder is the separate `ldsa-fast` binary (GPL-3.0-only): same bytes,
about 3.1× the scalar encoder's throughput on one thread in the published
cross-mode benchmark (1.73× when both are unverified). If `ldsa pack` reports
about 5 MB/s, that is the scalar reference path working as intended.

- Specification, vectors and benchmarks:
  <https://github.com/MarcusBrammeier/ldsa>
