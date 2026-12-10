# Testing

## Default suite

```sh
cargo test --release
```

The workspace runs the core unit tests, the conformance test and the CLI tests.
The current count is **105 passed, 1 ignored** (the ignored test is a CRC
throughput probe; run it deliberately with `cargo test -- --ignored`).

## What is covered

- superblock, frame headers, CRCs, layout and extension parsing;
- scalar k=8 and FIR codecs, including every committed vector;
- `tests/regressions.rs`: one test per pre-1.0 audit finding — incompressible
  FIR framing at every legal frame size, the cross-mode re-encode matrix,
  superblock authentication, forbidden flag combinations, the PRIO fold
  direction, `decode_frame_at` in every layout, and the extension-block and
  source-container parser rules;
- DSF bits 1/8, padding, data-chunk bounds and channel-layout preservation;
- DSDIFF interleaving, MSB-first handling, DST rejection and unknown-size rejection;
- LDSAM header CRC, chunk framing, duplicate rejection and target-hash checking;
- canonical `HASH` over the decoded master;
- `ldsa info`, `audit`, `convert`, `pack` and `unpack` end to end;
- hostile/truncated input: every parser returns an error, never a panic.

The conformance test reads `tests/vectors`, decodes `raw.ldsa`,
`archive-k16.ldsa`, `fir.ldsa`, `dff.ldsa` and the tagged variants, and requires
the payload to equal `base.dsf` frame for frame. It also parses `base.dff` and
`base.ldsam` and checks the sidecar target hash against the reference payload.

## Bounds

Two header fields multiply into an allocation; both are capped in the reader,
not only in the writers:

- `payload_bytes` must be in `1..=65536`;
- `channels` must be at most 8.

A malformed 200-byte file therefore cannot ask for gigabytes. The refusal is in
`validate_superblock_fields`, so `decode`, `decode_frames`, `decode_header`,
`audit` and the CLI all inherit it.

## Fuzzing

The fuzz harness lives in `fuzz/` and covers four parsers: the container decoder,
Sony DSF, DSDIFF and LDSAM. The seed corpus is the conformance vectors, so each
run starts from a valid file in every format.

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
DAC test. Playback, native DSD/DoP negotiation and device pacing are not part of this
reference core.