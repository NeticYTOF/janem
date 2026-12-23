//! discord's end to end encryption for calls, wrapped so the socket code never has to
//! know the protocol's names.
//!
//! dave is a group key exchange. the server hands every client an external sender,
//! each client publishes a key package, one client commits the group, everyone else
//! takes the welcome, and from then on every opus frame is encrypted with a key the
//! server never sees. this module holds one session and answers the questions the
//! socket asks: who is who, what do i send, what did they send, and can i speak.
//!
//! it is behind the `dave` feature. discord takes nobody into a call without it any more,
//! so a build that has none is turned away and says why.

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
    expected: std::collections::HashSet<u64>,
    user_id: u64,
    channel_id: u64,
    protocol_version: u16,
}

/// the newest version of the protocol this speaks
pub const VERSION: u16 = davey::DAVE_PROTOCOL_VERSION;

impl Dave {
    /// start a session for one voice connection
    pub fn new(protocol_version: u16, user_id: u64, channel_id: u64) -> Result<Self, Error> {
        let version = NonZeroU16::new(protocol_version).ok_or_else(|| {
            Error::Protocol("voice: dave version zero is not a version".into())
        })?;
        let session = DaveSession::new(version, user_id, channel_id, None)
            .map_err(|e| Error::Protocol(format!("voice: dave would not start: {e}")))?;
        Ok(Self {
            session,
            users: HashMap::new(),
            expected: std::collections::HashSet::new(),
            user_id,
            channel_id,
            protocol_version,
        })
    }

    /// throw the group away and start again, which is what the server asks for when it
    /// announces a new epoch. the keys stay until the next transition, and who is on which
    /// stream has not changed.
    pub fn reinit(&mut self, protocol_version: u16) -> Result<(), Error> {
        self.protocol_version = protocol_version;
        let version = NonZeroU16::new(self.protocol_version).ok_or_else(|| {
            Error::Protocol("voice: dave version zero is not a version".into())
        })?;
        self.session
            .reinit(version, self.user_id, self.channel_id, None)
            .map_err(|e| Error::Protocol(format!("voice: dave would not start over: {e}")))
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
        // nobody is let into the group that the server has not said is in the call
        let expected = self.everybody();
        match self.session.process_proposals(operation, proposals, Some(&expected)) {
            Ok(Some(commit)) => Ok(Some((commit.commit, commit.welcome))),
            Ok(None) => Ok(None),
            Err(e) => Err(Error::Protocol(format!("voice: dave refused proposals: {e}"))),
        }
    }

    /// take the welcome that adds us to the group. the new keys are not used until
    /// the server names a transition, which is `prepare_transition` below.
    pub fn welcome(&mut self, welcome: &[u8]) -> Result<(), Error> {
        let expected = self.everybody();
        self.session
            .process_welcome(welcome, Some(&expected))
            .map_err(|e| Error::Protocol(format!("voice: dave refused the welcome: {e}")))
    }

    /// the server saying which transition to move to, and on which protocol version.
    /// without this the group is joined but no sound is encrypted yet.
    pub fn prepare_transition(&mut self, transition_id: u16, protocol_version: u16) -> Result<(), Error> {
        self.session
            .prepare_transition(transition_id, protocol_version)
            .map_err(|e| Error::Protocol(format!("voice: dave could not change keys: {e}")))
    }

    /// the server saying everybody is ready, which is when the new keys start being used
    pub fn execute_transition(&mut self, transition_id: u16) -> Result<bool, Error> {
        self.session
            .execute_transition(transition_id)
            .map_err(|e| Error::Protocol(format!("voice: dave could not change keys: {e}")))
    }

    /// the version the group is on
    pub fn version(&self) -> u16 {
        self.protocol_version
    }

    /// everybody who may be in the group, this account with them
    fn everybody(&self) -> Vec<u64> {
        self.expected.iter().copied().chain([self.user_id]).collect()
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

    /// people the server says are in the call, which is what makes an add proposal expected
    /// rather than a surprise. it names who was there first and then each one who comes
    pub fn expect_users(&mut self, user_ids: &[u64]) {
        self.expected.extend(user_ids);
    }

    /// whether the server has said this person is in the call
    pub fn is_expected(&self, user_id: u64) -> bool {
        self.expected.contains(&user_id)
    }

    pub fn remove_client(&mut self, user_id: u64) {
        self.users.retain(|_, known| *known != user_id);
        self.expected.remove(&user_id);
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
        self.session.can_encrypt()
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

    /// seal one h264 picture with the group key
    pub fn encrypt_picture(&mut self, frame: &[u8]) -> Result<Vec<u8>, Error> {
        self.session
            .encrypt(MediaType::VIDEO, Codec::H264, frame)
            .map(|sealed| sealed.into_owned())
            .map_err(|e| Error::Protocol(format!("share: dave would not seal a picture: {e}")))
    }

    /// open one picture that came from someone else
    pub fn decrypt_picture(&mut self, user_id: u64, frame: &[u8]) -> Result<Vec<u8>, Error> {
        self.session
            .decrypt(user_id, MediaType::VIDEO, frame)
            .map_err(|e| Error::Protocol(format!("share: dave would not open a picture: {e}")))
    }

    /// open one opus frame that came from someone else. they can be heard before this side
    /// has a key of its own to talk with
    pub fn decrypt_opus(&mut self, user_id: u64, frame: &[u8]) -> Result<Vec<u8>, Error> {
        self.session
            .decrypt(user_id, MediaType::AUDIO, frame)
            .map_err(|e| Error::Protocol(format!("voice: dave would not open a frame: {e}")))
    }
}

/// what the voice socket says about encryption, read off the wire into one place, so
/// the socket loop reads as a list of answers rather than a pile of json
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// the server's external sender package
    ExternalSender(Vec<u8>),
    /// proposals to append or revoke, with the operation the server named
    Proposals { operation: u8, proposals: Vec<u8> },
    /// a commit someone made, and the transition it belongs to
    Commit { transition_id: u16, commit: Vec<u8> },
    /// the welcome that adds us to the group, and the transition it belongs to
    Welcome { transition_id: u16, welcome: Vec<u8> },
    /// the server starting a new epoch, which means a new key package
    PrepareEpoch { epoch: u64, protocol_version: u16 },
    /// the server moving to a new protocol version
    PrepareTransition { transition_id: u16, protocol_version: u16 },
    /// the server saying the new keys are live
    ExecuteTransition { transition_id: u16 },
    /// the server saying who is speaking on which stream. this is where the stream to
    /// person map comes from: the voice socket names both in one message.
    Speaking { ssrc: u32, user_id: u64 },
    /// clients that have joined the call
    Clients { user_ids: Vec<u64> },
    /// a client that left
    ClientLeft { user_id: u64 },
}

/// the opcodes the voice socket uses for encryption
pub mod op {
    pub const PREPARE_TRANSITION: u64 = 21;
    pub const EXECUTE_TRANSITION: u64 = 22;
    pub const READY_FOR_TRANSITION: u64 = 23;
    pub const PREPARE_EPOCH: u64 = 24;
    pub const CLIENTS_CONNECT: u64 = 11;
    pub const CLIENT_DISCONNECT: u64 = 13;
    pub const SPEAKING: u64 = 5;
    pub const EXTERNAL_SENDER: u64 = 25;
    pub const KEY_PACKAGE: u64 = 26;
    pub const PROPOSALS: u64 = 27;
    pub const COMMIT_WELCOME: u64 = 28;
    pub const ANNOUNCE_COMMIT: u64 = 29;
    pub const WELCOME: u64 = 30;
    pub const INVALID_COMMIT_WELCOME: u64 = 31;
}

/// the steps of the exchange itself, which are not json: the number of the frame, which step
/// it is, and what the group makes of the rest
pub fn parse_binary(frame: &[u8]) -> Option<(u16, Option<Op>)> {
    let (head, rest) = frame.split_at_checked(3)?;
    let transition = || {
        let (id, rest) = rest.split_at_checked(2)?;
        Some((u16::from_be_bytes([id[0], id[1]]), rest.to_vec()))
    };
    let step = match u64::from(head[2]) {
        op::EXTERNAL_SENDER => Some(Op::ExternalSender(rest.to_vec())),
        op::PROPOSALS => rest
            .split_first()
            .map(|(operation, proposals)| Op::Proposals { operation: *operation, proposals: proposals.to_vec() }),
        op::ANNOUNCE_COMMIT => {
            transition().map(|(transition_id, commit)| Op::Commit { transition_id, commit })
        }
        op::WELCOME => transition().map(|(transition_id, welcome)| Op::Welcome { transition_id, welcome }),
        _ => None,
    };
    Some((u16::from_be_bytes([head[0], head[1]]), step))
}

fn number(data: &serde_json::Value, field: &str) -> Option<u64> {
    data.get(field)?.as_u64()
}

/// a snowflake is a string on the wire, but tolerate a number so a hand written test
/// or an older server does not read as nobody
fn snowflake(data: &serde_json::Value, field: &str) -> Option<u64> {
    match data.get(field)? {
        serde_json::Value::String(text) => text.parse().ok(),
        other => other.as_u64(),
    }
}

/// read one json frame from the voice socket into an encryption step, or nothing when the
/// frame is not about encryption at all
pub fn parse_op(body: &serde_json::Value) -> Option<Op> {
    let opcode = body.get("op").and_then(serde_json::Value::as_u64)?;
    let data = body.get("d")?;
    match opcode {
        op::PREPARE_EPOCH => Some(Op::PrepareEpoch {
            epoch: number(data, "epoch")?,
            protocol_version: number(data, "protocol_version")? as u16,
        }),
        op::PREPARE_TRANSITION => Some(Op::PrepareTransition {
            transition_id: number(data, "transition_id")? as u16,
            protocol_version: number(data, "protocol_version")? as u16,
        }),
        op::EXECUTE_TRANSITION => Some(Op::ExecuteTransition {
            transition_id: number(data, "transition_id")? as u16,
        }),
        // the server's version of the speaking message carries both numbers; the
        // client's version carries only the flag, so a frame without a user is not one
        op::SPEAKING => Some(Op::Speaking {
            ssrc: number(data, "ssrc")? as u32,
            user_id: snowflake(data, "user_id")?,
        }),
        op::CLIENTS_CONNECT => Some(Op::Clients {
            user_ids: data
                .get("user_ids")?
                .as_array()?
                .iter()
                .filter_map(|id| id.as_str().and_then(|text| text.parse::<u64>().ok()))
                .collect(),
        }),
        op::CLIENT_DISCONNECT => Some(Op::ClientLeft { user_id: snowflake(data, "user_id")? }),
        _ => None,
    }
}

/// the key package as the voice socket wants it: which step this is, and then its bytes
pub fn key_package_message(package: &[u8]) -> Vec<u8> {
    [&[op::KEY_PACKAGE as u8], package].concat()
}

/// a commit, and behind it the welcome for whoever it lets in
pub fn commit_welcome_message(commit: &[u8], welcome: Option<&[u8]>) -> Vec<u8> {
    [&[op::COMMIT_WELCOME as u8], commit, welcome.unwrap_or_default()].concat()
}

pub fn ready_message(transition_id: u16) -> serde_json::Value {
    serde_json::json!({ "op": op::READY_FOR_TRANSITION, "d": { "transition_id": transition_id } })
}

pub fn invalid_message(transition_id: u16) -> serde_json::Value {
    serde_json::json!({ "op": op::INVALID_COMMIT_WELCOME, "d": { "transition_id": transition_id } })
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
    fn the_exchange_is_read_off_the_wire_as_bytes() {
        let sender = [&[0, 4, 25][..], b"the server key"].concat();
        assert_eq!(parse_binary(&sender), Some((4, Some(Op::ExternalSender(b"the server key".to_vec())))));
        let commit = [&[1, 0, 29, 0, 3][..], b"commit"].concat();
        let read = Op::Commit { transition_id: 3, commit: b"commit".to_vec() };
        assert_eq!(parse_binary(&commit), Some((256, Some(read))));
        let welcome = [&[0, 6, 30, 1, 1][..], b"hello"].concat();
        let read = Op::Welcome { transition_id: 257, welcome: b"hello".to_vec() };
        assert_eq!(parse_binary(&welcome), Some((6, Some(read))));
        let read = Op::Proposals { operation: 1, proposals: vec![9, 9] };
        assert_eq!(parse_binary(&[0, 7, 27, 1, 9, 9]), Some((7, Some(read))));
        // something new still counts as heard, and half a frame is nothing at all
        assert_eq!(parse_binary(&[0, 8, 99, 1]), Some((8, None)));
        assert_eq!(parse_binary(&[0, 9, 30, 1]), Some((9, None)));
        assert_eq!(parse_binary(&[0, 9]), None);
    }

    #[test]
    fn a_frame_about_something_else_is_not_an_encryption_step() {
        let body = serde_json::json!({ "op": 5, "d": { "speaking": 1 } });
        assert_eq!(parse_op(&body), None);
    }

    #[test]
    fn what_is_sent_back_is_the_step_and_then_its_bytes() {
        assert_eq!(key_package_message(b"package"), b"\x1apackage");
        assert_eq!(commit_welcome_message(b"commit", Some(b"welcome")), b"\x1ccommitwelcome");
        assert_eq!(commit_welcome_message(b"commit", None), b"\x1ccommit");
    }

    #[test]
    fn a_ready_message_names_the_transition() {
        let message = ready_message(7);
        assert_eq!(message["op"], 23);
        assert_eq!(message["d"]["transition_id"], 7);
    }


    #[test]
    fn the_server_speaking_message_is_where_the_stream_to_person_map_comes_from() {
        let body = serde_json::json!({ "op": 5, "d": { "speaking": 1, "ssrc": 4242, "user_id": "123456789012345678" } });
        assert_eq!(
            parse_op(&body),
            Some(Op::Speaking { ssrc: 4242, user_id: 123456789012345678 })
        );
    }

    #[test]
    fn our_own_speaking_message_is_not_a_map_entry() {
        // the client sends this one, and it carries no user, so it must not be read as
        // a server message about somebody
        let body = serde_json::json!({ "op": 5, "d": { "speaking": 1, "delay": 0, "ssrc": 4242 } });
        assert_eq!(parse_op(&body), None);
    }

    #[test]
    fn the_client_list_names_everyone_in_the_call() {
        let body = serde_json::json!({ "op": 11, "d": { "user_ids": ["111", "222"] } });
        assert_eq!(parse_op(&body), Some(Op::Clients { user_ids: vec![111, 222] }));
        let left = serde_json::json!({ "op": 13, "d": { "user_id": "111" } });
        assert_eq!(parse_op(&left), Some(Op::ClientLeft { user_id: 111 }));
    }

    #[test]
    fn the_expected_list_is_what_the_server_said() {
        let mut dave = Dave::new(1, 42, 99).expect("a session starts");
        dave.expect_users(&[7, 8]);
        assert!(dave.is_expected(7));
        assert!(!dave.is_expected(9));
        // somebody else comes, and one of them goes
        dave.expect_users(&[9]);
        dave.remove_client(7);
        assert!(dave.is_expected(8) && dave.is_expected(9) && !dave.is_expected(7));
    }

    #[test]
    fn an_unknown_proposal_operation_is_refused_by_number() {
        let mut dave = Dave::new(1, 42, 99).expect("a session starts");
        let err = dave.proposals(9, b"nothing").err().expect("refused").to_string();
        assert!(err.contains('9'), "{err}");
    }
}
