# PRIO folded counts drop the newest bit; last-frame random access fails on RAW

**Labels:** `bug` `medium` `codec`
**Status:** fixed in `6490a75`, released in 0.10.0
**Affects:** 0.9.0
**Supersedes drafts:** HIGH-01, HIGH-04

## What

**Fold direction.** `fold_counts` derives a `k-1` order table from a `k` order
one. The context index is accumulated as `ctx = ((ctx << 1) | bit) & mask`, so
the newest bit is in the LSB and the oldest in the MSB. Deriving a lower order
must discard the *oldest* bit, mapping index `i` to `i mod 2^(k-1)`. The code
summed `c[2x] + c[2x+1]`, which discards the newest bit — the single most
predictive bit in a one-bit sigma-delta stream — and keeps the oldest ones. The
doc comment described the wrong rule as well, in both directions.

**Random access.** `decode_frame_at` computed the final frame's end as
`sb.index_offset`, which is only correct when a trailing index exists. On RAW and
`FAST_START` files the last frame always failed.

## Impact

The fold is encoder-only, PRIO-only and does not change the wire. Measured cost
on held-out material, training at k=12 and folding to k=11 over three DSD files:

```
table entries differing between the two folds: 1962/2048
correct fold: 21,394,996 B
old fold    : 29,798,684 B   (+39.3%)
direct k=11 : 21,394,996 B   (identical to the corrected fold)
```

The corrected fold reproduces direct training exactly, which is the property the
fold is supposed to have. Any table trained before 0.10.0 that used a folded
order should be retrained.

`decode_frame_at` is the entry point a player uses for O(1) seek, so the last
frame of every uncompressed file was unreachable by index.

## Fix

`fold_counts` and `fold_counts_in_place` sum `c[x] + c[x + n]`; the doc comment
states the invariant that makes it exact. `decode_frame_at` uses
`layout.frame_end()`.

Tests: `fold_counts_drops_the_oldest_bit`,
`every_frame_decodes_by_index_in_every_layout`.
