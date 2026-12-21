//! discord's end to end encryption for calls, wrapped so the socket code never has to
//! know the protocol's names.
//!
//! dave is a group key exchange. the server hands every client an external sender,
//! each client publishes a key package, one client commits the group, everyone else
//! takes the welcome, and from then on every opus frame is encrypted with a key the
//! server never sees. this module holds one session and answers the questions the
//! socket asks: who is who, what do i send, what did they send, and can i speak.
//!
//! it is behind the `dave` feature. a build without it still joins calls and still
//! carries sound where the server does not insist, and says plainly that it cannot
//! join an encrypted one.

use std::collections::HashMap;
use std::num::NonZeroU16;

use davey::{Codec, DaveSession, MediaType, ProposalsOperationType};

use crate::error::Error;

/// one client as the voice server announces them: a user and the stream they speak on
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Client {
    pub user_id: u64,
    pub ssrc: u32,
}

/// one dave session, and the map from stream to person that comes with it
pub struct Dave {
    session: DaveSession,
    users: HashMap<u32, u64>,
}

impl Dave {
    /// start a session for one voice connection
    pub fn new(protocol_version: u16, user_id: u64, channel_id: u64) -> Result<Self, Error> {
        let version = NonZeroU16::new(protocol_version).ok_or_else(|| {
            Error::Protocol("voice: dave version zero is not a version".into())
        })?;
        let session = DaveSession::new(version, user_id, channel_id, None)
            .map_err(|e| Error::Protocol(format!("voice: dave would not start: {e}")))?;
        Ok(Self { session, users: HashMap::new() })
    }

    /// the server's external sender package. it has to arrive before a key package is
    /// worth making, because a key package is signed against it.
    pub fn external_sender(&mut self, package: &[u8]) -> Result<(), Error> {
        self.session.set_external_sender(package).map_err(|e| {
            Error::Protocol(format!("voice: dave refused the server's external sender: {e}"))
        })
    }

    /// the key package this client publishes so the group can add it
    pub fn key_package(&mut self) -> Result<Vec<u8>, Error> {
        self.session
            .create_key_package()
            .map_err(|e| Error::Protocol(format!("voice: dave could not make a key package: {e}")))
    }

    /// a commit for the group, and a welcome when someone is being let in. the socket
    /// sends these back to the server, which hands them to everyone else.
    pub fn proposals(
        &mut self,
        operation: u8,
        proposals: &[u8],
    ) -> Result<Option<(Vec<u8>, Option<Vec<u8>>)>, Error> {
        let operation = match operation {
            0 => ProposalsOperationType::APPEND,
            1 => ProposalsOperationType::REVOKE,
            other => {
                return Err(Error::Protocol(format!(
                    "voice: dave was given proposal operation {other}, which is neither append nor revoke"
                )))
            }
        };
        match self.session.process_proposals(operation, proposals, None) {
            Ok(Some(commit)) => Ok(Some((commit.commit, commit.welcome))),
            Ok(None) => Ok(None),
            Err(e) => Err(Error::Protocol(format!("voice: dave refused proposals: {e}"))),
        }
    }

    /// take the welcome that adds us to the group. the new keys are not used until
    /// the server names a transition, which is `prepare_transition` below.
    pub fn welcome(&mut self, welcome: &[u8]) -> Result<(), Error> {
        self.session
            .process_welcome(welcome, None)
            .map_err(|e| Error::Protocol(format!("voice: dave refused the welcome: {e}")))
    }

    /// the server saying which transition to move to, and on which protocol version.
    /// without this the group is joined but no sound is encrypted yet.
    pub fn prepare_transition(&mut self, transition_id: u16, protocol_version: u16) -> Result<(), Error> {
        self.session
            .prepare_transition(transition_id, protocol_version)
            .map_err(|e| Error::Protocol(format!("voice: dave could not change keys: {e}")))
    }

    /// take a commit someone else made
    pub fn commit(&mut self, commit: &[u8]) -> Result<bool, Error> {
        self.session
            .process_commit(commit)
            .map_err(|e| Error::Protocol(format!("voice: dave refused a commit: {e}")))
    }

    /// the server telling us a client joined, which is where the stream to person map
    /// comes from
    pub fn add_clients(&mut self, clients: &[Client]) {
        for client in clients {
            self.users.insert(client.ssrc, client.user_id);
        }
    }

    pub fn remove_client(&mut self, user_id: u64) {
        self.users.retain(|_, known| *known != user_id);
    }

    /// who is speaking on this stream, when the server has said
    pub fn user_for(&self, ssrc: u32) -> Option<u64> {
        self.users.get(&ssrc).copied()
    }

    /// how many people the map knows about
    pub fn known(&self) -> usize {
        self.users.len()
    }

    /// whether sound can be encrypted yet
    pub fn ready(&self) -> bool {
        self.session.is_ready()
    }

    /// a few words for the interface, because a call that cannot carry sound should
    /// say so in the status line rather than stay quiet
    pub fn status(&self) -> &'static str {
        if self.ready() {
            "encrypted"
        } else {
            "waiting for the key exchange"
        }
    }

    /// seal one opus frame with the group key
    pub fn encrypt_opus(&mut self, frame: &[u8]) -> Result<Vec<u8>, Error> {
        if !self.ready() {
            return Err(Error::Protocol(
                "voice: this call is encrypted and the key exchange has not finished".into(),
            ));
        }
        self.session
            .encrypt(MediaType::AUDIO, Codec::OPUS, frame)
            .map(|sealed| sealed.into_owned())
            .map_err(|e| Error::Protocol(format!("voice: dave would not seal a frame: {e}")))
    }

    /// open one opus frame that came from someone else
    pub fn decrypt_opus(&mut self, user_id: u64, frame: &[u8]) -> Result<Vec<u8>, Error> {
        self.session
            .decrypt(user_id, MediaType::AUDIO, frame)
            .map_err(|e| Error::Protocol(format!("voice: dave would not open a frame: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_starts_and_is_not_ready_until_the_exchange_finishes() {
        let dave = Dave::new(1, 42, 99).expect("a session starts");
        assert!(!dave.ready());
        assert_eq!(dave.status(), "waiting for the key exchange");
    }

    #[test]
    fn version_zero_is_refused_in_words() {
        let err = Dave::new(0, 42, 99).err().expect("refused").to_string();
        assert!(err.contains("version zero"), "{err}");
    }

    #[test]
    fn sealing_before_the_exchange_is_refused_in_words_rather_than_sending_plain_sound() {
        let mut dave = Dave::new(1, 42, 99).expect("a session starts");
        let err = dave.encrypt_opus(b"sound").err().expect("refused").to_string();
        assert!(err.contains("key exchange"), "{err}");
    }

    #[test]
    fn the_stream_to_person_map_follows_the_server() {
        let mut dave = Dave::new(1, 42, 99).expect("a session starts");
        dave.add_clients(&[
            Client { user_id: 7, ssrc: 1001 },
            Client { user_id: 8, ssrc: 1002 },
        ]);
        assert_eq!(dave.user_for(1001), Some(7));
        assert_eq!(dave.user_for(1002), Some(8));
        assert_eq!(dave.known(), 2);
        dave.remove_client(7);
        assert_eq!(dave.user_for(1001), None);
        assert_eq!(dave.known(), 1);
    }

    #[test]
    fn an_unknown_proposal_operation_is_refused_by_number() {
        let mut dave = Dave::new(1, 42, 99).expect("a session starts");
        let err = dave.proposals(9, b"nothing").err().expect("refused").to_string();
        assert!(err.contains('9'), "{err}");
    }
}
