//! the microphone side of a voice call: a device, a frame at a time.
//!
//! this module is behind the `audio` feature, because it binds native code, and a
//! build without it has to keep working and keep saying what is missing instead of
//! failing at the link step.
//!
//! the shape is three pieces that can each be understood on its own. `Collector`
//! turns whatever the device hands over, in whatever sized chunks, into exactly
//! twenty milliseconds of interleaved stereo, because that is the size opus and
//! discord both want. `Encoder` is opus itself at forty eight kilohertz stereo,
//! tuned for speech. `open` finds an input device that will run at forty eight
//! kilohertz and pushes its sound into a channel the sender drains.

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

use audiopus::coder::Encoder as Opus;
use audiopus::{Application, Channels, SampleRate};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;

use crate::error::Error;

/// discord speaks forty eight kilohertz
pub const RATE: u32 = 48_000;

/// one packet is twenty milliseconds, which is 960 frames of stereo
pub const FRAME_SAMPLES: usize = 960;

/// interleaved stereo, so twice the frames
pub const FRAME_VALUES: usize = FRAME_SAMPLES * 2;

/// an opus frame of speech never needs more than this, and a buffer that is too
/// small is the one mistake that loses sound silently
pub const MAX_OPUS: usize = 4_000;

/// what one twenty millisecond block of sound looks like before it is encoded
pub type Block = [i16; FRAME_VALUES];

/// gathers whatever the device gives us until there is a whole block to encode.
/// devices hand over anything from a few frames to thousands, and opus will only
/// take exactly 960, so the leftovers wait for the next chunk.
#[derive(Debug, Default)]
pub struct Collector {
    pending: Vec<i16>,
}

impl Collector {
    pub fn new() -> Self {
        Self::default()
    }

    /// take a chunk and return every whole block it completed
    pub fn push(&mut self, chunk: &[i16]) -> Vec<Block> {
        self.pending.extend_from_slice(chunk);
        let mut out = Vec::new();
        while self.pending.len() >= FRAME_VALUES {
            let mut block = [0i16; FRAME_VALUES];
            block.copy_from_slice(&self.pending[..FRAME_VALUES]);
            self.pending.drain(..FRAME_VALUES);
            out.push(block);
        }
        out
    }

    /// how much sound is waiting for the rest of its block
    pub fn waiting(&self) -> usize {
        self.pending.len()
    }

    /// throw away a partial block, which is what happens when the microphone stops
    pub fn clear(&mut self) {
        self.pending.clear();
    }
}

/// what a microphone heard, as the two sides a call carries: a mono one is the same on both,
/// and of more than two the first two are the front
fn two_sided(heard: &[i16], channels: u16) -> Vec<i16> {
    match channels {
        0 | 2 => heard.to_vec(),
        1 => heard.iter().flat_map(|&value| [value, value]).collect(),
        many => heard.chunks_exact(many.into()).flat_map(|frame| [frame[0], frame[1]]).collect(),
    }
}

/// lay a call's two sides out over the speakers there are: one gets both, and the ones past
/// the front two stay quiet. what is missing is silence, which is what nobody talking is
fn lay_out(waiting: &mut std::collections::VecDeque<i16>, slots: &mut [i16], channels: u16) {
    for frame in slots.chunks_mut(channels.max(1).into()) {
        let mut next = || waiting.pop_front().unwrap_or(0);
        let (left, right) = (next(), next());
        frame.fill(0);
        match frame {
            [both] => *both = ((i32::from(left) + i32::from(right)) / 2) as i16,
            [first, second, ..] => (*first, *second) = (left, right),
            [] => {}
        }
    }
}

/// opus, set up the way discord expects a voice client to set it up
pub struct Encoder {
    opus: Opus,
    out: Vec<u8>,
}

impl Encoder {
    pub fn new() -> Result<Self, Error> {
        let opus = Opus::new(SampleRate::Hz48000, Channels::Stereo, Application::Voip)
            .map_err(|e| Error::Protocol(format!("voice: the opus encoder would not start: {e}")))?;
        Ok(Self { opus, out: vec![0u8; MAX_OPUS] })
    }

    /// encode one block of sound into the frame that goes inside a packet
    pub fn encode(&mut self, block: &Block) -> Result<Vec<u8>, Error> {
        let wrote = self
            .opus
            .encode(block, &mut self.out)
            .map_err(|e| Error::Protocol(format!("voice: opus refused a frame: {e}")))?;
        Ok(self.out[..wrote].to_vec())
    }
}

/// a microphone that is running, and the sound it is handing over.
///
/// the device stream lives on a thread of its own, because cpal's stream is not
/// sendable and a call is driven by a tokio task. the thread parks while the call
/// is up, and the stream stops when this handle is dropped.
pub struct Capture {
    pub device: String,
    pub sample_rate: u32,
    pub channels: u16,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Capture {
    pub fn device_line(&self) -> String {
        format!("{} ({} Hz, {} ch)", self.device, self.sample_rate, self.channels)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// the microphones and speakers this machine has, in the order the system gives them.
/// a call that cannot open a device is fixed by naming one of these, so they have to be
/// easy to see without guessing.
pub fn devices() -> Result<(Vec<String>, Vec<String>), Error> {
    let host = cpal::default_host();
    let inputs = host
        .input_devices()
        .map_err(|e| Error::Protocol(format!("voice: the system would not list microphones: {e}")))?
        .filter_map(|device| device.name().ok())
        .collect();
    let outputs = host
        .output_devices()
        .map_err(|e| Error::Protocol(format!("voice: the system would not list speakers: {e}")))?
        .filter_map(|device| device.name().ok())
        .collect();
    Ok((inputs, outputs))
}

/// pick an input device and start it. the name is a hint: when it is given and no
/// device matches, the error names the one that was asked for.
pub fn open(wanted: Option<&str>) -> Result<(Capture, UnboundedReceiver<Vec<i16>>), Error> {
    // an unbounded channel so the device thread never blocks and never waits on the
    // sender. sound that piles up is dropped by the sender on purpose, not here.
    let (sender, receiver) = unbounded_channel();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(String, u16), String>>();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let thread_stop = stop.clone();
    let wanted = wanted.map(str::to_owned);

    std::thread::Builder::new()
        .name("janem-voice-in".into())
        .spawn(move || {
            match start(wanted.as_deref(), sender) {
                Ok((device, channels, stream)) => {
                    let _ = ready_tx.send(Ok((device, channels)));
                    // hold the stream open until the call ends
                    while !thread_stop.load(std::sync::atomic::Ordering::Relaxed) {
                        std::thread::park_timeout(std::time::Duration::from_millis(200));
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e.message().to_owned()));
                }
            }
        })
        .map_err(|e| Error::Protocol(format!("voice: could not start the microphone thread: {e}")))?;

    let (device, channels) = match ready_rx.recv() {
        Ok(Ok(pair)) => pair,
        Ok(Err(message)) => return Err(Error::Protocol(message)),
        Err(_) => {
            return Err(Error::Protocol("voice: the microphone thread stopped at once".into()))
        }
    };

    Ok((Capture { device, sample_rate: RATE, channels, stop }, receiver))
}

/// build the device and its stream. this runs on the microphone thread and does not
/// return until the stream is playing, so the caller learns whether it worked.
fn start(
    wanted: Option<&str>,
    sender: tokio::sync::mpsc::UnboundedSender<Vec<i16>>,
) -> Result<(String, u16, cpal::Stream), Error> {
    let host = cpal::default_host();
    let device = match wanted {
        Some(name) => host
            .input_devices()
            .map_err(|e| Error::Protocol(format!("voice: no input devices: {e}")))?
            .find(|d| d.name().map(|n| n.eq_ignore_ascii_case(name)).unwrap_or(false))
            .ok_or_else(|| Error::Protocol(format!("voice: there is no input device called {name}")))?,
        None => host
            .default_input_device()
            .ok_or_else(|| Error::Protocol("voice: this machine has no default microphone".into()))?,
    };
    let device_name = device.name().unwrap_or_else(|_| "microphone".into());

    // forty eight kilohertz or nothing. resampling inside the client would be a
    // second project and a place for sound to drift, so a device that will not run
    // at discord's rate is refused by name and by rate
    let chosen = device
        .supported_input_configs()
        .map_err(|e| Error::Protocol(format!("voice: {device_name} would not say what it can do: {e}")))?
        .find(|range| {
            range.sample_format() == SampleFormat::I16
                && range.min_sample_rate().0 <= RATE
                && range.max_sample_rate().0 >= RATE
        })
        .ok_or_else(|| {
            Error::Protocol(format!(
                "voice: {device_name} does not offer 16 bit sound at {RATE} Hz, so it cannot feed a call"
            ))
        })?;
    let config = chosen.with_sample_rate(cpal::SampleRate(RATE));
    let channels = config.channels();

    let stream = device
        .build_input_stream(
            &config.into(),
            move |data: &[i16], _: &cpal::InputCallbackInfo| {
                // a full channel means the sender has stopped reading, and losing
                // sound beats blocking the audio thread
                let _ = sender.send(two_sided(data, channels));
            },
            move |err| tracing::warn!("voice: the microphone said {err}"),
            None,
        )
        .map_err(|e| Error::Protocol(format!("voice: {device_name} would not start: {e}")))?;
    stream
        .play()
        .map_err(|e| Error::Protocol(format!("voice: {device_name} would not play: {e}")))?;

    Ok((device_name, channels, stream))
}

/// a speaker that is running, with a small ring of sound waiting to be played.
///
/// like the microphone, the stream lives on a thread of its own. the ring is short
/// on purpose: if sound cannot be played as fast as it arrives, dropping the oldest
/// keeps the call in the present instead of drifting further behind.
pub struct Output {
    pub device: String,
    pub sample_rate: u32,
    pub channels: u16,
    queue: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<i16>>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// how much decoded sound may wait to be played: a fifth of a second
pub const QUEUE_LIMIT: usize = 9_600;

impl Output {
    pub fn device_line(&self) -> String {
        format!("{} ({} Hz, {} ch)", self.device, self.sample_rate, self.channels)
    }

    /// hand decoded sound to the device, dropping the oldest when the ring is full
    pub fn push(&self, samples: &[i16]) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.extend(samples.iter().copied());
            while queue.len() > QUEUE_LIMIT {
                queue.pop_front();
            }
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// pick an output device and start it. the sound is handed over by `push`.
pub fn open_output(wanted: Option<&str>) -> Result<Output, Error> {
    let queue = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(String, u16), String>>();
    let thread_queue = queue.clone();
    let thread_stop = stop.clone();
    let wanted = wanted.map(str::to_owned);

    std::thread::Builder::new()
        .name("janem-voice-out".into())
        .spawn(move || match start_output(wanted.as_deref(), thread_queue) {
            Ok((device, channels, stream)) => {
                let _ = ready_tx.send(Ok((device, channels)));
                while !thread_stop.load(std::sync::atomic::Ordering::Relaxed) {
                    std::thread::park_timeout(std::time::Duration::from_millis(200));
                }
                drop(stream);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e.message().to_owned()));
            }
        })
        .map_err(|e| Error::Protocol(format!("voice: could not start the speaker thread: {e}")))?;

    let (device, channels) = match ready_rx.recv() {
        Ok(Ok(pair)) => pair,
        Ok(Err(message)) => return Err(Error::Protocol(message)),
        Err(_) => return Err(Error::Protocol("voice: the speaker thread stopped at once".into())),
    };
    Ok(Output { device, sample_rate: RATE, channels, queue, stop })
}

fn start_output(
    wanted: Option<&str>,
    queue: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<i16>>>,
) -> Result<(String, u16, cpal::Stream), Error> {
    let host = cpal::default_host();
    let device = match wanted {
        Some(name) => host
            .output_devices()
            .map_err(|e| Error::Protocol(format!("voice: no output devices: {e}")))?
            .find(|d| d.name().map(|n| n.eq_ignore_ascii_case(name)).unwrap_or(false))
            .ok_or_else(|| Error::Protocol(format!("voice: there is no output device called {name}")))?,
        None => host
            .default_output_device()
            .ok_or_else(|| Error::Protocol("voice: this machine has no default speaker".into()))?,
    };
    let device_name = device.name().unwrap_or_else(|_| "speaker".into());

    let chosen = device
        .supported_output_configs()
        .map_err(|e| Error::Protocol(format!("voice: {device_name} would not say what it can do: {e}")))?
        .find(|range| {
            range.sample_format() == SampleFormat::I16
                && range.min_sample_rate().0 <= RATE
                && range.max_sample_rate().0 >= RATE
        })
        .ok_or_else(|| {
            Error::Protocol(format!(
                "voice: {device_name} does not offer 16 bit sound at {RATE} Hz, so it cannot play a call"
            ))
        })?;
    let config = chosen.with_sample_rate(cpal::SampleRate(RATE));
    let channels = config.channels();

    let stream = device
        .build_output_stream(
            &config.into(),
            move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                let mut queue = match queue.lock() {
                    Ok(queue) => queue,
                    Err(_) => return,
                };
                lay_out(&mut queue, data, channels);
            },
            move |err| tracing::warn!("voice: the speaker said {err}"),
            None,
        )
        .map_err(|e| Error::Protocol(format!("voice: {device_name} would not start: {e}")))?;
    stream
        .play()
        .map_err(|e| Error::Protocol(format!("voice: {device_name} would not play: {e}")))?;

    Ok((device_name, channels, stream))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_block_is_one_block() {
        let mut c = Collector::new();
        let chunk = vec![7i16; FRAME_VALUES];
        let blocks = c.push(&chunk);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0][0], 7);
        assert_eq!(c.waiting(), 0);
    }

    #[test]
    fn a_small_chunk_waits_for_the_rest() {
        let mut c = Collector::new();
        assert!(c.push(&vec![1i16; 100]).is_empty());
        assert_eq!(c.waiting(), 100);
        let blocks = c.push(&vec![2i16; FRAME_VALUES - 100]);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0][99], 1);
        assert_eq!(blocks[0][100], 2);
        assert_eq!(c.waiting(), 0);
    }

    #[test]
    fn a_big_chunk_becomes_several_blocks_and_keeps_the_rest() {
        let mut c = Collector::new();
        let blocks = c.push(&vec![0i16; FRAME_VALUES * 2 + 10]);
        assert_eq!(blocks.len(), 2);
        assert_eq!(c.waiting(), 10);
    }

    #[test]
    fn a_device_with_one_side_or_many_sounds_like_the_call() {
        // a headset's one microphone was taken for two, and spoke at twice the speed
        assert_eq!(two_sided(&[1, 2, 3], 1), [1, 1, 2, 2, 3, 3]);
        assert_eq!(two_sided(&[1, 2, 3, 4], 2), [1, 2, 3, 4]);
        assert_eq!(two_sided(&[1, 2, 9, 9, 3, 4, 9, 9], 4), [1, 2, 3, 4]);

        let played = |channels: u16, slots: usize| {
            let mut waiting = std::collections::VecDeque::from([10, 20, 30, 40]);
            let mut out = vec![7i16; slots];
            lay_out(&mut waiting, &mut out, channels);
            out
        };
        assert_eq!(played(2, 6), [10, 20, 30, 40, 0, 0]);
        assert_eq!(played(1, 3), [15, 35, 0]);
        assert_eq!(played(6, 12), [10, 20, 0, 0, 0, 0, 30, 40, 0, 0, 0, 0]);
    }

    #[test]
    fn clearing_throws_away_the_partial_block() {
        let mut c = Collector::new();
        c.push(&vec![0i16; 500]);
        c.clear();
        assert_eq!(c.waiting(), 0);
    }

    #[test]
    fn opus_turns_a_block_of_silence_into_a_small_frame() {
        let mut e = Encoder::new().expect("opus starts");
        let frame = e.encode(&[0i16; FRAME_VALUES]).expect("silence encodes");
        assert!(!frame.is_empty());
        assert!(frame.len() < MAX_OPUS);
    }

    #[test]
    fn opus_turns_a_tone_into_a_frame_too() {
        let mut e = Encoder::new().expect("opus starts");
        let mut block = [0i16; FRAME_VALUES];
        for (i, value) in block.iter_mut().enumerate() {
            *value = (((i / 2) as f32 * 0.05).sin() * 8000.0) as i16;
        }
        let frame = e.encode(&block).expect("a tone encodes");
        assert!(!frame.is_empty());
    }
}
