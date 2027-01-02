# The mechanical read before the first build

Nothing on this branch has been compiled since 09:00 on 2 January. The window opens at
04:00, and what a compiler finds in its first ten seconds is worth finding before it
opens, because the window is better spent on things that need a compiler.

This is a read, not a build. Every line below was checked by eye against the definition
it depends on. Nothing here is a test result, and no claim below is that the crate
compiles.

## What was checked, and what it settled

**The `or_default` helper is generic.** `model.rs`'s `fn or_default<'de, D, T>` takes
`T: Deserialize<'de> + Default`, so the `String` and `u8` fields this branch added with
`deserialize_with = "or_default"` are the same shape as the ones already there. That was
the likeliest silent mismatch: an attribute written for one type and applied to another.

**The five helpers `post_form` calls have the signatures it assumes.** `patience(u64)`,
`mime_for(&str) -> &'static str`, `turn(&str, Option<u64>)`,
`refused(&str, Option<u64>, &str, u32)` and
`absorb_headers(&str, Option<u64>, &HeaderMap)`. `post_form` holds its route key in a
`String` and passes `&route_key`, which derefs to `&str`; `attempt` is inferred from
`refused`'s `u32`. The one thing a compiler would still catch is a `refund` call:
`upload_message` refunds on a network failure and `post_form` copies that, but the two
pass their keys differently (`&'static str` there, `&String` here) and only a compiler
settles whether the coercion lands.

**`Route::key` has an arm for every variant this branch added.** It is an exhaustive
match over `Self`, so a missing arm is a compile error and not a silent one; the check
was that the fifteen new variants each have one: the three webhook routes, the three
emoji routes, the three sticker routes, the two invite routes, the two boost routes and
the settings route.

**The command dispatch has an arm for every command this branch added.** Seventeen:
`Webhooks`, `EditWebhook`, `DeleteWebhook`, `WebhookCreate`, the three emoji, the three
sticker, `InvitePreview`, `AcceptInvite`, `BoostSlots`, `Boost`, `SendPoll`,
`ForwardMessage`, `CustomStatus`.

**No event or command match elsewhere is left short.** `client.rs`'s dispatch match is
exhaustive and has the arms; the per-channel ordering match has a `_ => None` and
`SendPoll` and `ForwardMessage` were added to the `said` arm anyway, because losing the
ordering would not be a compile error and would be a race; the two `ClientEvent` matches
in `client.rs`'s tests and the one in `main.rs` all end in a catch-all arm.

## The one thing this read found that a compiler would not

`run.rs`'s event pump ends at `run.rs:796` with `_ => self.dirty = true,`. That is what
makes the branch's fifteen new events safe to add without touching the interface - and it
is also why an event that needs its own handling will arrive, do nothing but redraw, and
compile cleanly. Every screen built on `Webhooks`, `WebhookChanged`, `WebhookUrl`,
`StickerChanged`, `InvitePreview` or `BoostSlots` has to add its arm deliberately; the
compiler will not ask for it.

## What is still only a compiler's to settle

Three of the four were settled by reading afterwards, and none of them by a compiler. The
reasoning is written out so the build can check the reasoning instead of re-deriving it:

- **the `refund` key coercion lands.** `RateLimiter::refund` takes `route: &str`. `upload_message`
  holds its key as a `&'static str` and passes it directly; `post_form` holds a `String` and passes
  `&route_key`, a `&String` at a `&str` parameter, which is deref-coerced. That is a language rule
  rather than a guess, and it is still a rule applied by hand.
- **`BoostSlot`'s `Option<Value>` and `InviteChannel`'s renamed `type` read discord's answers.**
  `Option<Value>` takes an object, a null and an absence alike; `type` is a number, and
  `or_default` reads it as `Option<u8>`, so a number lands and a null becomes 0. Both now have a
  test that reads a full answer field by field.
- **`json!` takes the interpolated `Value`.** A value position in `json!` accepts anything
  `Serialize`, and `Value` is, so `{ "custom_status": Value::Null }` and
  `{ "custom_status": Value::Object(said) }` both compile.

What is left for the compiler: every test expectation in this branch, which has never been run, and
the fold of the two multipart loops into one.

The order for 04:00 is in the branch's notes: build first, fix what the build says, and
only then read the gate.

## The second pass, after the next eight features

The first pass covered what had landed by `4590470`. Eight more commits landed after it,
so the same checks were run again over the larger surface, and one thing was found that
mattered - not a compile error, a wrong answer.

**`Route` now has ninety-nine variants and ninety-nine key arms.** It is the only
exhaustive match over the enum; the other two `match self` sites in `rest.rs` are over
`Method`, which did not change. A missing arm would be a compile error, so this check is
confirmation rather than protection.

**`Command` and `ClientEvent` derive only `Debug`.** That is the whole bound every field
of every variant added since has to meet, and each of them does: the five edit structs,
`SecretUrl`, the model types and `PathBuf` all derive it. Nothing requires `Clone`, `Eq`
or `Hash`, which is what would have made `SecretUrl` - which has no `Hash` - a problem.

**Every command added since has a dispatch arm.** The check counted, for each of the
hundred and four variants, how many times `Command::<name>` appears in `client.rs`: every
one added tonight appears at least twice. Seventeen older commands appear once, which
means they are dispatched and simply have no test of their own; that is worth knowing
before somebody assumes a command is tested because it exists.

**The dispatch match has no catch-all.** Its four `_ =>` arms are inner matches - a
webhook list with neither a channel nor a guild, an auto-mod rule with neither a rule nor
a trigger type, a channel edit with neither, and an emoji's reaction text. So a command
with no arm is a compile error rather than a silent no-op, which is the opposite of the
event pump and is the right way round for the side that writes.

**What the pass found: the audit numbers were wrong.** Seven labels in
`model::audit_action` named the wrong action, and three of them would have shown on the
first real audit screen - including the auto-mod rules sitting on the numbers that belong
to scheduled events. Every number is now checked against discord's own table, which is
the point: the remembered version had two runs of three numbers swapped, and it looked
exactly as convincing as the right one. Fixed at `350aa29`.

## Two rules this pass left behind

**A silent failure is a bug unless it says why.** Six were found in one afternoon and every
one was the same shape: a `let _ =` on a `Result`, an `if let Ok(...)` whose else is
nothing, or an `.ok()` that turns a failure into an absence. The key package that never
went out, the store that was never opened, the gif picker that was never answered, the two
direct-message lists that never refreshed, and a server dropped out of the second ready
frame. Each left the person with something that looked fine and was not, and none of them
would have been found by a compiler. The rule on this branch: one of those three forms on a
fallible call either carries a comment saying why the silence is right, or it is a bug. The
places that already say why - a progress note dropped on a full channel because the next is
a moment away, a signal sent to a receiver that has gone, a corrupt line skipped in the
history - are the model, and the sweep for the rest is in the commits of 2 January.

**A field declared, read and written by nothing is not in this tree.** That is the shape
that made a settings row which could never appear on the other project. `App` has 208 public
fields and every one has a write path: an assignment through it, or a mutation through it
(`.insert`, `.push`, `.borrow_mut`, `.set`, `.replace`, `.take`, `.clear`, `.extend`,
`.remove`, `.get_mut`, `.write`, `.lock`, `.entry`). The cache's 35 fields are the same, with
`max_messages` written once where it is made and `emoji_turn` incremented rather than
assigned. The method's limit, so it is not read as more than it is: a field only ever replaced
wholesale in a struct literal would look unwritten to this check.

**And no subtraction on a count that can go below zero.** Every `.len() - n` and every count
subtraction found by grep in the discord crate was read with its guard: a drain guarded by
`len() > room`, an index taken immediately after a push, a `saturating_sub` that is then moved
forward to a newline, and a fragment loop whose offset is always below the length.

**Units were checked, and are clean.** Every time that crosses a boundary was read on both
sides: the account's age is seconds everywhere, with the snowflake's milliseconds divided by
a thousand in one place and `barred` comparing it against `chrono::timestamp()`; a
`retry_after` is read as seconds and multiplied into `retry_after_ms` once; both heartbeats
are milliseconds on the wire and `from_millis` at the reader, in the gateway and in the qr
login. Nothing mixes them. This is written down so that nobody has to check it again.

The open questions from the first pass still stand, and 04:00 still starts with them.

## What the 224 `#[serde(default)]`s are for

Read at `85d8f42`. Eighteen types in `model.rs` parse from `{}` because every field they have is
defaulted. That is not wrong by itself: discord omits fields it means to omit, and for some of
these the absence *is* the value. For the rest it was easier than deciding, and the cost is that
a fixture with a renamed field parses as zero and the test that reads it stays green.

| type | fields | why it defaults | verdict |
| --- | --- | --- | --- |
| `Member` | 10 | discord always sends `user`, `roles`, `joined_at`; the rest vary by server | `user` is not optional by nature: a member with no id is a row nobody can look up |
| `Invite` | 9 | `uses`, `expires_at`, `inviter` are genuinely absent for a server invite | `code` is the key and is not optional |
| `Poll` | 5 | `results` is absent until somebody votes, `expiry` until it ends | `question.text` and `answers` are what a poll is; not optional in meaning |
| `PollAnswer` | 2 | both always sent | `answer_id` is what a vote names; not optional |
| `PollCount` | 3 | `me_voted` is absent when false | `id` and `count` are not optional |
| `PollMedia` | 2 | an answer is text or an emoji | genuinely optional both ways |
| `PollResults` | 2 | absent until the first vote; `is_finalized` false unless ended | genuinely optional |
| `Emoji` | 5 | a unicode emoji has a name and no id | genuinely optional |
| `ReactionCounts` | 2 | an absent `me` is `false`, which is the value | genuinely optional |
| `WelcomeScreen` | 2 | a screen with no channels and no description is a real state | genuinely optional |
| `WelcomeChannel` | 4 | `description` and the emoji are optional on discord's own screen | `channel_id` is the key; not optional |
| `GuildFolder` | 4 | discord sends all four | convenience; nothing is looked up by them alone, so it stays |
| `CommandChoice` | 2 | both always sent | convenience; a choice with no value cannot be sent back, and nothing else reads it |
| `BoostSlot` | 2 | no subscription is the normal case | genuinely optional |
| `InviteGuild` | 3 | icon and splash are absent for a server without them | genuinely optional |
| `SearchResults` | 2 | no results is an empty list and a zero | genuinely optional |
| `AuditPage` | 2 | an empty page is a page | genuinely optional |
| `Hush` | 3 | janem's own type, not discord's | defaults are the right shape for a set of flags |

The rule that follows from the table:

> A field that a row is looked up by, or that the row is meaningless without, is required in
> meaning even where it is defaulted in parsing. The parser stays lenient because a frame that
> fails to parse is a frame that is lost: `apply_dispatch` logs it to the diary and the screen
> goes on without it (`apply_dispatch`), and one member with no user must not cost the whole
> guild. The check belongs where the row is used: skip it, and say so, rather than keeping a row
> that says nothing.

One type in the eighteen already has the shape the rest lack: `AuditEntry.id` is required, so an
entry whose id is renamed fails to parse instead of becoming an entry numbered zero. The cost is
the entry, which is the trade the rest of the crate makes the other way, in favour of the frame.

So the seven fields the table calls not optional do not get their `#[serde(default)]` removed at
the first build. They get a use-site check: `Member` with no `user`, `Invite` with no `code`,
`PollAnswer` with no `answer_id`, `PollCount` with no `id`, `WelcomeChannel` with no `channel_id`,
`Poll` with no question text, `CommandChoice` with no value. That is a change with a test each,
not a sweep.

## The `let _ =` sweep, by class

252 in the crate at `8b82d51`, 173 of them a `.send(..)` on a channel. Sorted by what the silence
is for:

- **a channel send** (173): the only failure is that the other end is gone, which is the client
  shutting down. There is nobody left to tell and it is not a fault. No comment needed: the class
  is the reason.
- **cleanup** (`std::fs::remove_file`, `remove_dir_all`, `socket.close`, `socket.read`): a file
  that was already gone is not a failure, and the socket is being closed anyway.
- **waiting on a task that already reported** (`let _ = before.await`, in the spawn that waits for the place's previous command): the
  failure inside it was handled where it happened.
- **a warning suppression that reads like a failure** (`let _ = (on, &me_now)`,
  in the arm for a build without the video feature, the build without the video feature): not a swallowed error at all, and the
  one shape here a reader will misread. `#[allow(unused_variables)]` would say it better.
- **a cache write this side makes itself** (nine sites in `handle_command`, all of the shape `let _ = guard.apply(..)`): `let _ = guard.apply(..)` and one `let _ = guard.keep_message(..)`.
  These are the exception the rule was written for. `apply_dispatch` writes a frame the cache
  could not read to the diary and warns ; these nine do neither. Same failure, two
  behaviours, decided by which path the frame took.

To fix at the build, not before it: a `tell_cache` helper beside `apply_dispatch` that does the
log-and-warn, and the nine sites routed through it. Not done here because four of them hold a
`guard` from an outer scope and the change is uncompiled.

## Silence that says why, by example

These are the shapes the rule above wants, and they are worth reading before adding a fourth:

- `nonce_of`: a nonce comes back the way it was sent, so a number is kept as
  words rather than parsed and printed again.
- `answered`: a failure for a command this client did not run is somebody else's, and is
  given no name rather than a wrong one.
- `dm_list_changed`: a channel with no `guild_id` at all is a conversation, the same
  answer as a null one.
- `offered_is_here` beside `offered_here`: the shape for a silence that is right now and
  wrong later. A list that is not here yet says nothing to the screen and a line to the diary; a
  list that is here and lacks the command answers with an empty one, which is true whatever the
  screen does with it.

## client.rs as a whole

Read end to end at `bea233f`: 8,087 lines, of which 1-4,520 and 8,011-8,060 are the program and
the rest is tests.

Line by line it is careful. As a file it is four programs in one: the gateway's frames turned
into events (`apply_dispatch` and the pump), the interface's commands turned into requests
(`handle_command`), three state machines that have nothing to do with either (the call, the screen
share, the share being watched), and the fetching of files and faces. None of those needs the
others, and every one of them is tested through the same hand-built channel bench because none of
them can be reached on its own. That is the file's real fault: 89 tests, and not one can assert a
single arm - only a whole conversation between channels.

Four tables are kept by hand and nothing compares them: the `Command` variants, the arms of
`handle_command`, the `ClientEvent` variants, and the dispatch names `apply_dispatch` answers. The
compiler enforces exactly one of those relationships - the command match must be exhaustive and
has no catch-all, so a new command cannot be forgotten. The other three can. An event no screen
draws, or a dispatch name that falls through to `None`, compiles, passes every test, and shows up
as a screen that is quietly out of date. This is the same drift as the intents list, one level up,
and it is why the two dispatch tables were the most valuable thing the read found.

Error handling is decided per arm rather than by the file: nine cache writes swallow what
`apply_dispatch` logs, one arm writes a diary line for a failure the arm above it drops, and
`let _ =` appears 252 times. The rule now says which of those are right. Nothing makes the file
follow it.

The cache is written from two kinds of place: through `apply_dispatch`, which logs, and directly
with `guard.apply(..)` plus an event built by hand. Each direct write carries a comment arguing
why a local echo will not fight the gateway's. The argument is correct every time it is made, and
having to make it every time is the design fault.

What to do about it, in order, and none of it a rewrite:

1. One function that writes a dispatch to the cache, so the log-and-warn cannot be skipped.
2. One test that walks `ClientEvent` and fails on a variant no screen handles, and one that walks
   `apply_dispatch`'s names against the gateway's intents.
3. The three state machines in their own modules, where a test can drive one without a bench.

These are named rather than numbered, and that is deliberate: every reference in this section
moved by a dozen lines in the commits that followed the paragraph citing it. The names are what to
search for; a line number in a document like this one is wrong within a day.

## rest.rs as a whole

Read at `9c82517`: 4,156 lines, about ninety endpoint methods over one `request`.

Line by line it is the most careful file in the crate: every refusal has a reason, the limiter is
asked before every call and refunded when a call never left, and the two places a request can be
sent twice are commented as such.

As a file, the fault is that the retry-and-limit loop exists in four copies - `request`,
`upload_message`, `post_form` and `pour` - and they have drifted. The network retry (`repeats`) and
the 110000 retry live only in `request`, so a GET whose connection drops is asked again and a
sticker upload whose connection drops fails. `post_form`'s comment says the duplication is
deliberate, because folding the two together would mean rewriting a working upload with no
compiler to check it. That was right for the day and is wrong for the year: the drift it was
meant to prevent has already happened, in the direction nobody was watching.

The ninety endpoint methods are formulaic and only checked at the socket level, so a wrong path or
a wrong body shape in one of them is invisible until somebody uses that one. `Route::key` is a
cross-check for limits, not for paths.

And the file writes files - `pour`, its own `.part` names, `std::fs::write` - while `store.rs` also
owns the disk, with a different `.part` naming scheme. "Where files live" is two files' business.

## store.rs as a whole

599 lines: one newline-delimited json file per channel, a `{"cut":true}` marker for a file whose
top was cut off, `{"id":..,"gone":true}` tombstones, append-only, cut back at 32 mib to the newest
16. The newline-completion step in `write_lines` is the kind of thing that is only written by
somebody who has been bitten.

What it does wrong as a whole: there is no format version. The file is a stream of bare json
objects whose shape is `Message`'s serialization, so a change to that shape makes old files parse
as wrong messages or be skipped line by line, and a skipped line looks exactly like a channel with
nothing in it. The module's own doc says the cost is bounded - the gateway refills the cache - but
the failure is silent and undiagnosable, and a single `{"v":1}` first line would make it neither.

Three disk budgets live here too - 32 mib per channel, 16 kept, 512 mib of media - and no one
place says what the cache may cost.

## run.rs as a whole

23,051 lines, 720 functions, 504 tests, one module: the event pump, the whole app state machine,
key handling, every overlay, the composer and the rendering glue.

The pump's tail is a good example of its shape and its fault. `dirty` and `stale` are two flags,
both `bool`, set from six places in one function and cleared in one. `dirty` rebuilds now; `stale`
rebuilds when the gather timer allows. A site that sets the wrong one compiles, passes the tests,
and leaves a frame up to a gather late - which is a bug nobody would look for, because both fields
look like "something changed". An enum with three arms would make the mistake a type error.

The catch-all `_ => self.dirty = true` at the end of the pump is what makes a new event safe to add
and impossible to notice. That is the trade the whole file is built on, and it is why a screen that
needs its own arm has to be remembered rather than demanded.

And the file is its own test suite: 504 tests in the same 23,000 lines is why it is 23,000 lines.

## Two changes made for the compiler to check

Both are in, both are unverified, and both are the shape the file-level sections above asked for.

**store.rs says which version it is** (`2fc1808`). A new file starts with `{"v":1}`. A file without
the line was written before there was one and is version 1 for ever: it is never given the line
afterwards, because a line added now would sit in the middle of the file. `cut` keeps the version at
the top of what it writes, `begins_here` reads two lines rather than one because the marker now
follows the version, and `recent` refuses a file naming a version this binary does not know, saying
so, rather than skipping its lines into a channel that looks empty. Three tests, one per rule.

**run.rs's pump owes one thing, not two flags** (`79c2cec`). `dirty` and `stale` were both `bool`
and both meant "something changed"; the difference was when the snapshot should be rebuilt from it.
`Rebuild::Nothing | WhenDue | Now`, ordered by urgency, replaces them, with `raise` (max) at the 34
set sites and `wants(due)` at the gate. Raising the wrong one is now a type error rather than a
frame that is a gather late.
