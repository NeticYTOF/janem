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

    /// decode one frame. the result is borrowed from the player, so it has to be
    /// handed to the speaker before the next frame is decoded
    pub fn decode(&mut self, frame: &[u8]) -> Result<&[i16], Error> {
        let wrote = self
            .opus
            .decode(Some(frame), &mut self.out, false)
            .map_err(|e| Error::Protocol(format!("voice: opus refused a packet: {e}")))?;
        Ok(&self.out[..wrote * 2])
    }
}

/// read the socket until it closes, opening each packet and playing what is inside
pub async fn run(
    socket: Arc<UdpSocket>,
    key: Vec<u8>,
    output: Output,
    dave: Option<super::DaveSlot>,
    callers: super::CallersHandle,
    events: tokio::sync::mpsc::Sender<crate::client::ClientEvent>,
) -> Result<(), Error> {
    let mut player = Player::new()?;
    let mut buffer = vec![0u8; 2048];
    let mut played = 0u64;
    // who was heard recently, so the interface can show a ring around the people who
    // are actually talking rather than the ones who say they are
    let mut heard: std::collections::HashMap<u64, std::time::Instant> =
        std::collections::HashMap::new();
    let mut announced: Vec<u64> = Vec::new();
    let mut last_sweep = std::time::Instant::now();
    // a watched share is decoded on this same socket: video packets carry a different
    // payload type, so they are picked out before the sound path ever sees them
    #[cfg(feature = "video")]
    let mut assembler = super::watch::Assembler::new();
    #[cfg(feature = "video")]
    let mut watcher = super::watch::Player::new().ok();
    #[cfg(feature = "video")]
    let mut last_picture = std::time::Instant::now() - std::time::Duration::from_secs(1);
    loop {
        let (length, _from) = socket
            .recv_from(&mut buffer)
            .await
            .map_err(|e| Error::Network(format!("voice udp recv: {e}")))?;
        if length <= packet::HEADER_LEN + packet::TAG_LEN {
            continue;
        }
        #[cfg(feature = "video")]
        if let Some(incoming) = super::watch::parse(&buffer[..length]) {
            if let (Some(watcher), Ok(payload)) = (watcher.as_mut(), super::watch::open(&key, &incoming))
                && let Some(frame) = assembler.push(&payload, incoming.last)
                && let Ok(Some(picture)) = watcher.picture(&frame)
            {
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
                            rows: 12,
                            blocks: picture.blocks(34, 12),
                        })
                        .await;
                }
            }
            continue;
        }
        let ssrc = packet::ssrc_of(&buffer[..length]);
        let Ok((_, _, frame)) = packet::open(&key, &buffer[..length]) else {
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
        match player.decode(&frame) {
            Ok(samples) => {
                // how loud this person should be, and silence when they are muted. a
                // stream nobody has claimed plays as sent rather than being dropped.
                let mut shaped = samples.to_vec();
                let user = ssrc.and_then(|ssrc| {
                    callers.lock().ok().and_then(|callers| callers.user_for(ssrc))
                });
                if let Some(user) = user
                    && let Ok(callers) = callers.lock()
                {
                    callers.shape(user, &mut shaped);
                }
                output.push(&shaped);
                played += 1;
                if let Some(user) = user {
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
            Err(_) => continue,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::audio::{Collector, Encoder};

    #[test]
    fn a_frame_we_encoded_comes_back_as_sound() {
        let mut encoder = Encoder::new().expect("opus starts");
        let mut player = Player::new().expect("the decoder starts");
        let mut block = [0i16; FRAME_VALUES];
        for (i, value) in block.iter_mut().enumerate() {
            *value = (((i / 2) as f32 * 0.05).sin() * 6000.0) as i16;
        }
        let frame = encoder.encode(&block).expect("encodes");
        let samples = player.decode(&frame).expect("decodes");
        assert_eq!(samples.len(), FRAME_VALUES);
        // the sound that comes back is not silence, which is all a lossy codec
        // promises about a tone it has just been given
        assert!(samples.iter().any(|s| s.abs() > 100));
    }

    #[test]
    fn a_packet_of_noise_is_refused_rather_than_played() {
        let mut player = Player::new().expect("the decoder starts");
        assert!(player.decode(&[0xFF; 40]).is_err());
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
