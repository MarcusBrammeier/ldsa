# Conformance vectors

`base.dsf` is 2 ch, 2,822,400 Hz, 4 frames of 4096 bytes, bit_order 0.
`base.dff` is the same payload in DSDIFF form (byte-interleaved, MSB-first).
`base.ldsam` is the LDSAM golden vector: its target hash is the canonical
hash of `base.dsf`.
`base-tagged.dsf`, `archive-k16-tagged.ldsa` and `fir-tagged.ldsa` are the same
payloads with a trailing ID3 tag, for tag-preservation tests. `dff.ldsa` is the
DSDIFF input encoded through the same path.
`pattern.dsf` and `pattern.ldsa` are a separate 2-channel, 4096-byte-per-channel
xorshift source and its raw LDSA container. They are deliberately not
byte- or bit-palindromic, so a byte-reversal bug cannot hide in a two-value
fixture. `pattern.ldsa` decodes to `pattern.dsf`, not to `base.dsf`.
Every other `.ldsa` here decodes to the same 1-bit master as `base.dsf`. The
tagged variants additionally carry the ID3 tag. `dff.ldsa` unpacks as an
MSB-first DSF: its bit-order header byte differs from the LSB-first fixture
while the audio bits are identical.
`SHA256SUMS` records every committed file. `CANONICAL-HASHES` records the
canonical master digest for each source and container, so a non-Rust decoder can
check its decoded payload without reproducing `genvec`.
Regenerate from the repo root with
`cargo run --release --manifest-path crates/ldsa-cli/Cargo.toml --features genvec --bin genvec -- tests/vectors`.

`k8-standalone.ldsa` is the adaptive k=8 body with `context_k = 0` and no
`PRIO` chunk (unlike `k8.ldsa`, which pins a PRIO k=8 table). `prio-v2.ldsa`
uses the deflated PRIO chunk. `hash.ldsa` is raw audio plus a `HASH` chunk.
`fir-tag1.ldsa` carries k=8 coded channels under `FLAG_FIR` (FIR channel tag 1).
`layout-5.dsf`/`layout-5.ldsa` are 4-channel audio with a non-zero
`channel_layout` (DSF type 5), which the zero-layout `sixch` fixture cannot pin.

The remaining containers each pair with their own source: `pattern-fir.ldsa` →
`pattern.dsf`, `sixch.ldsa` → `sixch.dsf` (6-channel, layout 0), and
`tailbits.ldsa` → `tailbits.dsf` (non-byte-aligned tail). `fir-64k.ldsa`,
`faststart.ldsa`, `footer.ldsa` and `k8.ldsa` (a `PRIO` k=8 table, not the
standalone k=8 body) all decode to `base.dsf`.

`base.dsf` is a two-value (`0x00` / `0xff`) framing fixture, not a bit-order
stress test; `pattern.dsf` is the non-palindromic companion for that. The
regression suite also exercises `bit_order = 0` with xorshift noise across RAW,
k=8 and FIR. `base.ldsam` is LDSAM version 3, so each chunk's CRC-32C covers
its fourcc, length and payload.

`crates/ldsa-core/tests/fixtures/rev1-fir-64k.ldsa` is a real v0.9.0 one-frame
65,536-byte FIR archive. It lives outside this directory because it is not
current-wire; `revision_one_64k_fir_archives_still_decode` pins it.
