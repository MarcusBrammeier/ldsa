# Fuzzing

Four `cargo-fuzz` targets, one per byte parser:

| target | entry points |
|---|---|
| `container` | `format::decode`, `decode_frames`, `decode_header`, `read_extension`, `FrameLayout::from_slice` |
| `dsf` | `dsf::parse_dsf`, `parse_dsf_with_meta` |
| `dff` | `dff::parse_dff` |
| `ldsam` | `ldsam::Ldsam::parse` |

The committed seeds in `corpus/<target>/` are the conformance vectors, so each
run starts from a valid file in that format.

```sh
cargo install cargo-fuzz
cargo +nightly fuzz run container -- -runs=100000
cargo +nightly fuzz run dsf       -- -runs=100000
cargo +nightly fuzz run dff       -- -runs=100000
cargo +nightly fuzz run ldsam     -- -runs=100000
```

Expected result: every target terminates with `Done ... runs` and no crash. A
crash is a parser bug; `cargo fuzz tmin <target> <artifact>` reduces it to a
minimal reproducer, which belongs in `tests/` once fixed.
