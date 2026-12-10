# LDSA name and marks

The licences that apply to the LDSA project (MIT, Apache-2.0, CC BY 4.0, CC0, GPL-3.0-only)
grant copyright and, where applicable, patent rights. **They do not grant
trademark rights.** This file says what you may do with the name without asking.

## What you may do without permission

- **Say what your software does.** "Reads and writes LDSA files", "LDSA decoder
  for X", "`.ldsa` support" are all fine, in prose, documentation, store
  listings and comparison tables.
- **Use the name in the format itself.** The magic `LDSA`, the extension
  `.ldsa`, the media type if one is registered, and the identifier in
  `sample_rate`-style metadata are facts about the file, not branding.
- **Fork and redistribute.** You may ship a modified decoder under the licences
  above. Keep the name out of the *product* name (see below).

## What needs permission

- **Naming a product or company after the format.** "LDSA Player", "LDSA Pro
  Studio", "LDSA Audio Ltd." imply endorsement that has not been given. Use a
  neutral product name and describe compatibility in prose.
- **Claiming conformance you have not measured.** A "100% LDSA compatible" or
  "LDSA certified" claim requires passing every vector in `tests/vectors` plus
  the hostile-variant rejections in `spec/SPEC.md`. If you claim it, publish the
  result. A claim that a file "sounds better" is not a conformance claim and is
  not covered here.
- **Logos and wordmarks used as a badge.** Text in running prose is fine; a logo
  on a box or a store icon is not.

## Forks

A fork of this repository may keep the code and must keep the licence files and
the `NOTICE`. It should not present itself as the reference implementation. If
you change the wire, it is not LDSA any more: rename the format, the magic and
the extension.

## Status

This is a statement of intent. The name is asserted as a project identifier so
that "LDSA" keeps meaning one wire format rather than becoming a generic label
for 1-bit containers.
