


//! the other direction of a share: a datagram becomes a picture.
//!
//! the wire shape is the one `video` writes and `share` sends, so this side is the
//! inverse of both. a packet carries a header, sometimes the playout delay extension,
//! and a body sealed with the lite counter nonce. the body holds one h264 fragment, and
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
    /// the sealed body, counter at the end
    pub body: Vec<u8>,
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

    // the extension is a four byte header and then whole thirty two bit words
    let mut offset = 12;
    if first & 0x10 != 0 {
        if packet.len() < offset + 4 {
            return None;
        }
        let words = u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]) as usize;
        offset += 4 + words * 4;
        if packet.len() < offset {
            return None;
        }
    }

    Some(Incoming {
        sequence,
        timestamp,
        ssrc,
        last,
        body: packet[offset..].to_vec(),
    })
}

/// open a packet with the share's key
pub fn open(key: &[u8], incoming: &Incoming) -> Result<Vec<u8>, Error> {
    video::open_lite(key, &incoming.body)
}

/// put the fragments of one frame back together.
///
/// a frame arrives as one nal unit, or as fu-a fragments of one. the assembler keeps
/// what it has until the marker bit says the frame is complete, then hands back the
/// whole access unit in annex b, which is what a decoder takes.
#[derive(Debug, Default)]
pub struct Assembler {
    /// what has arrived of the frame being built
    unit: Vec<u8>,
    /// whether the unit being built has had its first fragment
    started: bool,
}

impl Assembler {
    /// a fresh assembler
    pub fn new() -> Self {
        Self::default()
    }

    /// take one payload, and hand back the whole frame when it is finished
    pub fn push(&mut self, payload: &[u8], last: bool) -> Option<Vec<u8>> {
        if payload.is_empty() {
            return None;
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
                self.unit.clear();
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
        } else {
            // a whole nal unit, which starts a frame of its own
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

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Vec<u8> {
        (0..32u8).collect()
    }

    #[cfg(feature = "video")]
    #[test]
    fn a_whole_unit_arrives_as_itself() {
        let unit = vec![0x65, 1, 2, 3, 4];
        let packets = super::super::share::packets_for(&unit, &key(), 1, 90000, 7, 0).expect("packets");
        let incoming = parse(&packets[0]).expect("a video packet");
        assert!(incoming.last);
        let payload = open(&key(), &incoming).expect("opens");
        let mut assembler = Assembler::new();
        let frame = assembler.push(&payload, incoming.last).expect("a frame");
        assert_eq!(frame, vec![0, 0, 0, 1, 0x65, 1, 2, 3, 4]);
    }

    #[cfg(feature = "video")]
    #[test]
    fn a_big_unit_comes_back_whole_from_its_fragments() {
        let mut unit = vec![0x65];
        unit.extend((0..3000u32).map(|n| (n % 251) as u8));
        let packets =
            super::super::share::packets_for(&unit, &key(), 100, 90000, 7, 10).expect("packets");
        assert!(packets.len() > 1, "the unit is split");

        let mut assembler = Assembler::new();
        let mut frame = None;
        for packet in &packets {
            let incoming = parse(packet).expect("a video packet");
            let payload = open(&key(), &incoming).expect("opens");
            if let Some(done) = assembler.push(&payload, incoming.last) {
                frame = Some(done);
            }
        }
        let frame = frame.expect("the frame is finished");
        assert_eq!(&frame[..5], &[0, 0, 0, 1, 0x65]);
        assert_eq!(&frame[5..], &unit[1..], "every byte of the unit is back");
    }

    #[test]
    fn a_fragment_without_its_start_is_dropped() {
        let mut assembler = Assembler::new();
        let payload = vec![0x7C, 0x05, 9, 9, 9];
        assert!(assembler.push(&payload, false).is_none());
    }

    #[cfg(feature = "video")]
    #[test]
    fn the_playout_delay_extension_is_skipped() {
        let unit = vec![0x65, 7, 7, 7];
        let packets = super::super::share::packets_for(&unit, &key(), 1, 90000, 7, 0).expect("packets");
        assert_eq!(packets[0][12], 0xBE);
        let incoming = parse(&packets[0]).expect("a video packet");
        let payload = open(&key(), &incoming).expect("opens");
        assert_eq!(payload, unit);
    }

    #[test]
    fn an_audio_packet_is_not_read_as_video() {
        let audio = super::super::packet::seal(&key(), 1, 0, 7, &[1, 2, 3]).expect("sealed");
        assert!(parse(&audio).is_none(), "payload type 120 is sound");
    }

    #[test]
    fn a_packet_too_short_to_hold_a_header_is_refused() {
        assert!(parse(&[0x80, 101]).is_none());
    }
}