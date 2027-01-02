# pending tests

these are tests for invariants nothing asserts yet, written down rather than written. none of
them is a cargo target: cargo builds the `.rs` files directly inside `tests/`, not the ones in
a subdirectory, so nothing here compiles, runs, or can break the 04:00 gate. that is on
purpose, and it is why they are here rather than in `tests/` proper.

each file says at the top what it needs before it can move up one directory, and what it is
for. the day that thing lands, the file moves up, is compiled, and either passes or is wrong
in a way worth knowing.

## where each one is blocked, read at e050629

- `each_keeps_the_rest.rs` - nothing blocks it but the crate boundary: `model::each` is
  `pub(crate)`, so this cannot be an integration test as it stands. The cheap move is into the
  `#[cfg(test)]` module at the bottom of `model.rs`, where `each` is already in scope and the
  crate gains no public surface. Three tests, no feature gate, and they would run in the plain
  gate.
- `has_image.rs` - `Query` and `search` are exported, so it can move up as it stands once the json
  in its two fixtures is checked against `model::Message`'s deserializer (the fields it uses are
  `attachments`, `content`, `timestamp` and `author`). What it asserts is the thing `search.rs`'s
  own tests do not: that a word and a filter together both have to hold.
- `sequencer_count.rs` - blocked twice. `voice::packet` is not reachable from outside the crate,
  and the voice tree is behind `audio` and `video`, so it would not run in the plain gate even if
  it were exported. It belongs as a unit test beside `Sequencer` in `voice/packet.rs`, where it
  costs no public surface and runs whenever the voice tree is compiled.

None of the three is a hole in the gate. The gate cannot see them today, and moving any of them is
a change that needs a build rather than a doc edit, which is why they are still here.

