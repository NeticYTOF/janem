# The five audio rows: what each one actually needs

Written at `cf1a0c7`, reading the tree rather than remembering it. No source file was
touched for this document, and nothing here is built.

The five rows left in `docs/feature-gap.md` looked like one job. They are not: two are
REST, one is already done, one needs a file format the crate does not have, and one is a
setting for numbers that are already parameters. The order below follows that.

## 1. Device selection: already done, and it wants a command and a row

The backend side exists end to end.

- `voice::audio::devices()` lists the machine's microphones and speakers by name
  (`voice/audio.rs:151`).
- `voice::audio::open(Some(name))` picks a microphone by name and refuses with the name it
  was asked for when nothing matches (`voice/audio.rs:168`, `:209`); the speaker side is
  the same shape (`voice/audio.rs:335`).
- `config::VoiceConfig` already holds `input` and `output`, reads them from a `[voice]`
  section, and has tests for both (`config.rs:56-64`, `:234-247`).

What is missing is only that nothing can ask for the list: there is no
`Command::Devices`, so the interface cannot draw a picker. That is one command, one event,
one test, and a row in the settings drawer. It needs the `audio` feature to compile.

**Checkable without a device:** the command's dispatch and the event, with the listing
stubbed. **Not checkable:** that the names match what the machine prints.

## 2. Soundboard: entirely REST, no audio path at all

Discord plays the sound server-side. Sending one is a POST and nothing else, and the
soundboard resource confirms it fires a `VOICE_CHANNEL_EFFECT_SEND` gateway event rather
than carrying audio in either direction.

- `GET /soundboard-default-sounds` and `GET /guilds/{g}/soundboard-sounds` - the picker's
  contents, both plain reads.
- `POST /channels/{c}/send-soundboard-sound` with `{sound_id, source_guild_id?}` - the
  send. It requires being connected to the voice channel, not muted, not deafened and not
  suppressed.
- Guild sounds can be created, changed and deleted. Creation is a multipart upload with a
  file, at most 512 kb and 5.2 seconds - **exactly the shape `Rest::post_form` was built
  for last night**, so it costs nothing new.

This is the row that is secretly the same shape as what is already there: it is an emoji
with a sound instead of a picture. It needs no feature gate, and its tests are mock-REST
tests like the sticker ones.

**Checkable without a device:** everything except hearing the sound. **Not checkable:**
that a sound actually plays for other people.

## 3. Stage channels: an op the crate already sends, plus four routes

A stage is a voice channel whose voice state says whether you are a speaker or in the
audience. The crate already sends the op that carries it - `voice.rs:120` builds the
gateway's op 4 voice state update - so this is a matter of two more fields on a payload
that exists:

- joining as audience: `channel_id` plus `suppress: true`;
- asking to speak: `request_to_speak_timestamp`, an iso instant, on the same op;
- leaving the audience to speak: `request_to_speak_timestamp: null` and `suppress: false`
  once a moderator lets you up;
- becoming a speaker without asking, which is the moderator's own move.

The reading side is already there: `model.rs:1573` notes a member who is suppressed or in
the audience, and the interface has `is_stage` (`app.rs:162`, `adapter.rs:514`).

The liveness of a stage is a separate object: `POST`, `GET`, `PATCH` and `DELETE` on
`/stage-instances`, with a topic of 1 to 120 characters and a privacy level of 2 for guild
only. A stage channel is live exactly while a stage instance exists, and discord deletes
it by itself after minutes with no speakers - so a client that shows a stage must handle
the instance disappearing without anybody pressing anything.

**Checkable without a device:** the payloads and the four routes, by mock REST and by
asserting the op 4 body. **Not checkable:** that discord accepts a request to speak, which
needs a real stage and a moderator.

## 4. Voice messages: the one that needs a file format

A voice message is a message with `IS_VOICE_MESSAGE` (`1 << 13`, so 8192) whose attachment
carries `duration_secs` and `waveform`, and whose content type begins with `audio/`. The
waveform is one byte per datapoint, base64, at most 256 datapoints, sampled at most once
per 100 ms. Discord's own clients upload one channel of 48 kHz Opus at 32 kbps in an OGG
container.

What the crate has: a 48 kHz capture path (`voice/audio.rs:168`), an Opus encoder
(`voice/audio.rs:16`, `:451`), and a multipart upload (`rest.rs:2386`). What it does not
have, anywhere in the tree, is an OGG container - so this is the only one of the five that
writes a new format. The pieces, in order of how much they can be checked:

1. **an OGG page writer**: `OpusHead`, `OpusTags`, and pages of the encoded packets. Pure
   functions, no device, testable by parsing back what it writes and by the page checksum.
2. **the waveform**: 256 bytes from the recorded samples, base64. Also pure, also
   testable.
3. **the recorder**: start capture, keep the packets, stop on a key, and hand back a file
   and a duration. Needs a microphone.
4. **the send**: `payload_json` with `flags: 8192` and an `attachments` array naming
   `duration_secs` and `waveform`, and the file part typed `audio/ogg`. The upload path
   already builds a multipart form; it needs those two fields added, not a second path.

**The reading side is a gap too**, and it is smaller: `model::Attachment` (`model.rs:380`)
has no `waveform` and no `duration_secs`, so a voice message that arrives today loses the
two things that make it drawable. That part is two fields with defaults and a test, and it
should land first, because a voice message you cannot draw is not a voice message.

**Checkable without a device:** the page writer, the waveform, the payload, and the
attachment fields. **Not checkable:** that discord accepts the container, which is the one
thing that only a real send settles.

## 5. Stream quality: the numbers are already parameters

`voice/stream.rs:249` and `:268` already take `width`, `height`, `fps` and `kbps`, and
`video_status` (`:136`) advertises them to the other end through op 12, including
`max_bitrate` and `max_framerate`. So there is nothing to build in the encoder.

What is missing is where the numbers come from and how they change: a setting beside the
others in `config.rs`, and a way to send a new op 12 without dropping the share. That is a
config field, a command, and a payload.

**Checkable without a device:** the payload and the config round trip. **Not checkable:**
that a lower bitrate looks better rather than worse on a real connection, which is a
judgement, not a test.

## The order, and why

1. **Device selection** - smallest, already built, and it closes the support case that
   costs the most time: a call that will not open a device and cannot say which ones exist.
2. **Soundboard** - no audio path, reuses `post_form`, and it is the row most likely to be
   mistaken for audio work.
3. **Stage channels** - two fields on a payload that exists, plus four routes.
4. **Voice messages** - the largest, because of the container. Its reading half should
   land first and on its own.
5. **Stream quality** - last, because the knobs are already parameters and the value is a
   judgement that a test cannot make.

Two of the five need no feature gate at all (soundboard, stage), two need `audio` (device
selection, voice messages) and one needs `video` (stream quality). The default test run
does not compile the feature-gated files - six of them - so anything built behind `audio`
or `video` is only checked by a build with the feature on, and the 04:00 window should say
which feature each gate run used.
