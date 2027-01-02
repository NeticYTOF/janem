//! the wire shape of a voice call: the header discord puts in front of every frame, the
//! counter that goes behind it, and the sealing and opening of one opus frame with the
//! key the session description carried.
//!
//! the mode is the one discord says every client has to speak. the header is sent in the
//! clear and is sealed against being changed, and the number each packet is sealed under
//! is its last four bytes. any other mode is refused in words rather than guessed at, so
//! a call never turns into silence with no explanation.

#[cfg(feature = "dave")]
use chacha20poly1305::{
    XChaCha20Poly1305,
    aead::{Aead, KeyInit, Payload, generic_array::GenericArray},
};

use crate::error::Error;

/// the header in front of every voice frame: two bytes of version and payload type,
/// two of sequence, four of timestamp in samples at forty eight kilohertz, four of
/// the ssrc this connection speaks as. no extension, no csrc, no padding.
pub const HEADER_LEN: usize = 12;

/// how much of a sealed packet is the authentication tag rather than sound
pub const TAG_LEN: usize = 16;

/// the number a packet was sealed under, which is sent behind it
pub const NONCE_LEN: usize = 4;

/// one packet carries twenty milliseconds of sound, and a millisecond is 48 samples
pub const FRAME_SAMPLES: u32 = 960;

/// the mode every client has to support and the only one this speaks
pub const MODE: &str = "aead_xchacha20_poly1305_rtpsize";

/// refuse a mode we cannot actually seal, with words that say which one it was
pub fn check_mode(mode: &str) -> Result<(), Error> {
    if mode == MODE {
        Ok(())
    } else {
        Err(Error::Protocol(format!(
            "voice: discord asked for the {mode} mode and janem only speaks {MODE}"
        )))
    }
}

/// the header for one packet
pub fn header(sequence: u16, timestamp: u32, ssrc: u32) -> [u8; HEADER_LEN] {
    let mut out = [0u8; HEADER_LEN];
    out[0] = 0x80; // version two
    out[1] = 0x78; // no extension, no csrc, payload type 120
    out[2..4].copy_from_slice(&sequence.to_be_bytes());
    out[4..8].copy_from_slice(&timestamp.to_be_bytes());
    out[8..12].copy_from_slice(&ssrc.to_be_bytes());
    out
}

/// the nonce is the packet's own number and then twenty zero bytes
#[cfg(feature = "dave")]
fn nonce(count: [u8; NONCE_LEN]) -> [u8; 24] {
    let mut out = [0u8; 24];
    out[..NONCE_LEN].copy_from_slice(&count);
    out
}

#[cfg(feature = "dave")]
fn cipher(key: &[u8]) -> Result<XChaCha20Poly1305, Error> {
    if key.len() != 32 {
        return Err(Error::Protocol(format!(
            "voice: the secret key was {} bytes and it has to be 32",
            key.len()
        )));
    }
    Ok(XChaCha20Poly1305::new(GenericArray::from_slice(key)))
}

/// the sealed form of what goes in a packet, with its tag
#[cfg(feature = "dave")]
fn encrypt(key: &[u8], count: [u8; NONCE_LEN], header: &[u8], inside: &[u8]) -> Result<Vec<u8>, Error> {
    cipher(key)?
        .encrypt(GenericArray::from_slice(&nonce(count)), Payload { msg: inside, aad: header })
        .map_err(|_| Error::Protocol("voice: sealing a frame failed".into()))
}

#[cfg(feature = "dave")]
fn decrypt(key: &[u8], count: [u8; NONCE_LEN], header: &[u8], sealed: &[u8]) -> Result<Vec<u8>, Error> {
    cipher(key)?
        .decrypt(GenericArray::from_slice(&nonce(count)), Payload { msg: sealed, aad: header })
        .map_err(|_| Error::Protocol("voice: a packet would not open, so the key is wrong or it was tampered with".into()))
}

/// a build without the encryption says so, and never sends anything in the clear
#[cfg(not(feature = "dave"))]
fn encrypt(_: &[u8], _: [u8; NONCE_LEN], _: &[u8], _: &[u8]) -> Result<Vec<u8>, Error> {
    Err(Error::Protocol("voice: this build cannot encrypt a call, it needs the audio feature".into()))
}

#[cfg(not(feature = "dave"))]
use encrypt as decrypt;

/// seal one opus frame into a packet: header, then the sealed body with its tag, then the
/// number it was sealed under, which must not be used twice with one key
pub fn seal(
    key: &[u8],
    count: u32,
    sequence: u16,
    timestamp: u32,
    ssrc: u32,
    frame: &[u8],
) -> Result<Vec<u8>, Error> {
    seal_behind(key, count, &header(sequence, timestamp, ssrc), frame)
}

/// seal anything behind a header that is sent in the clear
pub fn seal_behind(key: &[u8], count: u32, header: &[u8], inside: &[u8]) -> Result<Vec<u8>, Error> {
    let body = encrypt(key, count.to_be_bytes(), header, inside)?;
    let mut packet = Vec::with_capacity(header.len() + body.len() + NONCE_LEN);
    packet.extend_from_slice(header);
    packet.extend_from_slice(&body);
    packet.extend_from_slice(&count.to_be_bytes());
    Ok(packet)
}

/// the stream a packet came from, which is how the receiving side knows who is
/// speaking before it can open an encrypted frame
pub fn ssrc_of(packet: &[u8]) -> Option<u32> {
    if packet.len() < HEADER_LEN {
        return None;
    }
    Some(u32::from_be_bytes([packet[8], packet[9], packet[10], packet[11]]))
}

/// open a packet back into the frame it carries, and the numbers that came with it
pub fn open(key: &[u8], packet: &[u8]) -> Result<(u16, u32, Vec<u8>), Error> {
    let short = || Error::Protocol(format!("voice: a packet of {} bytes is too short to hold a frame", packet.len()));
    if packet.len() < HEADER_LEN + TAG_LEN + NONCE_LEN {
        return Err(short());
    }
    // what is sent in the clear is the header, whoever else was mixed into the sound, and
    // the four bytes that say how long the extension is. the extension itself is sealed
    let extended = packet[0] & 0x10 != 0;
    let clear = HEADER_LEN + 4 * usize::from(packet[0] & 0x0F) + if extended { 4 } else { 0 };
    let sealed = clear..packet.len() - NONCE_LEN;
    if sealed.start + TAG_LEN > sealed.end {
        return Err(short());
    }
    let header = &packet[..clear];
    let mut count = [0u8; NONCE_LEN];
    count.copy_from_slice(&packet[sealed.end..]);
    let sequence = u16::from_be_bytes([header[2], header[3]]);
    let timestamp = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
    let mut frame = decrypt(key, count, header, &packet[sealed])?;
    // the padding at the end says how long it is, and the extension is counted in words
    if packet[0] & 0x20 != 0 {
        let padding = usize::from(frame.last().copied().unwrap_or(0));
        frame.truncate(frame.len().saturating_sub(padding));
    }
    if extended {
        let words = usize::from(u16::from_be_bytes([header[clear - 2], header[clear - 1]]));
        if words * 4 > frame.len() {
            return Err(short());
        }
        frame.drain(..words * 4);
    }
    Ok((sequence, timestamp, frame))
}

/// the counter side of a sender: every packet takes the next sequence number and
/// moves the clock forward by however many samples it carried
#[derive(Debug, Clone, Default)]
pub struct Sequencer {
    sequence: u16,
    timestamp: u32,
    sealed: u32,
}

impl Sequencer {
    pub fn new() -> Self {
        Self::default()
    }

    /// the next packet's numbers. a fresh sender starts at zero, which is what
    /// discord expects on a new connection
    pub fn next(&mut self, samples: u32) -> (u16, u32) {
        let now = (self.sequence, self.timestamp);
        self.sequence = self.sequence.wrapping_add(1);
        self.timestamp = self.timestamp.wrapping_add(samples);
        now
    }

    /// the number to seal the next packet under
    pub fn count(&mut self) -> u32 {
        self.sealed = self.sealed.wrapping_add(1);
        self.sealed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Vec<u8> {
        (0..32u8).collect()
    }

    #[cfg(not(feature = "dave"))]
    #[test]
    fn a_build_without_the_encryption_sends_nothing_in_the_clear() {
        let said = [seal(&key(), 1, 1, 0, 1, b"hello").err(), open(&key(), &[0x80; 60]).err()];
        for said in said {
            assert!(said.expect("refused").to_string().contains("cannot encrypt a call"));
        }
    }

    #[test]
    fn the_header_is_twelve_bytes_with_the_numbers_where_discord_looks_for_them() {
        let h = header(258, 0x0001_0203, 0xDEAD_BEEF);
        assert_eq!(h.len(), 12);
        assert_eq!(h[0], 0x80);
        assert_eq!(h[1], 0x78);
        assert_eq!(&h[2..4], &[1, 2]);
        assert_eq!(&h[4..8], &[0, 1, 2, 3]);
        assert_eq!(&h[8..12], &[0xDE, 0xAD, 0xBE, 0xEF]);
    }

    #[test]
    fn a_packet_says_which_stream_it_came_from() {
        assert_eq!(ssrc_of(&header(1, 0, 4242)), Some(4242));
        assert_eq!(ssrc_of(&[0u8; 4]), None);
    }

    #[cfg(feature = "dave")]
    #[test]
    fn a_packet_is_sealed_the_way_discord_says() {
        // put together here from the cipher alone, the way another client would
        let head = header(5, 960, 77);
        let mut number = [0u8; 24];
        number[..4].copy_from_slice(&[0, 0, 1, 2]);
        let body = cipher(&key())
            .unwrap()
            .encrypt(GenericArray::from_slice(&number), Payload { msg: b"sound", aad: &head })
            .unwrap();
        let theirs = [&head[..], &body, &[0, 0, 1, 2]].concat();
        assert_eq!(seal(&key(), 258, 5, 960, 77, b"sound").unwrap(), theirs);
    }

    #[cfg(feature = "dave")]
    #[test]
    fn an_extension_and_padding_are_not_part_of_the_sound() {
        // one other speaker, an extension of two words, and three bytes of padding
        let mut head = header(5, 960, 77).to_vec();
        head[0] = 0x80 | 0x20 | 0x10 | 1;
        head.extend_from_slice(&[0, 0, 0, 9]);
        head.extend_from_slice(&[0xBE, 0xDE, 0, 2]);
        let inside = [&[1u8; 8][..], b"sound", &[0, 0, 3]].concat();
        let body = cipher(&key())
            .unwrap()
            .encrypt(GenericArray::from_slice(&nonce([0, 0, 0, 7])), Payload { msg: &inside, aad: &head })
            .unwrap();
        let packet = [&head[..], &body, &[0, 0, 0, 7]].concat();
        assert_eq!(open(&key(), &packet).unwrap(), (5, 960, b"sound".to_vec()));
        // one that says its extension is longer than it is
        head[19] = 200;
        let body = cipher(&key())
            .unwrap()
            .encrypt(GenericArray::from_slice(&nonce([0, 0, 0, 8])), Payload { msg: &inside, aad: &head })
            .unwrap();
        assert!(open(&key(), &[&head[..], &body, &[0, 0, 0, 8]].concat()).is_err());
    }

    #[cfg(feature = "dave")]
    #[test]
    fn a_sealed_frame_opens_back_to_the_same_sound_and_the_same_numbers() {
        let frame: Vec<u8> = (0..80u8).map(|i| i.wrapping_mul(7)).collect();
        let packet = seal(&key(), 1, 9, 960, 77, &frame).unwrap();
        assert_eq!(packet.len(), 12 + frame.len() + TAG_LEN + NONCE_LEN);
        let (sequence, timestamp, opened) = open(&key(), &packet).unwrap();
        assert_eq!(sequence, 9);
        assert_eq!(timestamp, 960);
        assert_eq!(opened, frame);
    }

    #[cfg(feature = "dave")]
    #[test]
    fn a_packet_sealed_with_another_key_will_not_open() {
        let packet = seal(&key(), 1, 1, 0, 1, b"hello").unwrap();
        let mut other = key();
        other[0] ^= 0xFF;
        assert!(open(&other, &packet).is_err());
    }

    #[cfg(feature = "dave")]
    #[test]
    fn a_changed_byte_breaks_the_packet() {
        // in the header, in the sound and in the number behind it
        for at in [2, 14, 32] {
            let mut packet = seal(&key(), 1, 1, 0, 1, b"hello").unwrap();
            packet[at] ^= 0x01;
            assert!(open(&key(), &packet).is_err(), "byte {at}");
        }
    }

    #[test]
    fn a_short_packet_is_refused_in_words() {
        let err = open(&key(), &[0u8; 4]).unwrap_err().to_string();
        assert!(err.contains("too short"), "{err}");
    }

    #[cfg(feature = "dave")]
    #[test]
    fn a_key_of_the_wrong_length_is_refused_in_words() {
        let err = seal(&[1, 2, 3], 1, 1, 0, 1, b"x").unwrap_err().to_string();
        assert!(err.contains("32"), "{err}");
    }

    #[test]
    fn another_mode_is_refused_by_name() {
        assert!(check_mode(MODE).is_ok());
        let err = check_mode("xsalsa20_poly1305").unwrap_err().to_string();
        assert!(err.contains("the xsalsa20_poly1305 mode"), "{err}");
    }

    #[test]
    fn the_sequencer_walks_forward_a_frame_at_a_time() {
        let mut s = Sequencer::new();
        assert_eq!(s.next(FRAME_SAMPLES), (0, 0));
        assert_eq!(s.next(FRAME_SAMPLES), (1, 960));
        assert_eq!(s.next(FRAME_SAMPLES), (2, 1920));
    }

    #[test]
    fn the_seal_number_climbs_and_wraps_rather_than_repeating() {
        let mut s = Sequencer::new();
        // a fresh sender seals its first packet under one, not zero, so no packet is sealed
        // twice under the same key
        assert_eq!(s.count(), 1);
        assert_eq!(s.count(), 2);
        // and the end of the range goes back to the start rather than panicking or sticking
        let mut spent = Sequencer { sealed: u32::MAX, ..Sequencer::new() };
        assert_eq!(spent.count(), 0);
    }

    // the two numbers a sender keeps are separate on purpose: the sequence and the clock go on
    // the wire, the seal count never does, and neither may move the other. the two tests above
    // walk each of them; these hold the pair apart
    #[test]
    fn sealing_a_packet_does_not_move_the_sequence_and_the_other_way_round() {
        let mut s = Sequencer::new();
        assert_eq!(s.next(FRAME_SAMPLES), (0, 0));
        // sealing twice says nothing about the next packet's number
        assert_eq!(s.count(), 1);
        assert_eq!(s.count(), 2);
        assert_eq!(s.next(FRAME_SAMPLES), (1, 960), "the seal count is not the sequence");
        // and taking a packet number says nothing about the next seal
        assert_eq!(s.count(), 3);
    }

    #[test]
    fn a_sequencer_that_has_only_sealed_still_starts_its_packets_at_zero() {
        let mut s = Sequencer::new();
        for _ in 0..10 {
            s.count();
        }
        assert_eq!(s.next(FRAME_SAMPLES), (0, 0), "a fresh connection starts at zero whatever was sealed");
    }
}
