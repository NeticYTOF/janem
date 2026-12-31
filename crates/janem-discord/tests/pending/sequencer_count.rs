//! `packet::Sequencer` keeps three numbers: the sequence a packet goes out under, the clock
//! it carries, and the count it is sealed under (packet.rs:167-195). two of the three have a
//! test each; the thing nothing asserts is that the pair is independent, which is the whole
//! reason `count` is a separate method from `next` in voice.rs (the sequence at voice.rs:637,
//! the seal count at voice.rs:657).
//!
//! this file needs `voice::packet` to be reachable from outside the crate (`pub mod packet`
//! in voice.rs, or a re-export). if it already is, it compiles as it stands once moved up to
//! `tests/sequencer_count.rs`.

use janem_discord::voice::packet::{FRAME_SAMPLES, Sequencer};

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
