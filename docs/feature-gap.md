# What Discord's own client does that janem cannot

An inventory, not an impression. Written at `24e52c2` and rewritten at `043664c` when the
administrative calls landed; measured against the tree rather than remembered: the capability list is the union of `janem_discord::Command` (`client.rs:56`),
`Chore` (`chore.rs:9`), `ClientEvent` (`client.rs:505`), the 36 `OverlayKind`s (`app.rs:1538`) and every binding named in
`keymap.rs`. Where a row says **none**, none of those names it, and the evidence column records the
endpoint check in `crates/janem-discord/src`.

## The finding first

The conversational half is complete. Messages, edits, deletes, replies, reactions, threads,
forums with tags, polls voted on, pins, search with filters, files both ways, mentions and inbox,
DMs and group DMs, friends and blocks, folders, per-server and per-channel notification levels,
mutes, calls with screen share and camera, per-person volume, push to talk, noise suppression,
slash commands, gifs, stickers, emoji, onboarding, looks and themes, a keymap screen, a debug
screen. A person can live in janem.

What was missing was almost entirely the **administrative** half, plus a handful of newer
conversational features. The administrative half now exists in the crate, one commit per feature,
and **every one of those commits is unverified**: nothing has been compiled since 09:00 on 2
January and the first build is 04:00. What is still missing is the interface - no overlay, drawer or
row action calls any of these yet, except the invite - so the rows below are still the work.

## Administration: the calls exist, the screens do not

| feature | janem today | what it needs | evidence |
| --- | --- | --- | --- |
| create, list and revoke an invite | make one and copy the link (`CreateInvite`, `8b02ccf`, `3bbd005`); the link is built where a test can see it | listing a channel's invites, revoking one, and a row action that shows the code | `create_invite` in `rest.rs` |
| kick a member | `KickMember` (`bdbd1b9`) | a row action behind a confirm | `kick_member` |
| ban, unban, list bans | `BanMember`, `UnbanMember`, `ListBans` (`379c62c`, `26f27fc`) | a drawer, with the reason field `request` already carries | `ban_member`, `unban_member`, `bans` |
| time out a member | `TimeOutMember` (`fee30e4`), through `barred::seconds` and `barred::instant`, the two directions of the field | a row action with a duration | `time_out` |
| roles: create, edit, delete, assign, colour, hoist, permissions | `ListRoles`, `MemberRole`, `RoleEdit`, `DeleteRole` (`6f06fec`, `e6b85cf`, `c8e1e3f`) | a role screen with the permission bitfield editor | `roles`, `edit_role` |
| channel management: create, edit, delete, reorder, permissions | `ChannelEdit`, `DeleteChannel`, `ReorderChannels`, `SetPermission`, `ClearPermission` (`5b2a173`, `af1baf6`, `759a1fc`) | a channel screen | `edit_channel`, `reorder_channels` |
| server settings: name, icon, verification, system channel | `EditGuild` (`c39ca75`); the welcome screen is read and written by `WelcomeScreen` and `EditWelcomeScreen` | a settings drawer | `edit_guild`, `welcome_screen` |
| audit log | `AuditLog`, read and paged (`dd3fa9e`), names through `model::audit_action` | a drawer that shows the names | `audit_log` |
| auto-mod rules | `AutoModRules`, `AutoModRule`, `DeleteAutoModRule` (`8750e48`) | a rules screen | `auto_mod_rules` |
| emoji and sticker management | `EmojiCreate`, `EmojiEdit`, `EmojiDelete` (`d7aea2b`); `StickerCreate`, `StickerEdit`, `StickerDelete` (`4bc484e`) | a screen for each. stickers answer with the sticker rather than `CommandOk`, because `GUILD_STICKERS_UPDATE` is not handled; the commit that handles it can shrink that answer | `create_emoji`, `create_sticker` |
| webhooks | `Webhooks`, `WebhookCreate`, `EditWebhook`, `DeleteWebhook` (`18853d3`, `c33890d`) | a webhook screen. the url is the credential: it travels as `secret::SecretUrl`, prints `<redacted>`, and is reached only through `expose()` | `webhooks`, `create_webhook` |
| server discovery and joining by invite | `InvitePreview`, `AcceptInvite` (`f218b38`); `rest::invite_code` takes a link or a bare code | a prompt overlay to paste into | `invite`, `accept_invite` |
| boost a server | `BoostSlots`, `Boost` (`043664c`), and `BoostSlot::in_use` says which are spent | a boost row that offers only the free ones | `boost_slots`, `boost` |

## Conversational features that are read but not written

Four of these now have their calls, one commit each, and all four are unverified like the
administration set: nothing compiled since 09:00, first build 04:00.

| feature | janem today | what it needs |
| --- | --- | --- |
| create a poll | `SendPoll` (`d5003a5`): question, two to ten answers, duration and multiselect, with the bounds checked in the crate | a composer screen for it |
| forward a message | `ForwardMessage` (`56af886`): a message with no text and `message_reference: { type: 1 }`, carrying the original's own channel | a "forward to" drawer reusing the switcher |
| voice message | none | upload with the `voice-message` flag and a waveform; recording is `audio` behind a feature |
| custom status | `CustomStatus` (`6b5a0cd`): set as an object, cleared as a null, with an optional expiry discord enforces | a row in the settings drawer beside the existing account rows |
| super reactions (burst) | sent by `BurstReaction` (`f7a2478`), never toggling; read back on `model::Reaction`, which now carries `count_details`, `burst_colors`, `me_burst` and `burst` | a screen that draws a burst differently from an ordinary reaction. note this row used to name `ClientEvent::Reactions`, which does not exist: a reaction arrives as `MessageUpdated` with the message out of the cache |
| message edit history | none | no API; Discord's own client shows it through an app, not the API |

## Voice, stage and events

| feature | janem today | what it needs |
| --- | --- | --- |
| stage channels: audience, request to speak, become a speaker | stage channels are read (`model.rs`, `state.rs`) and stage audio goes through `voice/noise.rs`, but there is no audience action | `PUT /guilds/{g}/members/{u}` with `channel_id` plus a stage-specific request route; a stage row in the call bar |
| soundboard | none | `GET /soundboard-default-sounds`, `POST /channels/{c}/send-soundboard-sound`; needs the dave/voice tree |
| scheduled events | `ScheduledEvents`, `ScheduledEventCreate`, `ScheduledEventEdit`, `ScheduledEventDelete` (`ScheduledEvent` in `model.rs`); external events only, with a place in words | a row in the channel list and a start-time picker; an event in a voice or stage channel is a different shape and is not made yet |
| choose input and output device, voice region | none | the audio feature owns device selection; there is no screen for it |
| stream quality and which window to share | share exists (`ShareScreen`, `WatchShare`) | the picker lives in the platform capture layer; the client only says on or off |

## A caution about this inventory, found by trying to build from it

The first draft of this document listed rows saying janem could not copy a message's link, copy a
message's text, or jump to the message a reply answers. All three already exist. They are rows in
the Actions overlay (`run.rs:7484` "copy link", `:7480` "copy text") and a test of their own
(`the_actions_offer_to_go_to_the_message_a_reply_answers`, `run.rs:10725`), dispatched by their
label rather than by a binding, so none of them appears in the five lists this document was built
from.

So a capability lives in one of four places: a `Command`, a `Chore`, an overlay row, or a binding.
Counting only the first, second and fourth invents gaps that are already closed. Every row in the
tables above was checked against the crate by its endpoint as well as by its name; the rows in
this section were not, and three of them were wrong. What survives here is checked by name only,
and whoever builds one of them should check the endpoint first:

- a blocked-users list: `Chore::Ignore` and `Chore::Block` set the state, and nothing lists it.
- a per-category "mark read": `AckGuild` marks a whole server read.
- a "send without telling anybody" toggle in the composer: `flags` is read for it
  (`Message::is_written`, `FORWARD`) and the composer has no way to set it.
- quote-and-reply: `quote` appears in `run.rs` nine times, and not once in a composer path that
  was checked here.

## What is not a gap, and should not be treated as one

- **Localisation.** Discord ships 30+ languages. janem is English, and its own copy is written for
  one person in a specific voice; translating it is a different project, not a missing feature.
- **Nitro, gifts, quests and the shop.** A client that ignores the store is not incomplete.
- **Rich presence cards from other apps.** `Command::Playing` sets this account's own activity; the
  cards Discord renders for Spotify and games are a client-rendering feature nobody has asked for.

## The one built tonight

**Create an invite.** It is the first row above that is a real gap, needs no account, and fits in
the window: `Command::CreateInvite` in `client.rs`, a `Route::ChannelInvite` and
`rest::create_invite` that returns the code, a `ClientEvent::Invite` carrying it back with the
nonce, and a test that answers the call from a fixture and asserts the code arrives. The row that
asks for one, and the line that copies `discord.gg/<code>`, are the next step: the backend half is
what this window had room to prove.

## What the invite still needs, and where each piece goes

The backend half is `e5a8c2d` and a test proves it. To make it reachable from the screen, three
pieces, in the order that keeps the tree compiling at every step:

1. **A row.** `run.rs` builds a channel's row actions around `run.rs:8353`
   (`out.push(("mark as read".to_owned(), Action::Chore(Chore::Read(channel))))`). A row
   `("make an invite", Action::Invite(channel))` goes beside it, and the overlay's label dispatch -
   the match that reads `"copy link"` at `run.rs:7484` - gets the arm that answers to it.
2. **An `Action` the loop turns into the command.** `Action` (`run.rs:1151`) has no generic
   "send this command" arm: it has `Chore`, `Ask` and a dozen named ones. `Action::Invite` is the
   smallest addition. The drain that turns an `Action` into a send is not in the five places it
   looks like it should be, and this is written down so nobody searches them twice: not the
   matches at `run.rs:3425`, `:3466`, `:3800` or `:4977` (those are key handlers reading
   `Action::None`), not `binding_for` at `:8899`, and not the chore arms at `:8390` or `:8903`.
   Find where `Action::Send(text)` is *consumed* rather than built - `:2738` builds it - and put
   the arm beside that one.
3. **The answer.** The event pump at `run.rs:305` is where a `ClientEvent` becomes something on
   screen; `PinsChanged` and `ThreadsChanged` are the two examples already there.
   `ClientEvent::Invite` wants `copy_and_say(app, Some(format!("discord.gg/{code}")), "an invite")`,
   which is the helper the copy rows already use at `run.rs:7480`.

One commit per piece and the gate after each. The third is the one that can be wrong in a way only
a person would notice, so it is the one that deserves the frame.


### The drain was found, and it is in the binary

`Action::Send(text)` is consumed at `crates/janem/src/main.rs:1129`, in the closure the binary hands
to `janem_tui::run` (`move |app, action| match action {`). That is the whole reason the search
failed inside `janem-tui`: the library owns the enum and never consumes it, and the binary is the
only place an `Action` becomes a `Command`. Every action that has to reach Discord is an arm there.

The invite is wired through it now, in one commit: an `Action::Invite(channel)` variant, the arm in
that closure that sends `Command::CreateInvite`, a `("make an invite", Action::Invite(channel))` row
beside "mark as read" in a channel's rows, and an arm in the event pump at `run.rs:305` that copies
`discord.gg/<code>` and says so. The tui gate at that head prints 863 passed, 1 failed, 0 ignored,
with the one red still the settings question; nothing else moved.


## The invite pump's test, planned

The row and the drain are tested (e098813). The pump arm is not, and this is what testing it would
take, written down so the 04:00 window can do it rather than work it out.

The arm is in `run.rs`'s event pump, in the `match` on `ClientEvent` that starts around `run.rs:245`.
Two things make it awkward to test where it sits:

1. it is a method on the struct that owns the cache, the threads and the dirty flags, so a test
   needs that struct built around a cache and a `ChannelId` it can read;
2. its effect is `crate::clipboard::copy(&link)`, which writes an escape sequence to stdout. A test
   cannot read stdout back, so what it can assert is the string that was built.

The shape that works, and that stays honest:

- lift the string into a function of its own, `fn invite_link(code: &str) -> String`, beside
  `message_link` at `run.rs:7695`, which is the same idea for a message and is already tested by
  `copying_a_message_has_a_link_to_put_on_the_clipboard` at `run.rs:10696`;
- test `invite_link("abc123") == "discord.gg/abc123"`, which is the part that can be wrong;
- leave the arm itself untested and say so, or move the copy behind the same seam `copy_and_say`
  uses, which is the honest way to make the side effect observable if somebody wants it tested.

That is a one-line change plus a test, not a harness. The reason it is not done tonight is the
window, not the difficulty.

