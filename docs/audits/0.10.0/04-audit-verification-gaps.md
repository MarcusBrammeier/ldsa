# `audit` and `unpack` skip the footer, an unflagged PRIO chunk and the frame index

**Labels:** `bug` `high` `integrity` `cli`
**Status:** fixed in `6490a75`, released in 0.10.0
**Affects:** 0.9.0
**Supersedes drafts:** HIGH-03

## What

`ldsa audit` is the archival verification command. Its parallel path
(`crates/ldsa-cli/src/parallel.rs`) never called `verify_footer`, so on a file
with `FLAG_FOOTER` set it did not check:

1. the `LEND` magic or layout,
2. the footer's frame and bit counts against the header,
3. the whole-stream CRC-64/XZ digest,
4. that a `PRIO` chunk implies `FLAG_PRIORS` (`decode` rejects this, `audit` did
   not, so a file could audit CLEAN and fail to play),
5. that a frame's header index matches its position in the sequence.

## Impact

`CLEAN` on a file with a corrupted or missing footer, and on a file whose frames
had been reordered or re-indexed. For the one command whose whole job is
verification, that is the product.

## Reproduction

```
0xDE-filled LEND footer, valid header CRC:  core decode -> Err("footer magic missing")
                                            ldsa audit  -> CLEAN (0.9.0)
frame 0 header index set to 999:            ldsa audit  -> CLEAN (0.9.0)
```

## Fix

`verify_footer_stream` validates the trailer and digests the body incrementally,
so the check costs one buffer rather than the whole file. `plan()` rejects an
unflagged `PRIO`. Workers compare `frame.index` to the job's sequence number.

Verified against crafted fixtures: bad footer magic, wrong footer digest and a
swapped frame index all exit non-zero now.
