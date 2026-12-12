# LDSA 0.18.0 — release notes

**Decode and audit release.** Wire revision 2, the encoder and every archive
byte are unchanged; only the reader got faster and one DSF-writing bug was
fixed. Files written by 0.18.0 are byte-identical to 0.17.0, and 0.17.0
archives decode byte-identically.

## What changed

- **Four-chain multichannel decode.** Four adjacent tag-2 channels decode in
  one `fir::unpack_quad_into` call: 4-channel frames run whole, 8-channel as
  two quads, and 6-channel as 4+2 (the last pair keeps the two-chain path).
  Mono, odd counts and tag-0/1 fallbacks keep the existing decoder.
- **`audit` hashes canonical order directly.** The decoder emits MSB-first
  bytes in one mode (`decode_frame_body_canonical`,
  `decode_frame_image_into_canonical`, `decode_frame_image_pair_into_canonical`,
  `FrameReader::set_canonical`), and `AudioHasher::new_canonical` hashes them
  without the per-byte `reverse_bits` pass that used to undo DSF order. One
  full byte pass per frame removed from both CLIs.
- **DSF writer fix (also affects `ldsa unpack`).** A DFF-sourced archive
  decodes to MSB-first bytes. `DsfWriter` used to copy them verbatim and write
  `bitsPerSample = 8`, so `unpack x.ldsa out.dsf` produced bit-reversed audio
  in a non-standard header. It now reverses into LSB-first DSF order, masks a
  partial tail from the low end, and always writes `bitsPerSample = 1`.
- **Not in this release:** SHA-NI and ARMv8 SHA2 acceleration. Hardware SHA is
  a commercial-tier feature; the open release ships the software path.

## Measured on the reference host

Intel Core i5-9500 (6c/6t, no SHA-NI), 10 GiB RAM, Linux 7.0.14, warm page
cache, 64 KiB frames. 0.17.0 binaries vs 0.18.0, alternating runs; medians of
three for the 6-thread rows. 6-channel figures use a 559,742,976-byte 5.1 DSD64
payload; stereo audit uses a 96 MB DSD64 archive.

| Operation | 0.17.0 | 0.18.0 | delta |
|---|---:|---:|---:|
| Unpack 6ch, 1 thread | 25.963 s · 21.6 MB/s | 23.135 s · **24.2 MB/s** | +12.2% |
| Unpack 6ch, 6 threads | 4.902 s · 114.2 MB/s | 4.285 s · **130.6 MB/s** | +14.4% |
| Audit 6ch, 6 threads | 5.311 s · 105.4 MB/s | 4.625 s · **121.0 MB/s** | +14.8% |
| Audit stereo, 1 thread | 4.115 s · 23.3 MB/s | 3.652 s · **26.3 MB/s** | +12.7% |
| Audit stereo, 6 threads | 0.878 s · 109.4 MB/s | 0.776 s · **123.6 MB/s** | +13.1% |
| Audit stereo, core scalar | 5.196 s | 5.020 s | +3.4% |

Decoded output is byte-identical at 1 and 6 threads, and 0.18.0 encodes the
same archive bytes as 0.17.0.

## 10-file public corpus (2.214 GB, DSD64–DSD256)

0.17.0 binary; 0.18.0 encoding is byte-identical and its decode/audit is the
same or faster. Both tools, same host, 6 threads.

| Operation | ldsa-fast | WavPack 5.8.1 `-h` | ratio |
|---|---:|---:|---:|
| Encode | 94.45 MB/s | 45.70 MB/s | 2.07× |
| Unpack | 125.88 MB/s | 49.11 MB/s | 2.56× |
| Audit | 109.23 MB/s | 48.83 MB/s | 2.24× |
| Verify | 51.40 MB/s (10/10) | 22.58 MB/s (4/10) | 2.28× |

Density: **2.1176×** vs WavPack **2.0959×**, i.e. 1.03% smaller output.
`wavpack -v` aborts on 6 of the 10 non-zero-padded DSF files; LDSA verifies all
10.

## 179-file library (56.358 GB, 179/179 exit 0)

One row per valid library file that WavPack also encodes. Same host and 6
threads; WavPack rows from the matched reference sweep.

| Operation | ldsa-fast | WavPack `-h` | ratio |
|---|---:|---:|---:|
| Encode, 1 thread | 19.94 MB/s | 13.31 MB/s | 1.50× |
| Encode, 6 threads | 95.03 MB/s | 40.69 MB/s | 2.34× |
| Unpack, 6 threads | 121.61 MB/s | 48.51 MB/s | 2.51× |
| Audit, 6 threads | 108.54 MB/s | 46.69 MB/s | 2.32× |
| Verify, 6 threads | 50.43 MB/s (179/179) | 21.45 MB/s (175/179) | 2.35× |

Density: **1.8887×** vs WavPack **1.8219×**, i.e. 3.7% smaller output over the
whole library. Four WavPack verifies abort on non-zero-padded DSF files.
