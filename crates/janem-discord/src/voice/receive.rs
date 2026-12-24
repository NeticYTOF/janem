//! the listening side of a call: packets in, sound out.
//!
//! every packet that arrives on the voice socket is sealed the same way the ones we
//! send are, so it opens with the same key. what comes out is one opus frame, which
//! decodes to twenty milliseconds of sound and goes into the speaker's ring. a
//! packet that will not open is skipped rather than fatal: the server also sends
//! things that are not sound, and a wrong key shows up as silence instead of a crash.

use std::sync::Arc;

use audiopus::coder::Decoder as Opus;
use audiopus::{Channels, SampleRate};
use tokio::net::UdpSocket;

use crate::error::Error;

use super::audio::{Output, FRAME_VALUES};
use super::packet;

/// one opus packet, decoded into sound
pub struct Player {
    opus: Opus,
    out: Vec<i16>,
}

impl Player {
    pub fn new() -> Result<Self, Error> {
        let opus = Opus::new(SampleRate::Hz48000, Channels::Stereo)
            .map_err(|e| Error::Protocol(format!("voice: the opus decoder would not start: {e}")))?;
        Ok(Self { opus, out: vec![0i16; FRAME_VALUES] })
    }

    /// decode one frame, or conceal the one that never arrived. the result is borrowed
    /// from the player, so it has to be handed to the speaker before the next frame is
    /// decoded
    pub fn decode(&mut self, frame: Option<&[u8]>) -> Result<&[i16], Error> {
        let wrote = self
            .opus
            .decode(frame, &mut self.out, false)
            .map_err(|e| Error::Protocol(format!("voice: opus refused a packet: {e}")))?;
        Ok(&self.out[..wrote * 2])
    }
}

/// one packet on its way to the speaker
pub struct Waiting {
    /// who sent it, when the call knows
    pub user: Option<u64>,
    /// the opus frame, or none when the packet that should have been here never arrived
    pub frame: Option<Vec<u8>>,
}

/// how many packets a stream holds before it starts playing
const DEPTH: usize = 3;
/// how long the oldest packet waits for the one before it before it plays anyway
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(80);
/// how many packets in a row may be concealed before the stream jumps to what has
/// actually arrived, so one bad second does not leave it playing behind forever
const CONCEAL_LIMIT: u8 = 3;
/// how many packets one stream may hold. a burst beyond this is stale, not late
const HELD_LIMIT: usize = 50;

/// is `a` after `b`, with the sequence numbers wrapping the way they do
fn ahead(a: u16, b: u16) -> bool {
    a.wrapping_sub(b) < 0x8000 && a != b
}

/// one person's stream, as it waits to be played
struct Stream {
    /// the sequence number the next packet to play should have
    next: u16,
    /// what has arrived and not played, in order
    packets: std::collections::VecDeque<(u16, Option<u64>, Vec<u8>, std::time::Instant)>,
    /// who was last heard on this stream, so a concealed packet still lights the right
    /// name rather than nobody
    last_user: Option<u64>,
    /// how many packets in a row have been concealed
    missed: u8,
}

/// the jitter buffer
///
/// sound waits here long enough that a packet arriving a little late still plays in
/// order, which is the difference between a call that sounds like a call and one that
/// clicks and stutters whenever the network hiccups. a packet that never arrives is
/// concealed rather than left as a hole, and a stream that falls too far behind jumps
/// forward instead of playing old sound forever.
#[derive(Default)]
struct Jitter {
    streams: std::collections::BTreeMap<u64, Stream>,
}

impl Jitter {
    fn new() -> Self {
        Self::default()
    }

    /// take one packet in
    fn push(
        &mut self,
        ssrc: u64,
        seq: u16,
        user: Option<u64>,
        frame: Vec<u8>,
        now: std::time::Instant,
    ) {
        let stream = self.streams.entry(ssrc).or_insert_with(|| Stream {
            next: seq,
            packets: std::collections::VecDeque::new(),
            last_user: None,
            missed: 0,
        });
        // a packet already held, or one so old it is behind what has played, is a
        // duplicate of sound already heard
        if !ahead(seq, stream.next) && seq != stream.next {
            return;
        }
        if stream.packets.iter().any(|(held, _, _, _)| *held == seq) {
            return;
        }
        let at = stream
            .packets
            .iter()
            .position(|(held, _, _, _)| ahead(*held, seq))
            .unwrap_or(stream.packets.len());
        stream.packets.insert(at, (seq, user, frame, now));
        while stream.packets.len() > HELD_LIMIT {
            stream.packets.pop_front();
            stream.next = stream.next.wrapping_add(1);
        }
    }

    /// what should play now: one packet per stream, a concealment where one is missing
    fn due(&mut self, now: std::time::Instant) -> Vec<Waiting> {
        let mut out = Vec::new();
        for stream in self.streams.values_mut() {
            let Some((head, head_user, _, head_at)) = stream.packets.front() else {
                continue;
            };
            let head = *head;
            let head_user = *head_user;
            let waited = now.saturating_duration_since(*head_at);
            if head == stream.next {
                let (_, user, frame, _) = stream
                    .packets
                    .pop_front()
                    .expect("the head was just read");
                stream.last_user = user.or(stream.last_user);
                stream.next = stream.next.wrapping_add(1);
                stream.missed = 0;
                out.push(Waiting { user, frame: Some(frame) });
                continue;
            }
            // the head is ahead of what should play, so something in between is missing
            if ahead(head, stream.next) {
                if stream.packets.len() >= DEPTH || waited >= PATIENCE {
                    stream.missed = stream.missed.saturating_add(1);
                    if stream.missed > CONCEAL_LIMIT {
                        // too far behind: skip to what has arrived rather than
                        // conceal a silence nobody is sending
                        stream.next = head;
                        stream.missed = 0;
                        continue;
                    }
                    stream.next = stream.next.wrapping_add(1);
                    out.push(Waiting { user: head_user.or(stream.last_user), frame: None });
                }
                continue;
            }
            // the head is behind what should play, which is late sound, not missing sound
            stream.packets.pop_front();
        }
        out
    }
}

/// read the socket until it closes, opening each packet and playing what is inside
pub async fn run(
    socket: Arc<UdpSocket>,
    key: Vec<u8>,
    // without one the pictures and who is talking still come
    output: Option<Output>,
    dave: Option<super::DaveSlot>,
    callers: super::CallersHandle,
    events: tokio::sync::mpsc::Sender<crate::client::ClientEvent>,
) -> Result<(), Error> {
    let mut player = Player::new()?;
    let mut buffer = vec![0u8; 2048];
    let mut played = 0u64;
    // the speaker's clock: one packet every twenty milliseconds, whatever the network
    // did in between
    let mut jitter = Jitter::new();
    let mut ticker = tokio::time::interval(std::time::Duration::from_millis(20));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // who was heard recently, so the interface can show a ring around the people who
    // are actually talking rather than the ones who say they are
    let mut heard: std::collections::HashMap<u64, std::time::Instant> =
        std::collections::HashMap::new();
    let mut announced: Vec<u64> = Vec::new();
    let mut last_sweep = std::time::Instant::now();
    // a watched share is decoded on this same socket: video packets carry a different
    // payload type, so they are picked out before the sound path ever sees them
    #[cfg(feature = "video")]
    let mut watching: std::collections::HashMap<u32, (super::watch::Assembler, super::watch::Player)> =
        std::collections::HashMap::new();
    #[cfg(feature = "video")]
    let mut last_picture = std::time::Instant::now() - std::time::Duration::from_secs(1);
    loop {
        // the socket and the clock take turns: packets land in the buffer as they
        // arrive, and what is due plays on the tick, in order
        tokio::select! {
        received = socket.recv_from(&mut buffer) => {
        let (length, _from) = received
            .map_err(|e| Error::Network(format!("voice udp recv: {e}")))?;
        if length <= packet::HEADER_LEN + packet::TAG_LEN {
            continue;
        }
        #[cfg(feature = "video")]
        if let Some(incoming) = super::watch::parse(&buffer[..length]) {
            // each has pieces and a decoder of its own, or two pictures become one
            if !watching.contains_key(&incoming.ssrc)
                && let Ok(player) = super::watch::Player::new()
            {
                watching.insert(incoming.ssrc, (super::watch::Assembler::new(), player));
            }
            let Some((assembler, watcher)) = watching.get_mut(&incoming.ssrc) else { continue };
            let Ok(payload) = super::watch::open(&key, &buffer[..length]) else { continue };
            let Some(frame) = assembler.push(&payload, incoming.timestamp, incoming.last) else { continue };
            #[cfg(feature = "dave")]
            let frame = match &dave {
                Some(group) => {
                    let who = callers.lock().ok().and_then(|callers| callers.user_for(incoming.ssrc));
                    let Some(who) = who else { continue };
                    let Ok(frame) = group.lock().await.decrypt_picture(who, &frame) else { continue };
                    frame
                }
                None => frame,
            };
            if let Ok(Some(picture)) = watcher.picture(&frame) {
                // four pictures a second is more than the interface can show and far
                // less than a share sends
                if last_picture.elapsed() >= std::time::Duration::from_millis(250) {
                    last_picture = std::time::Instant::now();
                    let user_id = callers
                        .lock()
                        .ok()
                        .and_then(|callers| callers.user_for(incoming.ssrc))
                        .map(|id| id.to_string());
                    let _ = events
                        .send(crate::client::ClientEvent::Share {
                            user_id,
                            columns: 34,
                            rows: picture.cells(34, 12),
                            // finer than the corner it is in, for when it is made big
                            blocks: picture.blocks(136, 72),
                            watched: false,
                        })
                        .await;
                }
            }
            continue;
        }
        let ssrc = packet::ssrc_of(&buffer[..length]);
        let Ok((seq, _, frame)) = packet::open(&key, &buffer[..length]) else {
            continue;
        };

        // in an encrypted call the frame inside the packet is sealed with the group
        // key as well, and opening it needs to know who sent it. a stream nobody has
        // claimed yet is skipped rather than guessed at.
        #[cfg(feature = "dave")]
        let frame = match (&dave, packet::ssrc_of(&buffer[..length])) {
            (Some(group), Some(ssrc)) => {
                let mut group = group.lock().await;
                match group.user_for(ssrc) {
                    Some(user_id) => match group.decrypt_opus(user_id, &frame) {
                        Ok(opened) => opened,
                        Err(_) => continue,
                    },
                    None => continue,
                }
            }
            _ => frame,
        };
        #[cfg(not(feature = "dave"))]
        let _ = &dave;
        // who sent it, so the buffer can light the right name and apply that
        // person's volume when the packet finally plays
        let user = ssrc.and_then(|ssrc| {
            callers.lock().ok().and_then(|callers| callers.user_for(ssrc))
        });
        jitter.push(ssrc.map(u64::from).unwrap_or(0), seq, user, frame, std::time::Instant::now());
        }
        _ = ticker.tick() => {
            for waiting in jitter.due(std::time::Instant::now()) {
                let Ok(samples) = player.decode(waiting.frame.as_deref()) else {
                    continue;
                };
                // how loud this person should be, and silence when they are muted. a
                // stream nobody has claimed plays as sent rather than being dropped.
                let mut shaped = samples.to_vec();
                if let Some(user) = waiting.user
                    && let Ok(callers) = callers.lock()
                {
                    callers.shape(user, &mut shaped);
                }
                if let Some(output) = &output {
                    output.push(&shaped);
                }
                played += 1;
                if let Some(user) = waiting.user {
                    heard.insert(user, std::time::Instant::now());
                }
                // a sweep every fifth of a second is enough for a ring and cheap enough
                // that it never touches the sound path
                if last_sweep.elapsed() > std::time::Duration::from_millis(200) {
                    last_sweep = std::time::Instant::now();
                    heard.retain(|_, at| at.elapsed() < std::time::Duration::from_millis(400));
                    let mut now: Vec<u64> = heard.keys().copied().collect();
                    now.sort_unstable();
                    if now != announced {
                        announced = now.clone();
                        let ids: Vec<String> = now.iter().map(|id| id.to_string()).collect();
                        let _ = events
                            .send(crate::client::ClientEvent::VoiceSpeaking { user_ids: ids })
                            .await;
                    }
                }
                if played == 1 {
                    tracing::info!("voice: first packet decoded");
                }
            }
        }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::audio::{Collector, Encoder};

    fn at(ms: u64) -> std::time::Instant {
        std::time::Instant::now() + std::time::Duration::from_millis(ms)
    }

    fn frames(due: Vec<Waiting>) -> Vec<Option<Vec<u8>>> {
        due.into_iter().map(|waiting| waiting.frame).collect()
    }

    #[test]
    fn a_late_packet_still_plays_in_order() {
        let mut jitter = Jitter::new();
        let now = at(0);
        // the first packet sets where the stream starts, and plays at once
        jitter.push(1, 10, Some(7), vec![10], now);
        assert_eq!(frames(jitter.due(now)), vec![Some(vec![10])]);
        // the one after it is missing, and only one packet is held: wait, do not skip
        jitter.push(1, 12, Some(7), vec![12], now);
        assert!(jitter.due(now).is_empty(), "it waits for the one in between");
        // it turns up a little late, and everything still plays in order
        jitter.push(1, 11, Some(7), vec![11], now);
        assert_eq!(frames(jitter.due(now)), vec![Some(vec![11])]);
        assert_eq!(frames(jitter.due(now)), vec![Some(vec![12])]);
        assert!(jitter.due(now).is_empty());
    }

    #[test]
    fn a_packet_that_never_arrives_is_concealed_instead_of_holding_everything_up() {
        let mut jitter = Jitter::new();
        let now = at(0);
        jitter.push(1, 10, Some(7), vec![10], now);
        assert_eq!(jitter.due(now).len(), 1);
        jitter.push(1, 12, Some(7), vec![12], now);
        jitter.push(1, 13, Some(7), vec![13], now);
        jitter.push(1, 14, Some(7), vec![14], now);
        // three held is enough to say 11 is gone rather than merely late
        let concealed = jitter.due(now);
        assert_eq!(concealed.len(), 1);
        assert!(concealed[0].frame.is_none(), "the missing packet is concealed");
        assert_eq!(concealed[0].user, Some(7), "and it still lights the right name");
        assert_eq!(frames(jitter.due(now)), vec![Some(vec![12])]);

        // and with nothing else arriving, one held packet plays once the wait is up
        let mut patient = Jitter::new();
        patient.push(1, 20, None, vec![20], now);
        assert_eq!(patient.due(now).len(), 1);
        patient.push(1, 22, None, vec![22], now);
        assert!(patient.due(now).is_empty(), "still waiting for 21");
        let late = patient.due(now + std::time::Duration::from_millis(200));
        assert_eq!(late.len(), 1);
        assert!(late[0].frame.is_none(), "after the wait, 21 is concealed");
    }

    #[test]
    fn a_stream_that_falls_far_behind_jumps_to_what_arrived() {
        let mut jitter = Jitter::new();
        let now = at(0);
        jitter.push(1, 10, None, vec![10], now);
        for seq in 20..24u16 {
            jitter.push(1, seq, None, vec![seq as u8], now);
        }
        let mut concealed = 0;
        let mut heard = Vec::new();
        for _ in 0..10 {
            for waiting in jitter.due(now) {
                match waiting.frame {
                    Some(frame) => heard.push(frame[0]),
                    None => concealed += 1,
                }
            }
        }
        assert_eq!(concealed, 3, "a few are concealed, then it gives up");
        assert_eq!(heard, vec![10, 20, 21, 22, 23], "and it catches up to the sound that came");
    }

    #[test]
    fn a_duplicate_packet_is_dropped_rather_than_played_twice() {
        let mut jitter = Jitter::new();
        let now = at(0);
        jitter.push(1, 10, None, vec![10], now);
        jitter.push(1, 10, None, vec![10], now);
        assert_eq!(jitter.due(now).len(), 1);
        assert!(jitter.due(now).is_empty());
    }

    #[test]
    fn a_frame_we_encoded_comes_back_as_sound() {
        let mut encoder = Encoder::new().expect("opus starts");
        let mut player = Player::new().expect("the decoder starts");
        let mut block = [0i16; FRAME_VALUES];
        for (i, value) in block.iter_mut().enumerate() {
            *value = (((i / 2) as f32 * 0.05).sin() * 6000.0) as i16;
        }
        let frame = encoder.encode(&block).expect("encodes");
        let samples = player.decode(Some(&frame)).expect("decodes");
        assert_eq!(samples.len(), FRAME_VALUES);
        // the sound that comes back is not silence, which is all a lossy codec
        // promises about a tone it has just been given
        assert!(samples.iter().any(|s| s.abs() > 100));
    }

    #[test]
    fn a_packet_of_noise_is_refused_rather_than_played() {
        let mut player = Player::new().expect("the decoder starts");
        assert!(player.decode(Some(&[0xFF; 40])).is_err());
    }

    #[test]
    fn the_collector_and_the_player_agree_on_a_block() {
        // a block pushed through the collector is the shape the decoder produces
        let mut collector = Collector::new();
        let blocks = collector.push(&vec![0i16; FRAME_VALUES]);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].len(), FRAME_VALUES);
    }
}
