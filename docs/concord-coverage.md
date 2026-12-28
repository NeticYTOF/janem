

# coverage

every row of the feature inventory, judged against the code of this repository by reading it.

- **implemented**: the behaviour is there, though it may look or be reached differently
- **partial**: some of it is there, and the note says what is missing
- **absent**: nothing does it

`tui/` is `crates/janem-tui/src/`, `discord/` is `crates/janem-discord/src/` and `bin/` is
`crates/janem/src/`. a name after a file is the function, type or value in it that carries the
behaviour. nothing here was tried against discord itself: the verdicts are about the code.

## AUTH

| id | verdict | where, or what is missing |
| --- | --- | --- |
| AUTH-001 | implemented | `discord/sign_in.rs` SignIn::walk and SignIn::enter, `tui/ui/login.rs` |
| AUTH-002 | implemented | `discord/sign_in.rs` SignIn::enter, `tui/run.rs` login_key |
| AUTH-003 | implemented | `discord/sign_in.rs` `SignIn::about` says which field a complaint is about, and `tui/ui/login.rs` draws it under that field: the token, the email or phone, the password, the code. 1cdaeca |
| AUTH-004 | implemented | `discord/sign_in.rs` SignIn::enter and SignIn::back, `discord/password_login.rs` read_login |
| AUTH-005 | implemented | `discord/sign_in.rs` SignIn::enter and SignIn::back, `discord/password_login.rs` check_code |
| AUTH-006 | implemented | `discord/qr_login.rs`, drawn by `tui/ui/login.rs` |
| AUTH-007 | implemented | `discord/password_login.rs` CAPTCHA is said as the refusal, and nothing tries to solve it |
| AUTH-008 | implemented | `discord/sign_in.rs` SignIn::field takes nothing while a request is out, SignIn::back stops it |
| AUTH-009 | implemented | `discord/sign_in.rs` Secret and SignIn::wipe |
| AUTH-010 | deliberate | `discord/auth.rs` keeps the session in the platform's secure storage and says why there is no second mode: "there is deliberately no second option. a session written to a file, a log, ...". concord has a file mode; janem does not on purpose |
| AUTH-011 | deliberate | `bin/main.rs` `load_token` reads the platform store and nothing else. concord also takes a token from the environment; janem does not on purpose, and the doc comment says why: "one place a session lives, so there is one place to look when it should be gone". an environment token would also be readable by every process the client starts |
| AUTH-012 | implemented | `bin/main.rs` Action::SignOut forgets the token and the account, `Outcome::SignOut` closes the session and puts the sign-in screen up with no restart asked for, and the row is on your own profile card as well as in the settings, asking twice from whichever list it was pressed in |
| AUTH-013 | implemented | no saved session opens the sign-in screen; a keychain that will not open, a session discord refuses when the client starts, and a session refused while it is running all put that screen up with the reason (`bin/main.rs`, `Outcome::Refused`, `Connection::AuthFailed {{ reason }}`), and a session that could not be forgotten says so rather than being tried again next start |
| AUTH-014 | implemented | `discord/password_login.rs` sends both headers concord sends on a login: `X-Super-Properties` (base64 json saying what the client is) and `X-Fingerprint`, asked of `POST /api/v9/experiments` once a run and kept. the QR flow keeps its own fingerprint from the handshake. a login that cannot fetch one is sent without it rather than held up |

## SHELL

| id | verdict | where, or what is missing |
| --- | --- | --- |
| SHELL-001 | implemented | `tui/ui/head.rs` draws the one line over the four panes (name, version, a newer version, the deafened mark); `tui/ui.rs` main lays out header, panes, status |
| SHELL-001a | implemented | `tui/ui/grid.rs` Grid::of keeps forty columns for the conversation and takes from the lists first |
| SHELL-002 | implemented | widths are kept by `tui/app.rs` remember_channel_width, remember_member_width and remember_rail_width; `H` hides and shows a list (`App::toggle_pane`, `Grid::without`), kept in `ui.hidden` |
| SHELL-003 | implemented | `tui/app.rs` focus_next by tab, h and l, and the arrows; `1`-`4` focus the four panes (`tui/run.rs`), and a poll under the cursor takes the digit first |
| SHELL-004 | implemented | `tui/run.rs` resize_pane on `<` and `>` and alt+h / alt+l, dragging any of the three edges, and the `servers wide` settings row |
| SHELL-005 | implemented | `tui/ui/status.rs` says the name, the connection, the call and the keys; the version, the new-version notice and the deafened mark are on the header line (`tui/ui/head.rs`) |
| SHELL-005a | implemented | `tui/ui/status.rs` draw fits the connection's reason to the room it has |
| SHELL-006 | implemented | the window stays open with everything in it, and says why it cannot do anything: the foot reads `offline: <reason>` in the danger colour (`tui/ui/status.rs`), the conversation carries `offline - nothing new will arrive` (`tui/ui/talk.rs`), the people list says `presence is old` (`tui/ui/side.rs`), and a send keeps its words and says it is not connected. framed at 80x24 from `--state offline`; the window staying open is tested |
| SHELL-007a | implemented | `tui/run.rs` dispatch asks first, with y and n as keys |
| SHELL-007b | implemented | `tui/run.rs` dispatch on Dismiss leaves a thread, then a forum, then goes back a pane, and a pin list is a level of its own: the message a pin jumped to goes back to the pins rather than to the channel, and the esc after that puts the list away. tested by `a_pin_jumped_to_goes_back_to_the_list_it_came_from` |
| SHELL-007c | implemented | `tui/run.rs` dispatch opens a server, a channel or a person, and enter on a message that has a thread opens the thread (`open_thread`), with the menu still on the key that asks for actions and left on a message with no thread; tested by `enter_on_a_message_opens_its_thread_and_the_rest_keep_the_menu` |
| SHELL-007d | implemented | `tui/run.rs` load_older and at_a_gap, from single steps and half pages |
| SHELL-007e | implemented | search on `/`, and tab on the box walks three places: the channel being read, the whole server, and the people in it, with the box saying which while it is on. over the people the list is the member list, narrowed as the words are typed with nothing asked of discord, and the one picked is opened. frame: `--state ready --overlay search --press 'tab tab'` at 80x24 and 140x40. tested by `the_search_box_can_be_turned_to_the_people` |
| SHELL-007f | implemented | `tui/keymap.rs` Keymap::leader_step reaches the settings, the inbox and the switcher, and `l` draws the screen again (`DEFAULT_LEADER`, tested by `the_leader_can_draw_the_screen_again`). your own card has a chord of its own, `ctrl+x p` (`open_own_card`, tested by `ctrl_x_then_p_opens_your_own_card_from_anywhere`): the plain alphabet is full, so it is a chord, and it opens the card `enter` opens on your own row and asks for the profile the way that path does. hiding and showing a pane is `H` on its own pane, not a leader letter |
| SHELL-007g | implemented | v joins and leaves, s shares, ctrl+t opens the microphone, alt+m deafens and undeafens (`Command::SetDeaf`, kept in `ui.self_deaf`) |
| SHELL-007h | absent | the settings are one list with headings over its parts - you, look, messages, sound and alerts, keys, about - rather than a dialog with a section list down one side, `tui/app.rs` OverlayKind::Settings and `settings_group`. f53dfc9 |
| SHELL-007i | implemented | the settings are `,` and ctrl+n, the switcher ctrl+p, the command palette ctrl+k and the notifications ctrl+i (`tui/keymap.rs` defaults) |
| SHELL-007j | partial | the message actions, marking a server read, following the thread under the keys (`w`, the row that says "tell me when it moves", which rings and unrings) hushing the server or channel (`x`, which opens the same lengths the row list opens) and closing the thread (`ctrl+x t`, a chord because no plain letter is left) have keys of their own, and the palette and the keys overlay list them. missing: the rest of the server, channel and thread actions, which are only in their list. the keys overlay is a searchable list, so the frame that shows the row is the overlay typed into: "f o l l o w" narrows it to `w follow the thread under the keys, or stop following it` |
| SHELL-008 | implemented | `ctrl+l` (`Binding::Redraw`, `Action::Redraw`) clears the terminal, forgets the sharp cache and the worn rows, and draws from the state again. it is in the keymap file and in the palette like every other binding |
| SHELL-009 | implemented | the leader window lists its actions under named groups, one run per place they work (`tui/app.rs` leader_rows sorts by `Binding::group`, leader_groups names each run, `tui/ui/popup.rs` draws the heading), tested by `the_leader_window_is_runs_of_rows_under_their_own_names`; the frames at 80x24 and 140x40 show the `message` heading over its rows |
| SHELL-010 | implemented | `tui/keymap.rs` `Keymap::leader_step` takes up to three keys and ctrl+x pairs. an element is a letter or a key written the way a key is written, so a chord can begin with ctrl+x or f2: the leader window writes such a key instead of closing on it, and the `[leader_chords]` reader takes one. the defaults are unchanged. tested by `a_leader_chord_can_begin_with_a_key_that_is_not_a_letter` |
| SHELL-011 | implemented | an empty list turns an action off, and the key that closes a box cannot be taken away with nothing in its place: `tui/keymap.rs` from_toml puts esc back on `dismiss` and says why, and a key that fires two bindings is named in a warning rather than left to win quietly. tested by `the_key_that_closes_a_box_cannot_be_taken_away` |
| SHELL-012 | implemented | `tui/ui/talk.rs` notice is a card as wide as its words, and its edge is drawn in the colour of what it is: `tui/app.rs` `Notice::{Said,Done,Wrong}` through `App::say`, `App::done` and `App::wrong`, which every place that carries bad news uses. a window too small for the card says it on one line over the conversation, and one with no conversation on screen says it in the foot. 3503b46, 5b56dd7, c6124cb |
| SHELL-012a | implemented | a newer notice takes the place of the older, `tui/app.rs` `age_notices`, and it brings its own kind; the same words said again start their own clock too, which `App::say` marks. 6d65e23, dbc4719 |
| SHELL-013 | implemented | `tui/ui/talk.rs` nothing_said draws seven bars of uneven length that breathe while the connection is not ready and the channel has nothing in it. framed at 80x24 from the new `loading` dump state |
| SHELL-013a | absent | there is no such figure to keep still |
| SHELL-014 | partial | `tui/run.rs` mouse_event picks on a click, opens the actions on a right click over a message, and a right click on a person opens that person's menu (which it did not before). a double click on a message replies to it, on purpose. missing: a double click that opens like enter instead of replying |
| SHELL-015 | implemented | one click opens a server, a channel or a person, and a setting turns that off so a click only puts the cursor on the row: the second click or enter opens it. framed at 200x50 |
| SHELL-016 | implemented | `tui/run.rs` key_press gives every key to the popup while there is one, OverlayKind::typed and OverlayKind::filters say what letters do |
| SHELL-016a | implemented | `tui/app.rs` App has one overlay at a time |
| SHELL-016b | partial | a form is a run of prompts and choices, each in place of the one before, and a list opened from the settings or the card leaves the form under it and comes back to it on escape (`App.back_to`). a list opened from a form can be framed now (`--overlay form-list`, which puts the settings form aside and opens the accounts list over it). what the frames show: at 80x24 the list covers the pane and no corner of the form shows, which is right; at 140x40 the form is drawn under the list and the two boxes leave three stacked bottom edges at the right, which is the stray corners this row was about and is still to fix |
| SHELL-017 | partial | `tui/run.rs` overlay keys walk by row, by page, and home and end reach the first and last row (the tests at 9385 and 17749 walk them). missing: scopes of their own in the keymap |
| SHELL-018 | implemented | `tui/keymap.rs` defaults: `MoveDown` and `MoveUp` are on down and up, so the arrows move wherever the keys are, and `SuggestNext`/`SuggestPrev` keep them moving inside the line being typed in. ctrl+n is the settings and ctrl+p the switcher, so neither is a second way to move. tested by `the_arrows_step_the_status_and_the_history_where_they_sit`, `a_line_to_type_in_takes_every_letter_and_the_arrows_walk_the_list`, and the keymap's own `the_defaults_are_what_the_help_says` |
| SHELL-019 | implemented | `tui/app.rs` overlay_for builds OverlayKind::Keymap out of the keymap in use |
| SHELL-020 | implemented | `tui/keymap.rs` Keymap::leader_step narrows the window to what can still come |

## POPUP

| id | verdict | where, or what is missing |
| --- | --- | --- |
| POPUP-001 | implemented | OverlayKind::Actions walks, picks and has a key on each row, and q puts a list away rather than the client: a box that takes letters keeps them, and one that does not closes (`tui/run.rs` handle_key). a row that would change nothing is offered dimmed rather than dropped: `as_it_stands` marks it, the popup draws that label faint, and `pick_chore` refuses it with "that is what it already is", while a row that means nothing for the thing under the keys still never appears. tested by `q_puts_a_list_away_rather_than_the_client`, `a_row_that_would_change_nothing_is_offered_dimmed` and `a_dimmed_row_can_be_read_but_not_picked` |
| POPUP-002 | implemented | `tui/run.rs` chores puts one row, "mute for", and that row opens the lengths in the same box (`mute_rows`, `pick_chore`) |
| POPUP-003 | implemented | the rooms are a step of their own: picking a row that starts "move " opens the rooms where it was, and escape comes back to that list. 2a7a459 |
| POPUP-004 | implemented | the mute lengths and the news levels are each one row that opens a step of its own (`mute_rows`, `news_rows`), and the level that holds says "(now)" |
| POPUP-005 | implemented | enter opens the card (`tui/run.rs` 3239) and a right click opens the menu on the same person, so the two halves of what a person is are both reachable. e59628e |
| POPUP-006 | implemented | OverlayKind::Links filters as you type and enter opens the browser |
| POPUP-007 | implemented | `tui/run.rs` ask_first offers it as the list with two rows, "no" and "yes, <the thing>", with y and n on the rows, and tab moves between the two answers without a walk down the list (the arm is guarded on RowActions with `chore_asked` set, because that is when the list is the question); tested by `tab_moves_between_the_two_answers_of_a_question`, and the frames at 80x24 and 140x40 show the cursor on "yes, leave the server" after tab |
| POPUP-008 | implemented | OverlayKind::Confirm for a deletion, resting on no, and pinning a message asks first through `ask_first` (`tui/run.rs`, the pin row): the question names what it is about, no is where the cursor starts, and unpinning puts it back without a question. tested by `the_pin_row_pins_and_the_same_row_unpins` |
| POPUP-009 | implemented | `tui/run.rs` ask_first |
| POPUP-010 | implemented | leaving asks first, and `tui/run.rs` ask_first puts the name in the question: "leave the server Wintergarden?". 39b8927 |
| POPUP-011 | implemented | the same question, with the group's name in it, from the selected row. 39b8927 |
| POPUP-012 | implemented | deleting a thread asks first, and the row says "delete the post" when what is under the keys is a post in a forum |
| POPUP-013 | absent | the settings are one list and open directly. the parts of it are named over their rows since f53dfc9, but there is no section list to move down |
| POPUP-014 | implemented | OverlayKind::Settings turns a row on enter and saves at once, and every row with levels moves with left and right where it sits: pictures steps auto, blocks, sixel, kitty and iterm2 (`app.rs` cycle_pictures), and status, notifications and messages kept step through their own levels (`app.rs` step_choice), the cursor staying on the row. status still sends the presence to discord. `the_arrows_step_the_status_and_the_history_where_they_sit`, `the_arrows_step_the_pictures_row_and_keep_the_cursor_on_it` |
| POPUP-015 | implemented | the settings have a `talk key` row: it opens a box that says what the key is, takes the next key pressed, and writes it back to `keymap.toml` through `Keymap::save`, so the key is changed in the app and the file stays the one place it is kept. escape keeps the key that is there. tested by `the_talk_key_can_be_pressed_in_the_settings`, framed at 80x24 and 140x40 |
| POPUP-016 | implemented | the picture viewer draws across the whole window rather than in the pane (`tui/ui/popup.rs` draw_picture takes the frame's area and leaves only the status line), so there is no full screen left to toggle into; z toggles between fitting and 2x or 4x (`Binding::ZoomToggle`), and viewer_key walks the files, saves, opens and copies the link. framed at 80x24 |
| POPUP-017 | implemented | `Ask::Person` answered by `discord/ask.rs` person_rows as a list that walks |
| POPUP-018 | implemented | your own card opens a prompt for each field, and it is a form with two halves: `tab` asks the other one, and the account's own fields and the ones this server keeps are never on the screen together (`App.card_here`). `sign out` is a row of it, and asks before it goes. a picture is set from a path, and the prompt takes that path pasted: a prompt is one of the boxes a paste lands on (`run.rs` `paste`, tested by `a_pasted_path_lands_on_the_picture_prompt_and_is_the_one_that_is_read`), with the line break a copy leaves behind taken off. a picture itself cannot ride on a terminal clipboard, which carries text; the path to one can, and that is what the row takes |
| POPUP-019 | implemented | the status is OverlayKind::Choice, and a list opened from the profile keeps the profile under it (`App::back_to`, set in `open_overlay` for Choice, Colours, Theme and Looks from the settings or the card), so escape comes back to the card; tested by `a_list_opened_from_the_profile_comes_back_to_the_profile` |
| POPUP-020 | implemented | OverlayKind::Reactions filters, picks and pins with ctrl+f, and 1-9 gives the reaction on that row (`run.rs` KeyCode::Char digit arm, `pick_reaction`); a digit past the end says the row is not there. `a_digit_gives_the_reaction_on_that_row` |
| POPUP-021 | implemented | a digit votes at once, and on a poll that takes several a second digit adds a vote rather than replacing it (`discord/state.rs` `votes`), and a digit on the answer already picked takes it back; the line of an answer you picked says "- your vote" (`tui/adapter.rs`). the answers are also a list of their own, `OverlayKind::Poll`, opened from `vote on the poll` in the message's actions: space ticks the row under the cursor and the list stays up, the rows read `[x] ship it` and `[ ] ship it later`, and the last row counts the ticks and sends them together (`Action::VotePollMany`, one command per answer, tested by `a_poll_is_ticked_in_a_list_and_sent_all_at_once`). frame: `--overlay poll` at 80x24 and 140x40 |
| POPUP-022 | implemented | `Ask::Reactors` lists them, enter opens the person, and putting their actions away puts the list back where it was (`App::back_to`) |
| POPUP-023 | implemented | OverlayKind::Debug shows the facts and then the last eight lines of the log, read once as the box opens: `tui/app.rs` log_lines, `discord/diary.rs` writes it when JANEM_LOG names a file. framed at 160x50 |
| POPUP-024 | implemented | OverlayKind::Keymap |
| POPUP-025 | implemented | OverlayKind::Switcher filters and picks, the caret moves in the line with the arrows, home and end, delete takes out what it is on (`Overlay::move_cursor`), and ctrl+c quits janem from anywhere, a box being open included (`handle_key` returns before anything else looks at the key) |
| POPUP-026 | implemented | OverlayKind::Inbox, where tab changes how much it covers: everywhere, or one server, with the title saying which. `A` marks the row under the cursor read: it acks that message's channel up to it and puts the list away (`Action::Ack`), tested by `a_row_marked_read_in_the_inbox_acks_that_message_and_puts_the_list_away`. the list is only ever what waits to be read, and `InboxRow::quiet` marks the rows that were deliberately not brought up, so a tab for "what is unread" has no second set to narrow to. that tab stays out by his decision (2026-12-28): the two tabs it has are the two questions the list can answer |
| POPUP-027 | partial | OverlayKind::Search is one line that takes filters as words, the caret moves in it (`Overlay::at`), and tab turns the box to the whole server, where enter asks it (`App::search_all`, `pick_overlay`), and the found list says where it looked (`App::answers_scope`). missing: separate fields to tab between |
| POPUP-028 | partial | `tui/run.rs` gif_enter searches and picks, and enter on a search that came back with nothing asks again rather than doing nothing (`gif_enter`). missing: the strip of titles. it stays missing on purpose: the picker only searches and trends (`discord/src/gifs.rs` asks tenor through discord's api), a category strip needs a categories endpoint that is not in the code and that nobody here has confirmed, and guessing an api shape is worse than an open row |
| POPUP-029 | partial | the composer takes the title on its first line and tab walks the tags, `tui/ui/write.rs` banner. missing: a form with fields for them |
| POPUP-030 | partial | OverlayKind::ThreadEdit renames and closes, `tui/run.rs` chores has the tags, the slow mode and the quiet time. missing: one form for all of it |
| POPUP-031 | implemented | OverlayKind::CallAudio turns somebody up and down and mutes or unmutes them (`Chore::ServerMute`), which is the same key the channel list uses |
| POPUP-032 | implemented | `tui/ui/talk.rs` notice takes no keys |
| POPUP-033 | partial | OverlayKind::Downloads lists the files with where each one went, why it failed, or how far it has got: `DownloadState::Fetching` carries the bytes so far and the whole when the server said, and the row reads "fetching  3.4 MB of 9.2 MB". the count comes from `download_to_with` in `discord/rest.rs`, which streams the file and hands each chunk's total over, and the client sends it as `ClientEvent::AttachmentProgress` for the row to take. enter opens the one under the cursor, delete takes off the ones that are finished. frame: `--state ready --overlay downloads` at 80x24 and 140x40, the fetching row part way. tested by `a_row_that_is_fetching_says_how_far_it_has_got`. missing: a live fetch to prove the count comes off the network. the dump harness draws mock state and cannot press a key in a live session, so the callback is proven to compile and connect (a probe run reached Ready in 52 guilds) and not proven to report a real file's bytes |
| POPUP-034 | implemented | `tui/sharp.rs` Sharp::gather puts emoji pictures over the cells they were marked in |

## GUILD

| id | verdict | where, or what is missing |
| --- | --- | --- |
| GUILD-001 | implemented | `tui/ui/side.rs` rail, with folders that open and shut |
| GUILD-002 | implemented | OverlayKind::Folders names a folder, and the rail's folder marker wears the folder's own colour: `tui/ui/side.rs` reads it off the folder row, `paint::legible` makes it readable on the paper, and the marker is styled with it. a text frame cannot show a colour, so it is proven by `a_folder_marker_wears_the_colour_the_account_gave_it`, which draws the rail into a buffer and reads the marker cell's colour. |
| GUILD-003 | implemented | `discord/state.rs` Cache::guild_summaries |
| GUILD-004a | implemented | `Command::AckGuild` marks them in batches, and the row is offered only for a server that has news (`tui/run.rs` chores), tested by `a_server_with_nothing_unread_is_not_offered_a_mark` |
| GUILD-004b | implemented | `tui/run.rs` chores: "mute for" opens the lengths, and "unmute" is offered for one that is muted |
| GUILD-004c | implemented | 15 minutes, 1, 3, 8 and 24 hours, and until it is undone |
| GUILD-004d | implemented | `Chore::ServerNews` sets the level discord keeps, the list says which it is, and one row turns the news on and off: `tui/run.rs` chores offers "turn the server's news off" when it is on and on when it is off, tested by `the_server_news_row_turns_it_on_and_off` |
| GUILD-004e | implemented | it asks first, and the question names the server being left (`tui/run.rs` ask_first: "leave the server <name>?"), asserted in `leaving_a_server_is_asked_twice_and_muting_it_once` |
| GUILD-004f | implemented | OverlayKind::Folders lists them all from one key (N), and a server that is in a folder has a "folders" row in its own actions that opens the same list (`tui/run.rs` chores pushes it, pick_chore opens it), tested by `a_server_in_a_folder_offers_the_folders_and_the_row_opens_them`, and the frames at 80x24 and 140x40 (`--folders --open-folder --focus servers --guild 1 --overlay row-actions`) show the `folders` row |
| GUILD-004g | implemented | `tui/app.rs` numbers the rows of the list about somebody, and the digit runs the row |
| GUILD-005 | implemented | the level is discord's, not the config's: `discord/state.rs` apply_quiet and take_level read it back, `Chore::ServerNews` writes it, and "notify me" lists the three levels with the one that holds marked "(now)". tested by `the_news_levels_are_a_step_of_their_own` |
| GUILD-006 | implemented | `discord/state.rs` Cache::to_read and `discord/rest.rs` ack_many |
| GUILD-007 | implemented | it asks first, and the question names what is about to go: the server being left, the channel being closed, and the thread being deleted, which takes its name from the thread open in the pane or from the list. `the_question_before_deleting_a_thread_names_it` reads the title |
| GUILD-008 | implemented | what does not apply is left out, or refused with a notice that says why. a row that would change nothing is offered dimmed (`as_it_stands` marks it, `App::dim_chores` carries it, `pick_chore` refuses it with "that is what it already is"). a row the account may not use at all is offered the same way (`why_not` asks only about the thread under the keys, `as_it_stands` carries the reason, so the notice says "only a moderator can do that to this thread" rather than "that is what it already is"). the faintness is a colour a text frame cannot print, so it is proven by `a_row_the_account_may_not_use_is_offered_dimmed_with_the_reason` and `a_dimmed_row_can_be_read_but_not_picked` reading the reason and the refusal |
| GUILD-009 | implemented | `tui/app.rs` remember_channel and land, kept as `ui.last_channels` |
| GUILD-010 | implemented | `tui/app.rs` remember_guild writes `ui.last_guild` when a channel is opened in a server, and restore_remembered_guild opens on it once when the list of servers arrives. tested, not framed: a dump does not run the refresh loop |
| GUILD-011 | implemented | folded categories are kept (`tui/app.rs` save_folds) and so is which of the rail's folders are open (`save_open_folders` writes `ui.open-folders`, `bin/main.rs` reads it back and `tui/run.rs` applies it when the folders arrive), tested by `the_folders_left_open_are_written_down_for_the_next_start` |
| GUILD-012 | implemented | `discord/state.rs` Cache::apply keeps a server that is only unavailable |
| GUILD-013 | partial | the rules screen and the verification levels hold the composer, `discord/barred.rs` barred. missing: onboarding |
| GUILD-014 | implemented | `discord/state.rs` apply_role and apply_emojis |
| GUILD-015 | implemented | `discord/state.rs` take_settings, apply_quiet and take_level |

## CHAN

| id | verdict | where, or what is missing |
| --- | --- | --- |
| CHAN-001 | implemented | `tui/ui/side.rs` channels draws categories that fold, a forum's posts in their place, and a channel's active threads as branches under it: three of them, indented with the thread glyph, faint, in the unread colour when they are unread, and `and N more` past three (`channel_list`). a click on a branch opens that thread, the way a click on a forum's post reads the post: the branches have a table of their own (`App.thread_rows`) so a click lands on the thread under the pointer, and the click handler asks the branches before the channels (tested by `a_click_on_a_thread_branch_opens_that_thread`). the keys keep their speed - j still reaches the next channel in one press, and a channel's threads are reached through the thread list - because stepping onto a branch was tried and four tests refused it (`docs/ui-pending-rework.md`) |
| CHAN-002 | implemented | `tui/ui/side.rs` glyph marks voice, forum, announcement, stage and group channels, and a group dm shows its mark where a person's presence would be (the theme's `group_channel`, added in `tui/icons.rs`); the frames at 80x24 and 140x40 show `◈` beside a group dm |
| CHAN-003 | partial | they are listed by name with who is around, and now two rows to a person: a three cell block with their first letter, the name after the dot, what they are doing on the second row cut at a whole word. the block is marked for the sharp pass, which puts the picture in when it lands. missing: no frame has shown the picture itself, or any of it at 80x24. 7e4dae6 b707dec |
| CHAN-004 | implemented | `tui/ui/side.rs` channels keeps the category over what matches |
| CHAN-005a | implemented | `tui/run.rs` dispatch on Voice joins the voice channel under the cursor, and leaves the call when there already is one (one key, two directions), tested by `the_voice_key_leaves_the_call_it_is_already_in` |
| CHAN-005b | implemented | `tui/run.rs` dispatch on Voice |
| CHAN-005c | partial | `Command::ShareScreen` starts and stops it. missing: a choice of what to share |
| CHAN-005d | partial | OverlayKind::Streams picks one and it plays inside janem. missing: mpv, and it as a row on the person |
| CHAN-005e | implemented | OverlayKind::CallAudio |
| CHAN-005f | partial | the pins are a popup, OverlayKind::Pins. missing: them as a conversation to scroll |
| CHAN-005g | implemented | OverlayKind::Threads lists a server's threads ("threads in hack club, unread first"), tab narrows it to the channel the rail is on ("threads in #general, tab for the server"), and the closed ones are asked for alone from the channel's own actions (`Ask::Archived`, the "closed threads" row); the 80x24 frames show both titles |
| CHAN-005h | implemented | `Chore::Read`, on every channel that is not a category, whether or not anything is unread: `chores` pushes it and `as_it_stands` keeps it |
| CHAN-005i | implemented | `Chore::Close`, one row that says which it is: more than one other person in the conversation reads "leave the group", otherwise "close the dm" |
| CHAN-005j | implemented | the same row, and it asks first |
| CHAN-005k | implemented | `Chore::Mute` behind one "mute for" row, the lengths as a step of their own: 15 minutes, 1, 3, 8 and 24 hours, until unmuted |
| CHAN-005l | implemented | `tui/run.rs` chores with `Chore::ServerMute` |
| CHAN-005m | implemented | `tui/run.rs` chores with `Chore::ServerDeafen` |
| CHAN-005n | implemented | `Chore::Move` behind one "move <name>" row, the rooms as a step of their own, the room they are already in left out |
| CHAN-005o | implemented | `Chore::Move` to nowhere |
| CHAN-005p | implemented | the rows are left out without the permission, and the title says what they are about: the thread being read, the server, or the channel |
| CHAN-006 | implemented | the same lengths as a server, 3 hours among them, behind the same one row |
| CHAN-007 | implemented | `discord/chore.rs` request and `discord/state.rs` take_mute |
| CHAN-008 | partial | both work and leaving asks first. missing: they are one row |
| CHAN-009 | partial | only for somebody in a call, with the permission. missing: the second step |
| CHAN-010 | implemented | `tui/run.rs` chores asks App::holds for each permission |
| CHAN-011 | implemented | `Command::FetchPins`, asked for when OverlayKind::Pins opens |
| CHAN-012 | implemented | OverlayKind::Threads says the name, the channel, whether it is unread, how many messages it holds and how many people are in it (the channel's own `message_count` and `member_count`, so a thread the server said nothing about says nothing rather than zero), and what was last said in it (`ThreadRow::last_words`). a post in a forum also says the tags the forum put on it, by name (`ThreadRow::tags`, resolved out of the forum's own tag list), and how many reactions its newest message has (`ThreadRow::reactions`, summed across emoji from the message the row already reads for its last words). a full stop separates those facts from what was last said, because two spaces vanish at a wrap and "1 reaction a card from a bot" read as one sentence |
| CHAN-013 | implemented | `Ask::Archived`, page by page, private ones as well |
| CHAN-014 | implemented | `tui/ui/side.rs` call and channels |
| CHAN-015 | implemented | read, unread and a count of mentions in `tui/adapter.rs` `channel_row`, and the level a channel tells you about is a list of its own: with the keys on a channel, the row-actions' "notify me" opens that channel's levels (everything, mentions only, nothing) with the one that holds marked, and picking one changes that channel's override rather than the server's (`Chore::ChannelNews`, which writes `channel_overrides.<id>.message_notifications`). a channel's own answer sits over its server's, as a thread's sits over its channel's. tested by `a_channel_can_be_told_what_to_tell_you_about` |
| CHAN-016 | implemented | `discord/state.rs` apply_unreads and apply_ack |
| CHAN-017 | implemented | `tui/ui/forum.rs` grid draws tiles with tags, the first picture, and "pinned", "locked", "closed" or a pair of them on the row the tags keep, from `App::standings` |
| CHAN-018 | implemented | `tui/run.rs` `chores` gives the open forum's own tags a row each, "tag: all (now)" marks the unfiltered view, and `pick_chore` narrows the posts to the tag picked and puts the box away. the frame shows the rows at 80x24 and 140x40. tested by `a_forum_can_be_narrowed_to_a_tag_from_its_own_list` |
| CHAN-019 | implemented | an empty channel says so in the conversation, a dm nobody has written in says whose conversation it is (`tui/ui/talk.rs`: "the start of your conversation with ..."), and what bars writing is over the box, `tui/ui/write.rs` banner. `a_dm_nobody_has_written_in_says_whose_conversation_it_is` reads both lines out of a frame |
| CHAN-020 | partial | a draft and its suggestions stay with their channel. missing: there is no draft translation to stop, and a paste is not called off |
| CHAN-021 | implemented | `discord/client.rs` run_loop on a second READY |
| CHAN-022 | partial | `tui/app.rs` App::switcher over every server, and a name typed in letters that are apart is still found (`Overlay::found`), after every name that holds the word in one piece. missing: a search over servers with a star |
| CHAN-023 | implemented | backspace and enter work, the arrows walk what is typed rather than the list (the `kind.filters()` arm in `tui/run.rs` moves the caret), and ctrl+c puts a popup away rather than the client, quitting only when nothing is over the screen; tested by `ctrl_c_puts_a_popup_away_before_it_puts_the_client_away` |
| CHAN-024 | implemented | `discord/state.rs` Cache::covering |
| CHAN-025 | partial | what an account may not see is left out of the list, `discord/state.rs` look. a refusal that comes later is said. missing: listing them as closed |
| CHAN-026 | implemented | `tui/app.rs` slow_mode_wait, counted down by `tui/ui/write.rs` banner |