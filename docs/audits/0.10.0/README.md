# Archived issue pack for the 0.9.0 audit findings

Eight reports covering every critical and high finding from the independent
audit of 0.9.0, consolidated from the eighteen drafts that audit produced. They
are kept here as an archival record rather than filed as GitHub issues. The
findings were fixed in `6490a75` and released in 0.10.0; the residual read
regression and spec errata are fixed in 0.10.1.

Consolidated rather than one issue per draft because several drafts were two
halves of one defect: CRIT-01 and CRIT-02 both describe the FIR framing
inconsistency, and no reader can fix one without the other, so they are one
report here. The `ldsa-fast` companions became tests against the same fix rather
than parallel issues, which also matches `CONTRIBUTING.md` (that repository takes
bug reports, not external PRs).

| file | severity | original drafts |
|---|---|---|
| `01-fir-framing.md` | critical | CRIT-01, CRIT-02, fast #15 |
| `02-reencode-mode-flags.md` | critical | CRIT-03 |
| `03-dff-padding-hash.md` | critical | HIGH-02 |
| `04-audit-verification-gaps.md` | high | HIGH-03 |
| `05-bounds-and-durability.md` | high | HIGH-08, HIGH-09, HIGH-10, fast #17, #18 |
| `06-extension-block-parsers.md` | high | HIGH-07 |
| `07-wire-revision-2-and-spec-errata.md` | high | CRIT-04, HIGH-05, HIGH-06 |
| `08-codec-correctness.md` | medium | HIGH-01, HIGH-04 |

Two drafts are deliberately not repeated:

- **HIGH-06's reserved-byte claim** is partly wrong: bytes 60..63 *were*
  validated to zero. The real defect was that they sat outside the CRC, which is
  covered in `07`.
- **HIGH-09's unbounded reorder map** is not a defect. `pending` is bounded by
  O(threads) given the two bounded channels: frame `next` is always at most ~3t
  reads away, because the only way a worker blocks is a full `done_rx`, and each
  read frees a slot. The reasoning is recorded in `pipeline()` so it is not
  re-filed. The two genuinely unbounded paths from that draft are fixed in `05`.
