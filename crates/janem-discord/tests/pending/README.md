# pending tests

these are tests for invariants nothing asserts yet, written down rather than written. none of
them is a cargo target: cargo builds the `.rs` files directly inside `tests/`, not the ones in
a subdirectory, so nothing here compiles, runs, or can break the 04:00 gate. that is on
purpose, and it is why they are here rather than in `tests/` proper.

each file says at the top what it needs before it can move up one directory, and what it is
for. the day that thing lands, the file moves up, is compiled, and either passes or is wrong
in a way worth knowing.
