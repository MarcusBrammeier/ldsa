# Security policy

LDSA parses untrusted binary input. Please report any of the following
privately, not in a public issue:

- a panic, out-of-bounds access, or integer overflow reachable from a file;
- a file that makes a reader allocate far more than its size justifies;
- a decoder divergence that silently produces different audio;
- a supply-chain or build problem in a published crate.

Use GitHub's private vulnerability reporting:
<https://github.com/MarcusBrammeier/ldsa/security/advisories/new>

Include the file or a minimal reproducer, the exact command, the crate and
Rust version, and what you expected versus what happened. Do not attach
copyrighted audio; a synthetic file or a byte-level description is enough.

Supported versions: the latest published minor release (currently 0.13.x). Fixes are issued as a patch
release on the current wire revision; the wire is never changed in a patch.
