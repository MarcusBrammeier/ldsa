# File-supplied lengths drive unbounded allocations, and one write path is destructive

**Labels:** `security` `high` `dos` `durability`
**Status:** fixed in `6490a75`, released in 0.10.0
**Affects:** 0.9.0 (core and `ldsa-fast`)
**Supersedes drafts:** HIGH-08, HIGH-09, HIGH-10, ldsa-fast #17, #18

## What

Five places trusted a number from the file to size an allocation or a write:

- `parallel::reader` allocated `vec![0u8; end - start]` straight from an index
  entry, before any header was parsed. A crafted index entry asked for 2 GB.
- `read_chunk_file`, `attach_chunk_file_source` and `ldsa-fast`'s
  `verify_stream` called `read_to_end` from `extension_offset`, so a crafted
  pointer on a multi-gigabyte sparse file pulled the whole file into RAM.
- `attach_chunk_file_source` called `set_len(start)` and *then* streamed the new
  block. Any I/O error in between destroyed the existing extension block — and
  with it the `PRIO` table, without which the coded frames cannot be decoded.
- `ldsa pack` and `ldsa convert` opened the destination directly, so a failed
  encode left a truncated archive where a healthy one had been.
- `dff::parse_header` validated chunk sizes against the *declared* form size, not
  the stream. Seeking past EOF succeeds, so a 102-byte file claiming 100 MB of
  audio parsed cleanly. `dsf::tag_range` and `dsf::read_metadata` accepted a
  metadata offset inside the audio payload (`metadata_offset = 1`), which made
  the CLI copy the master in as "artwork".

## Fix

- `format::max_frame_body_len(sb)` bounds every frame buffer; the reader rejects
  an index entry larger than a frame can physically hold.
- Every extension read is bounded before allocating and uses `take(limit)`,
  which also defends against the file growing mid-read.
- `attach_chunk_file_source` materialises the replacement block (capped at
  `EXT_MAX`) before truncating, then `sync_all`s.
- `pack` and `convert` write `OUT.part` and rename on success.
- `dff::parse_header` queries `Seek(End(0))` and refuses a form larger than the
  file. `dsf::tag_range` and `read_metadata` share `audio_end_of` and require the
  pointer to clear the audio payload, matching `parse_dsf_with_meta`.

Verified: a 3 GB sparse file with a well-formed index whose first entry claims
2 GB is rejected instantly with `frame 0 claims 1999999936 bytes; a frame can
hold at most 8259`.
