# Contributing to LDSA

The most useful thing you can send is a **spec bug**: a file that decodes
differently on two conformant readers, a field the text leaves ambiguous, or a
wire invariant the vectors do not pin. Those are worth more than code.

## Issues and spec feedback

Open an issue for anything. For a decode disagreement, include:

- the file (or a minimal reproducer) and its shape — rate, channels, frame
  size, tag size, bit order;
- the decoder you compared against and the exact bytes that differ;
- `ldsa audit` output if the file is one of ours.

Please do not attach copyrighted music. A synthesized fixture is enough — the
`genvec` binary in `crates/ldsa-cli` generates the conformance-style sources:
`cargo run -p ldsa-cli --features genvec --bin genvec`.

## Code contributions

`ldsa-core` and `ldsa-cli` are MIT OR Apache-2.0 and take normal contributions:
by opening a pull request you license your change under the same terms as the
crate you are touching, and you confirm you have the right to do so. There is no
CLA and no copyright assignment.

The accelerated encoder is a separate repository (`ldsa-fast`) under
GPL-3.0-only plus a commercial licence. It does not accept external code, because
a contributed patch would make commercial relicensing impossible. Bug reports
against it are welcome in its own tracker.

## Ground rules

This project follows the [Code of Conduct](CODE_OF_CONDUCT.md).

- **Byte-identity is a contract.** A change that alters the default output of
  `ldsa pack` is a wire change: it bumps the revision and needs vectors.
- **One framing implementation.** `ldsa_core::frame::FrameReader` is the only
  header/blob walk. Do not add a second one in a tool or a player.
- **Test both edges.** The extension-block bugs that reached production were
  all "valid at one end of the range, silently wrong at the other."
- Formatting opinions are fine in a PR, but they will never block a wire fix.
