//! the loop that makes a call audible in one direction: microphone in, packets out.
//!
//! it is behind the `audio` feature with the rest of the sound code. the shape is a
//! timer, not a stream: discord wants twenty milliseconds of sound every twenty
//! milliseconds, so a tick pulls one block off the queue and sends it. when the
//! microphone falls behind, the queue is capped and the oldest sound is dropped
//! rather than sent late, because late sound is worse than a small gap.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::UnboundedReceiver;

use crate::error::Error;

use super::audio::{self, Block, Collector, Encoder};
use super::noise::Noise;
use super::VoiceConnection;

/// one packet every twenty milliseconds
const TICK: Duration = Duration::from_millis(20);

/// how much sound may wait to be sent. a second of slack is plenty and anything
/// beyond it is stale, so it goes
const QUEUE_LIMIT: usize = 50;

/// how long after the last frame we tell the server he stopped talking
const TAIL: Duration = Duration::from_millis(250);

/// send what the microphone hears until the call ends. without one, or once it has gone away,
/// silence goes out, as it does for one that is shut
///
/// `open` is the microphone's gate. while it is shut the sound is thrown away instead
/// of sent, and silence goes out in its place: discord expects a packet every twenty
/// milliseconds for as long as the call lasts, so a shut microphone is quiet rather
/// than absent. that is what push to talk needs.
pub async fn run(
    mut call: VoiceConnection,
    microphone: Option<(audio::Capture, UnboundedReceiver<Vec<i16>>)>,
    open: Arc<AtomicBool>,
    noise_on: Arc<AtomicBool>,
) -> Result<(), Error> {
    // the device is open for as long as this is held
    let (_capture, mut sound) = microphone.unzip();
    if let Some(capture) = &_capture {
        tracing::info!("voice: sending from {}", capture.device_line());
    }

    let mut encoder = Encoder::new()?;
    let mut noise = Noise::new();
    let mut collector = Collector::new();
    let mut queue: VecDeque<Block> = VecDeque::new();
    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut talking = false;
    let mut last_frame = Instant::now();
    // encoded once, since it never changes
    let silence = encoder.encode(&[0i16; audio::FRAME_VALUES])?;

    // discord ends a call that sends sound before it has said whose it is, and a shut
    // microphone sends silence without ever saying that somebody is talking
    call.speaking(false)?;
    loop {
        tokio::select! {
            chunk = async { sound.as_mut()?.recv().await }, if sound.is_some() => {
                let Some(chunk) = chunk else {
                    // the device stopped, and the rest of the call goes on without it
                    sound = None;
                    continue;
                };
                for block in collector.push(&chunk) {
                    if queue.len() >= QUEUE_LIMIT {
                        queue.pop_front();
                    }
                    queue.push_back(block);
                }
            }
            _ = ticker.tick() => {
                if sound.is_none() || !open.load(Ordering::Relaxed) {
                    // a shut microphone drops what it caught rather than sending it
                    // late, and the ring around the name goes out
                    queue.clear();
                    if talking {
                        call.speaking(false)?;
                        talking = false;
                    }
                    call.send_frame(&silence).await?;
                    continue;
                }
                if let Some(mut block) = queue.pop_front() {
                    // the room is taken out here rather than in the capture callback,
                    // so the work happens on one thread and the setting can change
                    // between blocks
                    noise.set_on(noise_on.load(Ordering::Relaxed));
                    noise.apply(&mut block);
                    let frame = encoder.encode(&block)?;
                    if !talking {
                        call.speaking(true)?;
                        talking = true;
                    }
                    call.send_frame(&frame).await?;
                    last_frame = Instant::now();
                } else if talking && last_frame.elapsed() > TAIL {
                    call.speaking(false)?;
                    talking = false;
                }
            }
        }
    }
}
