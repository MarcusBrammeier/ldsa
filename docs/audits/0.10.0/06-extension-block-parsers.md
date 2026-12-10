# Three extension-block parsers disagree on the checks that matter

**Labels:** `bug` `high` `validation`
**Status:** fixed in `6490a75`, released in 0.10.0
**Affects:** 0.9.0 (core and CLI)
**Supersedes drafts:** HIGH-07

## What

`EXTB` had three readers with four different contracts:

| check | `each_chunk` | `parse_extension` | CLI `read_extension_stream` |
|---|---|---|---|
| max chunk count | 4096 | 64 | 64 |
| `EXT_MAX` | missing | enforced | enforced |
| duplicate FOURCC | not checked | checked | checked |
| truncated footer | `Err` | silently `Ok(None)` | `Err` |
| chunk header past end | `Err` | `Err` | reads into the footer |
| trailing bytes | ignored | ignored | ignored, and excluded from the CRC |

Two consequences worth stating separately: `read_extension_stream` checked
`ext_at >= end` instead of `ext_at + 12 > end`, so a 1..11-byte tail made it read
a chunk header out of the `LEND` footer; and it fed only the declared chunks into
the CRC, so trailing garbage could pass one parser and fail another.

## Fix

One function, `format::each_chunk`, with one contract: `EXTB` magic,
`count <= 64`, `area <= EXT_MAX`, CRC-32C over the whole area, no duplicate
FOURCC, no chunk running past the area, and `pos == area.len()` at the end —
trailing bytes are a structural error per the spec. `parse_extension` and the
CLI reader both delegate to it; the CLI reads the block (bounded by `EXT_MAX`)
and hands it to the same walker, so there is no second framing implementation.

Tests: `an_extension_block_rejects_trailing_bytes`,
`an_extension_block_rejects_duplicate_chunks`.
