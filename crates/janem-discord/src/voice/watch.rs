


//! the other direction of a share: a datagram becomes a picture.
//!
//! the wire shape is the one `video` writes and `share` sends, so this side is the
//! inverse of both. a packet carries a header, sometimes the playout delay extension,
//! and a sealed body. the body holds one h264 fragment, and
//! the fragments of one frame have to be put back together before a decoder will take
//! them.

use crate::error::Error;

use super::video;

/// one video packet as it arrives, with the header read and the body still sealed
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    /// where this packet sits in the stream
    pub sequence: u16,
    /// the frame this packet belongs to
    pub timestamp: u32,
    /// which share it came from
    pub ssrc: u32,
    /// true on the last packet of a frame
    pub last: bool,
}

/// read a datagram. anything that is not a video packet is refused rather than guessed
/// at, because a stray audio packet decoded as video is a crash and not a picture.
pub fn parse(packet: &[u8]) -> Option<Incoming> {
    if packet.len() < 12 {
        return None;
    }
    let first = packet[0];
    if first >> 6 != 2 {
        return None;
    }
    let second = packet[1];
    if second & 0x7F != video::H264_PAYLOAD_TYPE {
        return None;
    }
    let last = second & 0x80 != 0;
    let sequence = u16::from_be_bytes([packet[2], packet[3]]);
    let timestamp = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);
    let ssrc = u32::from_be_bytes([packet[8], packet[9], packet[10], packet[11]]);

    Some(Incoming { sequence, timestamp, ssrc, last })
}

/// open a packet with the share's key
pub fn open(key: &[u8], packet: &[u8]) -> Result<Vec<u8>, Error> {
    super::packet::open(key, packet).map(|(_, _, payload)| payload)
}

/// put the fragments of one frame back together.
///
/// a frame arrives as several nal units, each whole, a few to a packet, or as fu-a
/// fragments of one. the assembler keeps
/// what it has until the marker bit says the frame is complete, then hands back the
/// whole access unit in annex b, which is what a decoder takes.
#[derive(Debug, Default)]
pub struct Assembler {
    /// what has arrived of the frame being built
    unit: Vec<u8>,
    /// whether the unit being built has had its first fragment
    started: bool,
    /// which frame it is
    timestamp: u32,
}

impl Assembler {
    /// a fresh assembler
    pub fn new() -> Self {
        Self::default()
    }

    /// take one payload, and hand back the whole frame when it is finished
    pub fn push(&mut self, payload: &[u8], timestamp: u32, last: bool) -> Option<Vec<u8>> {
        if payload.is_empty() {
            return None;
        }
        // the end of the frame before this one was lost, and what there is of it goes too
        if timestamp != self.timestamp {
            self.unit.clear();
            self.started = false;
            self.timestamp = timestamp;
        }
        let kind = payload[0] & 0x1F;
        if kind == 28 {
            // fu-a: the first byte says it is a fragment, the second carries the real
            // nal type and whether this is the start or the end of the unit
            if payload.len() < 3 {
                return None;
            }
            let head = payload[0];
            let fu = payload[1];
            let real = fu & 0x1F;
            let start = fu & 0x80 != 0;
            let end = fu & 0x40 != 0;
            if start {
                self.unit.extend_from_slice(&[0, 0, 0, 1]);
                self.unit.push((head & 0xE0) | real);
                self.started = true;
            } else if !self.started {
                // a fragment with no start is a packet from a frame we never saw the
                // beginning of, and joining it to the next one would corrupt the picture
                return None;
            }
            self.unit.extend_from_slice(&payload[2..]);
            if end {
                self.started = false;
            }
        } else if kind == 24 {
            // several small units in one packet, each behind its length
            let mut rest = &payload[1..];
            while let Some((length, after)) = rest.split_first_chunk::<2>()
                && let Some((unit, after)) = after.split_at_checked(usize::from(u16::from_be_bytes(*length)))
            {
                self.unit.extend_from_slice(&[0, 0, 0, 1]);
                self.unit.extend_from_slice(unit);
                rest = after;
            }
        } else {
            // a whole nal unit
            self.unit.extend_from_slice(&[0, 0, 0, 1]);
            self.unit.extend_from_slice(payload);
        }

        if last {
            let done = std::mem::take(&mut self.unit);
            self.started = false;
            if done.is_empty() { None } else { Some(done) }
        } else {
            None
        }
    }
}


/// a decoded picture, in rgb, at whatever size the share was sent at
#[cfg(feature = "video")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// pixels across
    pub width: usize,
    /// pixels down
    pub height: usize,
    /// three bytes a pixel, row by row
    pub rgb: Vec<u8>,
}

#[cfg(feature = "video")]
impl Picture {
    /// the colour of one pixel, clamped to the picture
    pub fn pixel(&self, x: usize, y: usize) -> (u8, u8, u8) {
        if self.width == 0 || self.height == 0 {
            return (0, 0, 0);
        }
        let x = x.min(self.width - 1);
        let y = y.min(self.height - 1);
        let at = (y * self.width + x) * 3;
        (self.rgb[at], self.rgb[at + 1], self.rgb[at + 2])
    }

    /// how many rows of cells the picture takes at a width, a cell being twice as tall as it
    /// is wide
    pub fn cells(&self, columns: usize, most: usize) -> usize {
        (columns * self.height / self.width.max(1) / 2).clamp(3, most)
    }

    /// how bright each block of the picture is, on a scale of zero to a hundred, which
    /// is what a terminal cell can show
    pub fn blocks(&self, columns: usize, rows: usize) -> Vec<Vec<u8>> {
        if columns == 0 || rows == 0 || self.width == 0 || self.height == 0 {
            return Vec::new();
        }
        let mut out = vec![vec![0u8; columns]; rows];
        for (row, line) in out.iter_mut().enumerate() {
            for (column, cell) in line.iter_mut().enumerate() {
                let x0 = column * self.width / columns;
                let x1 = ((column + 1) * self.width / columns).max(x0 + 1);
                let y0 = row * self.height / rows;
                let y1 = ((row + 1) * self.height / rows).max(y0 + 1);
                let mut total = 0u32;
                let mut count = 0u32;
                for y in y0..y1.min(self.height) {
                    for x in x0..x1.min(self.width) {
                        let (r, g, b) = self.pixel(x, y);
                        // the same weights a terminal uses for brightness
                        total += (u32::from(r) * 30 + u32::from(g) * 59 + u32::from(b) * 11) / 100;
                        count += 1;
                    }
                }
                *cell = if count == 0 { 0 } else { (total * 100 / 255 / count) as u8 };
            }
        }
        out
    }
}

/// the decoder a watched share runs on: whole frames in, rgb pictures out
#[cfg(feature = "video")]
pub struct Player {
    decoder: openh264::decoder::Decoder,
}

#[cfg(feature = "video")]
impl Player {
    /// a decoder ready for the first keyframe
    pub fn new() -> Result<Self, Error> {
        let decoder = openh264::decoder::Decoder::new()
            .map_err(|e| Error::Protocol(format!("video: no decoder: {e}")))?;
        Ok(Self { decoder })
    }

    /// decode one whole frame. `None` means the decoder wanted more before it could
    /// produce a picture, which happens for the frames before the first keyframe.
    pub fn picture(&mut self, frame: &[u8]) -> Result<Option<Picture>, Error> {
        use openh264::formats::YUVSource;
        let decoded = self
            .decoder
            .decode(frame)
            .map_err(|e| Error::Protocol(format!("video: a frame would not decode: {e}")))?;
        let Some(decoded) = decoded else { return Ok(None) };
        let (width, height) = decoded.dimensions();
        let mut rgb = vec![0u8; width * height * 3];
        decoded.write_rgb8(&mut rgb);
        Ok(Some(Picture { width, height, rgb }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "video")]
    fn key() -> Vec<u8> {
        (0..32u8).collect()
    }

    #[cfg(feature = "video")]
    #[test]
    fn a_picture_comes_out_of_the_decoder_at_its_own_size() {
        // a frame with a left-to-right gradient, so a picture that is all one colour
        // would be caught
        let (width, height) = (64u32, 48u32);
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for _y in 0..height {
            for x in 0..width {
                let shade = (x * 255 / width.max(1)) as u8;
                rgba.extend_from_slice(&[shade, shade, shade, 255]);
            }
        }
        let frame = crate::voice::capture::frame_from_rgba(&rgba, width, height, width)
            .expect("a frame from pixels");
        let mut encoder = crate::voice::capture::Encoder::new().expect("an encoder");
        let encoded = encoder.encode(&frame).expect("an encoded frame");
        assert!(!encoded.is_empty());

        let mut player = Player::new().expect("a decoder");
        let picture = player.picture(&encoded).expect("decodes").expect("a picture");
        assert_eq!(picture.width, width as usize);
        assert_eq!(picture.height, height as usize);

        // the left side is dark and the right side is light, as the gradient was
        let left = picture.pixel(1, picture.height / 2);
        let right = picture.pixel(picture.width - 2, picture.height / 2);
        assert!(
            right.0 > left.0 + 40,
            "the gradient survives the codec: {left:?} to {right:?}"
        );

        let blocks = picture.blocks(20, 10);
        assert_eq!(blocks.len(), 10);
        assert_eq!(blocks[0].len(), 20);
        assert!(
            blocks[5][19] > blocks[5][0],
            "the right of the picture is brighter than the left"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn grey_is_grey_and_a_wide_picture_is_wide() {
        let flat = |light: u8, width: usize, height: usize| Picture { width, height, rgb: vec![light; width * height * 3] };
        for (light, seen) in [(0, 0), (128, 50), (200, 78), (255, 100)] {
            let said = flat(light, 32, 16).blocks(4, 2);
            assert_eq!(said, vec![vec![seen; 4]; 2], "{light} of 255");
        }
        assert_eq!(flat(0, 640, 360).cells(34, 12), 9);
        assert_eq!(flat(0, 360, 640).cells(34, 12), 12, "a phone held up does not run off the screen");
    }

    #[cfg(feature = "video")]
    #[test]
    fn a_whole_unit_arrives_as_itself() {
        let unit = vec![0x65, 1, 2, 3, 4];
        let packets = super::super::share::packets_for(&unit, &key(), 1, 90000, 7, 0, true).expect("packets");
        let incoming = parse(&packets[0]).expect("a video packet");
        assert!(incoming.last);
        let payload = open(&key(), &packets[0]).expect("opens");
        let mut assembler = Assembler::new();
        let frame = assembler.push(&payload, incoming.timestamp, incoming.last).expect("a frame");
        assert_eq!(frame, vec![0, 0, 0, 1, 0x65, 1, 2, 3, 4]);
    }

    #[cfg(feature = "video")]
    #[test]
    fn a_big_unit_comes_back_whole_from_its_fragments() {
        let mut unit = vec![0x65];
        unit.extend((0..3000u32).map(|n| (n % 251) as u8));
        let packets =
            super::super::share::packets_for(&unit, &key(), 100, 90000, 7, 10, true).expect("packets");
        assert!(packets.len() > 1, "the unit is split");

        let mut assembler = Assembler::new();
        let mut frame = None;
        for packet in &packets {
            let incoming = parse(packet).expect("a video packet");
            let payload = open(&key(), packet).expect("opens");
            if let Some(done) = assembler.push(&payload, incoming.timestamp, incoming.last) {
                frame = Some(done);
            }
        }
        let frame = frame.expect("the frame is finished");
        assert_eq!(&frame[..5], &[0, 0, 0, 1, 0x65]);
        assert_eq!(&frame[5..], &unit[1..], "every byte of the unit is back");
    }

    #[test]
    fn what_a_decoder_needs_first_stays_in_front_of_the_picture() {
        let mut assembler = Assembler::new();
        // half of an earlier picture, the end of which never came
        assert!(assembler.push(&[0x7C, 0x85, 1], 1, false).is_none());
        // the two small units in one packet, and then the picture in two pieces
        assert!(assembler.push(&[24, 0, 2, 0x67, 1, 0, 1, 0x68], 2, false).is_none());
        assert!(assembler.push(&[0x7C, 0x85, 2], 2, false).is_none());
        let frame = assembler.push(&[0x7C, 0x45, 3], 2, true).expect("a frame");
        assert_eq!(frame, [0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 0, 0, 0, 1, 0x65, 2, 3]);
        // a length that goes past the end is not followed
        assert!(assembler.push(&[24, 9, 9, 1], 3, true).is_none());
    }

    #[test]
    fn a_fragment_without_its_start_is_dropped() {
        let mut assembler = Assembler::new();
        let payload = vec![0x7C, 0x05, 9, 9, 9];
        assert!(assembler.push(&payload, 1, false).is_none());
    }

    #[cfg(feature = "video")]
    #[test]
    fn the_playout_delay_extension_is_skipped() {
        let unit = vec![0x65, 7, 7, 7];
        let packets = super::super::share::packets_for(&unit, &key(), 1, 90000, 7, 0, true).expect("packets");
        assert_eq!(packets[0][12], 0xBE);
        let payload = open(&key(), &packets[0]).expect("opens");
        assert_eq!(payload, unit);
    }

    #[test]
    fn an_audio_packet_is_not_read_as_video() {
        let audio = [&super::super::packet::header(1, 0, 7)[..], &[0; 24]].concat();
        assert!(parse(&audio).is_none(), "payload type 120 is sound");
    }

    #[test]
    fn a_packet_too_short_to_hold_a_header_is_refused() {
        assert!(parse(&[0x80, 101]).is_none());
    }
}