# Re-encoding a decoded container emits FIR bodies under a RAW superblock

**Labels:** `bug` `critical` `writer`
**Status:** fixed in `6490a75`, released in 0.10.0
**Affects:** 0.9.0
**Supersedes drafts:** CRIT-03

## What

The superblock written for a new file is built from zero — the comment in
`encode_core_mode` says so explicitly, and it is right. But the *frame builder*
was handed `ldsf.sb.clone()` with `flags |= if fir { FLAG_FIR } else { 0 }`.

`|=` cannot clear a bit. Re-encoding a container that was decoded from a FIR file
as RAW or k=8 therefore kept `FLAG_FIR` on the frame builder, which dispatches on
that flag, and emitted tagged FIR bodies while the file's own superblock said
"uncompressed, no FIR".

## Impact

The output does not decode. Any tool that decodes and re-encodes — a retagger, a
frame-size change, a RAW conversion — produced an unusable file.

## Reproduction

```rust
let dec = format::decode(&std::fs::read("tests/vectors/fir.ldsa")?)?;
let raw = format::encode(&dec);                  // RAW
format::decode(&raw)                             // Err
// "frames end at 32960, but the footer/extension starts at 24494"
let k8 = format::encode_with(&dec, true);
format::decode(&k8)                              // Err "blob runs past the body"
```

## Fix

The frame builder is given the flags computed for *this* file:

```rust
let mut sb_for_frames = ldsf.sb.clone();
sb_for_frames.flags = flags;
```

Test: `re_encode_across_every_mode_round_trips` covers FIR to RAW, FIR to k=8
and FIR to FIR.
