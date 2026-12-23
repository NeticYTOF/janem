//! the wire shape of a screen share: the video rtp header, the extension discord puts
//! on every packet, and the fragmentation of one h264 frame into packets that fit a
//! datagram. they are sealed the same way sound is.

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

/// what says how long the extension is, which is sent in the clear with the header
pub const EXTENSION_HEAD: [u8; 4] = [0xBE, 0xDE, 0, 1];

/// the one extension discord sends on video: a playout delay of zero, which says nothing
/// and is expected all the same. it is sealed with the picture. number 5, three bytes long
pub const EXTENSION: [u8; 4] = [5 << 4 | 2, 0, 0, 0];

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
