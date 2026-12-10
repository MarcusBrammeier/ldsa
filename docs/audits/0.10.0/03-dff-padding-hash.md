# Packing a .dff quadruples the audio and hashes 0x69 padding as master

**Labels:** `bug` `critical` `integrity` `cli`
**Status:** fixed in `6490a75`, released in 0.10.0
**Affects:** 0.9.0
**Supersedes drafts:** HIGH-02

## What

`ldsa pack` on a DSDIFF source built a `Container`, pushed every frame to
`FirWriter`, and finished with `finish(None, &[])`. The `None` discards the true
bit count, so:

- `total_bits_per_channel` was recorded as `frames x payload_bytes x 8`, not the
  real length;
- the canonical `HASH` covered the final frame's `0x69` filler as though it were
  audio;
- `--stride` was ignored (the writer kept its default config);
- the CLI printed `verified` without reading anything back.

## Impact

This is the worst failure mode an archival format can have: everything reports
success. `ldsa audit` returns `CLEAN` and `hash ok`, because the hash is
self-consistent — over the wrong bits. Unpacking produces a file four times the
length of the master.

```
tests/vectors/base.dff   32,870 B   real audio 16,383 B/ch
0.9.0 pack + unpack     131,164 B   0.186 s instead of 0.046 s
HASH 68cfeaaf...  vs  3e84bc97...  for the same audio packed from .dsf
```

The `.dff` and `.dsf` paths disagreed about the canonical hash of identical
audio, which is exactly what the canonical hash exists to prevent.

## Reproduction

```sh
ldsa pack base.dff b.ldsa --frame-bytes 65536      # prints "verified"
ldsa audit b.ldsa                                   # CLEAN, hash ok
ldsa unpack b.ldsa out.dsf && ls -l out.dsf         # 131,164 B
ldsa pack base.dsf c.ldsa --frame-bytes 65536
ldsa info c.ldsa | grep hash                        # a different hash
```

## Fix

The last frame goes through `FirWriter::finish`'s tail path with the exact
remaining bit count, so both `total_bits_per_channel` and `HASH` stop at real
audio. `--stride` is forwarded via `with_config`. The CLI decodes the file it
just wrote and compares the stored `HASH` against a freshly computed digest
before printing `verified`. The same tail handling was applied to
`ldsa convert`'s DSDIFF branch.

After the fix the `.dff` and `.dsf` paths produce the identical canonical hash
for identical audio, and unpack round-trips to 32,860 bytes at 0.046 s.
