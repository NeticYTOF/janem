//! the wire shape of a voice call: the twelve byte header discord puts in front of
//! every frame, the twenty four byte nonce that is built out of it, and the sealing
//! and opening of one opus frame with the key the session description carried.
//!
//! discord hands out xsalsa20-poly1305 to every client that does not ask for the
//! newer modes, so that is the one implemented here. the newer aead modes use the
//! same header with a different tag length; they are refused in words rather than
//! guessed at, so a call never turns into silence with no explanation.

use aead::generic_array::GenericArray;
use crypto_secretbox::aead::{Aead, KeyInit};
use crypto_secretbox::XSalsa20Poly1305;

use crate::error::Error;

/// the header in front of every voice frame: two bytes of version and payload type,
/// two of sequence, four of timestamp in samples at forty eight kilohertz, four of
/// the ssrc this connection speaks as. no extension, no csrc, no padding.
pub const HEADER_LEN: usize = 12;

/// how much of a sealed packet is the authentication tag rather than sound
pub const TAG_LEN: usize = 16;

/// one packet carries twenty milliseconds of sound, and a millisecond is 48 samples
pub const FRAME_SAMPLES: u32 = 960;

/// the mode every client supports and the only one this speaks
pub const MODE: &str = "xsalsa20_poly1305";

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

/// the nonce is the header itself and then twelve zero bytes. both ends build it
/// the same way from the packet they are holding, so it never has to be sent.
pub fn nonce(header: &[u8; HEADER_LEN]) -> [u8; 24] {
    let mut out = [0u8; 24];
    out[..HEADER_LEN].copy_from_slice(header);
    out
}

fn cipher(key: &[u8]) -> Result<XSalsa20Poly1305, Error> {
    if key.len() != 32 {
        return Err(Error::Protocol(format!(
            "voice: the secret key was {} bytes and it has to be 32",
            key.len()
        )));
    }
    Ok(XSalsa20Poly1305::new(GenericArray::from_slice(key)))
}

/// seal one opus frame into a packet: header, then the sealed body with its tag
pub fn seal(key: &[u8], sequence: u16, timestamp: u32, ssrc: u32, frame: &[u8]) -> Result<Vec<u8>, Error> {
    let cipher = cipher(key)?;
    let header = header(sequence, timestamp, ssrc);
    let body = cipher
        .encrypt(GenericArray::from_slice(&nonce(&header)), frame)
        .map_err(|_| Error::Protocol("voice: sealing a frame failed".into()))?;
    let mut packet = Vec::with_capacity(HEADER_LEN + body.len());
    packet.extend_from_slice(&header);
    packet.extend_from_slice(&body);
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
    if packet.len() < HEADER_LEN + TAG_LEN {
        return Err(Error::Protocol(format!(
            "voice: a packet of {} bytes is too short to hold a frame",
            packet.len()
        )));
    }
    let cipher = cipher(key)?;
    let mut header = [0u8; HEADER_LEN];
    header.copy_from_slice(&packet[..HEADER_LEN]);
    let sequence = u16::from_be_bytes([header[2], header[3]]);
    let timestamp = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
    let frame = cipher
        .decrypt(GenericArray::from_slice(&nonce(&header)), &packet[HEADER_LEN..])
        .map_err(|_| Error::Protocol("voice: a packet would not open, so the key is wrong or it was tampered with".into()))?;
    Ok((sequence, timestamp, frame))
}

/// the counter side of a sender: every packet takes the next sequence number and
/// moves the clock forward by however many samples it carried
#[derive(Debug, Clone, Default)]
pub struct Sequencer {
    sequence: u16,
    timestamp: u32,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Vec<u8> {
        (0..32u8).collect()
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
        let packet = seal(&key(), 1, 0, 4242, b"sound").unwrap();
        assert_eq!(ssrc_of(&packet), Some(4242));
        assert_eq!(ssrc_of(&[0u8; 4]), None);
    }

    #[test]
    fn the_nonce_is_the_header_and_twelve_zeros() {
        let h = header(1, 2, 3);
        let n = nonce(&h);
        assert_eq!(&n[..12], &h[..]);
        assert_eq!(&n[12..], &[0u8; 12]);
    }

    #[test]
    fn a_sealed_frame_opens_back_to_the_same_sound_and_the_same_numbers() {
        let frame: Vec<u8> = (0..80u8).map(|i| i.wrapping_mul(7)).collect();
        let packet = seal(&key(), 9, 960, 77, &frame).unwrap();
        assert_eq!(packet.len(), 12 + frame.len() + TAG_LEN);
        let (sequence, timestamp, opened) = open(&key(), &packet).unwrap();
        assert_eq!(sequence, 9);
        assert_eq!(timestamp, 960);
        assert_eq!(opened, frame);
    }

    #[test]
    fn a_packet_sealed_with_another_key_will_not_open() {
        let packet = seal(&key(), 1, 0, 1, b"hello").unwrap();
        let mut other = key();
        other[0] ^= 0xFF;
        assert!(open(&other, &packet).is_err());
    }

    #[test]
    fn a_changed_byte_breaks_the_packet() {
        let mut packet = seal(&key(), 1, 0, 1, b"hello").unwrap();
        let last = packet.len() - 1;
        packet[last] ^= 0x01;
        assert!(open(&key(), &packet).is_err());
    }

    #[test]
    fn a_short_packet_is_refused_in_words() {
        let err = open(&key(), &[0u8; 4]).unwrap_err().to_string();
        assert!(err.contains("too short"), "{err}");
    }

    #[test]
    fn a_key_of_the_wrong_length_is_refused_in_words() {
        let err = seal(&[1, 2, 3], 1, 0, 1, b"x").unwrap_err().to_string();
        assert!(err.contains("32"), "{err}");
    }

    #[test]
    fn another_mode_is_refused_by_name() {
        assert!(check_mode(MODE).is_ok());
        let err = check_mode("aead_xchacha20_poly1305_rtpsize").unwrap_err().to_string();
        assert!(err.contains("aead_xchacha20_poly1305_rtpsize"), "{err}");
    }

    #[test]
    fn the_sequencer_walks_forward_a_frame_at_a_time() {
        let mut s = Sequencer::new();
        assert_eq!(s.next(FRAME_SAMPLES), (0, 0));
        assert_eq!(s.next(FRAME_SAMPLES), (1, 960));
        assert_eq!(s.next(FRAME_SAMPLES), (2, 1920));
    }
}
