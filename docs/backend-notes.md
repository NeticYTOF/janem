# backend notes

Things about the backend, the protocol and the store that are worth writing down: what is ignored and
why, what is not fixed and why, and what a test does not cover. The interface has its own two files
(`concord-coverage.md` and `ui-pending-rework.md`); this one is for everything under `crates/janem-discord`
and the parts of `crates/janem` that are not the screen.

Nothing here is a frame matter, and nothing here claims a result nobody saw.

a test count in this file is the number of `#[test]` and `#[tokio::test]` attributes in the file named. an earlier
version of this file carried other numbers, counted from something else, and they were wrong: where the two
disagree, the count here is the one to trust.

every test name in this file was checked against the tree on 31 December, by pulling each backticked name out of it
and looking for it in `crates/*/src`: 293 of them, every one a real test, none invented, and every module path the
file names exists. the check is mechanical and can be run again the same way, and it wants running again after any
stretch that adds a test, since the number moves.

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


## the core rows of `parity.md`, and the test behind each

read on 31 Dec against the code, one row at a time. a row is listed with the tests that hold it; where
nothing turned up by name, it says so rather than leaving the row looking proven.

- gateway connection, identify, heartbeat with ack tracking: `hello_parses_its_interval`,
  `identify_asks_for_the_intents_we_need`, `a_connection_that_held_starts_the_waiting_over`.
- resume instead of reconnect, sequence and session id: `resume_carries_the_sequence`,
  `coming_back_asks_for_the_same_version`, `a_dispatch_frame_keeps_name_sequence_and_body`.
- close code table and backoff: `fatal_and_resumable_close_codes_are_separated`, `backoff_grows_then_caps`.
  zombie socket detection: read on 31 Dec, and no test holds it. the decision is one `if` in the
  connection loop (`gateway.rs`, the heartbeat arm of the select): a heartbeat still unacknowledged when
  the next tick comes means the socket is dead, and the connection is reconnected, resumable if the
  session says it can be. it cannot be reached without the loop, and the loop needs a socket, so the
  clause is written down as code that is there rather than as behaviour a test proves. the flag is
  `awaiting_ack`, set when a heartbeat goes out and cleared only by an ack, so the tick that finds it still set is
  the tick that gives up on the socket. if it ever needs a test, the decision wants lifting out of the loop into a
  function of its own first.
- rest client with per route buckets, global limit, 429 parking: `a_known_bucket_runs_out_and_then_waits`,
  `a_global_limit_parks_every_route`, `buckets_are_separate_per_major_parameter`,
  `everybody_who_waited_does_not_go_at_once`, `refund_gives_a_slot_back`,
  `an_edit_or_a_delete_is_not_throttled_by_a_read`, `sending_a_message_is_not_throttled_by_reading_the_channel`.
- typed error classes, no string matching: `classes_map_from_status`, `retry_after_is_read_from_the_body`,
  `a_refused_body_keeps_discords_message_and_code`, `a_body_that_is_not_json_is_still_an_error_with_a_sentence`.
- cache folded from gateway events, ring buffer per channel: `state.rs` holds 63 tests and the row is
  backed on both halves. the folding: `a_new_message_lands_in_the_channel`,
  `a_thread_that_arrives_is_a_channel_with_a_parent`, `a_channel_that_is_deleted_takes_its_threads_with_it`,
  `voice_states_are_kept_channel_by_channel_and_let_go_when_people_leave`,
  `the_cache_separates_friends_from_requests_and_blocks`, `what_is_read_of_a_server_is_not_what_is_read_of_its_first_channel`,
  and the rest of the `apply_*` family. the buffer: `the_ring_buffer_drops_the_oldest` and
  `a_channel_nobody_reads_is_kept_short_and_one_being_read_is_not`.
- local store, append only history per channel: `messages_round_trip_in_order`,
  `a_page_seen_again_is_not_written_again_and_an_older_one_finds_its_place`,
  `what_was_edited_or_deleted_is_read_back_that_way`, `a_file_that_has_grown_too_long_is_cut_back_to_its_newest_end`,
  `a_line_that_was_cut_short_takes_nothing_with_it`, `appending_the_same_message_twice_writes_one_line`,
  `recent_keeps_the_newest_and_drops_the_oldest`, `files_fetched_longest_ago_go_when_there_are_too_many`,
  `an_unknown_channel_is_empty_not_an_error`.
- local message search with `from:`: `from_narrows_to_one_author`, `a_plain_query_matches_the_body_case_insensitively`,
  `duplicates_from_cache_and_store_collapse`, `results_are_newest_first_and_limited`, `after_and_before_narrow_by_day`,
  `has_link_looks_for_a_url`, `has_file_needs_an_attachment`, `an_unknown_filter_is_searched_as_words`.
- config file with defaults for everything: `defaults_are_valid`, `a_partial_file_keeps_the_defaults`,
  `a_patch_replaces_a_key_and_keeps_the_comments`, `a_patch_adds_a_key_the_section_did_not_have`,
  `a_patch_makes_the_section_when_it_is_missing`, `a_value_with_quotes_and_slashes_survives_the_round_trip`,
  `a_patch_writes_a_file_and_reads_back_as_a_config`.

the theme and icon rows of that section are `crates/janem-tui`, so they are the interface's and not this
file's.


## the login rows of `parity.md`, and the tests behind them

read on 31 Dec the same way, counted per file: `auth.rs` 9 tests, `sign_in.rs` 19, `password_login.rs` 9, and
`qr_login.rs` 7, six plain and one async, so the section is backed rather than merely written:

- the session in the platform's secure store: `the_secure_store_round_trips_a_dummy_value`,
  `a_signed_in_page_returns_a_token`, `a_signed_out_page_returns_nothing`, `a_short_or_partial_value_is_not_a_session`.
- multiple accounts: `the_account_list_keeps_one_row_per_account`, `a_broken_account_list_reads_as_empty`,
  `an_account_gets_its_own_entry_and_the_first_keeps_the_plain_one`, `the_only_account_is_the_one_that_is_loaded`,
  `with_two_accounts_or_none_nothing_is_guessed`.
- signing in with a token: `a_pasted_token_is_checked_and_then_kept`, `a_token_that_is_not_one_is_never_sent`,
  `a_token_discord_turned_down_stays_on_its_screen_with_the_reason`.
- email and password: `a_right_password_is_a_session`, `a_wrong_password_asks_for_the_password_again_and_keeps_the_name`,
  `half_a_password_form_is_never_sent`, `a_password_leaves_with_the_attempt_and_is_not_kept`,
  `a_login_says_what_the_client_is`, `a_request_carries_the_fingerprint_when_there_is_one`,
  `a_phone_number_is_sent_without_its_gaps`.
- the second step, both ways: `a_code_from_the_app_ends_in_a_session`, `a_texted_code_is_asked_for_before_it_is_typed`,
  `a_wrong_code_comes_back_to_the_same_step_for_both_methods`, `an_account_that_needs_seeing_to_says_what_and_where`.
- the qr way in: `a_scanned_code_ends_in_a_session`, `a_code_that_ran_out_is_taken_down_until_the_next_one_comes`,
  `a_phone_that_says_no_is_said_over_the_ways_in`.
- and the two that matter most for what a login must never do: `nothing_typed_is_in_a_debug_line`,
  `every_refusal_is_in_words_and_carries_nothing_out_of_the_body`, `a_secret_grows_without_losing_a_letter`.

the pile's own "not verified against a live account" stays true and stays written: every one of these is a
unit test over the request and the body it builds, not a sign-in to discord. the one test that would need
discord is the ignored `the_real_gateway_gives_a_code`.


## the voice and screen share rows of `parity.md`

read on 31 Dec. this part of the backend is the best covered of any, counted the same way: voice.rs 32, 28 plain
and four async, dave.rs 13, receive.rs 9, stream.rs 9, watch.rs 9, share.rs 7, capture.rs 8. the rows, with what
holds
them:

- voice channels, join and leave: `the_ticket_needs_all_three_parts_before_the_socket_opens`,
  `the_server_update_is_read_for_its_endpoint_and_token`, `the_state_update_is_read_for_its_session`,
  `a_hello_gives_the_heartbeat_interval`, `a_join_the_gateway_never_answers_is_given_up_on`,
  `a_join_that_hangs_gives_up_instead_of_handshaking_for_ever`, `a_voice_state_names_the_person_and_the_channel`,
  `a_voice_state_with_no_channel_is_somebody_leaving`, `the_ip_question_is_seventy_four_bytes_with_our_ssrc_in_it`,
  `the_answer_is_read_back_as_an_address_and_a_port`.
- encrypted calls (dave): `a_session_starts_and_is_not_ready_until_the_exchange_finishes`,
  `the_exchange_is_read_off_the_wire_as_bytes`, `what_is_sent_back_is_the_step_and_then_its_bytes`,
  `a_frame_about_something_else_is_not_an_encryption_step`, `an_unknown_proposal_operation_is_refused_by_number`,
  `the_client_list_names_everyone_in_the_call`.
- volume and mute per person: `a_muted_person_is_silence`, `the_gain_scales_and_never_wraps_around`,
  `the_volume_keys_stop_at_the_ends`, `someone_leaving_takes_their_stream_and_their_volume_with_them`.
- who is talking: `the_server_speaking_frame_names_who_is_on_a_stream`, `the_stream_to_person_map_follows_the_server`,
  `the_server_speaking_message_is_where_the_stream_to_person_map_comes_from`.
- the sound itself: `a_late_packet_still_plays_in_order`,
  `a_packet_that_never_arrives_is_concealed_instead_of_holding_everything_up`,
  `a_duplicate_packet_is_dropped_rather_than_played_twice`, `a_stream_that_falls_far_behind_jumps_to_what_arrived`,
  `a_packet_of_noise_is_refused_rather_than_played`, `two_people_talking_at_once_are_heard_at_once`,
  `a_frame_we_encoded_comes_back_as_sound`.
- broadcast a screen share: `a_share_is_not_ready_until_both_answers_are_in`, `the_two_answers_fill_the_ticket`,
  `the_share_socket_speaks_the_newest_version_and_has_keys_of_its_own`, `the_picture_gets_the_ssrc_above_the_audio_one`,
  `the_protocol_selection_offers_opus_and_h264`, plus share.rs's `a_frame_goes_out_as_packets_that_open_back_to_its_units`
  and `annex_b_splits_into_its_units_and_drops_the_start_codes`.
- watch somebody's screen share: `a_picture_comes_out_of_the_decoder_at_its_own_size`,
  `a_big_unit_comes_back_whole_from_its_fragments`, `a_fragment_without_its_start_is_dropped`,
  `an_audio_packet_is_not_read_as_video`, `a_packet_too_short_to_hold_a_header_is_refused`,
  `the_playout_delay_extension_is_skipped`, `what_a_decoder_needs_first_stays_in_front_of_the_picture`.

the two rows I first left unproven are proven too, once the files were opened: picking a microphone and a
speaker is held by `voice/audio.rs` (`a_device_with_one_side_or_many_sounds_like_the_call`,
`a_whole_block_is_one_block`, `a_small_chunk_waits_for_the_rest`,
`a_big_chunk_becomes_several_blocks_and_keeps_the_rest`, `clearing_throws_away_the_partial_block`,
`opus_turns_a_block_of_silence_into_a_small_frame`, `opus_turns_a_tone_into_a_frame_too`), and video calls
by `voice/camera.rs` and `voice/video.rs` (`a_small_picture_keeps_its_own_size`,
`a_big_picture_is_shrunk_to_the_width_we_send_and_keeps_its_shape`,
`a_bright_picture_comes_out_bright_and_a_dark_one_dark`, `a_short_picture_and_an_empty_one_are_refused_in_words`,
`the_video_header_carries_the_marker_bit_on_the_last_packet`, `a_small_frame_goes_as_one_packet`,
`a_big_frame_is_split_into_fu_a_fragments_that_say_start_and_end`, `an_empty_frame_makes_no_packets`). they
are under `voice/` rather than `src/`, which is why the first pass did not find them, and that is worth
knowing about this file: a name that does not turn up may only be in a subdirectory.

and one thing the voice rows do not say about themselves: `voice/pretend.rs` is a voice server for the
tests, which says what discord's says in the same order and the same bytes, over a loopback socket, with the
encryption group set up on the server's side by openmls. it is the only place a call happens from the first
hello to somebody being heard. five tests, and which of them a build runs depends on its features:

- a build with no encryption is told which feature to turn on, when the server closes with 4017
  (`a_build_that_cannot_encrypt_says_what_to_do_about_it`, and that one needs no encryption at all).
- two people are let into a call and one hears the other, with nothing going out before everybody is ready and
  never in the clear (`two_people_are_let_into_a_call_and_one_hears_the_other`).
- somebody with no microphone stays in the call sending silence, and says whose sound it is first
  (`somebody_without_a_microphone_stays_in_the_call`, needs `audio`).
- somebody with no speaker still sees who is talking and then that they stopped
  (`somebody_without_a_speaker_still_sees_who_is_talking`, needs `audio`).
- a shared screen is opened by the one let in, light on the right and dark on the left, and the server ending
  the share is heard (`a_screen_that_is_shared_is_seen_by_who_is_let_in`, needs `video`).

it is still not discord: the server is loopback and written to agree with the client, which is what makes it the
right test for the handshake and no proof at all that discord agrees with it.

and the three files under `voice/` those rows lean on without naming:

- `voice/packet.rs` - the wire shape of one packet: a twelve-byte header (version two, payload type 120, the
  sequence, the timestamp in samples at 48 kHz, the ssrc), the sealed opus frame with its sixteen-byte tag, and
  the four bytes of the number it was sealed under, which is the first four bytes of the nonce with twenty zeros
  behind them. the header goes out in the clear and is sealed against being changed, because it is the aad. one
  mode is spoken, `aead_xchacha20_poly1305_rtpsize`, and any other is refused by name rather than guessed at.
  opening cuts off what a packet may carry beside the sound: other streams mixed in, an extension, padding. a
  build without the encryption refuses to seal or to open instead of sending anything in the clear. thirteen tests,
  six of which need `dave` and one of which needs its absence:
  `the_header_is_twelve_bytes_with_the_numbers_where_discord_looks_for_them`,
  `a_packet_says_which_stream_it_came_from`, `a_short_packet_is_refused_in_words`,
  `another_mode_is_refused_by_name`, `the_sequencer_walks_forward_a_frame_at_a_time`,
  `a_build_without_the_encryption_sends_nothing_in_the_clear`, `a_packet_is_sealed_the_way_discord_says` (built
  from the cipher alone, the way another client would), `an_extension_and_padding_are_not_part_of_the_sound`,
  `a_sealed_frame_opens_back_to_the_same_sound_and_the_same_numbers`,
  `a_packet_sealed_with_another_key_will_not_open`, `a_changed_byte_breaks_the_packet` (in the header, in the
  sound, and in the number behind it) and `a_key_of_the_wrong_length_is_refused_in_words`. `Sequencer::count`, the number a packet is sealed under, is held by
  `the_seal_number_climbs_and_wraps_rather_than_repeating`.
- `voice/noise.rs` - the room taken out of the microphone: a steep two-stage high pass at 90 Hz, because one
  stage is gentle enough to leave half a bus outside, then a gate that measures each block against the room's own
  level, which it learns from what it hears, falling fast so a quieter room is believed and rising slowly so
  speech never becomes the floor. it stays open for twelve blocks after the last loud one and ramps over five
  milliseconds so it does not click, and off leaves the sound exactly as it came in. five tests:
  `a_room_that_is_only_a_room_is_turned_down`, `a_voice_over_the_room_is_let_through`,
  `the_room_is_learned_rather_than_assumed`, `the_gate_takes_a_few_samples_to_open_so_it_does_not_click`,
  `off_leaves_the_sound_exactly_as_it_came_in` and `the_rumble_under_a_voice_goes_even_while_the_gate_is_open`.
  its own comment is honest about the limit: it does not model noise, so a television talking in the next room
  still gets through.
- `voice/sender.rs` - the loop that makes a call audible one way, on a twenty-millisecond timer rather than a
  stream, because discord wants a packet that often. blocks wait in a queue capped at a second, and when the
  microphone falls behind the oldest goes, because late sound is worse than a gap. a shut microphone, or none at
  all, still sends silence on every tick, after saying that nobody is talking, because discord ends a call that
  sends sound before it has said whose it is. the room is taken out on the tick rather than in the capture
  callback, so the setting can change between blocks. no tests in the file; what it does is held by
  `somebody_without_a_microphone_stays_in_the_call` in `voice/pretend.rs`, which runs it with no microphone and
  checks that silence arrives sealed and that the server was told whose it is.

## what the backend does that `parity.md` never mentions

the pile is a list of features, so the parts that are plumbing have no row of their own. read on 31 Dec:

- `update.rs` - the version check: the version is the workspace's own, and a newer one is the one to say is
  out. held by `the_version_is_the_one_the_workspace_carries` and `a_version_after_this_one_is_the_one_to_say_is_out`.
- `diary.rs` - the log, and the promise that a message's own words never reach it: held by
  `nothing_anybody_wrote_gets_into_a_line`, which is the test that matters most in this file.
- `gifs.rs` - the tenor search and the trending strip: held by eight tests, including
  `the_good_ones_come_through_in_order`, `an_item_with_no_url_is_dropped_rather_than_breaking_the_search`,
  `the_strip_reads_the_categories_out_of_trending`, `a_body_with_no_results_is_an_empty_search_not_a_crash`.
- `chore.rs` - the writes that ask first, and the ones that carry a time: held by
  `a_block_is_a_relationship_of_its_own_kind`, `a_thread_closes_by_itself_and_goes_as_slowly_as_it_was_told_to`,
  `a_mute_says_how_long_and_an_unmute_says_only_that`.
- `playing.rs` - what the account says it is doing, which `parity.md` mentions only as "rich presence from
  other programs, built, off unless `rich_presence = true`, unit tested only": the file has one test.
- `ask.rs` - the questions whose answer is a list to read, and the lines that list is made of: a translation,
  who reacted to a message and the rest of them past the first page, somebody's profile with the note kept on
  them, the recent mentions, the people list, a channel's closed threads, and discord's own search of a server
  or of one dm. it also builds the search line out of what was typed: `from:`, `mentions:`, `in:`, `has:`,
  `pinned:`, `before:` and `after:`, with a date turned into an id by the same epoch arithmetic `ids.rs` uses,
  and a name nobody has coming back as a sentence instead of a query. five tests in the file:
  `a_line_that_goes_to_a_message_names_who_it_names` (a mention becomes the name of whoever it is),
  `whoever_waits_for_an_answer_is_first_among_the_friends` (the order the people list reads in: whoever is
  waiting first, then friends by name, then those it is waiting for, then the ignored and the blocked),
  `a_search_narrows_by_who_and_what_and_looks_for_the_rest`, `a_search_can_be_narrowed_to_a_day` (and a date
  that is not a date stays a word) and `a_hit_is_a_line_that_knows_where_it_was_said`, which also holds a page
  past the furthest one, discord still reading a server, and the line a reaction's people make. `person_rows`
  and `thread_row` have no test of their own: they are lines built out of fields. the answering itself, which
  turns each question into a request and reads the answer back, is held in `client.rs` by
  `whoever_reacted_is_listed_past_the_first_hundred`, `closed_threads_and_mentions_go_on_past_the_first_page`,
  `closed_private_threads_are_listed_with_the_others`, `a_search_takes_the_names_that_are_on_screen` and
  `a_place_that_cannot_be_searched_yet_is_not_one_with_nothing_in_it`.
- `barred.rs` - why nothing can be written in a server over and above its roles: the rules gate, onboarding
  not answered, a timeout, an unverified email or phone, an account too new, a member too new. discord answers
  all of them with the same refusal, so the reason is worked out here, where it can be said before anything is
  typed away, with a sentence each and a time where one runs out. no tests in the file itself. the ladder is
  walked by `what_a_server_wants_first_is_known_before_it_refuses` in `state.rs`: rules held only while the
  server still asks for them, nothing held against an account for what discord did not say, a new member
  waiting ten minutes unless they have a role, a timeout holding whoever has a role too and lifting at the
  second it ends. onboarding is held by `a_server_that_asks_questions_is_owed_until_they_are_answered`. two
  things no test reaches: an account younger than five minutes, because the ladder never goes through
  verification level 2, and the hours and days `left` writes, because it is asserted once, at nine minutes.
- `ids.rs` - nine snowflake newtypes from one macro (guild, channel, message, user, role, emoji, attachment,
  application, webhook), so a channel id cannot be passed where a message id belongs, plus the deserializer
  that takes an id as a string or as a number. held by `round_trips_through_json` and
  `timestamp_matches_a_known_snowflake`. neither hands the deserializer a bare number, so the numeric form the
  module's own comment mentions is not what these two tests prove.

- `config.rs` - one TOML file, every field optional, unknown keys ignored, and a missing file not an error, because
  the defaults are valid. the backend reads the connection and cache settings; the `[ui]` table is parsed and never
  looked into, because a colour is not the backend's business. writes go through `patch`, which is line surgery on
  the file that is there rather than a rewrite, so a hand-edited config keeps its comments, its order and every
  section the patch does not touch, and `toml_string` quotes a value so a status line holding a quote or a
  backslash survives the round trip. `patch_text` is split out from the file work so the surgery is tested without
  one. eleven tests: `a_voice_section_names_the_devices_a_call_should_use`,
  `a_config_without_a_voice_section_uses_the_system_defaults`, `a_patch_replaces_a_key_and_keeps_the_comments`,
  `a_patch_adds_a_key_the_section_did_not_have`, `a_patch_makes_the_section_when_it_is_missing`,
  `a_top_level_key_is_written_above_the_first_section`, `a_value_with_quotes_and_slashes_survives_the_round_trip`,
  `a_patch_writes_a_file_and_reads_back_as_a_config` (which also proves a second patch keeps the first),
  `defaults_are_valid`, `a_partial_file_keeps_the_defaults` and `a_ui_section_is_kept_but_not_interpreted`.
  `cache_path` and `default_path` have no test between them: one makes a directory under the platform's config
  dir, the other asks the platform where that is.
- `ratelimit.rs` - the limiter `rest.rs` asks before every request goes out. counters are per bucket, keyed by
  the bucket id discord sends plus the major parameter, so a channel's bucket and a guild's never share, and the
  route-to-bucket mapping is learned from responses. a slot is reserved before the request leaves, so two tasks
  cannot both take the last one, and a slot wasted on a network error is handed back (`refund`). a bucket whose
  end has passed is refilled once and given a new end a second out, so it is not full again for everybody who
  asks before the first answer is back. a 429 empties its bucket until the time discord named, or, when it says
  global, parks every route until then and keeps the later of two parks; `global_wait` is what the status line
  reads. the clock is a trait so the tests move time by hand. eleven tests: `an_unknown_route_goes_straight_through`,
  `a_known_bucket_runs_out_and_then_waits`, `everybody_who_waited_does_not_go_at_once`,
  `a_global_limit_parks_every_route`, `buckets_are_separate_per_major_parameter`,
  `an_edit_or_a_delete_is_not_throttled_by_a_read`, `sending_a_message_is_not_throttled_by_reading_the_channel`,
  `refund_gives_a_slot_back` and `a_park_made_before_the_bucket_was_known_moves_to_the_bucket_when_it_is`.
  the two paths that had no test now do: the per-bucket 429, which every earlier test
  called only as a global one, is `a_bucket_refusal_parks_that_bucket_and_not_everything`, and the wait coming back
  to zero is `a_global_wait_comes_back_to_zero_when_it_is_over`.
- `search.rs` - searching the messages janem already has, with no network at all: the cache, which is what the
  gateway has sent since the client started, and the store, which is everything it has ever seen, merged by id and
  read newest first with the body matched case-insensitively. the query is parsed by hand: `from:`, `has:image`,
  `has:file`, `has:link`, `after:` and `before:`, and anything else is looked for as words, so a half-typed filter
  never throws the query away. a date counts only when it looks like one, ten characters with a dash at four and
  seven, and a day is compared on the first ten characters of the message's iso timestamp, which is why nothing
  has to be parsed to compare them. ten tests hold it: `a_date_filter_only_counts_when_it_is_a_date`,
  `after_and_before_narrow_by_day`, `has_link_looks_for_a_url`, `has_file_needs_an_attachment`,
  `an_unknown_filter_is_searched_as_words`, `a_plain_query_matches_the_body_case_insensitively`,
  `from_narrows_to_one_author`, `duplicates_from_cache_and_store_collapse` and `results_are_newest_first_and_limited`.
  `has:image` was the one filter no test named, and it has one now: `has_image_wants_a_picture_and_not_only_a_file`.
  and the file's own comment is behind the code: it says discord's
  search endpoint "can come later", and it is already in `ask.rs` and `rest.rs`.
- `login_driver.rs` - what runs a sign-in while the screen keeps being drawn: one attempt at a time, each on a
  single-worker runtime of its own, reporting as it goes and ending in one event. starting another, or stopping,
  drops the one that was running and the line it was talking on, so an answer that comes late has nobody to come
  to. an attempt that breaks comes back as "signing in stopped half way through, try again", and a machine with no
  room to start one is told so on the next read. dropping the driver aborts the attempt and shuts the runtime down
  in the background, so a key being made never holds up quitting. held by
  `an_attempt_reports_as_it_goes_and_then_ends`, `an_attempt_that_breaks_says_so` and
  `a_stopped_attempt_is_never_heard_from_again`. two paths have no test. the no-room-to-start sentence needs a
  machine that cannot start a runtime. `check_token` needs a server: it builds a `Rest` and asks discord whose token
  it is, which is the one way to know a token is anybody's, so the honest test is `client.rs`'s bench - a local
  server answering the route - and not a fake. left unwritten rather than faked on 31 Dec, and named here so the
  next pass knows it is a gap and not an oversight.
- `error.rs` - one error type for the whole backend, with a class the interface switches on instead of matching
  strings: auth, permission, rate limit, network, protocol, internal. an http answer is mapped by its status, with
  discord's own message and code kept beside the sentence rather than folded into it, because the code is what a
  person quotes when they report the thing. a 429 carries the wait and whether it was global, and a body that is
  not json is still an error with a sentence saying there was no message. `message()` is what may go on screen: no
  token, no headers, and a rate limit said in seconds. four tests: `classes_map_from_status`,
  `retry_after_is_read_from_the_body`, `a_refused_body_keeps_discords_message_and_code` and
  `a_body_that_is_not_json_is_still_an_error_with_a_sentence`. the last of those pins a decision rather than a
  fact: a 502 that is not json comes back as `Protocol`, which is recorded as an open question at the top of this
  file and deliberately not changed.
- `lib.rs` - the crate's public surface and its two numbers: `MAX_UPLOAD_BYTES` at 10 MiB and `MESSAGE_LIMIT` at
  2000 characters, with `Limits` for what an account and a server actually allow. nitro takes the message to 4000
  characters and the file to 500 MiB, the cheaper tiers to 50 MiB, a boosted server to 50 or 100 MiB, and any
  `MAX_FILE_SIZE_<n>_MB` feature takes the largest of them. `size_words` says a size the way a person reads it:
  kilobytes under a megabyte, so nothing reads as "0 mb", and one decimal above it, so a file just over a limit
  does not read as a whole megabyte over. no tests in the file: `size_words` is held by
  `a_file_that_weighs_too_much_is_named_with_its_size` in `rest.rs` ("2 kb" and "10.0 mb"), and `Limits` by
  `how_much_a_message_takes_is_up_to_the_account_and_the_server` in `state.rs`.
- `gateway.rs`, 810 lines, 14 tests, eleven plain and three async - one websocket, owned by `run`, which does not
  return until shutdown: connect, hello, identify or resume, read frames, answer heartbeats, dispatch, and on any
  close decide between resuming and identifying fresh, reporting every decision as a `GatewaySignal` so the client
  turns it into a connection state without knowing the protocol. a session is resumable only with both an id and a
  sequence; a close code that is fatal ends in `AuthFailed`, and one that needs a fresh identify clears the session.
  the wait between attempts is 1s, 2s, 4s and so on up to 30s, and a connection that lasted a minute puts the count
  back to one, because discord ends connections now and then and the wait should not grow for as long as janem is
  open. the connection itself is given twenty seconds to come up, so one that is neither made nor refused, as after
  a laptop was asleep, is not waited for until the program is closed. intents are an explicit list, since what is
  not asked for never arrives. nothing is said before the welcome, because discord hangs up on a client that speaks
  first; the last presence is kept so a reconnect carries it; a ping is answered with a pong; a frame that cannot be
  parsed is skipped with a warning rather than ending the connection; and every ack reports its latency. held by
  `hello_parses_its_interval`, `a_dispatch_frame_keeps_name_sequence_and_body`,
  `identify_asks_for_the_intents_we_need`, `a_status_goes_out_as_a_presence_frame`,
  `a_status_with_no_activity_sends_no_activities`, `a_status_the_file_made_up_becomes_online`,
  `coming_back_asks_for_the_same_version`, `resume_carries_the_sequence`,
  `fatal_and_resumable_close_codes_are_separated`, `a_connection_that_held_starts_the_waiting_over`,
  `backoff_grows_then_caps`, `a_session_that_is_over_is_not_begun_again_where_it_was_to_be_picked_up`,
  `the_connection_is_kept_alive_while_nobody_is_reading_what_comes` and
  `nothing_is_said_before_the_welcome_and_the_status_is_right_from_the_start`. three things are not named by any of
  the 14: the zombie-socket clause above, `way_back` putting the query back on a resume url that came without one,
  and the three lookups `look_at`, `find_people` and `who_are`, which are request shapes.
- `model.rs` - the shapes discord sends, thirty-odd of them (user, member, role, emoji, reaction, attachment,
  channel with its forum tags, message, embed, poll, sticker, application command, presence, read state, guild,
  voice state, current user), each keeping the untouched json in `raw` so a field added tomorrow is not lost. the
  header promises every one reads leniently: unknown fields ignored, missing optional fields `None`, a malformed
  required field a protocol error rather than a panic. lists go through `each`, which drops the one thing it cannot
  read and keeps the rest, because a server is worth more than one odd emoji in it. ten tests in two modules:
  `a_sticker_knows_its_line_and_its_picture`, `a_forum_offers_its_tags_and_a_post_carries_theirs` (where an id the
  forum does not offer is dropped rather than shown as a number), `a_channel_with_no_tags_reads_as_activity_order`,
  `a_message_parses_with_unknown_fields_kept_in_raw`, `a_custom_emoji_builds_reaction_text`,
  `role_colour_converts_or_is_absent`, `a_search_answer_flattens_into_hits`,
  `a_profile_carries_the_bio_the_colour_and_the_servers_you_share` and
  `a_profile_with_nothing_but_a_user_still_reads` and `one_thing_in_a_list_that_cannot_be_read_costs_only_that_thing`.
  two things worth knowing before trusting the list. `raw` is dead: every struct declares it, the header above says
  it keeps the original json so a field added tomorrow is not lost, and nothing in either crate ever fills it or
  reads it - searching for `raw: Some(`, `.raw =` and `.raw` across both crates on 31 Dec found only the declarations.
  so the test named for that escape hatch asserts the opposite of its name: it checks that the message reads and that
  the unknown field is ignored. filling `raw` would be a change to every parse in the crate and is written down here
  rather than made. and `each`'s promise, that one unreadable item costs only that item, now has a test.
- `translate.rs` - putting a message into your language by a service named in `[translate]`, LibreTranslate or
  DeepL, and sending nothing anywhere unless a url is configured and somebody asks: with no url the answer is a
  sentence saying what to put in config.toml. DeepL is picked out by its url containing `deepl.com` and gets its own
  auth header with the language uppercased; anything else is asked the LibreTranslate way, with the key in the body.
  both answers are read from `translatedText` or `/translations/0/text`, a refused answer is a network error naming
  the status, and a 200 with no words in it is "gave no words back". one test, `either_service_is_understood`, which
  holds only the reading of the two bodies: neither request shape has one, and neither has the sentence for a config
  with no url. the service is a `OnceLock`, so the first `use_service` wins and a config change later in the run
  never reaches it.
- `client.rs`, 4924 lines, 51 tests, fourteen plain and thirty-seven async - one place that ties the gateway, the
  rest client and the cache together, and the only thing the interface may hold. `Client::spawn` gives back a
  `Handle` and an event receiver at once; commands go in through the handle, every state change comes back as a
  `ClientEvent`, and the cache is readable through `CacheView` for anything that is not a change. `Command` alone
  is about four hundred and fifty lines of variants and `ClientEvent` three hundred and fifty, which is the real
  size of the contract the interface depends on. scope of this reading: the header, the two enums' extents and all
  fifty-one test names, not every test body, so this names what holds what rather than retelling each one.
  - the session and what the cache hears: `a_ready_dispatch_becomes_a_ready_event`,
    `the_second_frame_of_a_big_account_starts_the_session_too`,
    `a_session_that_starts_over_reads_the_open_channel_again`,
    `what_only_the_cache_hears_still_reaches_the_screen`, `a_message_dispatch_carries_the_message`,
    `an_uninteresting_dispatch_produces_no_event`, `a_status_changed_elsewhere_is_the_one_announced_next`,
    `a_status_changed_elsewhere_keeps_the_words_that_go_with_it`,
    `only_the_command_index_dispatch_names_a_server_to_ask_again` and
    `only_a_dm_changing_asks_for_the_dm_list_again`.
  - the history on disk: `the_history_on_disk_hears_of_edits_and_deletions`,
    `the_last_thing_said_is_not_shown_once_it_was_deleted_while_nobody_was_here`,
    `whoever_wrote_the_history_is_asked_about_once`, `a_file_somebody_asks_for_is_saved_however_big_it_is` and
    `a_channel_whose_newest_message_was_deleted_can_be_read`.
  - commands and the applications behind them: `a_command_that_comes_to_nothing_says_which_and_why`,
    `the_commands_of_the_place_being_read_are_not_lost_to_another_server`, `commands_that_did_not_come_are_asked_for_again`,
    `what_an_app_offers_is_asked_for_and_sent_as_what_it_stands_for` and
    `opening_a_server_asks_what_it_asks_people_when_they_join`.
  - saying and reading: `what_is_said_quickly_arrives_in_the_order_it_was_said`,
    `a_channel_that_goes_fast_is_not_marked_read_once_for_every_message`,
    `marking_a_server_read_says_so_channel_by_channel_and_here_as_well`,
    `a_reaction_picked_twice_is_put_on_and_taken_off`, `what_is_turned_on_and_off_again_ends_up_off`,
    `a_vote_is_sent_whole_and_counted_once`, `two_answers_to_a_poll_given_quickly_are_both_kept`,
    `a_forum_lists_what_is_going_on_in_it_and_not_only_what_is_over` and
    `every_page_of_the_pins_is_read_and_then_they_are_seen`.
  - people, answers and the rest: `a_friend_request_is_said_unless_discord_says_not_to`,
    `whoever_reacted_is_listed_past_the_first_hundred`, `closed_threads_and_mentions_go_on_past_the_first_page`,
    `closed_private_threads_are_listed_with_the_others`, `a_search_takes_the_names_that_are_on_screen`,
    `a_place_that_cannot_be_searched_yet_is_not_one_with_nothing_in_it` and
    `a_slow_answer_does_not_hold_up_what_is_being_said`.
  - calls and shares: `everybody_who_is_in_a_call_is_listed_and_not_only_who_comes_after`,
    `the_next_call_is_connected_to_however_the_last_one_ended`,
    `a_microphone_that_was_shut_stays_shut_from_one_call_to_the_next`,
    `a_call_whose_connection_went_is_come_back_to_and_one_that_ended_is_not`,
    `a_missing_device_costs_its_own_half_of_the_call`, `what_a_call_started_ends_with_it`,
    `leaving_a_call_is_said_to_the_server_the_call_is_in`, `a_share_that_cannot_begin_does_not_end_the_call`,
    `watching_a_share_is_asked_for_in_the_call_it_is_in`, `both_answers_are_needed_to_watch_and_only_those_about_it`,
    `a_share_that_discord_ends_is_over_here_too` and `calling_somebody_rings_them_once_the_call_is_there`.
  - and the three about a name on disk, from their own small module: `a_name_cannot_escape_the_directory`,
    `an_empty_or_dotty_name_still_gets_one` and `a_normal_name_is_left_alone`.
  what this does not say: that each `Command` variant has a test of its own, because they do not. the paths above
  are the ones with a test behind them, and a variant with none is only as good as the reading of it.
and the honest boundary of the voice work above: none of it touches a real microphone, speaker, camera or
screen. the three ignored tests are the only ones that do, and they are ignored on purpose (see the top of this
file).


## the client and the store

`rest.rs` and `store.rs` are named nowhere in `parity.md`, which is fair: one is the way every request goes out,
the other is the history kept on disk, and neither is a feature. read on 31 Dec.

- `rest.rs`, 2315 lines, 21 tests. the rate limiter is per route bucket and fed from discord's own headers
  (`absorb_headers`); a wait short enough to sit through is sat through, and a longer one is handed back at once
  (`turn`, ten seconds). a 429 is sent once more after the wait it named, because discord answers 429 without
  running the request, and handed back after that (`worth_another_try`). slow mode, code 20016, is the channel's
  refusal and not the bucket's; a search that is not ready, code 110000, is given its own seconds, capped at
  five. neither of those two has a test. the rest is held by
  `a_refused_request_is_tried_once_more_and_then_handed_back`, `a_message_refused_for_hours_is_handed_back_now`,
  `a_file_told_to_wait_is_sent_after_the_wait`, `an_answer_that_broke_off_is_not_an_empty_one`,
  `a_group_dm_call_has_its_own_bucket` and `route_keys_are_stable_strings`.
- the same file is where a typed command becomes the shape discord reads: a number sent as a number, a yes or no
  taken from the words people type, a choice sent by its value and not its name, a required option named before
  discord is asked at all, a subcommand nested the way discord reads it, and a menu that needs one of its
  subcommands named. held by `a_number_option_is_sent_as_a_number`,
  `a_yes_or_no_option_takes_the_words_people_type`, `a_choice_is_sent_as_its_value_not_its_name`,
  `a_required_option_with_no_word_is_named_before_discord_is_asked`,
  `a_subcommand_is_sent_as_the_nested_option_discord_reads`, `a_menu_needs_one_of_its_subcommands_named` and
  `the_rest_of_the_line_is_said_and_people_go_by_their_ids`.
- and the parts that only matter under load: a file given the time its size needs
  (`a_big_file_is_given_the_time_it_takes`), a file too heavy named with its size before anything is sent
  (`a_file_that_weighs_too_much_is_named_with_its_size`), nothing pulled into memory for a download past
  discord's own 25 MiB, and every query built through one escaper so a search term cannot become two parameters
  (`a_search_term_is_escaped_so_it_cannot_become_two_parameters`, `a_query_keeps_its_words_and_escapes_the_rest`,
  `a_unicode_emoji_is_percent_encoded`, `a_custom_emoji_keeps_its_colon`, `a_page_goes_one_way_and_says_which`).
- what else the client reaches with no test among those 21: relationships and a friend request by name, a profile
  for a user and for a guild, group DMs made, added to and left, a note on a person, a nickname and pronouns per
  server, onboarding questions, a poll vote, stickers, and one plain GET. the rail's folders do have one,
  `the_rail_folders_read_back_and_write_the_shape_discord_expects`. the rest are request shapes, and only a live
  account proves a request shape.
- `store.rs`, 496 lines, 11 tests. one append-only newline-delimited json file per channel under the cache
  directory, no database, and deleting it costs history and nothing else, because the gateway refills the cache.
  a write ends a line that was cut short before appending, so a crash loses at most the last line
  (`a_line_that_was_cut_short_takes_nothing_with_it`); a file past 32 MiB is cut back to its newest 16 MiB
  (`a_file_that_has_grown_too_long_is_cut_back_to_its_newest_end`); a page seen again is not written twice, and
  an older page finds its place by id
  (`a_page_seen_again_is_not_written_again_and_an_older_one_finds_its_place`,
  `appending_the_same_message_twice_writes_one_line`); an edit or a deletion is a line of its own and is read back
  that way (`what_was_edited_or_deleted_is_read_back_that_way`); and `recent` reads more lines than it was asked
  for, because an older page can be written after newer messages, and then decides by id
  (`recent_keeps_the_newest_and_drops_the_oldest`).
- attachments live inside the store, capped at 512 MiB together: past that, the ones fetched longest ago go until
  half is left, and only files with the store's own name shape are touched, because the folder can be wherever
  the config says (`files_fetched_longest_ago_go_when_there_are_too_many`,
  `the_media_directory_is_created_inside_the_store`). an unknown channel reads as empty rather than as an error
  (`an_unknown_channel_is_empty_not_an_error`), and the store can list its channels and be cleared
  (`the_store_lists_its_channels_and_can_be_cleared`).

the boundary is the same one as everywhere above: none of this ran against discord. what these tests hold is the
part that can be proved without a token, and the wrappers that only send a request are not that part.
## the voice figures in this file, checked against the constants

every number this file gives for the jitter buffer, the microphone's gate and the frame
clock was read against the code on 31 december. they agree:

- the tick is 20 ms (`receive.rs:236`), a lone packet waits 80 ms for the one before it
  (`PATIENCE`, `receive.rs:58`), and three packets in a row may be concealed with the
  fourth jumping to what has arrived (`CONCEAL_LIMIT` 3, `receive.rs:61`).
- the gate holds open twelve blocks and ramps over 240 samples (`HOLD`, `noise.rs:29`;
  `RAMP`, `noise.rs:32`). a block is 20 ms on this side, so twelve of them is the quarter
  of a second this file says, which is the code's own arithmetic too. the two high pass
  stages sit at 90 hz (`noise.rs:34`).
- a frame is 960 samples at 48 khz, which is 20 ms (`audio.rs:27`, `audio.rs:24`,
  `packet.rs:30`). the sending loop ticks at 20 ms, holds 50 blocks and clears the
  speaking flag 250 ms after the sound stops (`sender.rs:23`, `sender.rs:27`,
  `sender.rs:30`), so "a quarter of a second" and "one second of sound" are both right.
- the join deadlines are 15 s twice: `JOIN_TIMEOUT` for the gateway to name a voice server
  and `HANDSHAKE_TIMEOUT` for the voice socket to come up (`voice.rs:368`, `voice.rs:362`).

one comment in the code is stale, and it is worth knowing because it describes a shape the
code does not have: `DEPTH` in `receive.rs:55-56` says "how many packets a stream holds
before it starts playing". nothing reads it that way. a stream is made with its next
sequence set to the first packet that makes it, so playback starts at once, which is what
this file says above; `DEPTH` is the number of held packets at which a missing one is
conceded rather than waited for. the comment is not changed here, because the tree was
frozen for code tonight.
## reading gateway.rs and stream.rs for a dead session, 31 december

these were read for one class of bug: a connection that is dead but looks like a bad
network, a reconnect that never offers a way out, and anything that can stall a reader.
nothing was changed. the line numbers are the tree at `64cbf2a`.

### after hello the gateway has no deadline

`PATIENCE` (`gateway.rs:296`) covers the tcp connect and the hello and nothing else. after
that the only thing that notices a dead socket is the heartbeat: `awaiting_ack` is set when
a beat goes out (`gateway.rs:452`) and the next tick turns an unanswered one into a
reconnect (`gateway.rs:441-447`). a socket that is gone but still accepts a write is
therefore caught, at worst two heartbeat intervals late, and discord's interval is about
41 s, so up to 82 s.

what is not caught is a socket where the write itself blocks. every send on the socket is
`write.send(...).await` with no timeout around it: the beat (`gateway.rs:448-451`), what the
interface asked to say (`gateway.rs:464-467`), a pong (`gateway.rs:479-480`), the reply to a
server heartbeat (`gateway.rs:526-530`). a half-open connection whose send buffer has filled
parks the whole loop inside one of those awaits: no tick, no ack check, no
`shutdown.changed()` (`gateway.rs:439`), and the status line goes on saying connected. it is
the dead session the other two clients had, reached a different way. the shape that would
close it is a timeout around each send, or a write half that cannot block the read half.

### a reconnect with no way out, and a counter that hides it

only a close code in `close_code_is_fatal` (`gateway.rs:131`) reaches `Outcome::Fatal`, and
`AuthFailed` is the only thing that ends the gateway task (`gateway.rs:343-345`) and puts
the sign-in screen up (run.rs:847 sets `app.refused`; main.rs:1101-1111 turns that into
`Screen::Login`). so the sign-in path does exist and is wired. what does not reach it is a
token that stops working without one of those codes in it: everything else reconnects.

`tries` (`gateway.rs:290-293`) puts the attempt count back to 1 after any connection that
lasted 60 seconds, and `backoff` (`gateway.rs:282-286`) then waits 2 s. a session that
connects, identifies and dies at 61 s reconnects every ~63 s for as long as janem is open,
at a wait that never grows, with no prompt and no ceiling on the number of tries. and
because the tui starts its reconnect clock when it enters `Reconnecting` (run.rs:834-837)
and every cycle passes through ready, the "reconnecting for Ns" on the status line restarts
from zero each time: the one number that would show a person an hour-long outage resets
every minute.

`ConnectionState::Offline` (`client.rs:38`) is the state built for exactly this, and the
client never makes it. the only constructions in the tree are fixtures and tests
(main.rs:2503, film.rs:74, run.rs:10296). so the two lines written for it, "offline -
nothing new will arrive" (talk.rs:1037) and "offline: {reason}" (status.rs:97), cannot be
reached in a real run. this is the same shape as `raw`: a promise with nothing behind it.

4003 and 4005 are not in the fatal list either. whether discord sends either to a client
that always identifies first is a question this reading did not answer; if it does, it is
the same loop.

### a reader that stalls takes the client with it

the gateway does not make the socket wait for the reader: signals go into an unbounded
`waiting` line (`gateway.rs:311-312`) that a forwarding task drains into the client's
4096-slot channel (`client.rs:1004`). that part is honest, and the comment saying the socket
must not wait is true. what is missing is a limit on the line itself. when the ui stalls,
which the comment names as a draft open in an editor, the client's loop blocks in
`events.send(...).await` (2048 slots, `client.rs:1002`), the 4096 fill, and every dispatch
after that queues in `waiting` with no cap and no drop policy. two consequences: memory
grows with every message in every channel for as long as the stall lasts, and the loop
cannot see `shutdown.changed()` (`client.rs:1174`) while it is parked in a send, so quitting
waits for a reader that is not reading.

### the share handshake has no deadline at all

a voice join is wrapped in one deadline: `connect` (`voice.rs:376-395`) puts the whole
handshake inside `HANDSHAKE_TIMEOUT`, 15 s (`voice.rs:362`), with the udp question keeping
its own 5 s inside it (`voice.rs:455`). `stream::open` (`voice/stream.rs:281-329`) has
neither: the connect has no timeout and the three `wait_for` calls (`stream.rs:287`,
`stream.rs:301`, `stream.rs:329`) wait on frames that may never come, with only the udp step
bounded at 5 s (`stream.rs:314`). a share pointed at a server that accepts the socket and
then says nothing sits in `watch_share` (`client.rs:2181-2187`) for as long as the program
runs, with no failure and nothing on screen. it does not stall the gateway, because the
watch runs as its own task, so this one is a share that never starts rather than a client
that stops.

### the first heartbeat, which the voice side waits for and the gateway does not

`tokio::time::interval`'s first tick is immediate. `control_loop` takes it before the loop
starts, with a comment saying why (`voice.rs:722-724`). `run` does not (`gateway.rs:429`),
so a heartbeat goes out with a null sequence right after identify and before ready, while
the comment three lines down (`gateway.rs:433-435`) says nothing is said before the welcome.
discord accepts a heartbeat before ready, so this is very likely harmless. it is written
down because the two files disagree and a reader would take the comment as true.

### what was read and held

a fatal close returns before any resume is attempted (`gateway.rs:486-487`); a close that
wants a fresh identify clears the session first (`gateway.rs:489-492`,
`close_code_needs_fresh_identify` at `gateway.rs:136`); a refused resume arrives as
`INVALID_SESSION` and clears the session before the next identify (`gateway.rs:538-546`);
an unparseable frame is skipped rather than ending the connection (`gateway.rs:511-514`);
and the voice control loop treats two unanswered beats as lost (`voice.rs:761`), which is
the check the gateway has as a bool and the voice side as a count.
## the rate limiter, read for what it does not hold

read on 31 december after the two tests below were added. nothing changed.

### what is held

a bucket is parked by a 429 that is not global, and only that bucket is
(`a_bucket_refusal_parks_that_bucket_and_not_everything`, `ratelimit.rs:375-390`); a global
park ends and `global_wait` reads zero again (`a_global_wait_comes_back_to_zero_when_it_is_over`,
`ratelimit.rs:392-400`); two routes that discord counts apart stay apart
(`an_edit_or_a_delete_is_not_throttled_by_a_read`, `sending_a_message_is_not_throttled_by_reading_the_channel`);
a slot reserved and wasted comes back (`refund_gives_a_slot_back`); and a bucket that refills
is refilled once rather than for every waiter (`everybody_who_waited_does_not_go_at_once`).

### `global_wait` has no caller outside its own tests

`global_wait` (`ratelimit.rs:210-217`) is documented as "how long everything is parked, for
the status line", and nothing calls it. searching every crate finds it in `ratelimit.rs` and
nowhere else: not in `rest.rs`, not in `client.rs`, not in the tui. so a global park is
invisible to the person waiting through it, and the accessor written to show it is dead code
of the same kind as `ConnectionState::Offline`. one of the two has to give: either the status
line reads it, or the comment stops promising a reader.

### a 429 that lands on a bucket nobody has learned yet

`refused` (`rest.rs:371-383`) parks the bucket before any header from that response has been
read, because `absorb_headers` (`rest.rs:402-422`) is what teaches the limiter a route's
bucket id, and on a route's first 429 there is no id to teach it. `penalise`
(`ratelimit.rs:199-207`) then makes a bucket under the route key itself. when the retry
succeeds and `absorb_headers` finally learns the real bucket id, `observe`
(`ratelimit.rs:160-170`) maps the route to that id and makes a second bucket, and the parked
one is never read again: `reserve` looks up `inner.routes` first (`ratelimit.rs:104`). the
park is silently dropped, on the one path where dropping it is how an account gets limited
harder. whether it happens in practice turns on the order `absorb_headers` and `refused` are
called in for a 429 response, which is the next thing to read in `rest.rs`; the fix shape is
to read the headers of a refused response before parking, or to key the park by route when no
bucket is known and move it when one is.

### what has no test at all

- `absorb_headers` (`rest.rs:402-422`): the four header names, the float `reset-after`, and
  the rule that a response carrying none of bucket, limit or remaining teaches nothing
  (`rest.rs:419`). a misspelled header here costs a bucket that never fills up until the
  account is refused, and nothing would say so.
- `refused` (`rest.rs:371-383`): the slow mode branch that returns without parking anything
  (`rest.rs:376-378`), and the one second default when a 429 body has no `retry_after`
  (`rest.rs:374`; the parsing itself is tested in `error.rs` at
  `retry_after_is_read_from_the_body` and `the_class_of_a_status_and_a_body`, but the
  limiter side is not).
- `turn` handing back a wait too long to sit through (`rest.rs:394-397`): that a ten minute
  park becomes an error rather than a sleep is the difference between a client that says
  "wait 10 minutes" and one that looks hung.
- `observe` with only a `reset-after` and no bucket, limit or remaining: dropped whole by
  `rest.rs:419`, which is either right or a lost bucket, and no test says which was meant.

these four are written down rather than written, because a new test in `rest.rs` has to be
compiled to be worth anything and the only compile tonight is the 04:00 gate.
## two decisions taken on 31 december, and the fix list they belong to

### `raw` comes out

`model.rs:3` says every struct is a strict reading of what discord sends "plus a `raw` escape
hatch". the hatch is not there. nine structs declare it (`model.rs:107`, `:256`, `:277`,
`:307`, `:356`, `:638`, `:711`, `:875`, `:1166`), one place sets it to none (`model.rs:1330`),
and no parse fills it and nothing reads it: searching every crate for a read of the field
finds none. a promise in a header with nothing behind it is worse than no promise, because
the next person reads it and relies on a field that will always be none.

the decision is that it comes out: the nine declarations and the line that constructs it, and
the header sentence with them. the alternative was to fill it for the few types where an
unknown field actually costs a person something, and that is the right change on its own
merits, but it means touching every parse in the crate hours before the only compile of the
night, which is how a window gets spent debugging a change nobody asked for. so: remove now,
and if an escape hatch is wanted later it comes back for the types that earn it, filled and
with a test, rather than declared everywhere and filled nowhere.

the change itself is not made tonight. the tree is frozen for code until the 04:00 gate
proves it compiles, and this is the first item after that gate.

### the fix list, in the order it should be done

1. the half-open write on the gateway (`gateway.rs:448-451`, `:464-467`, `:479-480`,
   `:526-530`). a send with no timeout parks the socket loop inside itself, so the ack check,
   the tick and the shutdown check all stop while the status line says connected. this is the
   one to do first: it is the only finding where the client looks healthy and is not.
2. the reconnect, and `ConnectionState::Offline` with it (`gateway.rs:290-293`, `:282-286`,
   `run.rs:834-837`, `client.rs:38`). a session that dies at 61 s reconnects every ~63 s
   forever, at a wait that never grows, with the reconnect clock restarting every minute so
   nobody sees the outage. `Offline` is unreachable today; it becomes reachable exactly when
   the client can tell a dead session from a flapping network, which is the same change. no
   drawing is involved: the state and the two lines written for it (talk.rs:1037,
   status.rs:97) already exist.
3. the share handshake deadline (`voice/stream.rs:281-329` against `voice.rs:376-395`).
   a share that never starts should say so after 15 s like a voice join does, rather than
   sit in `watch_share` for the life of the program.
4. the rate limiter's unheld edges: a 429 parked on a bucket nobody has learned yet
   (`rest.rs:371-383` against `rest.rs:402-422`), and `global_wait` having no caller
   (`ratelimit.rs:210-217`).
5. the gateway's first heartbeat going out before ready while its own comment says nothing
   does (`gateway.rs:429`, `:433-435` against `voice.rs:722-724`). comment or code, not both.
## the 429 ordering, read on 31 december: the park lands on the right bucket

the question was whether `refused` parks a bucket before `absorb_headers` has taught the
limiter the route's bucket id. it does not. in both request paths the headers are read first
and the refusal second: `rest.rs:326` then `rest.rs:333`, and `rest.rs:948` then
`rest.rs:956`. so by the time `penalise` runs (`rest.rs:379`), `observe` has already mapped
the route to the bucket id the 429 carried (`ratelimit.rs:160-170`), and the park lands on
the real bucket rather than on a route-keyed copy. the bug as written up above is not real
on either path.

what was left of it is now closed. `absorb_headers` teaches nothing unless the response carries
at least one of bucket, limit or remaining (`rest.rs:419`), so a 429 with none of the three -
which is what a proxy's 429 or a non-discord one looks like - leaves the route unlearned and
`penalise` makes the route-keyed bucket (`ratelimit.rs:199-207`). the first successful answer
for that route then learns the real id, and the park used to be orphaned there. **it is
carried now**: `observe` takes the route-keyed bucket off the map when the id it is given is
not the route's own key (`ratelimit.rs:167-171`), and when that park is still running it wins
over the headers just read - `reset_at` the later of the two, `remaining` zero
(`ratelimit.rs:191-196`), because a refusal is newer news than a count. the test is
`a_park_made_before_the_bucket_was_known_moves_to_the_bucket_when_it_is` (`ratelimit.rs:388`).
re-read on 2 january against the code rather than the write-up, and the write-up was a day
behind.

and the same shape as `global_wait`: `Rest::limiter` (`rest.rs:280-283`) is documented "so
the client can report a global wait", and nothing calls it either. both halves of the global
park, the accessor on the limiter and the way out of the rest client, exist and are unused.

## the patch for the half-open write, written out but not applied (1 Jan)

**applied on 1 Jan before the window, so read the tree as the authority:** the deadline, the
helper and all five sends are in at 012b0f4, and the test for a stuck sink at 14565a5. what
follows is the patch as it was written before it was applied.

the finding: every send on the gateway socket is `write.send(...).await` with no deadline, so a
socket that is gone but has not errored parks the whole loop inside the send. no tick, no ack
check, no `shutdown.changed()`, and the status line goes on saying connected. this is the exact
patch, in the order it applies. nothing below is in the tree.

### 1. the deadline, beside `PATIENCE` (gateway.rs:296)

```rust
/// how long the socket gets to take one message. a write on a half-open connection does not
/// fail, it waits: the kernel holds the bytes until its send buffer fills and then the write
/// parks, with no tick and no ack check behind it. discord's heartbeat is about 41 s and an
/// unanswered beat already costs a reconnect, so this only has to be short enough to name the
/// real cause first, and long enough never to fire on a healthy socket, where a message of a
/// few hundred bytes goes out in milliseconds
const SEND_PATIENCE: Duration = Duration::from_secs(10);
```

why ten seconds: a healthy write of a heartbeat or a presence payload is microseconds to
milliseconds, so 10 s is three or four orders of magnitude of headroom; and it is a quarter of
discord's ~41 s heartbeat interval, so it fires before the ack check would and the reason on the
Disconnected signal names the truth ("stopped taking writes") rather than "heartbeat not
acknowledged". anything under a second risks firing on a slow machine mid-GC; anything over
about 20 s lets the ack check speak first.

### 2. the helper, after `tries` (gateway.rs:290-293)

```rust
/// send one message, or say the socket has stopped taking them
async fn say<W>(write: &mut W, message: WsMessage) -> Result<(), Error>
where
    W: futures_util::Sink<WsMessage> + Unpin,
{
    say_for(write, message, SEND_PATIENCE).await
}

/// the same with the deadline handed in, so a test does not sit through ten seconds
async fn say_for<W>(write: &mut W, message: WsMessage, patience: Duration) -> Result<(), Error>
where
    W: futures_util::Sink<WsMessage> + Unpin,
{
    match tokio::time::timeout(patience, write.send(message)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(err)) => Err(Error::Network(err.to_string())),
        Err(_) => Err(Error::Network("the socket stopped taking writes".into())),
    }
}
```

`futures_util::SinkExt` is already imported (gateway.rs:11), and `Duration` too (gateway.rs:9),
so no new imports.

a stuck write comes back as `Error::Network`, which is the path `run` already has: the Err arm
(gateway.rs:352-364) sends `GatewaySignal::Disconnected`, clears `session.resume_url` and backs
off. so nothing downstream changes and the session is still resumable, which is what a
half-open socket wants.

### 3. the four call sites

heartbeat (gateway.rs:448-451):
```rust
                write
                    .send(WsMessage::Text(heartbeat(session.sequence).to_string().into()))
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?;
```
becomes
```rust
                say(&mut write, WsMessage::Text(heartbeat(session.sequence).to_string().into()))
                    .await?;
```

whatever the interface asked to say (gateway.rs:464-467):
```rust
                        write
                            .send(WsMessage::Text(payload.to_string().into()))
                            .await
                            .map_err(|e| Error::Network(e.to_string()))?;
```
becomes
```rust
                        say(&mut write, WsMessage::Text(payload.to_string().into())).await?;
```

pong (gateway.rs:479-480):
```rust
                        write.send(WsMessage::Pong(payload)).await
                            .map_err(|e| Error::Network(e.to_string()))?;
```
becomes
```rust
                        say(&mut write, WsMessage::Pong(payload)).await?;
```

the reply to a server heartbeat (gateway.rs:526-530):
```rust
                    op::HEARTBEAT => {
                        write
                            .send(WsMessage::Text(heartbeat(session.sequence).to_string().into()))
                            .await
                            .map_err(|e| Error::Network(e.to_string()))?;
                    }
```
becomes
```rust
                    op::HEARTBEAT => {
                        say(&mut write, WsMessage::Text(heartbeat(session.sequence).to_string().into()))
                            .await?;
                    }
```

and a fifth of the same shape, outside the four because it is before the loop: the identify or
resume frame (gateway.rs:424-427)
```rust
    write
        .send(WsMessage::Text(first.to_string().into()))
        .await
        .map_err(|e| Error::Network(e.to_string()))?;
```
becomes
```rust
    say(&mut write, WsMessage::Text(first.to_string().into())).await?;
```
`PATIENCE` (gateway.rs:376-388) wraps the connect and the hello and nothing else, so this send
is as unbounded as the other four and belongs in the same patch.

### 4. what the status line does while it waits

for up to ten seconds nothing changes and the foot still says ready, because the loop is parked
inside the send and has not reported anything. that is the cost of this patch and it is the
honest one: ten seconds of a stale "connected" instead of forever. when the deadline fires the
existing path runs unchanged: `run` sends `Disconnected { reason: "the socket stopped taking
writes", resumable }`, the client sets `ConnectionState::Reconnecting { resumable }`
(client.rs:1233-1237), and the foot switches to "reconnecting, the session resumes"
(app.rs:5538-5540) with its timer starting at run.rs:836. no drawing changes, no new state.

### 5. the test, and the honest word on "fails today"

there is no test in the tree that fails today for these four sites, and it is worth saying why
rather than pretending: the hang is inside `Sink::send`, which today has no seam to hand a stuck
sink to, and a socket-level test cannot fill a kernel send buffer with 100-byte heartbeats in
bounded time, so no test can reach it from outside. the seam is part of the patch.

with the patch, this goes in `gateway.rs`'s tests and takes 20 ms:

```rust
    #[tokio::test]
    async fn a_socket_that_will_not_take_a_write_ends_the_connection_instead_of_hanging() {
        /// a sink that is never ready: what a half-open connection's send buffer looks like
        struct Stuck;
        impl futures_util::Sink<WsMessage> for Stuck {
            type Error = tokio_tungstenite::tungstenite::Error;
            fn poll_ready(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Result<(), Self::Error>> {
                std::task::Poll::Pending
            }
            fn start_send(self: std::pin::Pin<&mut Self>, _: WsMessage) -> Result<(), Self::Error> {
                unreachable!("nothing is ever ready to take one")
            }
            fn poll_flush(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Result<(), Self::Error>> {
                std::task::Poll::Pending
            }
            fn poll_close(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Result<(), Self::Error>> {
                std::task::Poll::Pending
            }
        }
        let mut stuck = Stuck;
        let said = say_for(&mut stuck, WsMessage::Text("{}".into()), Duration::from_millis(20)).await;
        match said {
            Err(Error::Network(why)) => assert!(why.contains("stopped taking writes"), "{why}"),
            other => panic!("a stuck socket has to end the wait, and it gave {other:?}"),
        }
    }
```

written before the helper it does not compile, which is the red; after the helper it is green in
20 ms. anyone applying this who wants a red test first gets it by writing the test first and
watching it fail to find `say_for`.

### 6. what to run when it is applied

`cargo test -p janem-discord` is the cheap proof and it is known to link on this machine
(334 passed at 06:33 on 1.3 GB, see "Where the gate stands, 1 Jan"). the gateway's tests are in
that crate, so the patch is provable without the workspace link that dies.

## the rest of the fix list, written out but not applied (1 Jan, window closed)

**applied on 1 Jan before the window, so read the tree as the authority:** item 2 at dd6bb17
with its tests at 14565a5, item 3 at fd3f2d5, item 4 at ecaf540, item 5 at e690493. what follows
is what was written before any of it was applied.

the first item, the half-open write, is written out above. these are the four after it, in the
order the list has them. nothing below is in the tree, and the one public interface change is
named as such rather than made.

### 2. the reconnect, and `Offline` becoming reachable

today: `run` reconnects for ever (`gateway.rs:347-368`), `tries` (`:290-293`) puts the count back
to 1 after any connection that lasted 60 s, and every failure arrives at the client as
`Disconnected { reason, resumable }` (`:116-122`) which the client turns into `Reconnecting`
(`client.rs:1233-1238`). `ConnectionState::Offline { reason }` (`client.rs:38-42`) is never
built, so the words written for it (`status.rs:97-100`, `talk.rs:1036-1038`) cannot be reached,
and a session that dies at 61 s reconnects every ~63 s with the tui's reconnect clock restarting
from zero each time (`run.rs:834-837`).

the fix is one number the gateway learns and one branch the client takes.

**the interface change, approved on 1 Jan:** `GatewaySignal::Disconnected` gains a field. it was
approved as written, with `OFFLINE_AFTER` staying a constant carrying the reasoning beside it so a
wrong number is one number in one place rather than a decision taken twice.

```rust
    /// the server closed and the session may be resumable
    Disconnected {
        /// why, for the log
        reason: String,
        /// whether a resume will work
        resumable: bool,
        /// how long it has been failing to reach a welcome, zero when this ended a session that
        /// had been working
        failing_for: Duration,
    },
```

that is the only public shape that changes. everything else below is private to `gateway.rs` or
`client.rs`.

**the gateway side.** in `run`, before the loop:

```rust
    // when this run started failing to get a connection up. a connection that reaches the
    // welcome clears it, because then the network is not what is wrong
    let mut failing_since: Option<tokio::time::Instant> = None;
```

`connect_once` already takes `&mut session` and `&mut presence`, so it takes `&mut failing_since`
too, and where `welcome` first becomes true (`gateway.rs:550`) it does `*failing_since = None;`.
in the loop, before `connect_once`, `failing_since.get_or_insert(began);` using the `began` that
is already there (`gateway.rs:327`), and both reconnect arms (`:347-363`) send

```rust
                let failing_for = failing_since.map(|at| at.elapsed()).unwrap_or_default();
                let _ = waiting.send(GatewaySignal::Disconnected { reason, resumable, failing_for });
```

`Outcome` needs no change, and the retry loop does not change at all: it keeps trying at
`backoff(attempt)`, which is still capped at 30 s.

**the client side.** in `client.rs`, near the top with the other constants:

```rust
/// how long a connection has to be failing before it is offline rather than reconnecting. under
/// this a lid or a tunnel is still "reconnecting" and the words would be wrong; over it a person
/// has already started wondering, and the sentence they need is a different one
const OFFLINE_AFTER: Duration = Duration::from_secs(300);
```

and the arm becomes

```rust
                    GatewaySignal::Disconnected { reason, resumable, failing_for } => {
                        let state = if failing_for >= OFFLINE_AFTER {
                            ConnectionState::Offline {
                                reason: format!("no answer from discord for {}s", failing_for.as_secs()),
                            }
                        } else {
                            ConnectionState::Reconnecting { resumable }
                        };
                        let _ = events.send(ClientEvent::Connection(state)).await;
                        tracing::info!(%reason, resumable, failing_for = ?failing_for, "gateway disconnected");
                    }
```

why 300 s: under a minute and every lid close and every tunnel says "offline", which is wrong
and teaches a person to ignore it; over ten and they have already gone looking. five minutes is
the first point at which "offline" is more useful than "reconnecting", and it is a number to
argue about rather than a fact.

what this does to the status line, with no drawing change at all: while the failure is under
five minutes the foot says "reconnecting, the session resumes" and the timer restarts as it does
now. at five minutes it says "offline: no answer from discord for 300s", and it stays saying
that across every retry, because each retry arrives with a larger `failing_for` and lands on the
same branch. the churn of "reconnecting for 0s" every minute stops, which is the visible half of
the bug, and it stops without the tui's clock being touched. the two existing offline strings
become reachable, and `main.rs`'s `--state offline` frame is finally a frame of a state the
client can actually be in.

**tests.** written first, these do not compile, and that is the red, in the same way as the
half-open patch: nothing can fail today for a field that does not exist. with the patch:

- `gateway.rs`: `a_run_that_never_reaches_a_welcome_says_how_long_it_has_been_failing` - a stand
  in server that accepts and closes at once, three cycles, and the third `Disconnected` carries
  a `failing_for` greater than zero. the harness for a stand in server is already in the file
  (`gateway.rs:691-771`).
- `gateway.rs`: `a_session_that_reached_a_welcome_starts_the_failure_clock_again` - one cycle
  that gets to ready, then a close, and `failing_for` is zero on that signal.
- `client.rs`: `a_connection_that_has_been_failing_for_five_minutes_is_offline` - feed the client
  one `Disconnected` with `failing_for: Duration::from_secs(301)` and assert the state it reports
  is `Offline`, and one with `failing_for: Duration::from_secs(299)` and assert `Reconnecting`.

### 3. the share handshake deadline

`voice::connect` wraps its whole handshake in `HANDSHAKE_TIMEOUT` (`voice.rs:376-395`).
`voice::stream::open` has no such wrapper (`voice/stream.rs:270-350`), so a share pointed at a
server that accepts and then says nothing sits in `watch_share` for the life of the program
(`client.rs:2181-2187`). the same wrapper, once, on each public entry:

```rust
pub async fn watch(ticket: &StreamTicket, user_id: &str) -> Result<StreamConnection, crate::error::Error> {
    match tokio::time::timeout(super::HANDSHAKE_TIMEOUT, watch_at(ticket.url(), ticket, user_id)).await {
        Ok(result) => result,
        Err(_) => Err(crate::error::Error::Network(format!(
            "the share server did not answer in {}s",
            super::HANDSHAKE_TIMEOUT.as_secs()
        ))),
    }
}
```

and the same around `share_at`'s body. `HANDSHAKE_TIMEOUT` is already public (`voice.rs:362`), so
nothing new is exported. the udp step keeps its own 5 s inside (`stream.rs:314`). test:
`stream.rs`, `a_share_the_server_never_answers_is_given_up_on` - a listener that accepts and says
nothing, asserting an error that names the seconds. it takes 15 s of real time unless the deadline
is handed in, so the shape that stays fast is the one `voice` already uses: a private `open_at`
with the deadline as an argument, and the test calls it with 20 ms.

### 4. the rate limiter's one real edge

`absorb_headers` teaches nothing when a response carries none of bucket, limit or remaining
(`rest.rs:419`), so a 429 with none of the three parks a bucket under the route key
(`ratelimit.rs:199-207`) which is orphaned the moment the real bucket id is learned
(`ratelimit.rs:160-170`, and `reserve` looks the route up first at `:104`). the fix is in
`observe`, where the mapping is learned: carry a live park across.

```rust
                // a park made before this route had a bucket of its own belongs to the bucket it
                // has now, so it moves rather than sitting where nothing will read it
                let carried = inner.buckets.remove(&route_key).filter(|stale| stale.reset_at > now);
                // ...then the entry is fetched as it is today, and after it:
                if let Some(stale) = carried {
                    entry.reset_at = entry.reset_at.max(stale.reset_at);
                    entry.remaining = 0;
                }
```

the borrow needs the entry taken after the removal, which is why it is two steps. test:
`ratelimit.rs`, `a_park_made_before_the_bucket_was_known_moves_to_the_bucket_when_it_is`, and a
second that a park which has already expired is not carried.

### 5. the gateway's first heartbeat

`interval`'s first tick is immediate, `control_loop` takes it before its loop with a comment
saying why (`voice.rs:722-724`), and `run` does not (`gateway.rs:429`), so a heartbeat goes out
before ready while the comment three lines down says nothing is said before the welcome. the one
line that makes the two files agree, and makes the comment true:

```rust
    let mut heartbeat_timer = tokio::time::interval(interval);
    heartbeat_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // the first tick of a fresh interval is immediate, and the welcome has not arrived yet, so
    // the first real beat waits its turn
    heartbeat_timer.tick().await;
```

no test: the difference is one heartbeat frame that discord accepts either way, and the file's
own comment is the thing that was wrong.

### what to run when any of this is applied

`cargo test -p janem-discord`, which is known to link on this machine at 1.3 GB (334 passed at
06:33 on 1 Jan). all five items live in that crate, so none of them needs the workspace link
that dies.

## the batch the next window runs (1 Jan, written after the window closed)

everything below is in the tree and nothing has been compiled. the command that proves the lot is
the **whole workspace**, not one crate:

```
cargo test --workspace
```

**do not run `-p janem-discord` alone and call it green.** that crate is 354 tests and the workspace
is **1,247** - `janem-tui/src/run.rs` alone holds 496, `ui.rs` 117, `app.rs` 26. two of the tests
written on 1 january are in the interface crate (the clamp on the overlay highlight in `app.rs`, and
`an_edit_that_is_dropped_says_so` in `run.rs`), so a green backend says nothing about either. a gate
that covers half the code is worse than no gate, because it says green about code it never compiled.

what it should say, if nothing below is wrong: **about 1,244 passed, 0 failed, and one ignored**. the
backend crate is 354 of those (344 before the 1 january batch, ten added: the stuck sink, three for
the failure clock and the offline branch, the share deadline, the rate limiter carry-over, four for
the rest client, plus the ones from that evening). the interface has never been run in a window at
all.

**one ignored, not three, and the total is not 1,247 either.** `janem-discord` has
`default = ["keychain"]`, so `audio`, `video`, `camera` and `dave` are off, and a plain
`cargo test --workspace` does not compile `voice/capture.rs`, `voice/share.rs`, `voice/camera.rs`,
`voice/audio.rs`, `voice/receive.rs` or `voice/sender.rs`. the only ignored test left in the gate is
`qr_login.rs:375`, which talks to discord; `voice/capture.rs:221` and `voice/share.rs:269` read the
real screen and are run by hand, but they are not in this run at all. 1,247 is a count of `#[test]`
and `#[tokio::test]` attributes in the source, every feature-gated file included, so it is an upper
bound rather than a number to check the gate against. **write down what the gate prints.** a suite
that reports fewer tests than this file expects is telling the truth about what it compiled, and the
first thing to read is which files it left out.

one place to look first if the interface suite is red rather than the backend: `9e78d27` changed
four rebuilds in `run.rs` from `overlay.selected = at.min(overlay.items.len() - 1)` to
`overlay.selected = at; overlay.clamp_selection()`, which clamps against `filtered()` instead of
`items`. that is the right rule, but it is a different number when a filter is typed, so any test
that asserts where the cursor landed after a rebuild is the first thing to read.

the commits, in the order they went in:

- `012b0f4` every send on the gateway socket has a deadline (`SEND_PATIENCE`, `say`/`say_for`),
  so a half-open socket cannot park the loop. five sends, including the identify/resume frame
  that `PATIENCE` never covered.
- `dd6bb17` `Disconnected` carries `failing_for`, cleared when a welcome arrives, and the client
  says offline past `OFFLINE_AFTER` (300 s) instead of reconnecting for ever.
- `fd3f2d5` a share handshake has the same fifteen second deadline a voice join has.
- `ecaf540` a rate limiter park made before the bucket was known moves onto the bucket when it
  is learned.
- `e690493` the immediate first heartbeat waits for the welcome, as the voice side already does.
- `9f65f98` `raw` comes out: nine declarations, the construction, the type alias, and the
  header sentence that promised an escape hatch nothing filled or read.
- `14565a5`, `657f2de`, `0eefc6a` the ten tests.
- `2c246cf`, `3fdc7dd` the two docs the change made false: backend.md's state table, and the
  offline section of `ui-pending-rework.md` that told Opus the state was fixture-only.

if it compiles and the count is right, the next things in order are: the `rest.rs` gaps the tests
above now partly close (the `observe`-with-only-a-reset-after case is still unasserted), then
`docs/backend-notes.md`'s open questions that need a live session rather than a test, and then
whatever the next window's own list says.

if it does not compile, the batch is small and self-contained: five call sites, one signal field,
one wrapper, one `observe` branch, one removed field from nine structs, and ten tests. the likeliest
places are the `Sink` bound on `say` (`futures_util::Sink<WsMessage> + Unpin`, and `&mut W` going
through `SinkExt::send`) and the `Stuck` sink in its test, which is the only hand written `Sink` in
the crate.

## the same shape on the voice socket, found after the gateway was fixed (1 Jan)

the gateway's sends now have a deadline. the voice control loop's do not, and the loop's own
liveness check cannot run while one of them is parked, so a call can hang in exactly the way the
gateway used to.

`control_loop` (`voice.rs:774`) writes on five paths, all `write.send(...).await` with no
timeout: the dave key package, made and sent before the loop (`voice.rs:819`), the replies to frames
that arrived during the handshake (`:808`), whatever the call asks it to say (`:827`), the heartbeat
itself (`:835`), and the replies to every frame after that (`:844`).

the loop does have a liveness check that the gateway lacked: two unanswered beats and it says
"the voice server stopped answering" (`voice.rs:836`). but the check lives in the same select
as the sends, so a send that never completes stops the beat from ever being sent, and the check
that would have caught the dead socket is the thing being starved. that is the same failure the
gateway had, one layer down, and it is worse here because a person is sitting in a call waiting
for someone to speak.

the handshake sends (`voice.rs:425`, `:463`) are covered already: `connect` wraps the whole
handshake in `HANDSHAKE_TIMEOUT` (`voice.rs:376-395`). it is only the loop after it that is open.

the fix is the one already written for the gateway, in this file's own words: a helper that sends
with a deadline and reports the two failures differently, so the loop says which happened.

```rust
/// how long the voice socket gets to take one message before the call is taken to be gone. the
/// beat is the only other way to notice, and a parked send starves it, so this has to be shorter
/// than two beats or it will never be the one that speaks
const SAY_PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

async fn say<W>(write: &mut W, message: Message) -> Result<(), ()>
where
    W: futures_util::Sink<Message> + Unpin,
{
    match tokio::time::timeout(SAY_PATIENCE, write.send(message)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) | Err(_) => Err(()),
    }
}
```

and the five sites become `if say(&mut write, reply).await.is_err() { return quiet(); }`, with the
beat arm using `lost("the voice socket stopped taking writes")` so the status line says what
happened rather than "went quiet".

one test, and it does not need a socket: the same `Stuck` sink the gateway's test uses, asserting
that `say` gives up in 20 ms when the patience is handed in. that means the helper takes the
patience as an argument like `say_for` does, for the same reason.

this is not applied. the batch for the next window is closed at ten tests and one removed field,
and this would be an eleventh change in a tree nobody has compiled yet. it goes at the front of
the list after the window is green.

### the reader that stalls, and the policy decided for it (1 Jan)

the reader that stalls (`gateway.rs:311-312`): `waiting` is unbounded and has no drop policy, so a
ui that stops reading lets every dispatch in every channel pile up behind it, and the client loop
cannot see `shutdown.changed()` while it is parked in an `events.send`.

**the policy, decided:** four things survive a stall, and everything else is dropped and counted.
What survives is a message of the person's own, a mention of them, anything to do with a call, and
anything in the channel currently open. Everything else is dropped while the reader is not
reading, and the person is told once, in one line, how many went while the interface was stuck.
Never silence, and never a screen that looks current when it is not.

the reasoning, kept so it does not have to be worked out again: those four are the ones where
missing something costs a person something they cannot get back by scrolling. their own message is
the thing they will look for; a mention is aimed at them; a call is live and cannot be replayed
from history; and the channel they have open is what they are looking at. everything else is
ambient, and a refetch brings it back, so dropping it costs a scroll rather than an answer.

the shape: `waiting` gets a cap (a few thousand is far more than a stall needs), the forwarding
task keeps the four kinds and counts the rest, and when the count goes up it sends one
`ClientEvent` saying how many were dropped and when. that is a new variant on `ClientEvent`, which
is the only interface change in it, and the status line is where the line belongs because it is
already the place that says what the connection is doing. not applied: it goes behind the green
window with everything else in this file.

## the five quiet `pub fn`s, verdicts (1 Jan)

the sweep of every `pub fn` in `janem-discord` (404 of them) left five with no real caller. one
read each, and what each is:

- **`channel_title` (`client.rs:3312-3315`) - delete.** it is `channel.display_name()` and nothing
  else, and nothing calls it: one reference in the tree, its own definition. not a promise, because
  the interface already has `display_name` on the channel it is holding; a wrapper that adds
  nothing is noise in a module whose job is events.
- **`to_string_id` (`ids.rs:32-36`) - delete.** it is generated by the `id_type!` macro for every id
  and no code calls it, because the same macro already gives each id a `Display` (`ids.rs:52-55`)
  and `to_string()` does the same thing through it. two ways to write an id, one of them unused.
- **`shared_server_count` (`model.rs:153-158`) - delete.** `self.mutual_guilds.len()` behind a
  method, and its only references are the two tests of itself (`model.rs:1363`, `:1372`). the field
  is public, so the count is one word away for whoever draws it. this is the shape `raw` had: a
  helper kept alive by a test rather than by a caller.
- **`tag_names` (`model.rs:732-743`) - a promise, keep it.** it turns a post's `applied_tags` into
  the forum's names and drops ids the forum does not offer, and the test at `model.rs:1256-1260`
  proves the dropping. nothing calls it, which means the interface shows a forum post's tags as
  ids or not at all. this is the one of the five where the missing caller is a missing feature
  rather than a missing clean-up, and it belongs on the handover list rather than in the bin.
- **`invalid_session` (`auth.rs:241-244`) - delete.** a one line `Error::Auth(...)` constructor with
  no caller. the sentence it builds is not lost: a session discord will not take already reaches a
  person through the gateway's fatal close, which puts the sign-in screen up (`run.rs:844-848`,
  `main.rs:1101-1111`) with words of its own. a second way to say something already said is the
  thing to remove.

four deletions and one handover, and none of them is applied: the window batch is closed and these
are clean-up rather than fixes. when they do go, they go together as one commit called what it is,
with the two tests of `shared_server_count` and the one of `channel_title` going with them - a
deleted function whose test stays behind is a compile error, not a gap.

## three events the backend sends and the interface never names (1 Jan)

the same sweep, one layer up: every `ClientEvent` variant in `client.rs` counted across the three
crates, senders in `janem-discord` against handlers in `janem-tui`. forty four variants, and three
of them are sent and never named anywhere in the tui at all:

- **`Ready { user, guilds }`** - sent once, at `client.rs:2279`, with the person and their servers.
  `janem-tui` contains no `ClientEvent::Ready` anywhere. so the first payload discord sends is
  carried all the way to the interface and dropped there.
- **`HistoryPage`** - sent on five paths in `client.rs` (the store answering a page of older
  messages), and never named in the tui.
- **`ReadStateUpdated`** - sent on three paths, and never named in the tui. that is the unread
  count on a channel.

what makes this worse than three unused names: a `match` on `ClientEvent` with a catch-all arm
compiles whatever the enum says, so the day one of these three is given a sender with new meaning,
or a handler is deleted by accident, nothing complains. `raw` was a field nothing filled; these are
events something fills and nothing reads, which is the same promise with more work behind it.

and the question that had to be answered before calling it a bug is answered: it is not a hidden
handler. the tui matches these fully qualified, as `janem_discord::ClientEvent::MessageCreated` and
so on (`run.rs:152-237`), so a grep for the variant name would find it either way, and there is no
glob import of the enum anywhere in the crate - the only `use ...::*` in the tui is `LoginEvent::*`
in `login.rs:586`. so `Ready`, `HistoryPage` and `ReadStateUpdated` are sent, carried to the
interface, and dropped there.

if it turns out there is no such import and no handler, then the three are the same shape as
`tag_names`: not dead code to delete, but features the interface was promised and never given -
`Ready` is what tells the screen whose account it is, `HistoryPage` is what lets a person scroll
past what the cache holds, and `ReadStateUpdated` is the unread mark. none of them is ours to wire,
since the drawing side is Opus's, so they go on the handover list with the global park and the tag
names.

## the next window, in one page (1 Jan)

1. **prove the batch.** `cargo test -p janem-discord` and nothing else first. it should print
   **344 passed, 0 failed, 1 ignored**. if it does not compile, the likeliest places are the `Sink`
   bound on `say` (`gateway.rs`) and the hand written `Stuck` sink in its test; if the count is not
   344, the difference is the first thing to read. the full list of what is in the batch is in "the
   batch the next window runs" above.
2. **if it is green, four deletions.** `channel_title` (`client.rs:3312-3315`), `to_string_id`
   (`ids.rs:32-36`), `shared_server_count` (`model.rs:153-158`) and `invalid_session`
   (`auth.rs:241-244`), one commit, with the three tests that hold them going in the same commit.
   the verdicts and reasons are in "the five quiet `pub fn`s" above.
3. **then the voice control loop** (`df985d9`): five unbounded sends, and the beat check that would
   catch a dead socket is starved by any one of them. patch shape written, test shape written.
4. **then the stalled reader** (`0f4cbe2`): a cap on `waiting` and the policy decided - the person's
   own message, a mention, anything to do with a call, and the open channel survive; the rest is
   dropped, counted, and said once.
5. **not ours, on the handover list for Opus** (`docs/ui-pending-rework.md`, items 5 to 7): the
   global park that `global_wait` was written for, `tag_names`, and the three events the tui never
   handles (`Ready`, `HistoryPage`, `ReadStateUpdated`).
6. **still open, nobody has scheduled it:** the workspace link, which is memory and his call; the
   `observe`-with-only-a-reset-after case in `rest.rs`; and the four pending drafts in
   `crates/janem-discord/tests/pending/`, which stay uncompiled until their seams land.
7. **do not redo:** `raw` is out (`9f65f98`) and its tests are gone; the state table in
   `docs/backend.md` and the offline section of `ui-pending-rework.md` now describe the tree, so a
   later pass that "corrects" them back is wrong.

## store.rs, read for the first time (1 Jan)

the store is one append-only ndjson file per channel and it is careful in the places it should be:
a truncated last line is ended before the next one is written (`store.rs:121-128`), a file over
32 MiB is cut back to its newest 16 MiB (`store.rs:19-22`, `:131`), and `recent` reads the tail
backwards rather than the whole file (`store.rs:193-206`, `tail` at `:264`). two things are worth
writing down.

### a tombstone can be written by omission, and it is permanent

`append_page` (`store.rs:59-73`) writes a `gone` line for every message the file holds that sits
strictly inside the page's own id range and is not in the page. the intent is honest - opening a
channel brings the same page every time, and a message that was in the file and is not in a
freshly fetched page was deleted. the weakness is that "not in the page" is treated as "deleted"
without asking why the page is short: a response truncated by the network, a page fetched with a
filter, or any future caller that hands it a partial slice will tombstone messages that are fine.

and a tombstone cannot be undone by a later page, which is the part that makes it a finding rather
than a risk. `same` (`store.rs:69-71`) counts a message as up to date when the file's line says
`gone`, so a complete page that contains that message again skips it rather than writing it back;
`recent` drops anything with a gone line (`store.rs:200-204`). so the only thing that can restore
a wrongly deleted message is `change` (`store.rs:88-90`), which writes unconditionally - and that
only happens if somebody edits it, which they will not, because it is not on screen.

**the second half is applied** (`b81a318`, tests in `9ce1579`): `same` (`store.rs:69-71`) no longer
counts a `gone` line as up to date, so a message that comes back in a page is written again and
clears its own tombstone - the mistake heals. the first half is still worth doing and no longer
urgent: `append_page` should only tombstone when it knows the page is whole (the response was not
truncated and the range is the channel's own). that part is **not applied**.

### `recent` can return fewer than it was asked for, and say nothing

`recent` reads `(limit * 2).max(200)` lines and keeps the newest `limit` *distinct* messages by id
(`store.rs:193-206`). but the lines it reads are not all distinct messages: edits and tombstones
are lines too, and a channel with a lot of editing has many lines per message. a hundred edits in
the tail turns 200 lines into a hundred or fewer messages, and `recent(100)` then returns what it
found and no error - so a caller cannot tell "that is all the history there is" from "the tail was
full of edits". **applied** (`b81a318`, test in `9ce1579`): `recent` calls a `gather` helper that keeps asking `tail`
for more lines until it has `limit` distinct messages or the file stops giving new ones, so a tail
full of edits or tombstones no longer turns a hundred into zero.

### and one thing that is fine, written down so nobody "fixes" it

there is no `sync_all` anywhere in the store, so a power cut can lose more than the last line. the
module's own claim (`store.rs:8-9`) is about a crash, not a power cut, and it is true as written:
what is lost is the tail, never what came before. adding a flush per message would cost more than
the history is worth on a laptop, so it stays.

## state.rs: the cache (read 1 january)

4,252 lines and about sixty tests. the shape is one `apply(name, body)` (`state.rs:941`) matching
roughly fifty gateway events and folding each into the cache; everything else is accessors, plus a
`CacheView` handle the interface holds. the coverage is real: nearly every rule the file states has
a test named after it, and the folds that carry the most (`apply_ready`, `apply_ack`, `leave`,
`keep_page`, `granted`) are the ones with the most.

### a channel can be removed three ways, and they disagree about what goes with it

`lose` (`state.rs:1076`) is the complete one: the channel, its messages, gaps, `ended`, typing,
read state and follow flag. `leave` (`state.rs:2151`) removes a server's channels by hand and takes
messages, typing and read state with them, then prunes gaps and `hidden` - but not `ended`, and not
`calls`. `drop_gone` (`state.rs:1309`) is the loosest of the three: it only does `channels.retain`,
so a channel deleted while janem was offline takes its row and leaves its messages, gaps, ended
flag, typing lines, read state and follow flag behind in the maps.

most of that is invisible, because the readers that matter look the channel up first (`overtaken`
filters on both `ended` and the channel still existing). the one that does not is `calls`
(`state.rs:2337`): a bare key iterator, with `rings` (`state.rs:2342`) answering from it without
asking whether the channel is still there - so a call in a channel that no longer exists keeps
ringing. the fix shape is for both `leave` and `drop_gone` to call `lose` per channel instead of
removing a subset by hand.

### `trim` drops the oldest messages without saying so

`make_room` (`state.rs:2242`) is careful: when it has to take from the middle it writes a gap at the
edge, so the interface can say there is more above. `trim` (`state.rs:388`) does not. it is called
from `open` (`state.rs:375`) twice, once for the channel being left and once for one pushed out of
`LATELY`, and both times it drains the front of the list with no gap recorded. `keep_message`'s
overflow loop (`state.rs:1846`) does the same.

`adapter.rs:354` hands `gaps` to the interface, and the interface uses it two ways: a divider drawn
under the row whose id is in the list (`run.rs:5852`), and the only thing that makes the load-older
key do anything at all (`run.rs:6123`). so a channel trimmed this way is worse than silent. after
leaving a channel and coming back, the oldest of what was held is gone and no key press asks for
it, because a gap is anchored to a row that is on screen and this hole is above every row there is.
this is the one finding in the file a person would notice.

the fix shape, not applied, and it is not the three lines `make_room` has: `gaps` cannot express a
hole above the first row. it needs a per-channel marker saying what is held does not start at the
beginning of the channel - set by `trim` (`state.rs:388`) and by `keep_message`'s overflow loop
(`state.rs:1846`), handed to the interface beside `gaps` in `adapter.rs:354`, and treated by
`run.rs:6123` as a gap that hangs on the first row instead of on a row in the middle.

### `session` is read at sign-in and never again

`apply_ready` takes `session_id` (`state.rs:1108`) and nothing else ever writes it. `SESSIONS_REPLACE`
is not in the dispatcher. the session is what `cache.session()` (`state.rs:555`) gives to
slash-command completion and to running one (`client.rs:1813`, `client.rs:1837`), and discord wants
the session it last named. small, and only wrong after discord replaces a session without being
asked.

### events the dispatcher does not name

`_ => {}` at `state.rs:1070`. the ones worth a decision:

- `PASSIVE_UPDATE_V1`/`V2`: the member list of a big server, sent instead of
  `GUILD_MEMBER_LIST_UPDATE`. not handled, so in a server large enough to get them the list goes
  stale and nothing corrects it. `GUILD_MEMBER_LIST_UPDATE` is handled, so the door is there; this
  is the other half of it.
- `GUILD_BAN_ADD`/`GUILD_BAN_REMOVE`: a ban arrives with a member remove as well, so the member row
  goes and nothing is left stale. no ban list is kept and nothing draws one, so ignoring these is a
  decision already made rather than a gap.
- `GUILD_STICKERS_UPDATE`: stickers are fetched over rest when the picker opens
  (`client.rs:3250`), so nothing is lost.
- `VOICE_SERVER_UPDATE`: handled in `client.rs:1312`, not the cache - it says where to connect,
  which is not state.
- `GUILD_SCHEDULED_EVENT_*`, `USER_SETTINGS_UPDATE`, `GUILD_JOIN_REQUEST_*`: nothing in janem draws
  them.

### `granted` is the expensive one

`granted` (`state.rs:1428`) folds the role list and every overwrite for one channel, from scratch,
every time it is asked. `look` (`state.rs:1495`) asks it for every channel in a server, and the
three role events in the dispatcher call `look(guild, None)` on each. a server with a thousand
channels and thirty roles is thirty thousand folds per role change, under the write lock, on the
thread that reads the socket - the one place in this file where a big server could stutter the
interface.

the fix shape, not applied: skip `look` when the role that changed is not one this account holds
and its permissions did not change, and otherwise re-look only the channels whose overwrites name
it.

### the clock inside the cache

three rules read the wall clock where they are folded rather than taking a time: `is_muted`
(`state.rs:705`), `standing` (`state.rs:740`), and the timeout branch of `granted`
(`state.rs:1468`). `barred` takes `now` as a parameter, which is why its tests can pin a time and
theirs cannot. not wrong; worth knowing before somebody writes a test that expects to choose the
clock.

### one thing that is right, written down so nobody "fixes" it

`apply_reaction` (`state.rs:1954`) is safe under a replayed frame: an add for an emoji already
marked `me` does not count twice, and a remove only decrements when the count was there. that is
the reconnect safety the rest of the file does not always have, and it is deliberate.

## client.rs: the socket loop (read 1 january)

4,837 lines in three pieces. `run_loop` (890 lines) is one `tokio::select!` over the gateway
signals, the command channel, the shutdown flag and the voice tasks; the two voice dispatches of a
join (`VOICE_STATE_UPDATE`, then `VOICE_SERVER_UPDATE`) are held until both are in hand, and the
join has a deadline of its own so "asking to join" cannot outlast the session. `handle_command`
(748) is every command the interface can send. `apply_dispatch` (163) is the one place a gateway
event becomes a cache write *and* a `ClientEvent` for the screen, which makes it the place a
change can reach the cache and never reach the interface.

the order inside the dispatch arm matters and is worth keeping: the store write for a new message
comes first, then the session-restart refetch, then `apply_dispatch`, then `write_down` for edits
and deletions, then the voice-member and dm-list checks. the one early `return` is
`events.send(...).is_err()` - the interface is gone, so the loop ends.

### what a big server says in passing

`PASSIVE_UPDATE_V1`/`V2` are what a server too big to send its member list sends instead, and
`state.rs` now folds them (ee3b030). `apply_dispatch` had no arm for them, so who is around changed
in the cache and nothing told the screen; they now answer `Moved` like the other cache-only events
(9e1c885, test `a_passive_update_says_the_screen_is_behind`).

### half a file is not a file

`FetchAttachment` decided a file was already there by `len() > 0`, and wrote what came straight to
that name. a connection that went in the middle left a truncated file under the finished name, and
every later attempt took it for a whole one - a picture drawn in half, or a file somebody asked to
keep that is quietly not what was sent. what comes is now written to `<name>.part` and renamed into
place only once all of it has come, and the `.part` is removed on failure (commit with this note).
the existing `a_file_somebody_asks_for_is_saved_however_big_it_is` already asserts one file in the
directory after a failed fetch and a good one; `a_file_that_comes_is_put_in_place_whole` is the
named guard.

### what a command answers

`handle_command` is 748 lines and 60-odd commands, and the shape is the same in almost every arm:
call `rest`, then `ClientEvent::CommandOk { nonce }` on success or `fail(nonce, error)` on failure.
`CommandOk` is what clears the optimistic row the interface put up when the send went out
(`sending_text`, `sending_files`, `sending_post`, cleared by nonce in `run.rs`), so an unanswered
nonce is a row that says "sending" for ever.

two arms answer only when they fail: `VotePoll` and `SendSticker`. today neither puts up an
optimistic row, so nothing on screen is left waiting - but they are the two places a future caller
could wait on a nonce that never comes. not a bug, written down so it does not become one.

`Search` is worth knowing about too: it searches what the cache holds (up to 500) plus what the
store has on disk (up to 500), never the server. a channel that was never opened finds nothing, and
a query that matches something older than those pages misses it.

### where a failure is swallowed, and where it is not

`handle_command` is honest about failure: every remote call goes through `fail(nonce, error)`, which
tells the interface which command failed and why. what is dropped on purpose is `let _ =
events.send(...)` - the interface is gone, so nobody is there to read it - and `let _ =
store.append(...)` / `store.append_page(...)`, where the file is a cache of what the cache already
has. `FetchSmall` is the one silent one: a small picture that cannot be fetched comes back as no
path and nothing says why, which is the right trade for an avatar.

## app.rs: the day over a message (read 1 january)

`day_label` (`app.rs:486`) is the one pure thing in the interface's state worth a reading of its
own, because it decides what date a message is filed under and nothing else checks it. it is in
the machine's own zone (`Local`), which is right for a terminal on somebody's desk; it says `today`
and `yesterday` and otherwise `3 january 2027`, with no weekday. `App::clock()` is what it is given
as `now`, so a screen left alone overnight keeps saying today until it is redrawn - a thing to know
before "fixing" the label rather than the redraw.

both it and the clock on a message (`adapter.rs:952`) turned a local time with `.single()`, which
answers nothing for the hour the clocks go back - that hour has two of every minute, and a message
from it got no day over it and no time on it. both use `.earliest()` now, so such a message is
filed under the first of its two times. not testable as it stands: which hour is repeated depends
on the machine's zone, and the test would have to know it.

### the highlight is an index into the filtered list, not into the list

`Overlay::selected` is read through `filtered()`: `run.rs` asks `overlay.filtered().get(overlay.selected)`
for the row under the cursor in the inbox, the emoji picker and the action lists. it was clamped
against `items.len()` in four places that rebuild a list and try to keep the cursor where it was
(downloads, the profile card, the people list, the poll list). those are two different numbers:
with a filter typed `filtered()` is shorter, and `filtered()` also stops at `shown`, so a list drawn
in pages was already longer than what is on screen. a list rebuilt under a typed filter therefore
left the cursor past the end - nothing highlighted, and the press doing nothing until an arrow key
was pressed.

`Overlay::clamp_selection()` (`app.rs`, next to `move_selection`) clamps against the list that is
actually read, and the four rebuilds use it. test
`a_list_that_shrinks_under_a_typed_filter_keeps_the_cursor_on_a_row`. `move_selection` itself is
six lines and right: it does nothing on an empty list and clamps otherwise.

### an empty box says why, and says it in one place

`open_overlay` builds the rows for each kind and does not guard the empty case itself, and that is
right: the drawing does, once. `popup.rs:252` - an overlay with no rows whose kind is not a prompt
says either `empty_line(kind, app.search_scope)` when nothing was typed, or `nothing matches
<query>` when something was; the gif and sticker pickers always use the first, because what is
typed there is the thing being made rather than a filter. so every list answers "why is this
empty", and the answer knows the difference between nothing being there and nothing matching what
somebody typed. `empty_line` is given the search scope, so the found list still says where it
looked when it found nothing.

two kinds guard earlier, where an empty list would be a lie rather than an absence: the poll list
says "this message has no poll" (`app.rs:2148`), and the action list says what the keys do instead
of offering nothing. that is the shape to keep - a reason at the kind when the list should never be
empty, and the one backstop in the drawing for everything else.

## voice.rs: the control plane (read 1 january)

1,410 lines: the join payloads, the handshake and its deadlines, the ip discovery packet, the
control loop, the DAVE key step, and `Callers` - the map from a stream id to a person, with the
volume and the local mute this account has set for them.

### a volume set for somebody is forgotten when they drop

`Callers::left` (`voice.rs:986`) drops the person's stream mapping and **keeps** what this account
set for them, the volume and the local mute. It used to remove both, and a test said so; that was
wrong for the reason a call makes clear: `Callers` is built once per join (`client.rs:1420`), so it
outlives anybody else's reconnect, and somebody who dropped for a second - a network blip, a phone
changing towers - came back at 100% and unmuted in the middle of a call they had been turned down
in. what is set for a person is about the person, not about their stream. it is forgotten when the
call ends, which is when the handle is dropped. the test now says that:
`someone_leaving_takes_their_stream_and_keeps_their_volume` (`voice.rs:1375`).

### the handshake and the control loop

the whole handshake sits inside `HANDSHAKE_TIMEOUT` (`voice.rs:382`), and the udp question keeps a
shorter 5s deadline inside it, because a datagram that never comes back is a different silence than
a socket that never answered at all. the encryption mode is refused before `Ready` is signalled
(`voice.rs:474`), so a mode this build cannot seal is a join that failed rather than a call that
connects and turns out to be silent.

the control loop (`voice.rs:702`) sends its first heartbeat one interval after the hello rather than
at once, and gives up when two beats in a row have gone unanswered (`voice.rs:761`) - about forty
seconds at discord's usual interval. the ack is credited to the newest nonce sent rather than to the
one it answers, which can only make the watchdog more patient and never less. the handle being
dropped means the call was left on purpose, and that is reported as nothing rather than as a
failure.

one thing to know and not "fix": the udp answer is taken from whatever source it arrives from - the
socket asks one question and accepts the first datagram that parses. discord's own clients do the
same, and what the packet decides is only which address and port to send to.

### the ip discovery answer is read as discord writes it

74 bytes: type, length, ssrc, a 64-byte address, then the port. `parse_ip_discovery`
(`voice.rs:343`) refuses anything shorter, cuts the address at its first zero byte, and refuses an
empty address or a zero port, which is what a refused question comes back as. the packet it answers
is built to the same shape (`voice.rs:334`).

## rest.rs: the one place a 429 is handled (read 1 january)

2,384 lines, and the reason it is one file is in its own first line: every call goes through
`Rest::request` (`rest.rs:289`), which reserves a slot from the limiter, sends, reads discord's rate
limit headers back into it, and maps a failure onto `Error`. nothing else in the backend talks http,
so there is exactly one place where a 429 can be handled, and that is what makes it readable.

the rules it keeps, in the order they matter:

- a refusal that named a wait is sat through by the next turn, and a wait too long to sit through is
  handed back at once rather than holding a screen for an hour (`turn`, `rest.rs:388`, `HELD` = 10s).
- a 429 is retried once after the wait it named, and no more (`worth_another_try`, `rest.rs:217`).
  discord answers 429 without running the request, so a retry cannot double anything up.
- a channel's slow mode is not a bucket: it is refused back to the person without penalising the
  limiter (`is_slow_mode`, `rest.rs:227`), because it is about one person's messages in one place.
- a place nobody has searched for a while answers 110000 with a `retry_after`, and that is waited
  out up to four times, capped at five seconds a try, then said plainly
  (`not_ready`, `rest.rs:234`).
- an upload is refused from the files' own sizes before any of them is read into memory
  (`rest.rs:901`), and the request's patience is scaled to the total size rather than fixed.

one inconsistency, left alone: a send that fails is refunded to the limiter (`rest.rs:944`) and a
body that fails to read after the headers arrived is not (`rest.rs:952`). that is arguably right -
the second one did run on discord's side - but it is the sort of pair somebody will "tidy" one day
without noticing which half was meant.

## model.rs: what discord sends, read carefully (read 1 january)

1,374 lines of structs and the handful of custom deserializers that make them survive what discord
actually writes. the rules, all in the first ninety lines:

- `one` (`model.rs:36`) drops **one** item that will not parse and writes a line in the diary naming
  the type, rather than failing the page it came in. a hundred good messages are not lost because
  the hundred and first has a field of the wrong type.
- `or_default` (`model.rs:50`) reads null as the empty value, because discord writes null where it
  means nothing.
- `bits` (`model.rs:69`) takes permissions as a string or as a number: the older api writes one and
  the current one the other, and a client that takes only one of them reads every permission as
  none.
- `whose` (`model.rs:78`) takes a person or only their id, which is what a mention and a reaction
  carry.

two kinds of time, and they are not the same one: `moment`/`moment_in` (`model.rs:59`) is
**milliseconds**, for what discord writes as a number, and `Message::at` (`model.rs:1027`) is
**whole seconds**, parsed from the rfc3339 timestamp, for anything that decides whether one message
came before another. the day divider takes seconds (`day_label`), the adapter passes `at()` straight
through, and that pair is right - it is written down because a millisecond value in `day_label`
would print no date at all rather than a wrong one, and nobody would know why.

## gateway.rs: the socket (read 1 january)

963 lines, and the shape is in its own first paragraph: `run` owns the connection and never returns
until shutdown - connect, identify or resume, read frames, answer heartbeats, dispatch, and on any
close decide between resuming and identifying fresh - and everything it decides comes out as a
`GatewaySignal`, so the client turns that into a connection state without knowing the protocol.

the rules worth knowing, and they are all right:

- resume when there is a session id **and** a sequence, identify otherwise (`Session::resumable`,
  `gateway.rs:274`); a close code that means the session is gone forces a fresh identify even when
  both are there (`close_code_needs_fresh_identify`, `gateway.rs:139`).
- one unanswered heartbeat is a reconnect (`gateway.rs:482`), which is discord's own rule: the ack
  is due before the next beat, so waiting for two would sit out twice the interval.
- nothing is said on the socket before the welcome (`gateway.rs:496`), because discord hangs up on
  whoever speaks first - a status asked for while there was no connection waits rather than being
  dropped.
- the identify asks for `"compress": false` (`gateway.rs:156`), which is why a binary frame is
  ignored on the read side: with compression off there are no events in one, and a client that
  negotiated it and then dropped binary frames would go quiet for no visible reason.
- the wait after a failure is 1, 2, 4, 8, 16, then 30 seconds (`backoff`, `gateway.rs:285`), and a
  connection that held for a minute starts the count again (`tries`, `gateway.rs:293`), so a session
  left open all day does not end up waiting half a minute after each of discord's own restarts.

## sign_in.rs: the way in (read 1 january)

967 lines and the most careful file in the backend. It is one state machine: `SignIn` is what the
login screen draws, `SignIn::on` is the only thing that changes it, everything that can happen is a
`LoginEvent` and everything it wants done comes back as a `LoginRequest`. Nothing in it opens a
connection, so every path and every failure is a list of events, which is why its tests can walk a
whole login without a socket.

what is typed is a `Secret` (`sign_in.rs:21`), and the care is worth writing down because it is the
kind of thing that gets tidied away:

- it is `Zeroizing`, so it is wiped when it is let go of, and its `Debug` prints `<n characters>`
  (`sign_in.rs:74`) rather than the words - a secret cannot reach a log line or a diary entry by
  being formatted.
- `push` (`sign_in.rs:38`) moves the string to a roomier buffer by hand when it grows, because a
  `String` that reallocates leaves its old self in memory and a secret that is "wiped" can still be
  in the heap it left behind.
- a paste is filtered of control characters before it goes in (`sign_in.rs:388`), so the line break
  every paste ends with cannot end up inside a token or a password.
- the password leaves with the attempt that uses it and is not kept (`a_password_leaves_with_the
  _attempt_and_is_not_kept`), and half a form is never sent (`half_a_password_form_is_never_sent`).

### what it handles, and what it does not

three ways in, and the whole of what the module can ask for is seven requests:

- **a token**, pasted, checked before it is kept (`CheckToken`), and never sent if it is not the
  shape of one.
- **a password**, with the second factor: `CheckPassword`, then either a code from an app or a text
  message (`SendSms`, `CodeSent`), then `CheckCode` with the method, the code and the ticket.
- **a qr code**, drawn in the terminal and scanned with the phone: `FetchQr`, then scanned,
  confirmed, cancelled, or expired with how many more are on the way (`QrExpired { again, of }`).

what it does **not** handle, and says so rather than failing somewhere else:

- **anything discord wants a browser for.** `LoginEvent::NeedsAction(Vec<String>)` is the account
  "seen to" before it will let anybody in - a captcha, an email to confirm, a password it wants
  changed. there is no request that acts on it: the list of `LoginRequest`s has no variant for
  solving one, so the machine can show what is wanted and cannot do it. that is the right shape for
  a terminal client, and it means a login that hits one is finished in a browser or not at all.
- **backup codes.** the second factor is an app or a text message; a person whose only second factor
  is a list of backup codes has no path here.

no finding. three files in a row with nothing to change is a result worth saying plainly: rest.rs,
model.rs, gateway.rs and this one are the parts of the backend that were built carefully and tested
where the rules are.

### the rest of the loop: what a command does

the command arm (`client.rs:1612` onwards) answers the few commands that need what only this loop
knows, and hands the rest to `handle_command` in a task of its own so a slow answer cannot hold the
socket. what is worth knowing about it:

- the commands that change only what **this account hears** are answered here and never sent to
  discord: `MutePerson` and `PersonVolume` go straight into `Callers`, `Talking` and
  `NoiseSuppression` set a flag the sender reads. none of them is a gateway frame, so none of them
  can be seen by anybody else.
- push-to-talk is one frame per change of the `muted` flag, not one per key press: letting go of the
  key between two sentences is not being muted, and the frame only goes when the flag it carries
  actually changed (`client.rs:1682`).
- deafened is muted as well, because discord refuses the other way round; outside a call the flag is
  kept by the interface and goes out with the next join (`client.rs:1699`).
- leaving a call is about the call that is going on rather than about what is on screen, and the
  ticket is thrown away either way, so a new call can never start from an old server and an old
  token (`client.rs:1727`). a share is stopped with the call rather than outliving it.
- a build without the video feature answers a share with the reason it cannot, in words, rather
  than doing nothing (`client.rs:1805`).
- `FetchCommands` throws its nonce away on purpose (`client.rs:1619`): a big server's list is slow,
  nothing waits for it, and the list arrives as its own event.

no finding here either. the two arms I read by branch rather than line by line are the command
completion and run ones, which are the same shape as the rest of `handle_command`.

### a bulk delete says one message and means many

`MESSAGE_DELETE_BULK` read `ids[0]` and sent a single `MessageDeleted`. the cache dropped every one
of them (`apply_delete_bulk`), so a mod purging a hundred messages left ninety-nine rows on screen
until the channel was asked for again. **fixed in 7f16e09**: `ClientEvent::MessagesDeleted` carries
every id, and the interface handles it in the same arm as `MessageDeleted`.

## `adapter.rs` - where backend state becomes the rows the interface draws

1,361 lines in `janem-tui`, and the only file that knows both sides: it reads the cache and
produces the plain `Snapshot` the interface renders, so every question about wording - how a
message reads, how a moment reads, how a size is said, what a bot's card becomes, what a poll bar
looks like - is answered here rather than in the draw code.

**what is tested.** twenty tests in four modules: `extras_tests` is the real one (embeds, stickers,
polls, inbox, a message's face and names, the cap on a huge card, the poll answers until it is
over), and `size_tests`, `shorten_tests` and the tail `tests` cover sizes, the cut line, the clock,
the hour form, a broken timestamp and a refused session keeping discord's words.

**what is not.** nothing tests `snapshot` itself - the 324-line builder at `adapter.rs:161` that
assembles guilds, channels, emoji, the inbox, the message rows, the members and the connection
state into the one struct everything draws from - and nothing names `channel_row`, `places`,
`poll_bar` or `ago`. the leaf formatting is covered; the assembly is not. this is the interface
crate, so all twenty are in the half of the suite that has never been run in a window.

**one fix so far (f99b117).** `shorten` counted its own output again for every character it copied,
which is quadratic in the length of the text; it now finds the cut with `char_indices().nth(max)`
once, with the output unchanged and a test that pins both the shape and a hundred-thousand-character
body. the callers are the profile card's fields (`adapter.rs:772-782`), cut at 600, 160, 300 and 60
characters, so in practice it was a sharp edge rather than a stutter - but nothing here bounds the
text, and the card is rebuilt every frame while it is open.

**one thing left as it is.** a cut line is `max + 1` wide, because the ellipsis goes after `max`
characters. the callers pass generous widths to a wrapping card so nothing is visibly wrong, but a
caller that reserved exactly `max` cells would be one over. that is a rendering decision, so it
belongs to whoever owns the drawing.

## the next list, in the order it will be read (written 2 january)

1. `auth.rs` - 301 lines, unread, and it keeps the token that `sign_in.rs` obtains. the same
   question as there: what it does, what it does not handle, and what it does with a token it
   cannot use.
2. `login_driver.rs` - 155 lines, the other half of the way in.
3. `search.rs` - 247 lines; search results become rows, and nothing has read how.
4. `qr_login.rs` - 355 lines, and the one ignored test in the gate lives here because it talks to
   discord.
5. `barred.rs` (93) and `chore.rs` (162) - what an account may and may not do, which is the backend
   under item 10 of `docs/ui-pending-rework.md`.
6. the small unread ones together: `update.rs` (82), `diary.rs` (62), `translate.rs` (50),
   `playing.rs` (152).
7. the interface's `ui/` modules, read for this doc only: the window runs their tests for the first
   time, and a red suite needs somewhere to look.

each one is read the way the others were - what it does, what it does not handle, and a test named
after the rule for anything that changes.

## `auth.rs` - the token's keeper (read 2 january)

301 lines and one job: the session lives in the platform's own store and nowhere else. there is
deliberately no second variant of `TokenStore` - a session in a file, a log, a terminal or an
argument is a session that has escaped, and the doc comment says so.

**what it handles.** one entry per account, named `discord-session:<user id>`, plus the list of
accounts under `discord-accounts` (id and name only - never a session, so the list can be drawn on
screen). the plain `discord-session` entry is the session stored before janem knew about accounts:
`load()` prefers it, and `main.rs`'s `adopt_session` moves it to the account's own entry and only
then clears the plain one, so a failure in between leaves the old session exactly where it was. a
pasted token has its copy-quotes taken off and is refused if it is `null`, empty or under twenty
characters.

**what it does not handle.** nothing checks the *shape* of a token, so a wrong paste of twenty
characters or more is stored and only refused by discord later - the person then sees "discord did
not accept the saved session, sign in again", which is honest but arrives a step late. a corrupt
account list reads as empty (deliberate: a broken list must not stop the client starting), and the
cost is that the sessions it described are orphaned - still in the store, reachable by nobody,
because clearing one needs the id the list would have given. and a build without the `keychain`
feature cannot save or load at all, but `clear` answers `Ok` rather than the error the other two
give; that is harmless (there is nothing it could have saved) and asymmetric enough to be worth
knowing.

**one fact for the window.** `the_secure_store_round_trips_a_dummy_value` (`auth.rs:333`) writes a
dummy value to the real platform store - the Windows Credential Manager on this machine - reads it
back and deletes it. it uses an account name no real session can have and never prints what it
read, so it cannot leak anything, but it does mean the suite is not hermetic: it touches the
credential store, and a crash between the write and the delete would leave one entry behind under
`janem-test-nobody`.

## `login_driver.rs` - one attempt at a time (read 2 january)

169 lines, no finding. it owns the tokio runtime the sign-in attempts run on, keeps at most one
attempt, and guarantees three things: `start` aborts whatever was running before it starts
something else; every attempt ends in an event, because the task sends its last answer before it
drops the sender; and an attempt that *breaks* still ends in one - the disconnected branch waits on
the task and turns an error into `Refused("signing in stopped half way through, try again")`
(`login_driver.rs:53-60`). `Drop` shuts the runtime down in the background rather than waiting,
because a key being made cannot be interrupted and nobody should wait for one to quit. the three
tests are exactly those three rules.

## `search.rs` - what a query means, and what the comment says it means (read 2 january)

247 lines. it searches the cache and the store together, merges by id, sorts newest first (ids are
snowflakes, so id order is time order) and truncates. the filters are `from:`, `has:image|file|link`,
`after:yyyy-mm-dd`, `before:yyyy-mm-dd`, and anything unrecognised becomes search words, so a
half-typed filter never throws the query away - all of that is tested.

**one mismatch, now fixed (6eef424).** the module comment said "plain words match anywhere", but
`parse` joined every plain word into one needle separated by single spaces and `matches` did one
substring test on it. so a search for `hello world` found only a message where those two words were
adjacent and in that order: not "world, hello", not "hello there world". the comment and the code
now agree on all-words: `Query` holds a `Vec<String>` of words and every one of them has to be in
the body, in any order, which is how discord's own search reads a query. tests
`every_word_has_to_be_there_and_the_order_does_not_matter`, and the older one-word tests still hold.

**one gap, also fixed in the same commit.** `has:link` looked only for `http://` or `https://` in the
body, so a message whose only link arrived as a card - a bot's embed, a link discord unfurled - did
not count as having a link. the embeds are on the message, and now they are asked
(`a_link_that_came_as_a_card_is_still_a_link`).

## `qr_login.rs` - the code a phone scans (read 2 january)

386 lines, no finding, and the most careful file of the night. an rsa key pair is made off the
side (`spawn_blocking`) while the socket opens, the public half goes out in `init`, discord sends a
sealed nonce and the answer proves the handshake holds the private half, and the name it gives the
handshake is what the code is made of: `https://discord.com/ra/<sha256 of the public key>`.

**the check that matters.** `pending_remote_init` carries a fingerprint, and it is compared against
the key's own name before a code is drawn (`qr_login.rs:111-119`). without it a gateway that named
somebody else's handshake would put that person's code on this screen and sign *them* in when the
phone scanned it. `a_code_for_somebody_elses_handshake_is_never_shown` holds it, empty string and
all.

**what it does.** four codes, one after another: a close with 4003 means nobody scanned, which is
`Ending::RanOut`, and `after` turns that into `QrExpired { again, of: 3 }` three times before it
refuses (`a_code_that_runs_out_is_replaced_three_times_and_then_it_stops`). a heartbeat that goes
unanswered is read the same way as nobody scanning rather than as an error, which is the right call
for a screen that should quietly offer another code. on a ticket the socket is closed first and only
then is the ticket handed in, with `X-Fingerprint` set to the handshake's own name.

**what it does not echo.** `exchanged` never puts the body into the reason it gives: a 400 whose
body carries `captcha_key` becomes a sentence about a captcha, and four other shapes - including a
200 whose `encrypted_token` will not open - are asserted not to contain the word the body held
(`a_ticket_becomes_a_session_or_a_reason`). that is the same rule as the sign-in screen: a refusal
says what happened, not what came back.

**the one ignored test in the gate.** `the_real_gateway_gives_a_code` (`qr_login.rs:376`) talks to
discord's real remote-auth gateway, takes the first code and asserts its matrix is 33 cells across,
then aborts. run it by hand with `cargo test -p janem-discord -- --ignored the_real_gateway` when the
question is whether discord still speaks this handshake at all - which is the question that would
otherwise be answered by a person finding out at the sign-in screen.

## `barred.rs` and `chore.rs` - what an account may do, and the call it is (read 2 january)

**`barred.rs`, 102 lines, no finding.** it works out why nothing can be written in a server before
anything is typed, because discord answers every one of these with the same refusal. the rules are
discord's own and they are all right: a timeout first, then membership screening (the pending mark
**and** the server still asking for it, so a server that stopped asking does not keep an old member
shut out), then the exemptions - `LET_PAST` is bit 2 of the member's flags, which is discord's
`BYPASSES_VERIFICATION`; any role at all; or a verified phone, which passes every level - and then
the levels themselves: 4 wants a verified phone, 1 a verified email, 2 an account five minutes old,
3 ten minutes in the server. `left()` rounds up in every unit, so it never says less time is left
than there is, and `said()` says which of the seven reasons it is rather than passing discord's
refusal through.

**`chore.rs`, 171 lines, no finding.** every action on a server, channel or thread as one enum, and
one function mapping it to a method, a path and a body. read against discord's api rather than
against itself: a mute writes `mute_config.selected_time_window` in seconds with -1 for forever, a
channel's own notification level goes in `channel_overrides`, a thread's quiet and pace are
`auto_archive_duration` and `rate_limit_per_user` on the channel, a post's tags are strings, a pin
is channel flag 2, a ring is `recipients: null`, and a block is a relationship of type 2. `Read` is
the one that answers `None`, because reading is the client's own business and not a request.

## the four small ones (read 2 january)

**`update.rs`, 92 lines.** asks `raw.githubusercontent.com` for `main`'s `Cargo.toml`, once, in the
background, six seconds at most, and reads the version under `[workspace.package]` - a crate's own
`[package]` version and a `version =` line before any heading are both refused, and both are tested.
one limit worth knowing: `parts()` wants three plain numbers, so a pre-release (`0.3.0-rc1`) parses
as nothing and `newer` answers false. nobody is told about a release candidate, which is probably
what was wanted.

**`diary.rs`, 62 lines.** nothing is written unless `JANEM_LOG` names a file, and every line goes
through `plain` first, which takes out everything inside double quotes (escaped quotes included) and
every run of more than five digits. the test is the rule: `GET /channels/1180000000000000001 404`
becomes `GET /channels/11800 404`, so five digits of a snowflake survive and the rest do not - a
partial id, never a whole one, and never a token, a name or a message.

**`translate.rs`, 50 lines.** off unless `[translate]` has a `url`; then it posts the text to
LibreTranslate or DeepL, choosing by whether the url contains `deepl.com`, with the key in an
`Authorization` header for one and in the body for the other. with no url configured it answers
**`Ok`** with a sentence saying how to turn it on - which is deliberate and reads well on screen, but
it means a caller cannot tell "here is your translation" from "here is how to configure one".

**`playing.rs`, 152 lines, and one real finding.** it takes `\\.\pipe\discord-ipc-0` with
`first_pipe_instance(true)`, so it cannot take the pipe discord's own client is holding - which is
the whole "stays out of the way" promise, and it is kept. a client's `client_id` has to be all
digits before it is put in a rest path, and the activity that goes on the wire is rebuilt from five
named parts, so `secrets` and the rest of what an app sends are dropped rather than passed on.

the finding: **one app going away clears another app's activity.** `talk` keeps `mine` per
connection, but the thing it writes to is a `watch::Sender<Option<Value>>` shared by every
connection (`playing.rs:68`, `playing.rs:100-102`), and the last writer wins. so with two apps
connected - two games, a game and a music player - whichever disconnects sends `None` and the
"playing" line goes even though the other one is still running and never said to stop. discord's own
client keeps the most recent `SET_ACTIVITY` and clears only when that same client clears. the fix is
small and self-contained: give each connection an id, keep the id of the one that last set an
activity next to the watch channel, and only send `None` on disconnect when the departing
connection is that one. not written tonight because it changes the signature `talk` and both
`listen` functions pass, which is three places to get right without a build.

## The next list - the rest of the drawing modules

Written after write.rs, forum.rs, head.rs and status.rs were read and saturated (1327a41,
7c1942d). Same shape every item: read the file in full, saturate anything that can underflow,
one test that draws it in a pane narrower than the screen gate allows, a doc entry, and a
commit. Nothing compiles before a window, so every test here is written and not run.

1. ui/grid.rs (262 lines, no tests). The title row and the divider arithmetic that every
   pane's width comes from, so a subtraction here is a subtraction everywhere.
2. notify.rs (252, no tests). The toast stack: placement by height, and a stack of them in a
   short window is the case nobody draws.
3. outside.rs (345, no tests). What is drawn over the screen from outside the conversation.
4. media.rs (694, no tests). Picture sizing and the row count it asks for.
5. sharp.rs (1047, no tests). The block-picture pipeline: cell arithmetic on a scaled image.
6. popup.rs rows() (720-988) and typing_line (477-689) - the two big functions in that file
   still unread. rows() has had its seven saturations; read the rest for what it assumes
   about the width it was given.
7. ui.rs's own layout sums. 1992 is `area.bottom() - write::height(...)`, which underflows in
   an area shorter than three rows; find the rest the same way (grep for ` - ` between two
   u16 layout values) and doc each for the interface owner unless it is arithmetic only.
8. The small ones as one batch: plain.rs (65), emoji.rs (126), icons.rs (134), backdrop.rs
   (125), clipboard.rs (58). Read, and write a test wherever there is a pure function.

## The real test counts, taken rather than assumed

Counted with a match on `^[[:space:]]*#\[(tokio::)?test\]` over every file in crates/janem-tui/src,
after write.rs, forum.rs, head.rs and status.rs were done. The next list above was written from
memory and was wrong about four of its eight items; this table is the one to use.

  lines | tests | file
   1381 |    20 | adapter.rs
   8081 |    26 | app.rs
    125 |     4 | backdrop.rs
     58 |     2 | clipboard.rs
    126 |     5 | emoji.rs
    134 |     1 | icons.rs
   2001 |    21 | keymap.rs
    373 |    13 | lib.rs
    362 |     0 | looks.rs
    990 |    24 | markdown.rs
    694 |    13 | media.rs
    304 |     5 | motion.rs
    252 |     9 | notify.rs
    345 |     6 | outside.rs
    694 |     5 | paint.rs
     65 |     1 | plain.rs
  22875 |   498 | run.rs
   1047 |     6 | sharp.rs
    242 |     4 | syntax.rs
    627 |     9 | theme.rs
   3441 |   117 | ui.rs
    443 |     0 | scenery/canvas.rs
    718 |    11 | scenery/mod.rs
   1483 |     0 | scenery/scenes.rs
    201 |     1 | ui/forum.rs
    262 |     4 | ui/grid.rs
    108 |     1 | ui/head.rs
    849 |    10 | ui/login.rs
   1216 |     2 | ui/popup.rs
   1341 |     7 | ui/side.rs
    220 |     1 | ui/status.rs
   1829 |     7 | ui/talk.rs
    195 |     1 | ui/text.rs
    515 |     2 | ui/write.rs

Three files have no tests at all, and they are the whole of what is left: looks.rs (362),
scenery/canvas.rs (443) and scenery/scenes.rs (1483). media.rs has thirteen and sharp.rs six,
so the drawing modules the last list named are done or were never empty; the arithmetic in
media.rs is already careful - every subtraction there is a min or a max(1) first (143, 270,
282, 283) or a saturating_sub (291).

So the list after this one is:

1. looks.rs (362, 0 tests). A look is a recipe of colours; the arithmetic is mixing and the
   rounding at the ends of it, and the file has never been run under a test.
2. scenery/canvas.rs (443, 0). The pixel canvas behind the background scenes.
3. scenery/scenes.rs (1483, 0). The scenes themselves: sizes, positions and the frame the
   animation is on. The largest untested file in the crate after run.rs.
4. sharp.rs (1047, 6 tests). Read what the six cover before adding; the picture pipeline is
   the place a cell count can go wrong silently.

## The 04:00 gate checklist

Written at the end of the night's reading pass. Everything below is unrun: no line written
tonight has been compiled, and no test added tonight has been executed. This is the order to
do it in, so the window is mechanical.

1. `git -C C:\Users\aarav\janem-agent status` - clean, on work/agent-ui, and note the head.
   Nothing tonight should have touched `C:\Github Code etc v2\janem`.
2. Free memory before a build. The machine has 15,677 MB and the 04:45 attempt died at exit 101
   with `0xc0000409` at the janem bin test target link with 1,460 MB free. If it is that tight,
   build the library targets first (`cargo test -p janem-tui --no-run`) rather than the bin.
3. `CARGO_BUILD_JOBS=1`, one cargo at a time, as always. `cargo check` cannot work in this repo
   (`.cargo/config.toml` passes `-C prefer-dynamic -C debuginfo=0`), so a build is the only
   thing that says whether any of this compiles.
4. `cargo test -p janem-tui`. This is the crate every change tonight is in. New tests to expect,
   in the order they are most likely to be red:
   - `the_conversation_in_a_narrow_pane_draws_and_does_not_fall_over` (talk.rs) - draws the
     conversation at twenty columns and at four, which is the most code under test of anything
     added tonight.
   - `the_box_in_a_narrow_pane_draws_and_does_not_fall_over` (write.rs) and
     `a_popup_in_a_narrow_window_draws_and_does_not_fall_over` (popup.rs) - both draw a pane
     narrower than the screen gate allows.
   - `every_scene_paints_a_pane_with_nothing_left_in_it` (scenes.rs) - thirteen scenes, three
     canvas sizes each. The most likely of all to find something, since it is the first time
     any of these scenes has run under a test.
   - `a_page_of_a_list_that_starts_past_the_scroll_does_not_fall_over` (paint.rs) - a page
     starting past the scroll, which used to be a subtraction below zero.
   - `a_canvas_of_no_cells_is_a_pane_resized_to_nothing` and the five in looks.rs - pure, and
     the least likely to be red.
5. Then `cargo test -p janem-discord`, which passed 334 passed, 0 failed, 1 ignored at 06:30.
6. Then the whole gate. Note the standing warning in these notes: a plain `cargo test` does not
   compile six feature-gated voice files, so the workspace gate runs one ignored test, not
   three, and 1,247 is an upper bound rather than a count.
7. A red test from tonight is a finding, not a nuisance. Every one of them asserts that
   something draws without panicking, or a claim the source file makes about itself (a colour is
   readable on its paper, a pattern has a character, the same scene paints the same picture
   twice). None of them asserts a picture, so none of them can be "fixed" by adjusting an
   expectation to match what was drawn.
8. After the gate: item 15 (`granted`, state.rs:1428 and 1495) and item 9 (the nickname
   `ptr::eq` in `pick_profile`) are the two open items on the pending-rework list, and both need
   a build to land.

What tonight added, by file: write.rs 2 tests, forum.rs 1, head.rs 1, status.rs 1, looks.rs 5,
scenery/canvas.rs 6, scenery/scenes.rs 3, paint.rs 1, talk.rs 1. What it fixed: three live
panics (canvas of no cells, `chunks_mut(0)`, and `paint` indexing an empty canvas), one latent
one (a list page starting past the scroll), and eleven saturations across the drawing modules.

## The hole in the gate: what a plain cargo test never compiles

`voice.rs` declares its submodules with feature gates, so a plain `cargo test -p janem-discord`
compiles seven of the thirteen voice files and none of these:

  file          | lines | tests | behind
  camera.rs     |   220 |     4 | camera
  audio.rs      |   467 |     7 | audio
  capture.rs    |   242 |     8 | video
  share.rs      |   327 |     7 | video
  dave.rs       |   494 |    13 | dave
  receive.rs    |   540 |     9 | audio
  sender.rs     |   112 |     0 | audio

That is 48 tests, and the thirteen in dave.rs are the encryption every call depends on.

Two more facts that matter for the gate command:

- `packet.rs` and `pretend.rs` ARE compiled without features, but their contents are gated by
  `#[cfg(feature = "dave")]` - ten sites in packet.rs - so a plain test run exercises the
  no-encryption fallback rather than the code a call actually uses. Their 13 and 5 tests compile
  and pass, which is worse than them not compiling: the number says the packet path is covered
  when what is covered is the stub.
- `watch.rs`, `stream.rs`, `video.rs` and `share.rs`'s internals are gated by `video` the same
  way.

So the gate command should gain one flag, and it needs no toolchain:

  cargo test -p janem-discord --features dave

`dave` is `chacha20poly1305`, `davey`, `openmls`, `openmls_basic_credential` and
`openmls_rust_crypto` - pure Rust, no native code, which is why the feature is separate from
audio and video in the manifest in the first place. It compiles dave.rs's thirteen tests and
flips packet.rs and pretend.rs onto the real path. If it does not compile, that is itself the
finding, and the error will be in the dave path rather than in anything written tonight.

The other two features need a toolchain, and the note is so that the gap is known rather than
forgotten:

- `audio` brings `cpal` and `audiopus` (a vendored libopus, so a C compiler) and adds audio.rs,
  receive.rs and sender.rs - 16 more tests.
- `video` brings `openh264` (built from source, so a C++ compiler) and `xcap`, and `camera`
  brings `nokhwa` on top of video; between them they add capture.rs, share.rs and the gated
  halves of watch.rs, video.rs and stream.rs - 19 more tests.

Until the gate runs with `dave`, the honest description of what the 334 passing tests cover is
"the gateway, the cache, the store and the no-encryption voice control plane". Not the calls.

### The dave flag is a second step, not part of the gate

Run the plain gate first and record its number, then run `cargo test -p janem-discord --features
dave` on its own. If dave is red it must not mask whether the base tree is green: the two
numbers answer different questions, and a single command would answer neither.

And the finding underneath the flag is the one to carry forward, in these words: **a test count
that says the packet path is covered while the stub is what ran.** Thirteen packet tests pass
today without `dave`, and what they pass against is the no-encryption fallback. That makes every
future number from this repo suspect unless the features it was run with are stated alongside
it - so the number to record is not "334 passed" but "334 passed with the default features, and
`--features dave` separately".

audio and video stay a written-down gap. No C toolchain tonight.

## The ranking, redone: production lines per test

Two methods, and they agree about everything that matters. The first counts the lines before the
first `#[cfg(test)]`; the second walks each `#[cfg(test)]` block to its closing brace and counts
the lines inside it as test lines. The second is the better one and is what the numbers below
are, with the caveat that both are line attributions rather than measurements - a brace in a
string inside a test would fool either.

  file              | production | tests | production lines per test
  ui/popup.rs       |      1,157 |     2 | 578
  scenery/scenes.rs |      1,489 |     3 | 496
  ui/write.rs       |        463 |     2 | 232
  ui/talk.rs        |      1,712 |     8 | 214
  ui/status.rs      |        194 |     1 | 194
  ui/text.rs        |        183 |     1 | 183
  ui/forum.rs       |        172 |     1 | 172
  ui/side.rs        |      1,165 |     7 | 166
  sharp.rs          |        822 |     6 | 137
  ui/head.rs        |         86 |     1 |  86
  keymap.rs         |      1,733 |    21 |  83
  paint.rs          |        618 |     6 | 103
  app.rs            |      7,540 |    29 | 260 (or 1,516 and 52 by the other method)

and at the other end: media.rs 36, markdown.rs 29, run.rs 19, notify.rs 18, ui.rs **4** - 440
production lines with 117 tests. The two files I had ranked worst, run.rs and app.rs, are near
the top of the best-covered list once their tests stop being counted as code.

What this changes: the aim was right and the order was wrong. The thinnest file in the crate is
**ui/popup.rs**, 1,157 production lines with two tests, and it is the file where tonight's
reading stopped at `draw` and left `rows()` (720-988, 268 lines) and `typing_line` (477-689, 212
lines) unread. That is where the next read starts, and it is worth more than any further pass
over app.rs.

The general lesson, written down because I got it wrong twice tonight: a file's length says
nothing about how much of it is code, and `Get-Content | Measure` plus a grep for `#[test]`
measure two different things. The number to rank by is production lines per test, and it has to
be computed rather than estimated.

## The sweep, closed: every drawing module read, and what it found

One page, so nobody has to reconstruct it from twenty commits.

Read in full, with the question "what value here came from a size, a count or an index that
something else decided": write.rs, forum.rs, head.rs, status.rs, side.rs, login.rs, paint.rs,
talk.rs, adapter.rs, ui/popup.rs (rows and typing_line included), sharp.rs, scenery/canvas.rs,
scenery/scenes.rs, scenery/mod.rs, looks.rs, text.rs, keymap.rs, grid.rs, notify.rs, outside.rs.

**Six that were real, and are fixed:**

- `Canvas::new` with no cells reached `chunks_mut(0)` - a pane dragged to nothing, a panic
  mid-frame. 1cd8831.
- `scenes::paint` then indexed that empty canvas through `Canvas::once`, which divides by the row
  width - the same fault one layer up. 7a5261f.
- `long_list` subtracted `first` from the scroll offset, which held only because its one caller
  recomputed the offset immediately before handing the page over. cf8b1f4.
- popup's `rows()` asked `items.len() - 1` of a list that can be empty, and the viewer took
  `hints.len() - 2` of a list that can be shorter than three. 5fed7da.
- popup's viewer took `card.x + 2` off a card that can be narrower than four, before the check
  that would have caught it. ea06401.
- popup's `typing_line` put its shelf three rows above a card that can be shorter than three, and
  its words one cell inside a card with no width. 3addf96.

**Eleven more of the same shape, saturated where they were safe by luck:** seven in write.rs's
box and its count margin (1327a41), three in talk.rs's conversation (bdea321), one in sharp.rs's
mark numbering (0875cb5). Plus two in ui.rs that the interface owner asked for (111b128), and the
channel cursor in app.rs left alone on an empty list rather than relying on a distant early
return (05ef69b).

**And the files that were careful already**, which is the majority and is worth recording as such:
side.rs, login.rs, adapter.rs, forum/head/status, grid.rs, notify.rs, outside.rs, text.rs,
keymap.rs, paint.rs's outline and frame, sharp.rs's `part()` clamp, and scenery/mod.rs's distance
transform, which guards every one of its eight neighbour steps with the bound that makes it safe.

Two things in the scenery worth knowing for any change there: `scenery/mod.rs` divides by
`size.0` in three places (379, 405, 413), and is safe only because an area with no width makes
every vector it walks empty first; and the picture pipeline's slices are in bounds only through
`part()`'s clamp and the fact that `find()` sees nothing but runs of marks inside the frame.

Not read yet, and all well covered by existing tests: markdown.rs (690 production lines, 24
tests), theme.rs (470/9), keymap.rs (1,733/21), run.rs (9,585/498), app.rs (7,540/29), ui.rs
(440/117), syntax.rs (172/4), motion.rs (238/5), scenery/mod.rs's settle (484/11 in the file).


## A field that describes something else

The rule this page keeps running into: a field in `App` that names something - a cursor, a
selection, an index, an id - is true of the thing it was set from, and nothing keeps it true
when that thing changes. Two ways it goes wrong, and where each is fixed.

**A cursor into a list that the same pick also narrows.** `App::post_index` counts rows of
`snapshot.posts`, and `snapshot.posts` is `all_posts` filtered by `post_filter` in
`App::sift_posts` (`app.rs:5976`). The filter key (`run.rs:4095`) does three things in one
place: set the filter, `sift_posts()`, and put the cursor at the top with `older_dry` reset.
The tag row in the actions list (`run.rs:8575`) did only the first, so picking `tag: solved`
from the list left every post on screen under a row that said "(now)", and left `post_index`
counted against the wider list for the next page that was asked for. Fixed at `run.rs:8575` by
doing the same three steps, with the comment saying why they belong together. A test states it:
`a_tag_picked_from_the_list_narrows_the_posts` (`run.rs`), which is the only test that picks a
tag row and asserts what the list shows afterwards.

**A cursor that is an index rather than a name, where the list can change under it.** The
place this is done right, for contrast: when the server speaks about a voice channel,
`run.rs:376` takes the `user_id` of the row under the cursor *before* rebuilding
`voice_members`, then finds that same person in the new list (`run.rs:412-413`), so the cursor
stays on the person rather than on the row number. `App::naming_folder` is the other shape -
an index into `folders` held across a prompt (`run.rs:6656`, spent at `run.rs:4691`) - and it
is safe only because nothing reorders or deletes a folder while that prompt is open. If folder
deletion ever becomes reachable from a prompt, that index has to become an id.

**Checked and sound, so a later change does not have to redo it:** `voice_index` is clamped on
every move and every handler that acts on a member uses `.get(...)` and bails
(`run.rs:3947`, `3959`, `3967`); `viewer_at` is re-checked against `viewer_files()` on every
step and `show_file` (`run.rs:3354`) refuses an index that is not there, saying which end it
ran into; `channel_filter` and `post_filter` are strings the list is derived from each frame,
so they cannot describe a list that no longer exists.


## The window order, as it now stands

Changed by main at 03:25, and it supersedes the order in the checklist above:

1. the plain gate, unchanged, recorded on its own (`cargo test -p janem-tui --no-run`, then
   `cargo test -p janem-tui`, `cargo test -p janem-discord`, the workspace gate)
2. **the `scenery/mod.rs::settle` panic, with the build in hand** - a panic reachable by dragging
   a window outranks a set of tests that have never compiled, and `settle` runs every frame, so a
   size change is the normal case rather than a corner. Fix it as the shape at the end of
   `docs/ui-pending-rework.md` says (clamps *and* the off-buffer test feeding `leaving`), and add
   the test that resizes the pane under a home that is already placed.
3. `cargo test -p janem-discord --features dave` as its own run
4. items 15 and 9, behind all of the above


## Five fixes with no tripwire, and where each test goes

Checked by reading each commit's own diff for added `#[test]` lines rather than the message. The
rest of tonight's fixes carry one; these do not.

1. `5fed7da` - `ui/popup.rs`, `rows()` asking `items.len() - 1` of an empty list, and the viewer
   taking `hints.len() - 2` of a short one. Test: an overlay with no items drawn through the same
   frame dump as `a_popup_in_a_narrow_window_draws_and_does_not_fall_over` (`ui/popup.rs:1204`).
2. `ea06401` - the viewer taking two off a card narrower than four. Test: a card of width 3 with
   the viewer up, drawn and inspected for its title line.
3. `3addf96` - `typing_line`'s shelf and its end-of-line. Test: a card of height 2 and width 2.
4. `0875cb5` - `sharp.rs:275`, `marks[usize::from(*number).saturating_sub(1)]`. Test: a `Sharp`
   that is `on()`, `known` holding a nought for one key, `number_of` with that key, asserting it
   returns `Some(0)` and that `marks[0]` is the new mark rather than a panic. `marks` is non-empty
   whenever a nought is in `known` (every insert pushes first), which is why index 0 is safe there
   and why the test has to set both.
5. `50a3258` - `adapter.rs`, an embed card's budget subtracting below zero. Test: an embed whose
   fields and footer together want more than the card, asserting the last line is not lost.

The four popup ones share one fixture; the sharp one is a number rather than a frame and is the
cheapest. None of them has been run - the window is the first time.


## The gate's numbers, counted on this tree (2 January, 04:19)

`docs/window-0400.md` does not exist - the checklist lives in this file, at "the gate" and at
"the window order, as it now stands" near the end. Its numbers were written across several
heads and none of them was measured on tonight's tree: 334 appears twice, 344 once, 354 twice,
"about 1,244" once, 1,247 once, and 805/327/2 from an older head (`7648c69`). They cannot all be
right and they are not what the gate should be judged against.

Counted from the source at `22ffa9f`, by attribute, across every `.rs` in each crate:

| crate | `#[test]` | `#[tokio::test]` | total | `#[ignore]` |
| --- | --- | --- | --- | --- |
| janem-tui | 863 | 0 | **863** | 0 |
| janem-discord | 362 | 72 | **434** | 3, of which 1 compiles in a plain run |
| janem (bin) | 2 | 0 | **2** | 0 |

**janem-tui has no `[features]` table, so 863 is the number a plain run should report**, and it is
the one number in this checklist that can be predicted exactly.

**janem-discord cannot be predicted and must be read off the run.** Its default features are
`keychain` alone; `audio`, `video`, `camera` and `dave` are off by default, and 63 `cfg(feature)`
lines sit across the crate. The 434 attributes are therefore more than a plain run compiles -
434 minus the previously recorded 354 is the size of the gated remainder, which is why the plain
run's number and the dave run's number answer different questions.

So the rule for the gate, replacing every number written here before:

- write down what each run prints, in its own line, with its features named;
- compare nothing to an old count except janem-tui's 863, and if that is not 863, a test was
  added or removed by somebody else and the number is still the truth, not a failure;
- the dave run's number is compared to the plain run's number from the same sitting, and the
  difference is what `--features dave` adds.

Per file, tonight's additions: `run.rs` 498 -> 501, `app.rs` 29 -> 30, `ui/popup.rs` 2 -> 4,
`sharp.rs` 6 -> 7.


The three `#[ignore]` are `qr_login.rs:375` ("talks to discord"), `voice/capture.rs:221` and
`voice/share.rs:269` ("reads the real screen"). The last two live in the voice tree, which is
behind `audio` and `video` and is not compiled by a plain run - so **a plain `cargo test -p
janem-discord` should report one ignored**, which is what the older entries in this file say, and
the number to be suspicious of is three.

## Measured on this tree, 2 January 06:55 (head 649b4f5)

Read off the runs, not predicted. Each line names its features, because they answer different
questions.

| run | features | result |
| --- | --- | --- |
| `cargo test -p janem-tui` | none - the crate has no `[features]` table | **863 passed / 1 failed / 0 ignored** |
| `cargo test -p janem-discord` | default, which is `keychain` alone | **361 passed / 0 failed / 1 ignored** |
| `cargo test -p janem-discord --features dave` | `keychain` + `dave` | **380 passed / 0 failed / 1 ignored** |

The plain run reports one ignored, as it should. The dave run adds 19 tests over the plain one and
nothing else: 380 - 361 = 19, and the ignored count does not move.

The one red is `run::tests::a_list_opened_from_the_settings_is_drawn_over_them`. It is the named
gap at the end of `docs/ui-pending-rework.md` and not a regression: the form is kept under a list
only when it is a Profile card (`ui.rs:172-182`) and the settings are a drawer. It stays red until
the UI owner picks one of the two ways out written there.

### The six janem-discord failures, and what closed each

They were all red at `79bb32c` (355 passed / 6 failed / 1 ignored). None was closed by loosening an
assertion.

- `client::tests::a_vote_and_a_sticker_answer_the_nonce_they_were_sent_with` - `2290a04`. Both arms
  did answer the nonce. The mock answered every request with the body `null`, so the sticker's REST
  call could not parse a message, the Err arm fired, and the test never reached the arm it was
  written for. The mock now answers `POST /channels/7/messages` with the message discord answers a
  sticker send with, so the Ok arm is what runs. Accepting either answer kind instead would have
  gone green on the old code.
- `state::tests::a_channel_that_lost_its_top_says_there_is_more_above` and
  `state::tests::asking_above_the_oldest_and_finding_nothing_is_the_beginning` - `0e0ad0d`, one bug.
  `keep_message` popped the front to make room and never set `above`, so `more_above` stayed false
  and nothing would have offered to fetch what went off the front. `trim` and `make_room` already
  set it; `keep_message` was the one path that did not.
- `state::tests::a_server_too_big_to_send_its_list_in_full_is_still_believed` - `0e0ad0d`. A member
  list from a server too big to send its members any other way carries the presence beside the
  member, and it was read from inside it, so every account in such a list read as offline. Both
  shapes are read now, which is why the older test that puts it inside still passes.
- `state::tests::a_server_that_is_left_takes_everything_about_it` - `0e0ad0d`, the fixture. It built
  `Cache::new()` with no READY, so the cache did not know its own id and could not tell that
  `ringing: ["1"]` was about it. The code was right; the fixture now says who the account is.
- `voice::stream::tests::a_share_the_server_never_answers_is_given_up_on` - `6639341`, the fixture.
  It accepted the connection and dropped the socket, which is hanging up rather than staying silent:
  on Windows the client gets a reset (10054) and a different failure than the one asserted. It now
  holds the socket open and says nothing, and the assertion is unchanged.

### The unused `rand`

`crates/janem-discord/Cargo.toml:44` declared `rand` and nothing in the crate mentions it, under any
feature: the only randomness in the crate is `getrandom::SysRng` in `qr_login.rs`, and the dave run
printed the same manifest warning as the plain one. Removed in `c3da5c2`; the next run of either
feature set confirms the manifest still resolves.


### After the doc work, same night (head c418dfa)

- `cargo test -p janem-tui`, alone on a clear machine, at `1389f28`: **863 passed / 1 failed / 0
  ignored**. The one red is the settings gap above. `9dda027`'s unused-mut fixes compiled: there is
  no `does not need to be mutable` warning anywhere in that build.
- `cargo test -p janem-discord` at `c418dfa`: **363 passed / 0 failed / 1 ignored**. That is the
  361 from `6639341` plus the two `each` tests that moved in from `tests/pending`. A third moved
  with them and was dropped in `c418dfa`, because the module above already held the same promise
  with a better fixture (`Each<Role>` at `model.rs:1315`); the two that stayed are the ones nothing
  held - a list that is absent is empty and not an error, and a list that is not a list is an error
  and not a panic.
- neither manifest prints a warning now. `rand` came out of the crate in `c3da5c2`, which moved
  cargo's complaint up to the workspace, and out of the workspace in `0817881`, with `Cargo.lock`
  following in `c418dfa`.
- `crates/janem-discord/tests/pending/` holds `has_image.rs` and `sequencer_count.rs`, each with the
  condition that blocks it written down in that directory's README.


### At 0959d01, the head the night ended on

Every number below was read off a run at this head, not carried over from an earlier one.

| run | features | result |
| --- | --- | --- |
| `cargo test -p janem-tui` | none - the crate has no `[features]` table | **863 passed / 1 failed / 0 ignored** |
| `cargo test -p janem-discord` | default, which is `keychain` alone | **363 in the library, 2 in tests/has_image.rs, 0 failed, 1 ignored** |
| `cargo test -p janem-discord --features dave` | `keychain` + `dave` | **384 in the library, 2 in tests/has_image.rs, 0 failed, 1 ignored** |

The one red is still `run::tests::a_list_opened_from_the_settings_is_drawn_over_them`, the named
gap above, at `run.rs:10320`. No build at this head printed a warning: the `rand` one is gone from
the crate and the workspace, and the unused-mut ones from the tui fixtures.

What moved between `6639341` and `0959d01`, and why:

- `c3da5c2`, `0817881`, `c418dfa` - `rand` out of the crate, then out of the workspace, with
  `Cargo.lock` following. The crate's only randomness is `getrandom::SysRng` in `qr_login.rs`.
- `0817881`, `c418dfa` - the `each` tests moved from `tests/pending` into `model.rs`'s own test
  module, minus the one that was already held a module above as `Each<Role>`.
- `55305d0`, `ba0150d` - `has_image` moved up to `tests/`, and its second test was wrong as
  drafted: it expected `has:image has:file` to reject a picture, and a picture is a file. It holds
  the pair that really differs now, a file that is not a picture.
- `0959d01` - the sequencer's two numbers are held apart in `voice/packet.rs`'s own test module.
  Those tests only compile under `--features dave`, which is why adding them moved the dave number
  and not the plain one.
- `tests/pending/` has no drafts left. Its README records where each of the four went and what it
  took to move it.


### Correction, 08:13: the plain number and the sequencer tests

Two things in the section above were wrong, and the run at `e5a8c2d` is what showed them.

1. The plain row said 363 in the library, and the section claimed every number was read at
   `0959d01`. The plain run was read at `c418dfa`, before `0959d01` added the sequencer tests. At
   `e5a8c2d` the plain run prints **366 in the library plus 2 in tests/has_image.rs**, which is the
   363, plus the two sequencer tests, plus the one the invite added.
2. The sequencer tests are not dave-only. `voice/packet.rs` compiles in a plain run, so its tests
   run in one, and the line above that says they moved the dave number and not the plain one is
   wrong. What is true: `--features dave` adds 19 tests over plain, and it did so both before and
   after the sequencer tests landed (21 apart while the plain number predated them, 19 now).

Read at `e5a8c2d`, which is the head that adds the invite:

- janem-discord plain: **366 in the library + 2 in tests/has_image.rs**, 0 failed, 1 ignored.
- janem-discord `--features dave`: **385 in the library + 2 in tests/has_image.rs**, 0 failed, 1
  ignored.

The lesson is the one this file keeps relearning: a number is only true of the head it was read at,
and a table that mixes heads is a table that lies by accident.

