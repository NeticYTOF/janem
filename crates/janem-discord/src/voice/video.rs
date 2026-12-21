//! the wire shape of a screen share: the video rtp header, the extension discord puts
//! on every frame, the lite nonce that video and rtcp are sealed with, and the
//! fragmentation of one h264 frame into packets that fit a datagram.
//!
//! this is read from a working client, `@xijulian/discord-video-stream` 3.2.4, because
//! discord does not document any of it. the parts that matter and are easy to get
//! wrong: video does not use the audio nonce, it uses a counter that travels with the
//! packet; the mode is `xsalsa20_poly1305_lite`; and h264 frames are split with fu-a
//! rather than being sent whole.

use aead::generic_array::GenericArray;
use crypto_secretbox::aead::{Aead, KeyInit};
use crypto_secretbox::XSalsa20Poly1305;

use crate::error::Error;

/// h264 is payload type 101 in discord's video
pub const H264_PAYLOAD_TYPE: u8 = 101;

/// what fits in a datagram without being dropped
pub const MTU: usize = 1200;

/// video counts time at ninety kilohertz, not at forty eight like sound
pub const CLOCK: u32 = 90_000;

/// the header in front of every video packet: twelve bytes, the same shape as sound
/// but with the marker bit meaning the last packet of a frame
pub fn header(
    sequence: u16,
    timestamp: u32,
    ssrc: u32,
    last_of_frame: bool,
    extension: bool,
) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0] = 0x80 | if extension { 0x10 } else { 0x00 };
    out[1] = H264_PAYLOAD_TYPE | if last_of_frame { 0x80 } else { 0x00 };
    out[2..4].copy_from_slice(&sequence.to_be_bytes());
    out[4..8].copy_from_slice(&timestamp.to_be_bytes());
    out[8..12].copy_from_slice(&ssrc.to_be_bytes());
    out
}

/// the one extension discord sends on video: a playout delay of zero, which says
/// nothing and is expected all the same
pub fn extension() -> [u8; 8] {
    let mut out = [0u8; 8];
    out[0] = 0xBE;
    out[1] = 0xDE;
    out[2..4].copy_from_slice(&1u16.to_be_bytes());
    out[4] = 5 << 4; // id 5, playout delay
    out[5] = 1; // length minus one: two bytes
    out[6] = 0;
    out[7] = 0;
    out
}

/// the nonce for video and rtcp: a counter in the first four bytes and zeros after it.
/// this is the lite mode, and it is not the audio nonce, which is built from the header.
pub fn lite_nonce(counter: u32) -> [u8; 24] {
    let mut out = [0u8; 24];
    out[..4].copy_from_slice(&counter.to_be_bytes());
    out
}

fn cipher(key: &[u8]) -> Result<XSalsa20Poly1305, Error> {
    if key.len() != 32 {
        return Err(Error::Protocol(format!(
            "video: the secret key was {} bytes and it has to be 32",
            key.len()
        )));
    }
    Ok(XSalsa20Poly1305::new(GenericArray::from_slice(key)))
}

/// seal a payload with the lite nonce, and return the sealed body followed by the four
/// bytes of counter the other end needs to open it
pub fn seal_lite(key: &[u8], counter: u32, payload: &[u8]) -> Result<Vec<u8>, Error> {
    let cipher = cipher(key)?;
    let body = cipher
        .encrypt(GenericArray::from_slice(&lite_nonce(counter)), payload)
        .map_err(|_| Error::Protocol("video: sealing a packet failed".into()))?;
    let mut out = body;
    out.extend_from_slice(&counter.to_be_bytes());
    Ok(out)
}

/// open a sealed body that carries its own counter at the end
pub fn open_lite(key: &[u8], body: &[u8]) -> Result<Vec<u8>, Error> {
    if body.len() < 4 + 16 {
        return Err(Error::Protocol(format!(
            "video: a body of {} bytes is too short to hold a packet",
            body.len()
        )));
    }
    let (sealed, counter) = body.split_at(body.len() - 4);
    let counter = u32::from_be_bytes([counter[0], counter[1], counter[2], counter[3]]);
    let cipher = cipher(key)?;
    cipher
        .decrypt(GenericArray::from_slice(&lite_nonce(counter)), sealed)
        .map_err(|_| {
            Error::Protocol(
                "video: a packet would not open, so the key is wrong or it was tampered with".into(),
            )
        })
}

/// split one h264 access unit into the payloads of the packets that carry it. a unit
/// that fits goes as it is; a bigger one is split into fu-a fragments, which is the
/// only fragmentation discord's video accepts.
pub fn fragment_h264(unit: &[u8], room: usize) -> Vec<Vec<u8>> {
    if unit.is_empty() {
        return Vec::new();
    }
    if unit.len() <= room {
        return vec![unit.to_vec()];
    }

    // the nal header byte carries the type and the forbidden bit; the fragments keep
    // the type and say start or end in the fu header
    let nal = unit[0];
    let kind = nal & 0x1F;
    let head = (nal & 0xE0) | 28; // fu-a
    let body = &unit[1..];
    let room = room.saturating_sub(2).max(1);

    let mut out = Vec::new();
    let mut offset = 0;
    while offset < body.len() {
        let take = room.min(body.len() - offset);
        let first = offset == 0;
        let last = offset + take >= body.len();
        let mut fragment = Vec::with_capacity(take + 2);
        fragment.push(head);
        fragment.push(kind | if first { 0x80 } else { 0x00 } | if last { 0x40 } else { 0x00 });
        fragment.extend_from_slice(&body[offset..offset + take]);
        out.push(fragment);
        offset += take;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Vec<u8> {
        (0..32u8).collect()
    }

    #[test]
    fn the_video_header_carries_the_marker_bit_on_the_last_packet() {
        let first = header(1, 90000, 7, false, true);
        assert_eq!(first[0], 0x90);
        assert_eq!(first[1], 101);
        let last = header(2, 90000, 7, true, true);
        assert_eq!(last[1], 101 | 0x80);
        assert_eq!(&last[2..4], &[0, 2]);
        assert_eq!(&last[8..12], &[0, 0, 0, 7]);
    }

    #[test]
    fn the_extension_is_the_playout_delay_discord_expects() {
        let ext = extension();
        assert_eq!(&ext[0..2], &[0xBE, 0xDE]);
        assert_eq!(&ext[2..4], &[0, 1]);
        assert_eq!(ext[4], 5 << 4);
        assert_eq!(ext[5], 1);
    }

    #[test]
    fn the_lite_nonce_is_a_counter_then_zeros() {
        let nonce = lite_nonce(258);
        assert_eq!(&nonce[..4], &[0, 0, 1, 2]);
        assert_eq!(&nonce[4..], &[0u8; 20]);
    }

    #[test]
    fn a_packet_sealed_with_the_lite_nonce_opens_back_with_its_own_counter() {
        let payload: Vec<u8> = (0..200u8).map(|i| i.wrapping_mul(3)).collect();
        let body = seal_lite(&key(), 42, &payload).unwrap();
        assert_eq!(&body[body.len() - 4..], &42u32.to_be_bytes());
        assert_eq!(open_lite(&key(), &body).unwrap(), payload);
    }

    #[test]
    fn a_packet_sealed_with_another_key_will_not_open() {
        let body = seal_lite(&key(), 1, b"frame").unwrap();
        let mut other = key();
        other[0] ^= 0xFF;
        assert!(open_lite(&other, &body).is_err());
    }

    #[test]
    fn a_small_frame_goes_as_one_packet() {
        let unit: Vec<u8> = std::iter::once(0x65).chain(std::iter::repeat(0x11).take(50)).collect();
        let fragments = fragment_h264(&unit, 1000);
        assert_eq!(fragments.len(), 1);
        assert_eq!(fragments[0], unit);
    }

    #[test]
    fn a_big_frame_is_split_into_fu_a_fragments_that_say_start_and_end() {
        let unit: Vec<u8> = std::iter::once(0x65).chain(std::iter::repeat(0x22).take(2500)).collect();
        let fragments = fragment_h264(&unit, 1000);
        assert!(fragments.len() >= 3);
        for fragment in &fragments {
            assert!(fragment.len() <= 1000);
            assert_eq!(fragment[0] & 0x1F, 28, "fu-a");
            assert_eq!(fragment[1] & 0x1F, 5, "the nal type is kept");
        }
        assert_eq!(fragments[0][1] & 0x80, 0x80, "the first says start");
        assert_eq!(fragments[0][1] & 0x40, 0x00);
        let last = fragments.last().unwrap();
        assert_eq!(last[1] & 0x40, 0x40, "the last says end");
        assert_eq!(last[1] & 0x80, 0x00);
    }

    #[test]
    fn an_empty_frame_makes_no_packets() {
        assert!(fragment_h264(&[], 1000).is_empty());
    }
}
