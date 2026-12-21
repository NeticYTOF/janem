//! what the microphone sounds like before it is sent: the room taken out.
//!
//! two things happen to every block of sound. a steep high pass takes out what no voice
//! makes, the rumble of a desk, a fan, a bus outside, which is almost all below a
//! hundred hertz. two stages rather than one, because one is gentle enough to leave
//! half of a bus outside in the mix. then a gate measures what is left against the room's own level: it
//! learns that level from the quiet parts and shuts when a block is only the room
//! again, opening the moment a voice comes over it.
//!
//! the level is learned rather than set, because every room is different and a number
//! picked for one machine is wrong on the next. it falls quickly so a room that gets
//! quieter is believed, and rises slowly so speech does not become the new floor.
//!
//! this is not a substitute for a real noise suppressor. it does not model noise, so a
//! television talking in the next room still gets through. it does take out the hum,
//! the hiss and the clatter that make a call tiring to listen to, and it costs nothing
//! to run.

/// how fast the room's level follows a quieter room
const FLOOR_FALL: f32 = 0.25;
/// and how slowly it follows a louder one, so a voice does not become the floor
const FLOOR_RISE: f32 = 0.0015;
/// the lowest the room can be believed to be, which is a very quiet room indeed
const FLOOR_MIN: f32 = 0.0005;
/// a block has to be this much louder than the room to count as someone talking
const OPEN_RATIO: f32 = 3.0;
/// how long the gate stays open after the last loud block, in blocks: twelve of these
/// is about a quarter of a second, which is longer than the gap between words
const HOLD: u32 = 12;
/// how many samples the gain takes to travel from shut to open, so the gate does not
/// click. five milliseconds is inaudible as a click and too short to hear as a fade
const RAMP: f32 = 1.0 / 240.0;
/// the high pass corner. below this is rumble and above it is voice
const CORNER_HZ: f32 = 90.0;
/// the rate the sound arrives at
const RATE: f32 = 48_000.0;

/// the room taken out of a block of sound
#[derive(Debug, Clone)]
pub struct Noise {
    /// whether anything happens at all
    on: bool,
    /// the room's own level, as a fraction of full scale
    floor: f32,
    /// how far open the gate is right now, from 0 to 1
    gain: f32,
    /// how many blocks are left of the hold after a voice
    hold: u32,
    /// the high pass, one set of state per channel, twice over: a single stage is
    /// gentle enough that a low rumble still comes through at half its size
    low: [f32; 2],
    high: [f32; 2],
    low2: [f32; 2],
    high2: [f32; 2],
    /// the high pass coefficient
    a: f32,
}

impl Default for Noise {
    fn default() -> Self {
        Self::new()
    }
}

impl Noise {
    /// a filter that is on, with the room believed to be very quiet until it has
    /// heard otherwise
    pub fn new() -> Self {
        Self {
            on: true,
            floor: FLOOR_MIN * 4.0,
            gain: 1.0,
            hold: HOLD,
            low: [0.0; 2],
            high: [0.0; 2],
            low2: [0.0; 2],
            high2: [0.0; 2],
            a: (-2.0 * std::f32::consts::PI * CORNER_HZ / RATE).exp(),
        }
    }

    /// turn it on or off. off leaves the sound exactly as it came in
    pub fn set_on(&mut self, on: bool) {
        if on != self.on {
            // a filter that starts halfway through a block would click, and a filter
            // that is turned off should not leave a half shut gate behind it
            self.gain = 1.0;
            self.hold = HOLD;
        }
        self.on = on;
    }

    /// whether it is on
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// the room's level as it currently stands, for anything that wants to show it
    pub fn floor(&self) -> f32 {
        self.floor
    }

    /// how far open the gate is, from 0 shut to 1 open
    pub fn gain(&self) -> f32 {
        self.gain
    }

    /// take the room out of one block of interleaved sound, in place
    ///
    /// the block is stereo, so samples alternate channels and each channel keeps its
    /// own filter state: sharing one would smear the sides together.
    pub fn apply(&mut self, block: &mut [i16]) {
        if !self.on || block.is_empty() {
            return;
        }
        let mut energy = 0.0f32;
        for (index, sample) in block.iter_mut().enumerate() {
            let channel = index % 2;
            let x = f32::from(*sample) / 32_768.0;
            let once = self.a * (self.high[channel] + x - self.low[channel]);
            self.low[channel] = x;
            self.high[channel] = once;
            let y = self.a * (self.high2[channel] + once - self.low2[channel]);
            self.low2[channel] = once;
            self.high2[channel] = y;
            energy += y * y;
            // the filtered sample is put back and the gain applied below, once the
            // whole block has been measured
            *sample = (y * 32_768.0).clamp(-32_768.0, 32_767.0) as i16;
        }
        let rms = (energy / block.len() as f32).sqrt();

        // the room is learned from every block, loud or quiet: a quiet block pulls the
        // estimate down fast, a loud one pushes it up slowly
        let step = if rms < self.floor { FLOOR_FALL } else { FLOOR_RISE };
        self.floor = (self.floor + (rms - self.floor) * step).max(FLOOR_MIN);

        let talking = rms > self.floor * OPEN_RATIO;
        if talking {
            self.hold = HOLD;
        } else if self.hold > 0 {
            self.hold -= 1;
        }
        let target = if talking || self.hold > 0 { 1.0 } else { 0.0 };
        if (self.gain - target).abs() < f32::EPSILON {
            if target == 0.0 {
                // fully shut: nothing to ramp, so the block is silence and the work
                // of multiplying it is skipped
                block.fill(0);
                return;
            }
            return;
        }
        for sample in block.iter_mut() {
            if self.gain < target {
                self.gain = (self.gain + RAMP).min(target);
            } else {
                self.gain = (self.gain - RAMP).max(target);
            }
            *sample = (f32::from(*sample) * self.gain).clamp(-32_768.0, 32_767.0) as i16;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a block of stereo sound at a steady level
    fn block(level: f32) -> Vec<i16> {
        // a tone rather than a constant, so the high pass has something to pass: a
        // constant would be removed by it entirely and every test would agree
        (0..960)
            .flat_map(|n| {
                let sample = (n as f32 * 2.0 * std::f32::consts::PI * 220.0 / RATE).sin();
                let value = (sample * level * 32_768.0) as i16;
                [value, value]
            })
            .collect()
    }

    fn energy(block: &[i16]) -> f32 {
        let sum: f32 = block.iter().map(|s| f32::from(*s) * f32::from(*s)).sum();
        (sum / block.len() as f32).sqrt()
    }

    #[test]
    fn a_room_that_is_only_a_room_is_turned_down() {
        let mut noise = Noise::new();
        // a quiet hiss, well under anything a voice makes
        let room = block(0.004);
        let before = energy(&room);
        let mut out = room.clone();
        // the first block still carries the gate's own opening, so the room is given
        // a moment to be learned before it is judged
        for _ in 0..40 {
            out = room.clone();
            noise.apply(&mut out);
        }
        let after = energy(&out);
        assert!(
            after < before * 0.1,
            "the room should be nearly gone: {before} became {after}"
        );
        assert!(noise.gain() < 0.01, "the gate should be shut, not {}", noise.gain());
    }

    #[test]
    fn a_voice_over_the_room_is_let_through() {
        let mut noise = Noise::new();
        let room = block(0.004);
        for _ in 0..40 {
            let mut quiet = room.clone();
            noise.apply(&mut quiet);
        }
        // someone talks: ten times the room, which is an ordinary speaking level
        let voice = block(0.04);
        let before = energy(&voice);
        let mut out = voice.clone();
        for _ in 0..6 {
            out = voice.clone();
            noise.apply(&mut out);
        }
        let after = energy(&out);
        assert!(
            after > before * 0.8,
            "the voice should come through nearly whole: {before} became {after}"
        );
        assert!(noise.gain() > 0.99, "the gate should be open, not {}", noise.gain());
    }

    #[test]
    fn the_room_is_learned_rather_than_assumed() {
        let mut noise = Noise::new();
        let start = noise.floor();
        // a room quieter than the guess it starts with is believed quickly
        let room = block(0.0005);
        for _ in 0..40 {
            let mut quiet = room.clone();
            noise.apply(&mut quiet);
        }
        assert!(
            noise.floor() < start / 2.0,
            "a quieter room should be believed: {start} became {}",
            noise.floor()
        );

        // and a voice is not mistaken for the room, however long it goes on
        let mut noise = Noise::new();
        let voice = block(0.04);
        for _ in 0..40 {
            let mut loud = voice.clone();
            noise.apply(&mut loud);
        }
        assert!(
            noise.floor() < 0.01,
            "a voice should not become the floor: {}",
            noise.floor()
        );
    }

    #[test]
    fn the_gate_takes_a_few_samples_to_open_so_it_does_not_click() {
        let mut noise = Noise::new();
        let room = block(0.004);
        for _ in 0..40 {
            let mut quiet = room.clone();
            noise.apply(&mut quiet);
        }
        let mut first = block(0.04);
        noise.apply(&mut first);
        // the first few samples are ramping, so they are quieter than what comes later
        let head = energy(&first[..40]);
        let tail = energy(&first[800..]);
        assert!(head < tail, "the gate should open over the block: {head} then {tail}");
    }

    #[test]
    fn off_leaves_the_sound_exactly_as_it_came_in() {
        let mut noise = Noise::new();
        noise.set_on(false);
        let room = block(0.004);
        let mut out = room.clone();
        noise.apply(&mut out);
        assert_eq!(out, room);
    }

    #[test]
    fn the_rumble_under_a_voice_goes_even_while_the_gate_is_open() {
        let mut noise = Noise::new();
        // a low tone, forty hertz, which no voice makes
        let rumble: Vec<i16> = (0..960)
            .flat_map(|n| {
                let sample = (n as f32 * 2.0 * std::f32::consts::PI * 40.0 / RATE).sin();
                let value = (sample * 0.3 * 32_768.0) as i16;
                [value, value]
            })
            .collect();
        let before = energy(&rumble);
        let mut out = rumble.clone();
        for _ in 0..4 {
            out = rumble.clone();
            noise.apply(&mut out);
        }
        let after = energy(&out);
        assert!(after < before * 0.5, "the rumble should be mostly gone: {before} became {after}");
    }
}
