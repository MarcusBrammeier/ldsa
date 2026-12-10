## What changed

## Checks

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `cargo test --release`
- [ ] `cargo test` (debug, overflow checks)
- [ ] If this changes the wire: SPEC.md updated, `genvec` rerun, `SHA256SUMS`
      regenerated, and a revision-1 compatibility fixture still decodes.

## Notes for the reviewer
