//! Snowflake ids as newtypes, so a channel id can never be passed where a message
//! id belongs.

use std::fmt;

/// a snowflake, which discord writes as a string nearly everywhere and as a number in a few
/// places, a zero for "nothing yet" among them
pub(crate) fn number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    struct Either;
    impl serde::de::Visitor<'_> for Either {
        type Value = u64;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an id")
        }
        fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<u64, E> {
            Ok(value)
        }
        fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<u64, E> {
            value.parse().map_err(|err| E::custom(format!("bad id: {err}")))
        }
    }
    d.deserialize_any(Either)
}

/// declare one id newtype: parse, format, serde as a string
macro_rules! id_type {
    ($name:ident, $what:literal) => {
        #[doc = concat!("id of a ", $what)]
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
        pub struct $name(pub u64);

        impl $name {
            /// the id as discord sends it: a decimal string
            pub fn to_string_id(self) -> String {
                self.0.to_string()
            }

            /// parse from the decimal string discord sends
            pub fn parse(value: &str) -> Result<Self, crate::error::Error> {
                value
                    .parse::<u64>()
                    .map(Self)
                    .map_err(|e| crate::error::Error::Protocol(format!("bad id {value:?}: {e}")))
            }

            /// when this id was created, in milliseconds since the unix epoch
            pub const fn timestamp_ms(self) -> u64 {
                (self.0 >> 22) + 1_420_070_400_000
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.0)
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(&self.0.to_string())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                number(d).map(Self)
            }
        }
    };
}

id_type!(GuildId, "guild");
id_type!(ChannelId, "channel");
id_type!(MessageId, "message");
id_type!(UserId, "user");
id_type!(RoleId, "role");
id_type!(EmojiId, "emoji");
id_type!(AttachmentId, "attachment");
id_type!(ApplicationId, "application");
id_type!(WebhookId, "webhook");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_json() {
        let id = ChannelId(1_234_567_890_123_456_789);
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, "\"1234567890123456789\"");
        let back: ChannelId = serde_json::from_str(&json).unwrap();
        assert_eq!(back, id);
    }

    #[test]
    fn timestamp_matches_a_known_snowflake() {
        // discord epoch is 2015-01-01: a zero snowflake is exactly that instant
        assert_eq!(MessageId(0).timestamp_ms(), 1_420_070_400_000);
        // one tick of the 22 bit shift is one millisecond
        assert_eq!(MessageId(1 << 22).timestamp_ms(), 1_420_070_400_001);
    }
}
