# LDSA 0.14.1 — release notes

Patch release. No wire change: `.ldsa` revision 2, LDSAM v3 and the vector
checksums are unchanged from 0.14.0.

## Fixes

- `ldsa-fast unpack --threads` now validates 1..=64. Released 0.14.0 silently
  clamped `--threads 0` to 1 (and `--threads 65` to 64) on `unpack` only, while
  `encode` and `audit` rejected them; all three now exit 2 with
  `--threads must be 1..=64`.
- `ldsa` usage errors print the complete arity range — `accepts 1..=2 file
  argument(s)` instead of `1..=` — and exit 2 for extra positional arguments,
  cross-subcommand flags and unknown options.
- `ldsa-fast encode --verify` returns the worker's error message once; the
  `frame N: frame N:` double prefix is gone.
- Documentation: `spec/SPEC.md`'s status line and `docs/TESTING.md`'s test count
  (115 passed, 1 ignored) now match the 0.14.x tree.
