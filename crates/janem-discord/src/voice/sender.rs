//! the loop that makes a call audible in one direction: microphone in, packets out.
//!
//! it is behind the `audio` feature with the rest of the sound code. the shape is a
//! timer, not a stream: discord wants twenty milliseconds of sound every twenty
//! milliseconds, so a tick pulls one block off the queue and sends it. when the
//! microphone falls behind, the queue is capped and the oldest sound is dropped
//! rather than sent late, because late sound is worse than a small gap.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::error::Error;

use super::audio::{self, Block, Collector, Encoder};
use super::VoiceConnection;

/// one packet every twenty milliseconds
const TICK: Duration = Duration::from_millis(20);

/// how much sound may wait to be sent. a second of slack is plenty and anything
/// beyond it is stale, so it goes
const QUEUE_LIMIT: usize = 50;

/// how long after the last frame we tell the server he stopped talking
const TAIL: Duration = Duration::from_millis(250);

/// open the microphone and send sound until the call ends or the device goes away
pub async fn run(mut call: VoiceConnection, device: Option<String>) -> Result<(), Error> {
    let (capture, mut sound) = audio::open(device.as_deref())?;
    tracing::info!("voice: sending from {}", capture.device_line());

    let mut encoder = Encoder::new()?;
    let mut collector = Collector::new();
    let mut queue: VecDeque<Block> = VecDeque::new();
    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut talking = false;
    let mut last_frame = Instant::now();

    loop {
        tokio::select! {
            chunk = sound.recv() => {
                let Some(chunk) = chunk else {
                    // the device stopped. say he is quiet and end cleanly rather than
                    // leave the ring around his name lit forever
                    let _ = call.speaking(false);
                    return Ok(());
                };
                for block in collector.push(&chunk) {
                    if queue.len() >= QUEUE_LIMIT {
                        queue.pop_front();
                    }
                    queue.push_back(block);
                }
            }
            _ = ticker.tick() => {
                if let Some(block) = queue.pop_front() {
                    let frame = encoder.encode(&block)?;
                    call.send_frame(&frame).await?;
                    last_frame = Instant::now();
                    if !talking {
                        call.speaking(true)?;
                        talking = true;
                    }
                } else if talking && last_frame.elapsed() > TAIL {
                    call.speaking(false)?;
                    talking = false;
                }
            }
        }
    }
}
