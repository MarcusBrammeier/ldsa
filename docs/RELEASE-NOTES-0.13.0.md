# LDSA 0.13.0 — release notes

Wire revision 2 is unchanged: every 0.11.x and 0.12.x archive decodes
identically, and `ldsa pack` writes the same bytes for the same input.

This release changes **where threading lives**, not the format.

## The permissive tier is now single-threaded end to end

`ldsa audit --threads` and `ldsa unpack --threads` have been removed. The
`ldsa` command — `info`, `audit`, `convert`, `pack`, `unpack` — is now one
thread, like `ldsa-core` itself.

Threaded decode is part of the accelerated `ldsa-fast` tier:

```sh
ldsa-fast audit  input.ldsa --threads 6
ldsa-fast unpack input.ldsa back.dsf --threads 6 [--dff]
```

Both accept and reject exactly the same files as `ldsa audit` / `ldsa unpack`,
because the file preamble now lives in one place.

**Migration:** replace `ldsa audit --threads N FILE` with
`ldsa-fast audit --threads N FILE`, and likewise for `unpack`. Scripts that call
`ldsa unpack` without `--threads` keep working unchanged; they simply run at the
single-thread rate.

## One shared decode preamble

`ldsa_core::stream::plan_file` now owns the file-backed superblock, index,
`EXTB` and `LEND` validation that both CLIs need. `ldsa_core::stream::frame_span`
exposes a frame's offset and length under a validated layout. The scalar reader
uses `FrameReader` one frame at a time; the accelerated reader runs the same
`decode_frame_image_into` over a credit-bounded worker pool.

## Measured cost of the split

Four DSD64 tracks (637 MB, 6-vCPU host), end-to-end:

| pass | 1 worker | 6 workers |
|---|---:|---:|
| `audit` (decode + CRC + hash) | 12.69 MB/s | 62.03 MB/s |
| `unpack` (decode + write) | 12.70 MB/s | 69.43 MB/s |

The 6-worker numbers agree with the published 64.82 MB/s corpus row (which is
`unpack` plus byte-compare). Single-threaded decode is still ~18× real time for
DSD64 stereo; the difference matters for bulk verification, not playback.

## Compatibility

- Archives: unchanged, revision 2, byte-identical encoder output.
- `ldsa-core`: new public module `stream`; no other API change.
- `ldsa-cli`: **breaking** — `--threads` is no longer accepted by any command
  (it is an unknown option, not silently ignored).
