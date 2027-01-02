//! putting a share on the wire: one encoded frame becomes the packets that carry it.
//!
//! the encoder hands back annex b, which is a stream of nal units with start codes; the
//! socket wants datagrams of at most a thousand two hundred bytes, each sealed on its
//! own, and the last packet of a frame marked so the other end knows the picture
//! is whole. this module is the part between those two facts.

use std::sync::Arc;

use tokio::net::UdpSocket;

use crate::error::Error;

use super::{DaveSlot, packet, video};

/// one unit of a share becomes the packets that carry it. `ends` says that it is the last
/// one of its picture, which is made of several
pub fn packets_for(
    unit: &[u8],
    key: &[u8],
    sequence: u16,
    timestamp: u32,
    ssrc: u32,
    counter: u32,
    ends: bool,
) -> Result<Vec<Vec<u8>>, Error> {
    // the header, the extension and the counter at the end all come out of the mtu
    let room = video::MTU.saturating_sub(12 + 8 + 16 + 4);
    let fragments = video::fragment_h264(unit, room);
    let total = fragments.len();

    let mut out = Vec::with_capacity(total);
    for (index, fragment) in fragments.into_iter().enumerate() {
        let last = ends && index + 1 == total;
        let header = video::header(sequence.wrapping_add(index as u16), timestamp, ssrc, last, true);
        let clear = [&header[..], &video::EXTENSION_HEAD].concat();
        let inside = [&video::EXTENSION[..], &fragment].concat();
        out.push(packet::seal_behind(key, counter.wrapping_add(index as u32), &clear, &inside)?);
    }
    Ok(out)
}

/// split an annex b stream into the nal units inside it, every byte of them: one that is
/// encrypted can end in anything
pub fn split_annex_b(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut units = Vec::new();
    // a stream that begins with a start code simply has nothing before it, and a
    // stream with no start code at all is one unit
    let mut start: Option<usize> = Some(0);
    let mut index = 0;
    while index + 3 <= bytes.len() {
        let three = bytes[index..index + 3] == [0, 0, 1];
        let four = index + 4 <= bytes.len() && bytes[index..index + 4] == [0, 0, 0, 1];
        if three || four {
            if let Some(begin) = start {
                if index > begin {
                    units.push(bytes[begin..index].to_vec());
                }
            }
            index += if four { 4 } else { 3 };
            start = Some(index);
            continue;
        }
        index += 1;
    }
    if let Some(begin) = start
        && bytes.len() > begin
    {
        units.push(bytes[begin..].to_vec());
    }
    units
}

/// a share in progress: the socket, the key, and the numbers every packet needs
pub struct Share {
    socket: Arc<UdpSocket>,
    target: String,
    key: Vec<u8>,
    ssrc: u32,
    sequence: u16,
    timestamp: u32,
    counter: u32,
    step: u32,
    dave: Option<DaveSlot>,
    pub frames: u64,
    pub packets: u64,
}

impl Share {
    pub fn new(socket: Arc<UdpSocket>, target: String, key: Vec<u8>, ssrc: u32, fps: u32, dave: Option<DaveSlot>) -> Self {
        Self {
            socket,
            target,
            key,
            ssrc,
            sequence: 0,
            timestamp: 0,
            counter: 0,
            step: video::CLOCK / fps.max(1),
            dave,
            frames: 0,
            packets: 0,
        }
    }

    /// whether a picture could be sent. an encrypted share waits for its keys, and the
    /// first picture after that has to be a whole one, so none is made before
    pub async fn ready(&self) -> bool {
        #[cfg(feature = "dave")]
        if let Some(group) = &self.dave {
            return group.lock().await.ready();
        }
        true
    }

    /// send one encoded frame: encrypt it for whoever is watching, split it into nal units,
    /// cut each into datagrams, seal every one, and put them on the socket in order
    pub async fn send_frame(&mut self, encoded: &[u8]) -> Result<usize, Error> {
        if !self.ready().await {
            return Ok(0);
        }
        #[cfg(feature = "dave")]
        let sealed = match &self.dave {
            Some(group) => Some(group.lock().await.encrypt_picture(encoded)?),
            None => None,
        };
        #[cfg(not(feature = "dave"))]
        let sealed: Option<Vec<u8>> = None;
        let units = split_annex_b(sealed.as_deref().unwrap_or(encoded));
        let mut sent = 0;
        for (at, unit) in units.iter().enumerate() {
            let ends = at + 1 == units.len();
            let packets = packets_for(
                unit, &self.key, self.sequence, self.timestamp, self.ssrc, self.counter, ends,
            )?;
            for packet in &packets {
                self.socket
                    .send_to(packet, &self.target)
                    .await
                    .map_err(|e| Error::Network(format!("video udp send: {e}")))?;
                sent += 1;
            }
            self.sequence = self.sequence.wrapping_add(packets.len() as u16);
            self.counter = self.counter.wrapping_add(packets.len() as u32);
        }
        self.timestamp = self.timestamp.wrapping_add(self.step);
        self.frames += 1;
        self.packets += sent as u64;
        Ok(sent)
    }
}


/// run a share on a frame clock until it is told to stop. the source hands over one
/// encoded frame each time it is called, so the clock can be tested without a screen
/// and without an encoder.
pub async fn run<S>(
    mut share: Share,
    mut source: S,
    fps: u32,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Result<(), Error>
where
    S: FnMut() -> Result<Vec<u8>, Error>,
{
    let step = std::time::Duration::from_millis(1000 / u64::from(fps.max(1)));
    let mut clock = tokio::time::interval(step);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = clock.tick() => {
                if !share.ready().await {
                    continue;
                }
                let encoded = source()?;
                if encoded.is_empty() {
                    continue;
                }
                share.send_frame(&encoded).await?;
            }
            changed = stop.changed() => {
                // the flag going true, or the other end going away, both mean stop
                if changed.is_err() || *stop.borrow() {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Vec<u8> {
        (0..32u8).collect()
    }

    #[test]
    fn annex_b_splits_into_its_units_and_drops_the_start_codes() {
        let mut stream = Vec::new();
        stream.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1F]);
        stream.extend_from_slice(&[0, 0, 1, 0x68, 0xCE, 0x3C, 0x80]);
        stream.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x88, 0x84]);
        let units = split_annex_b(&stream);
        assert_eq!(units.len(), 3);
        assert_eq!(units[0], vec![0x67, 0x42, 0x00, 0x1F]);
        assert_eq!(units[1], vec![0x68, 0xCE, 0x3C, 0x80]);
        assert_eq!(units[2], vec![0x65, 0x88, 0x84]);
    }

    #[test]
    fn a_stream_with_no_start_code_is_one_unit() {
        let units = split_annex_b(&[0x65, 1, 2, 3]);
        assert_eq!(units.len(), 1);
    }

    #[test]
    fn an_empty_stream_has_no_units() {
        assert!(split_annex_b(&[]).is_empty());
    }

    #[tokio::test]
    async fn a_frame_goes_out_as_packets_that_open_back_to_its_units() {
        let server = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let target = server.local_addr().unwrap().to_string();
        let client = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let mut share = Share::new(client, target, key(), 4321, 30, None);

        // one small unit and one big enough to need fragments
        let mut stream = Vec::new();
        stream.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x11, 0x22]);
        stream.extend_from_slice(&[0, 0, 0, 1, 0x41]);
        stream.extend(std::iter::repeat(0x33).take(3000));

        let sent = share.send_frame(&stream).await.expect("a frame goes out");
        assert!(sent >= 4, "the big unit is fragmented, so several packets: {sent}");

        let (mut seen, mut marks) = (Vec::new(), Vec::new());
        let mut buffer = vec![0u8; 2048];
        for _ in 0..sent {
            let (length, _) = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                server.recv_from(&mut buffer),
            )
            .await
            .unwrap()
            .unwrap();
            let packet = &buffer[..length];
            assert_eq!(packet[0] & 0x10, 0x10, "the extension bit is set");
            marks.push(packet[1] & 0x80 != 0);
            seen.push(super::packet::open(&key(), packet).expect("a packet opens").2);
        }

        // only the very last one ends the picture, not the last of each piece of it
        assert_eq!(marks.iter().filter(|mark| **mark).count(), 1);
        assert_eq!(marks.last(), Some(&true));

        // the small unit arrives whole, and the big one arrives as fragments that name
        // their type and carry start and end bits
        assert_eq!(seen[0], vec![0x65, 0x11, 0x22]);
        assert_eq!(seen[1][0] & 0x1F, 28);
        assert_eq!(seen[1][1] & 0x80, 0x80);
        assert_eq!(seen.last().unwrap()[1] & 0x40, 0x40);
    }


    #[tokio::test]
    #[ignore = "reads the real screen, so it is run by hand on the machine that has one"]
    async fn a_real_screen_becomes_packets() {
        use crate::voice::capture;
        let frame = capture::grab(0, 640).expect("a screen");
        let mut encoder = capture::Encoder::new().expect("an encoder");
        let encoded = encoder.encode(&frame).expect("an encoded frame");

        let server = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let target = server.local_addr().unwrap().to_string();
        let client = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let mut share = Share::new(client, target, key(), 7, 30, None);
        let sent = share.send_frame(&encoded).await.expect("packets go out");
        println!(
            "{}x{} frame, {} bytes encoded, {} packets sent",
            frame.width,
            frame.height,
            encoded.len(),
            sent
        );
        assert!(sent > 0);
    }


    #[tokio::test]
    async fn the_clock_sends_frames_and_stops_when_told() {
        let server = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let target = server.local_addr().unwrap().to_string();
        let client = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let share = Share::new(client, target, key(), 3, 30, None);

        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let mut made = 0;
        let source = move || {
            made += 1;
            Ok(vec![0, 0, 0, 1, 0x65, made as u8])
        };

        let running = tokio::spawn(run(share, source, 30, stop_rx));
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        // and it really sends, which the name promises and stopping alone does not prove: a
        // frame arrives at the server before the clock is told to stop
        let mut frame = [0u8; 256];
        let came = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            server.recv_from(&mut frame),
        )
        .await
        .expect("a frame is sent")
        .expect("the socket reads")
        .0;
        assert!(came > 0, "an empty datagram is not a frame");
        stop_tx.send(true).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), running)
            .await
            .expect("the loop stops when told")
            .expect("no panic")
            .expect("no error");
    }

    #[tokio::test]
    async fn the_clock_moves_forward_by_one_frame_at_thirty_a_second() {
        let server = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let target = server.local_addr().unwrap().to_string();
        let client = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let mut share = Share::new(client, target, key(), 1, 30, None);
        share.send_frame(&[0, 0, 0, 1, 0x65, 1]).await.unwrap();
        share.send_frame(&[0, 0, 0, 1, 0x65, 2]).await.unwrap();
        assert_eq!(share.frames, 2);
        assert_eq!(share.timestamp, 2 * (video::CLOCK / 30));
    }
}
