# Testing

## Default suite

```sh
cargo test --release
```

The workspace runs core unit tests, CLI unit/integration tests, conformance,
hostile-input, channel-pairing, pathological-stream, regression, and doc tests.
The verified `0.18.0` count is **135 passed, 1 ignored** in `ldsa` (the ignored
test is a CRC throughput probe; run deliberately with `cargo test -- --ignored`)
plus **19 passed** in `ldsa-fast` (`cargo test --release --locked`).

## What is covered

- superblock, frame headers, CRCs, layout, and extension parsing;
- scalar `k=8` and 64-tap FIR codecs, including `ScaledLut` (`bin_scale = 0`
  sign preservation) and every committed conformance vector;
- `tests/pairing.rs` (14 tests): mono, 2ch, 3ch, 5ch, 6ch (`4+2`), 8ch (`4+4`),
  mixed tag-0/tag-1/tag-2 layouts, and canonical MSB-first decode across DSF,
  DSDIFF, tag-0, and tag-1 frames;
- `tests/pathological.rs`: silence, square waves, `FF`/`55`/`AA`/`33`/`0F`/`03`,
  and PRBS round-trips;
- `tests/regressions.rs` (38 tests): one test per pre-1.0 audit finding —
  incompressible FIR framing at every legal frame size, cross-mode re-encode
  matrix, superblock authentication, forbidden flag combinations, PRIO fold
  direction, `decode_frame_at` in every layout, and extension/source parser
  rules;
- DSF `bitsPerSample = 1` / `8`, MSB-to-LSB conversion on DFF-sourced unpack,
  padding, data-chunk bounds, and channel-layout preservation;
- DSDIFF interleaving, MSB-first handling, DST rejection, and unknown-size
  rejection;
- LDSAM v1/v2/v3 header CRC, chunk framing, duplicate rejection, and target-hash
  checking;
- canonical `HASH` over the decoded master (including `AudioHasher::new_canonical`);
- `ldsa info`, `audit`, `convert`, `pack`, and `unpack` end to end;
- hostile/truncated input (`tests/hostile.rs`): every parser returns an error,
  never a panic.

The conformance test reads `tests/vectors`, decodes `raw.ldsa`,
`archive-k16.ldsa`, `fir.ldsa`, `dff.ldsa`, and the tagged variants, and
requires the payload to equal `base.dsf` frame for frame. It also parses
`base.dff` and `base.ldsam` and checks the sidecar target hash against the
reference payload.

## Bounds

Two header fields multiply into an allocation; both are capped in the reader,
not only in the writers:

- `payload_bytes` must be in `1..=65536`;
- `channels` must be at most 8.

A malformed 200-byte file therefore cannot ask for gigabytes. The refusal is in
`validate_superblock_fields`, so `decode`, `decode_frames`, `decode_header`,
`audit`, and the CLI all inherit it.

## Fuzzing

The fuzz harness lives in `fuzz/` and covers four parsers: the container
decoder, Sony DSF, DSDIFF, and LDSAM (plus two differential fuzzers in
`ldsa-fast/fuzz/`). The seed corpus is the conformance vectors, so each run
starts from a valid file in every format.

```sh
cargo install cargo-fuzz
cargo +nightly fuzz run container -- -runs=100000
cargo +nightly fuzz run dsf       -- -runs=100000
cargo +nightly fuzz run dff       -- -runs=100000
cargo +nightly fuzz run ldsam     -- -runs=100000
```

The parser contract is total on arbitrary bytes — every reader returns an error
or a value, never a panic. The historical four-minute campaign ran 26.8 million
executions without a crash; that is a smoke result, not a soak.

## Hardware

The reference core has no audio output. A successful file/image test is not a
DAC test. Playback, native DSD/DoP negotiation, and device pacing are not part
of this reference core.