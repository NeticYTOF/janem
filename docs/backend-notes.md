# backend notes

Things about the backend, the protocol and the store that are worth writing down: what is ignored and
why, what is not fixed and why, and what a test does not cover. The interface has its own two files
(`concord-coverage.md` and `ui-pending-rework.md`); this one is for everything under `crates/janem-discord`
and the parts of `crates/janem` that are not the screen.

Nothing here is a frame matter, and nothing here claims a result nobody saw.

## the three tests that are ignored, and why each stays ignored

- `voice/capture.rs` `a_real_screen_becomes_a_frame_that_encodes` - reads the real screen. What it adds
  over the ordinary tests is only "a screen this machine actually has can be grabbed and encoded", and
  the part that can be tested without a screen already is: `a_frame_has_the_size_it_was_asked_for_and_the_planes_are_the_right_length`,
  `black_lands_where_black_belongs_in_limited_range`, `white_lands_where_white_belongs`,
  `a_short_picture_is_refused_in_words`, `a_screen_with_no_size_is_refused_in_words`,
  `the_encoder_makes_annex_b_bytes_with_a_keyframe_first` and `a_second_frame_encodes_too`.
- `voice/share.rs` `a_real_screen_becomes_packets` - same reason, and the same answer: the packetising is
  covered by `annex_b_splits_into_its_units_and_drops_the_start_codes`,
  `a_stream_with_no_start_code_is_one_unit`, `an_empty_stream_has_no_units` and
  `a_frame_goes_out_as_packets_that_open_back_to_its_units`, which send over a real loopback socket with a
  made-up frame. What is left for the hand-run test is a screen, not a behaviour.
- `qr_login.rs` `the_real_gateway_gives_a_code` - talks to discord's gateway for real. It cannot be split,
  because the thing it checks is the conversation with the gateway itself; the parts around it (the code's
  shape, the wait, the expiry) are ordinary tests.

so there is nothing to un-ignore here, and a hand-run test that only repeats what a machine-free test
already proves would be the one to delete, not the one to fix.

## a 5xx from discord reads as a protocol error, and that is written down rather than changed

`Error::class` maps an `Http` failure by status: 401 auth, 403 permission, 429 rate limit, everything else
`Protocol`. A 500 or a 502 is discord's own failure, and `Protocol` is documented as "the payload was not
what the schema says", which is not what a 502 means. The honest shape is a class of its own for the
server's failure, but the classes are what the interface switches on, so adding one is an interface change
and is not this file's to make. `a_body_that_is_not_json_is_still_an_error_with_a_sentence` holds the
current mapping so it cannot move by accident, and says so in its comment.
