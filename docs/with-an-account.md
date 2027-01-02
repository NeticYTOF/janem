# With an account: what the gate cannot prove, and the first session

Companion to `docs/ui-handoff.md`. That document says how to change the interface. This one says
what a machine without a Discord account can and cannot establish, and what to do first when
somebody who can sign in is at the keyboard.

True of `0959d01` and of the commits that add these two files.

## What the gate already proves, with no account

Every number in the gate was produced without a session. That is not a limitation of the tests; it
is how they are built:

- **Backend tests never reach discord.com.** The ones that need HTTP start a listener on
  `127.0.0.1:0` and answer from a fixture (`client.rs`'s `answering(&[...])`), and the ones that
  need the gateway hand a payload straight to the cache (`cache.apply("MESSAGE_CREATE", &json!(...))`).
  A test that needed a real connection would be a test nobody could run twice.
- **Frame tests never need a terminal.** They build an `App`, draw into a `ratatui::Buffer`, and
  assert on cells, so a layout, a width or a z-order is checkable in a millisecond.
- **Key tests never need a keyboard.** `handle_key` is pure, so a binding is tested by calling it.

What that buys: the cache's behaviour under every event shape, the store's, the adapter's, the
layout at every width, the drawing arithmetic, the keymap, and the whole login state machine as a
state machine.

## What only an account can establish

In rough order of how much a person would care:

1. **The gateway handshake and resume**, and what the client does when a real connection drops and
   comes back. The tests drive the signals by hand; they cannot produce a real reconnect.
2. **Rate limits.** The limiter is tested against a mock that answers 429 with a `retry_after`. A
   real account's buckets are the only way to know the numbers are read correctly.
3. **Pictures.** `sharp.rs` picks sixel, the kitty protocol or iterm2's, and falls back to half
   blocks. Which one a given terminal actually takes, and whether the frame is clean at the seams,
   is only visible on a real terminal with real images.
4. **Voice.** The encrypted-call path compiles and its tests pass under `--features dave`, but a
   real voice socket, real jitter and a real mute are a different class of evidence.
5. **The login flows.** QR, code, MFA and the "this account is new" path are all tested as state
   machines. That they match what Discord actually sends is not.
6. **Desktop notifications**, which depend on the terminal's own escape-sequence support.
7. **How it feels.** Nothing in the gate measures the thing the whole design is for.

## The first session, in order

Reading only, throughout: no sends, no reactions, no joins, no settings writes. The one live use
that is always allowed is reading through `janem probe`. Anything that would write to the account
is the account holder's to do, or needs their word in the session itself.

1. **Sign in.** Watch the login screen do it: the line that says where things are, the rows, and
   the sentence under them. Note anything that appears before it is ready.
2. **A channel with pictures in it**, in a terminal that claims sixel or kitty support. Look for
   holes, seams, a picture that never sharpens, and a picture that sharpens while the page is
   moving. `sharp.rs`'s own doc says a big picture is sent when it comes to rest; that is the
   behaviour to check.
3. **The open question, with the real form on screen.** Open the settings, then open a list from
   them. This is the decision `docs/ui-pending-rework.md` ends on and
   `run::tests::a_list_opened_from_the_settings_is_drawn_over_them` holds open: either the form
   stays visible under the list, or a list from the settings replaces the form and the test and
   the sentence in that document change to match. Look at it before choosing; the test was written
   from the code, not from a frame.
4. **Resize.** Down to 24 columns, which is the floor the screen gate draws at, and up past 120.
   The order things give way is in `ui/grid.rs` and should be the order you see: people, then the
   server rail to initials, then the rail.
5. **Type a long line in a narrow pane**, then walk the cursor back through it. The typing line and
   the caret are the two places the arithmetic is tightest.
6. **A drawer over the composer.** Open the switcher and type: the line that filters it should be
   the line that was the composer, in the same place, and the list should grow up out of it.

Anything that looks wrong goes into `docs/ui-pending-rework.md` with the file and line number and
a shape for the fix, in the same voice as the items already there. A finding that stays in a chat
message is a finding the next person deletes.
