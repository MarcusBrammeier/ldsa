# LDSA 0.12.0 — release notes

Minor release. Wire revision 2 is unchanged; 0.11.x archives decode identically.
The conformance vector set grows, so `tests/vectors` hashes differ from 0.11.1 —
that is a test-corpus change, not a wire change.

## Conformance vectors

- **Standalone k=8** (`k8-standalone.ldsa`): adaptive k=8 with `context_k = 0`
  and no `PRIO` chunk, distinct from the PRIO k=8 fixture.
- **PRIO v2** (`prio-v2.ldsa`): the deflated prior table.
- **`HASH`** (`hash.ldsa`): raw audio plus the canonical master digest.
- **Non-zero `channel_layout`** (`layout-5.dsf` / `layout-5.ldsa`): 4-channel
  audio declared as DSF type 5.
- **FIR channel tag 1** (`fir-tag1.ldsa`): k=8 coded channels under `FLAG_FIR`.

## Adapters and CLI

- **DSDIFF metadata is preserved.** `ldsa convert` now carries a top-level
  `ID3 ` chunk from `.dff` into the archive; `DffStream` no longer loses tags.
- **DSDIFF 5.1 channel IDs are standard** (`MLFT,MRGT,C,LFE,LS,RS`), and the
  chunk walk is capped at 4096 top-level chunks.
- **`from_dsf` writes the current minor version** for non-zero layouts instead
  of downgrading to the reader's minimum.
- `sweep.sh` is portable to macOS/BSD, writes its temp file beside the output
  instead of `/tmp`, records output bytes and ratio, and adds WavPack `-h`/`-hh`
  rows when `wavpack` is installed.

## Docs and packaging

- Doctest examples in `ldsa-core` and `ldsa-fast` (visible on docs.rs).
- Commercial licensing points at `Security → Report a vulnerability`, and the
  C ABI status is documented.
- GitHub Discussions enabled; `ldsa-fast` security reports can go to either
  repository's advisory flow.
- New tag-triggered release workflow: Linux x86_64 gnu/musl, Linux ARM64,
  macOS arm64/x86_64 and Windows x86_64 tarballs, SHA-256 sums and build
  provenance attestations.
