# backend contract

This is the whole surface `janem-tui` is allowed to use. If something is not in
this file, the interface cannot do it, and that is deliberate: adding a feature
means adding a command or an event here first.

```rust
let (handle, events) = Client::spawn(config, token)?;
handle.send(Command::FetchHistory { channel_id, before: None, limit: 50 }).await?;
while let Ok(event) = events.recv().await { /* render */ }
```

## lifecycle

`Client::spawn` returns immediately. Nothing has connected yet. The first event
is always `Connection(ConnectionState::Connecting)`, and the connection state
machine is:

```
Connecting -> Ready            first identify accepted
Connecting -> AuthFailed       close 4004, or a 401 from the first rest call
Ready      -> Reconnecting     socket dropped, we will retry
Reconnecting -> Resuming       we still hold a session id and sequence
Resuming   -> Ready            resumed, replay follows
Resuming   -> Reconnecting     resume refused, next attempt identifies fresh
Reconnecting -> Offline        no connection has reached a welcome for five minutes
Offline    -> Ready            a connection finally got through, and the retrying never stopped
```

`Offline` is a state and not an ending. The socket loop keeps retrying at the same capped
backoff whether the state says reconnecting or offline, and the only thing the state changes is
what the status line can honestly say: under five minutes a person is told it is reconnecting,
past that they are told it is offline and for how long. The five minutes is `OFFLINE_AFTER` in
`client.rs`, and the number arrives on the `Disconnected` signal as `failing_for`, measured from
the last connection that reached a welcome rather than from the last close, so a session that
keeps flapping never counts as an outage.

The interface draws this state; it never decides it.

## commands

Every command that produces a result carries a `nonce`. The result comes back as
`CommandOk { nonce, .. }` or `CommandFailed { nonce, error }` with the same
nonce, in order for that nonce. A command with no result (`Typing`, `Shutdown`)
has no nonce.

| command | what it does | result |
| --- | --- | --- |
| `SendMessage` | post to a channel, optionally as a reply | `MessageCreated` with the optimistic id replaced by the real message |
| `EditMessage` | edit one of your own messages | `MessageUpdated` |
| `DeleteMessage` | delete one of your own messages | `MessageDeleted` |
| `AddReaction` / `RemoveReaction` | react with a unicode or custom emoji | `MessageUpdated`: the message is what changed, so a reaction goes out the way an edit does |
| `FetchHistory` | page backwards from a message id, or from the top | `HistoryPage` |
| `FetchMembers` | load or search a guild's member list | `MembersFetched` |
| `AckMessage` | mark a channel read up to a message | `ReadStateUpdated` |
| `Typing` | start a typing indicator, throttled by the backend | none |
| `RunCommand` | run a slash command in a channel as an interaction, with the words after its name as its options | `CommandOk`, or `CommandFailed` with discord's reason or with the option that is missing or wrong |
| `Shutdown` | stop every task, flush the store | none |

A command that is really a menu sends its subcommand as an option of its own kind
holding the options inside it, one level at a time, because a flat list of options is
not what discord reads for a subcommand. A subcommand with nothing inside it sends no
options at all rather than an empty list.

Sending a message is optimistic. The interface draws the message immediately with
the nonce as its id, and `MessageCreated` carries both the nonce and the real
message so the row is replaced in place instead of appearing twice. If the send
fails, `CommandFailed` carries the nonce and the interface marks that row failed
with a retry action.

## events

Events are the only way state changes reach the interface.

| event | carries | the interface does |
| --- | --- | --- |
| `Connection(state)` | one of the states above, plus a reason for `AuthFailed` and `Offline` | redraws the status line, enables or disables the composer |
| `Ready` | current user, guild list, session id | leaves the login screen, fills the guild rail |
| `GuildAdded` / `GuildUpdated` / `GuildRemoved` | guild, or just the id | adds, updates or drops a rail item |
| `ChannelsUpdated(guild)` | the guild's full channel list | rebuilds the channel pane for that guild |
| `MessageCreated` | channel id, message | appends, or fills a pending row |
| `MessageUpdated` | channel id, message | replaces that row |
| `MessageDeleted` | channel id, message id | strikes the row or removes it |
| `MessageUpdated` again | channel, message | a reaction or a poll vote going on or coming off arrives as the message that changed, so the row is re-read rather than patched |
| typing in the cache | channel, user, name, the moment it arrived | the cache keeps the entry and `typing()` leaves out anything older than ten seconds, so the line goes on its own. discord sends nothing when somebody stops or sends, so no event and no timer can say it: the clock is the only honest source |
| `PresenceUpdated` | guild, user, status | recolours a member row |
| voice states in the cache | guild, user, channel, whether they are muted or deafened, from the guild create and from every voice state update | `voice_rooms()` groups them by channel, so the interface can draw who is sitting in every voice channel rather than only the one it is in. a state with no channel is somebody leaving voice and their place goes with it, and the state is keyed by guild and user, so somebody moving between channels is in one room and not two |
| `MembersFetched` | guild, members, whether it was a search | fills the member pane |
| `HistoryPage` | channel, messages, whether more exist | prepends and keeps the scroll anchored |
| `ReadStateUpdated` | channel, last read id, mention count | clears or sets the unread marker |
| `CommandOk` / `CommandFailed` | nonce, result or typed error | resolves the pending row or shows the failure |
| `RateLimited` | route label, until | a small warn marker in the status line |
| `Latency(ms)` | heartbeat round trip | the status line number |
| `Error` | typed error, fatal flag | toast, or the error screen when fatal |

Events are ordered per channel. Across channels they are ordered by arrival, and
the interface must not assume anything else.

## snapshots

Anything the interface needs to draw that is not an event comes from the cache
view:

```rust
let view = handle.cache();              // cheap clone, read-only
let guilds = view.guilds();             // in the order discord sent them
let channels = view.channels(guild_id);
let messages = view.messages(channel_id, 50);   // newest last
let members = view.members(guild_id);
let user = view.user(user_id);
```

A snapshot is consistent for the duration of one call and may be stale a
millisecond later; the interface redraws on events, not on polling.

## errors

`Error` has a `class()` returning `Auth`, `Permission`, `RateLimit`, `Network`,
`Protocol` or `Internal`, and a `message()` that is safe to show. The interface
switches on the class, never on the text. `Auth` on a rest call means the token
is dead: the backend emits `Connection(AuthFailed)` and stops trying.

## accounts

one session per account, all in the platform's secure store. the first account a build
ever stored lives under the plain entry `discord-session`; every account added after
that lives under `discord-session:<user id>`, so a session stored before janem knew
about accounts is still found.

the list of accounts is its own entry, `discord-accounts`, holding a json array of
`{id, name}`. nothing in it is secret: an id and a display name, which is what makes it
safe to draw on the settings screen. a list that will not parse reads as empty rather
than stopping a start.

`TokenStore::load_for/save_for/clear_for(account: Option<&str>)` is the whole surface.
`None` means the plain entry, which is the route for a session stored before accounts
existed; an id means that account. `accounts()`, `remember(&account)` and
`forget_account(id)` keep the list in step.

who an account is takes one request to discord (`GET /users/@me`), made once, right
after the session is captured. if that request fails the session is still kept under the
plain entry and named on the next start, so a flaky network never throws away a sign in.

switching closes the connection in use before the other account's session is read, so
two accounts are never live at once, and the interface's state is dropped with it so the
account being left takes its guilds, its messages and its half-typed line along.

## what the backend guarantees

- no event is emitted for a channel before `Ready`
- every id in an event can be resolved through the cache view, except ids of
  things that were deleted in the same batch
- a command that needs a permission check the client cannot do locally will fail
  with `Permission` instead of silently doing nothing
- the store never blocks a command; a slow disk shows up as a late `HistoryPage`,
  never as a hung send

## the jitter buffer

sound is not played the moment it lands. each packet waits in a buffer, per stream,
until the one before it has played, so a packet that arrives a little late still plays
in order instead of being skipped or played out of turn. that is the whole difference
between a call that sounds like a call and one that clicks whenever the network hiccups.

the shape: a `Jitter` holds a queue per stream, ordered by sequence number with the
wrapping that 16-bit sequence numbers need. `push` takes a packet, `due` hands back what
should play on this twenty millisecond tick, one packet per stream. a stream starts
playing as soon as its first packet arrives, so the first word is not delayed.

a packet that never arrives is concealed rather than left as a hole: the decoder is
asked for packet loss concealment, which is a guess built from the sound around it and
sounds far better than silence. three in a row may be concealed; past that the stream
jumps to what has actually arrived, because a stream that fell a second behind should
catch up rather than conceal a silence nobody sent. a stream with one packet held waits
up to eighty milliseconds for the one before it, then gives up the same way.

muting, volume and who is talking all moved to the playing side with it: a packet
carries who sent it, so a concealed one still lights the right name.

## the microphone's gate

`Command::Talking { on }` opens or shuts the microphone without leaving the call. the
gate is one `AtomicBool` shared with the sender: while it is shut, the sender throws
away what the microphone caught instead of sending it late, tells the server the person
stopped talking, and sends encoded silence in its place. discord wants a packet every
twenty milliseconds for as long as the call lasts, so a shut microphone is quiet rather
than absent, and the call does not drop.

push to talk is that gate with a key held down. the terminal reports a release only when
it supports the keyboard enhancement protocol, which janem asks for at startup; where it
is refused, one press of the same key toggles the gate instead, because a hold that never
ends would leave the microphone open with no sign.

## voice, in layers

voice is four layers, and each one is honest about what it does not do yet.

the gateway layer asks to join a channel and reads the two dispatches that answer
it: the voice state, which carries the session id and the channel, and the voice
server, which carries the token and the endpoint. leaving clears both, so a second
join never reuses an old server or an old token.

the socket layer in `voice.rs` opens the voice websocket and walks the handshake:
hello for the heartbeat interval, identify with the server, the user and the
session, ip discovery over udp to learn the address the server sees us from,
select protocol to choose the transport and the mode, and finally the session
description, which carries the secret key and the ssrc we speak as.

the packet layer in `voice/packet.rs` is the wire shape and nothing else. a voice
packet is a twelve byte header, two of version and payload type, two of sequence,
four of timestamp in samples at forty eight kilohertz, four of the ssrc, and then
the sealed frame. the nonce is the header followed by twelve zero bytes, so both
ends build it from the packet they already hold and it is never sent. sealing is
xsalsa20-poly1305, which is the mode discord gives every client that does not ask
for a newer one. a mode we cannot seal is refused by name, because a call that
looks connected and stays silent is worse than a call that says why it will not
start. `Sequencer` hands out the numbers: one sequence per packet, and the clock
forward by the samples the packet carried, which is 960 for twenty milliseconds.

the audio layer in `voice/audio.rs` is behind the `audio` feature, because it is
the one piece that binds native code. `Collector` takes whatever sized chunks the
device hands over and returns whole twenty millisecond blocks, keeping the
remainder for the next chunk, because opus only takes exactly 960 frames and a
device hands over anything. `Encoder` is opus at forty eight kilohertz stereo in
voip mode, which is what a voice client is meant to ask for. `open` finds an input
device that will run at forty eight kilohertz and pushes its sound down a channel;
a device that will not run at that rate is refused by name and by rate rather than
resampled, because resampling in the client is a second project and a place for
sound to drift. opus builds from source on the same toolchain in about twenty
seconds, so the flag costs nothing but the dependency.

the handshake now hands back a `VoiceConnection` instead of a description: the udp
socket the server answered on, the address sound goes to, the key, the ssrc and the
sequencer, with `send_frame` taking one opus frame, sealing it and putting it on the
wire. that is proven end to end in a test that binds a stand in server socket, sends
a frame, receives it, and opens it back to the same bytes with the same numbers, and
then checks the second frame moves both numbers on by one frame's worth.

`voice/noise.rs` sits between the collector and the encoder and is not behind a
feature, because it is arithmetic on a block of numbers rather than a device. it does
two things: a steep high pass, two one pole stages at 90 hz, and a gate whose floor is
learned from the quiet blocks rather than set to a number, falling fast and rising
slowly so a voice does not become the floor it is measured against. the gate ramps
rather than switching, and holds open for a quarter of a second after the last loud
block, because a gate that shuts between words is worse to listen to than a room.

the sending loop in `voice/sender.rs` joins the two: it opens the microphone, pulls
whole blocks out of the collector, encodes each one, seals it and sends it on a
twenty millisecond timer, sets the speaking flag when sound starts flowing and
clears it a quarter of a second after it stops. the queue is capped at one second of
sound and the oldest block goes when it is full, because late sound is worse than a
short gap. the device stream runs on its own thread, since cpal's stream is not
sendable and a call is a tokio task; dropping the handle stops it.

the socket has a task of its own after the handshake: it beats on the interval the
hello gave, sends whatever the call asks it to send through a channel, and ends when
the socket closes. leaving a channel aborts that task, which drops the connection,
the socket and the microphone together instead of leaving them running behind an
idle screen.

the listening side in `voice/receive.rs` reads the same socket: it opens each packet
with the same key, decodes the frame with opus, and pushes the sound into the
speaker's ring, which plays silence when nobody is talking. a packet that will not
open is skipped rather than fatal, because the server also sends things that are not
sound and a wrong key should sound like silence, not crash a call. the speaker, like
the microphone, runs on its own thread with a short ring, so sound that cannot be
played in time is dropped rather than drifting behind.

what is still missing in voice, and is not claimed: every speaker goes into one
mixed stream, so there is no per person volume, no per person mute and no speaking
ring driven by what actually arrives; there is no jitter buffer, so a bursty network
sounds like gaps; and dave, discord's end to end encryption for calls, is not
implemented, which a server can require before it will carry a call at all.

dave has a way in. `davey` is a pure rust implementation of the protocol published
in december, and it compiles on this machine against the same toolchain with no
native code at all, behind the `dave` feature. `voice/dave.rs` wraps one session and
answers what the socket asks: the server's external sender, a key package, proposals
that turn into a commit and a welcome, a welcome that joins the group, a commit from
someone else, the transition the server names, and the seal and open around each
opus frame. sealing before the exchange has finished is refused in words rather than
sending plain sound into an encrypted call.

the same module keeps the stream to person map, which is what per person volume, per
person mute and a speaking ring driven by arriving sound all need.

the socket answers the exchange. identify now carries the highest dave version this
client speaks, and when the session description names a version a session is made for
the call. every encryption frame the server sends is read into one step and answered
in one place: the server's external sender is taken and our key package goes out, the
proposals come back as a commit and a welcome, a commit or a welcome is taken and
answered with ready or invalid, a new epoch starts the group over, and a protocol
change is prepared and answered with ready.

the sound goes through the group too. in an encrypted call the opus frame is sealed
with the group key before the packet is sealed with the call's key, which is the order
the protocol wants: encryption sits above transport, not instead of it. until the
exchange has finished there is no group key, and the sender holds the frame back
rather than sending plain sound into an encrypted call. the receiving side reads the
stream a packet came from, asks the group who that is, and opens the frame as that
person; a stream nobody has claimed yet is skipped rather than guessed at.

the group is told who is in the call. the client list the server sends sets the
expected members, a client disconnect removes one, and the server's speaking message,
which carries both the user and the stream they speak on, is what fills the stream to
person map. that message is also the reason a frame without a user is ignored: the
client sends the same opcode about itself, and reading that as a map entry would put
the wrong person on a stream.

a call also knows how loud each person is. `Callers` keeps the stream to person map
and a mute and a gain per person, and the receiving side shapes each person's sound
before it reaches the speaker: muted is silence, and a gain is applied with
saturation so a loud voice cannot wrap around into a crackle. the map is built in
every call, encrypted or not, because a mute per person is worth having in a call
with no encryption at all. what is not wired is the interface half: there are no keys
yet to mute the person under the cursor or turn them up, so the settings exist and
nothing sets them.

the devices are his to choose. `janem devices` lists the microphones and speakers the
machine has and marks the default of each, and a `[voice]` section in the config names
another by that name: `input` for the microphone, `output` for the speaker. empty
means the system default, which is what the machine picks on its own. on his machine
that command prints one of each, the amd microphone array and the realtek speakers.

the interface hears who is in the call. every voice state the gateway sends is kept per
channel, a state with no channel removes that person, and the channel joined is sent to
the interface with the name, the mute and the deafen of each person in it. the status
line counts them, so "voice: connected, 3 in the call" answers the first question
anyone has after joining. the name comes from the member the state carries, so no
second lookup is needed and nobody shows as a number.

the interface draws them. the people in the call sit under the channel they are in,
indented, with a dot and the word muted or deaf when the server says so, and nothing
appears when he is not in a call. checked at 100x30, 140x40 and 180x50 by rendering the
frame in a test and reading it back, which is how every screen here is checked.

the keys are his. in a call the channel pane drives the people in it: `[` and `]` walk
them, `m` silences the one picked, `+` and `-` turn them up and down by ten percent, and
the hint line names all of it while a call is up. the picked row carries the selection
marker, a silenced person says muted, and a changed volume shows as a percentage, so a
key press is never a guess. what he sets stays set when the server speaks again.

the ring comes from the sound, not from a claim. the listening side remembers who it
heard in the last four hundred milliseconds and, every fifth of a second, tells the
interface when that set changes; a person talking gets a filled dot in an accent colour,
a quiet one a hollow dot. nothing in that path touches the sound itself, and a call with
the speakers off still shows who is talking.

screen share has its first unknown cleared. discord wants vp8 or h264 for video, and the
h264 encoder that ships as a rust crate builds its own c++ source on this machine in
about thirty seconds, behind a `video` feature that nothing uses yet. that was the piece
most likely to be a wall, and it is not one. the rest of screen share is a capture path,
a frame clock and a decoder, and none of it is started.

the stream messages exist in code now, tested for their shape: asking to share, naming a
share, holding it and stopping it, and the voice state that says this client is sending
video. nothing sends them yet, because a share with no video behind it is a button that
lies, so they wait for the capture path rather than shipping as a dead key.

screen share can take a picture now. `voice/capture.rs`, behind the `video` feature,
grabs a screen, shrinks it to a size worth sending, turns it into the colour planes h264
wants, and encodes a frame to annex b. the shrinking and the colour conversion are
written here rather than taken from a dependency, because that is what decides whether a
share looks like the screen or like noise, and they are tested without a screen: black is
16 and white is 235 in the limited range h264 expects.

it was run against the real screen on this machine: 640x360 in, 13 kilobytes of h264 out,
in about two tenths of a second. that test is ignored by default because it reads the
screen, and run by hand.

the share has a wire now. `voice/share.rs` takes one encoded frame, splits the annex b
stream into its nal units, cuts each unit into datagrams that fit, seals every one with
the lite nonce, sets the marker on the last packet of each unit, and puts them on the
socket in order while moving the clock forward one frame at the frame rate. a stream with
no start code is one unit rather than nothing, which is a mistake the tests caught.

proven on this machine end to end, by hand: a real screen at 640x360 encoded to 13111
bytes and went out as 14 sealed packets. the suite also sends a frame over a real udp
socket pair and opens every packet back, checking the small unit arrives whole, the big
one arrives as fu-a fragments, and the start and end bits land where they should.

the share runs on a clock now: `share::run` takes a source that hands over one encoded
frame, sends it at the frame rate, and stops when it is told to, which is a flag from
whoever started it. the source is a closure rather than a screen, so the clock is tested
without a screen and without an encoder, and the loop is the same code a real share uses.

the share socket is open now. `voice/stream.rs` holds the whole second connection: the
two gateway answers that name it (a create answer with the stream key and the media
server, a server answer with the host and the token), the identify that asks for video
and a screen stream, the protocol selection that offers h264 beside opus and asks for
the counter nonce, and the video status that tells the server the picture sits one ssrc
above the audio one. the share identifies with the call's own session id, which is the
detail that took reading a working client to find, and it speaks version seven of the
voice protocol rather than the audio side's four.

a share socket that picks any mode other than the counter nonce is refused before a
packet goes out, the same way the audio side refuses a mode it cannot seal. a fake server
in the tests runs the whole handshake: hello, identify, the udp question, the protocol
selection, the key, and the video status, and it checks the status names ssrc plus one.

the interface can start one now. `s` in a call sends a share command, which puts up the
video state, asks for a stream, and waits for the two answers; when both are in, the
client opens the share socket and runs the frame clock with the real screen and a real
encoder behind it. pressing `s` again stops the clock, deletes the stream and puts the
video state back down. leaving the call does the same, so a share can never outlive the
call it belonged to. outside a call the key says it needs one instead of doing nothing.

the encoder is set up for what a share actually is: screen content, real time, at the
lowest complexity, which trades detail per frame for a frame that arrives on time. with
that, a 640x360 frame is about a tenth of a second here including the grab, so the clock
asks for twelve frames a second and waits for each one instead of dropping it. a slower
machine gets fewer frames rather than a queue of stale ones.

a watched share draws now. the picture is reduced to brightness blocks and drawn inside a
rounded box titled with the sharer's name, over the message area and under any popup, with
ten steps of character from blank to a filled block. it is deliberately small and plain:
a terminal cell is not a pixel, and a preview that pretended to be the real thing would be
a worse lie than a small honest one. the box clears what is under it, so no message text
bleeds through the picture.

the last wire is in: a share arriving on the voice socket becomes the preview. the sound
path and the picture share one socket, so a packet is looked at once and either it is a
video packet, in which case it goes to the assembler and the decoder, or it is sound and
goes to the codec. pictures are handed to the interface at most four times a second,
which is more than a terminal can show and far less than a share sends, and the box is
titled with whoever the call roster says owns that ssrc.

what is still not proven: none of this has been in a real call yet.

## screen share, what the reference says

discord does not document screen sharing, so these are read from a working client,
`@xijulian/discord-video-stream` version 3.2.4, whose source is readable on jsdelivr.
the opcodes are in `src/client/GatewayOpCodes.ts` and the payloads in
`src/client/Streamer.ts`.

a stream is three gateway messages on the ordinary socket, not the voice one:

- `STREAM_CREATE` (18) with `{ type: "guild", guild_id, channel_id, preferred_region }`
- `STREAM_SET_PAUSED` (22) with `{ stream_key, paused: false }` where the key is
  `guild:<guild_id>:<channel_id>:<user_id>`
- `STREAM_DELETE` (19) with `{ stream_key }` to stop

janem sends the first and the last of those and not the pause: there is no pause in the interface,
and the number 22 is now the voice socket's dave execute transition as well, so a pause helper
would have to take its number from this reference and not from `voice::op`.

and one voice state: `VOICE_STATE_UPDATE` (4) with `self_video: true` in the same
channel, which is what tells discord this client is sending video.

the stream is a second voice connection, not a mode of the first one. `STREAM_CREATE` is
answered with a server and a token, and the client opens another voice socket to it,
identifies with the same handshake janem already implements, and speaks there with its
own ssrc. the voice opcodes that matter for it are `VIDEO` (12), `MEDIA_SINK_WANTS` (15),
which is how a client says it wants video, `SESSION_UPDATE` (14) and `SPEAKING` (5), with
`speaking: 2` rather than 1 for video rather than sound.

so screen share reuses almost everything voice already has: the same identify, the same
key exchange, the same packet sealing, and a second connection alongside the first. what
is new is the codec, the rtp payload type for video, the frame clock, and the fact that
frames are drawn rather than played.

the packet shape is read now, and it is different from sound in three ways that would
each have cost a day of silence. video is sealed with `aead_xchacha20_poly1305_rtpsize`, the
same mode sound uses, which `stream.rs`'s tests assert when the mode is chosen: a counter in
the first four bytes of the nonce with the counter also appended to the packet. the header
carries a marker bit on the last packet of a frame. and every packet carries one rtp extension, a playout delay of zero,
which discord expects and which is easy to omit and then wonder why nothing arrives.

`voice/video.rs` has all of it with tests: the header with its marker bit, the extension,
the lite nonce, sealing and opening, and fu-a fragmentation of an h264 frame into packets
that fit a datagram, with the start and end bits on the first and last fragment. h264 is
payload type 101, the clock is ninety kilohertz, and the mtu is 1200.

that is the last piece to read before any of this is written into janem. every piece is
tested against the wire shapes and the library, but a call with another person in it
is the only thing that can prove the exchange finishes and sound comes back. the next
time he joins a call with the audio and dave flags on, that is the test.
