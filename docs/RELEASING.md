# Releasing LDSA

The release spans two repositories and three crates. Publish in this order:
`ldsa-core` → `ldsa-cli` → `ldsa-fast`. `ldsa-fast` cannot resolve until its
`ldsa-core` dependency is on crates.io.

## Before tagging

1. Bump `version` in `crates/ldsa-core/Cargo.toml` and
   `crates/ldsa-cli/Cargo.toml`, and the matching `ldsa-core` requirement.
2. Update every status string in the same commit: root `README.md`,
   `crates/ldsa-core/README.md`, `spec/SPEC.md`, and the new
   `docs/RELEASE-NOTES-<version>.md`. CI checks these against the manifest.
3. If the wire changed, rerun `genvec` and commit the regenerated vectors and
   `SHA256SUMS`.
4. Build the previous release tag in a worktree and audit its **default**
   output with the new binary. `tests/vectors` only holds current-wire files;
   a relabelled 4 KiB vector is not a revision-1 64 KiB fixture.
5. Run `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D
   warnings`, `cargo test --release`, `cargo test`, and `cargo doc --no-deps
   --workspace`.
6. `cargo publish --dry-run -p ldsa-core`.

## Both repositories

- The only shared files that are copied are `licenses/ldsa-core/{NOTICE,
  LICENSE-MIT, LICENSE-APACHE}`. They must stay byte-identical to the core
  repository; `ldsa-fast` CI diffs them against a core checkout.
- `TRADEMARK.md` in `ldsa-fast` is a pointer to the canonical core file. Do not
  copy the text; edit the core file only.
- `ldsa-fast/licenses/ldsa-core/README.md` deliberately has no version number,
  so a bump cannot leave the vendored copy stale.
- The canonical reference benchmark lives in `ldsa/docs/BENCHMARKS.md`;
  `ldsa-fast/docs/BENCHMARKS.md` points to it. Do not duplicate results in the
  accelerated repository.

## Publish

Pushing an annotated `v*` tag also runs `.github/workflows/release.yml`, which
builds Linux x86_64 gnu/musl, Linux ARM64, macOS arm64/x86_64 and Windows
x86_64 tarballs, attests provenance and creates the GitHub release with
`SHA256SUMS`. Publish the crates first so the tag's CI resolves the published
core.

1. `cargo publish -p ldsa-core`, wait for the crates.io index entry.
2. `cargo publish -p ldsa-cli`.
3. Bump and publish `ldsa-fast`.
4. Build the release tarballs (Linux gnu/musl, macOS when available), extract
   each one and run `ldsa info` + `ldsa audit` on a vector before uploading.
5. `gh release create` with the tarballs and `SHA256SUMS`. Do not leave a
   release page with source archives only: users will pair an old binary with a
   new core.
