# ldsa-cli

The `ldsa` command for the **LDSA** container (**DSD64–DSD1024**, `.dsf` and
`.dff`): `info`, `audit`, `convert`, `pack`, `unpack`. Zero external
dependencies, scalar, single-threaded, and byte-identical to `ldsa-core 0.18.0`.

```sh
cargo install ldsa-cli
ldsa info   file.ldsa
ldsa audit  file.ldsa
ldsa pack   input.dsf output.ldsa
ldsa pack   input.dff output.ldsa
ldsa unpack output.ldsa back.dsf
ldsa unpack output.ldsa back.dff --dff
```

`audit` and `unpack` walk frames through `ldsa-core`'s `FrameReader` (including
4-chain multichannel decode on 4/6/8-channel frames). `audit` decodes directly
into canonical MSB-first order (`FrameReader::set_canonical` +
`AudioHasher::new_canonical`) and verifies every frame CRC-32C and master
SHA-256 `HASH`. `unpack` streams to standard LSB-first `bitsPerSample = 1` DSF
(converting MSB-first DFF-sourced archives cleanly) or streaming DSDIFF
(`--dff`). There is no `--threads` option in this permissive CLI: multi-threaded
execution and batch directory mode live in the separate GPL-3.0 `ldsa-fast`
crate and produce bit-identical archives.

`cargo install ldsa-cli` installs the `ldsa` binary. The `genvec` conformance
vector generator is behind the `genvec` feature and is not installed by default:

```sh
cargo run -p ldsa-cli --features genvec --bin genvec -- <out-dir>
```

Licensed **MIT OR Apache-2.0**.

- Specification, vectors, and benchmarks:
  <https://github.com/MarcusBrammeier/ldsa>
- Benchmark reference:
  <https://github.com/MarcusBrammeier/ldsa/blob/main/docs/BENCHMARKS.md>