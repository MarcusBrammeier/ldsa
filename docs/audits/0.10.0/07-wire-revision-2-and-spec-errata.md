# Superblock CRC leaves bytes 60..64 unauthenticated; SPEC contradicts the codec

**Labels:** `wire-format` `high` `documentation`
**Status:** fixed in `6490a75`, released in 0.10.0 — wire revision 2
**Affects:** 0.9.0
**Supersedes drafts:** CRIT-04, HIGH-05, HIGH-06

## What

**Authentication.** The superblock CRC covered `[0..48] ++ [52..60]`. Byte 63 is
`context_k` and bytes 60..63 are reserved, so a single flipped byte changed a
header field without breaking verification:

```
fir.ldsa, byte 63 set 0 -> 20, no CRC update: decode ok (0.9.0)
```

**Specification.** A clean-room decoder written from `SPEC.md` would not
reproduce the codec:

- `predicted = (pred >= 0)` — as a boolean this is 1 when `pred >= 0`, which
  inverts every residual. The implementation returns 0. Both readings are
  supported by the surrounding text, which says a tie predicts bit 0.
- The `PRIO` v2 deflated table specifies "a flat prior (p0 = 0.5)". The
  implementation starts from table byte 128, so `p0_16 = 128 * 257 = 32896` and
  the coder probability is `32896 >> 5 = 1028`, not 1024. An encoder that starts
  at exactly 0.5 produces different bytes.
- Neither checksum was pinned by parameter (reflect, poly, init, xorout), and
  several variants share each name.

**Validation.** `validate_superblock_fields` accepted `FLAG_FIR | FLAG_PRIORS`,
`FLAG_PRIORS` without `FLAG_EXTENSIONS`, `FLAG_FIR` on an uncompressed file, and
a nonzero extension pointer with no `FLAG_EXTENSIONS`. Two readers could take
different branches on the same bytes.

## Fix

- Wire revision 2 covers `[0..48] ++ [52..64]`. The span is chosen by the file's
  own revision byte, so revision-1 files keep verifying under the span they were
  written with — no published revision is reinterpreted. `MIN_READ_MINOR` and
  `VERSION_MAX_MINOR` make the range explicit.
- Feature gates compare against their own `*_MIN_MINOR` constant instead of the
  current revision. Previously, bumping the revision would have invalidated
  every revision-1 FIR file.
- Context depth is a legal `0`/`8` without a PRIO table, and must match
  `PRIO.k` when one is present.
- The specification states the predicted bit explicitly, pins the PRIO v2 flat
  prior to 1028 with the arithmetic shown, names both CRC parameter sets, and
  makes the `BLOB_LEN32` width rule normative.

Compatibility: readers older than 0.10.0 refuse revision 2. There is no shim —
the CRC is the thing that changed.
