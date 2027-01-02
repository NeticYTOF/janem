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

- whether the `refund` key coercion in `post_form` lands;
- whether the `serde` attributes on `BoostSlot`'s `Option<serde_json::Value>` field and
  `InviteChannel`'s renamed `type` deserialize discord's real answers;
- whether `serde_json::json!` accepts the interpolated `Value` in `set_custom_status`'s
  clear arm;
- every test expectation in this branch, which has never been run.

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
