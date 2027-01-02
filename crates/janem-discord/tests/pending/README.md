# pending tests

these are tests for invariants nothing asserts yet, written down rather than written. none of
them is a cargo target: cargo builds the `.rs` files directly inside `tests/`, not the ones in
a subdirectory, so nothing here compiles, runs, or can break the 04:00 gate. that is on
purpose, and it is why they are here rather than in `tests/` proper.

each file says at the top what it needs before it can move up one directory, and what it is
for. the day that thing lands, the file moves up, is compiled, and either passes or is wrong
in a way worth knowing.

## where each one is blocked, read at e050629

- `each_keeps_the_rest.rs` - moved. Its three tests are in the `#[cfg(test)]` module at the bottom
  of `model.rs`, where `each` is in scope, and they run in the plain gate.
- `has_image.rs` - moved. It is `tests/has_image.rs` now and both tests pass. One of them was
  wrong as drafted: it expected `has:image has:file` to reject a picture, and a picture is a file.
  It asserts the pair that really differs now, a file that is not a picture.
- `sequencer_count.rs` - blocked twice. `voice::packet` is not reachable from outside the crate,
  and the voice tree is behind `audio` and `video`, so it would not run in the plain gate even if
  it were exported. It belongs as a unit test beside `Sequencer` in `voice/packet.rs`, where it
  costs no public surface and runs whenever the voice tree is compiled.

None of the three is a hole in the gate. The gate cannot see them today, and moving any of them is
a change that needs a build rather than a doc edit, which is why they are still here.

