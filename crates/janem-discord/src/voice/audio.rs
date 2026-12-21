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

use std::sync::mpsc::{channel, Receiver};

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

/// a microphone that is running, and the sound it is handing over
pub struct Capture {
    _stream: cpal::Stream,
    pub device: String,
    pub sample_rate: u32,
    pub channels: u16,
}

impl Capture {
    pub fn device_line(&self) -> String {
        format!("{} ({} Hz, {} ch)", self.device, self.sample_rate, self.channels)
    }
}

/// pick an input device and start it. the name is a hint: when it is given and no
/// device matches, the error names the one that was asked for.
pub fn open(wanted: Option<&str>) -> Result<(Capture, Receiver<Vec<i16>>), Error> {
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

    let (sender, receiver) = channel();
    let stream = device
        .build_input_stream(
            &config.into(),
            move |data: &[i16], _: &cpal::InputCallbackInfo| {
                // a full channel means the sender has stopped reading, and losing
                // sound beats blocking the audio thread
                let _ = sender.send(data.to_vec());
            },
            move |err| tracing::warn!("voice: the microphone said {err}"),
            None,
        )
        .map_err(|e| Error::Protocol(format!("voice: {device_name} would not start: {e}")))?;
    stream
        .play()
        .map_err(|e| Error::Protocol(format!("voice: {device_name} would not play: {e}")))?;

    Ok((
        Capture { _stream: stream, device: device_name, sample_rate: RATE, channels },
        receiver,
    ))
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
