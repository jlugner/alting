use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;
use ulid::Ulid;

#[derive(Debug, Error)]
pub enum IdError {
    #[error("invalid id '{value}': expected prefix {expected}")]
    InvalidPrefix { value: String, expected: String },
    #[error("invalid ULID suffix in '{value}': {source}")]
    InvalidUlid {
        value: String,
        source: ulid::DecodeError,
    },
}

fn validate_ulid_part(full: &str, prefix: &str) -> Result<(), IdError> {
    let rest = full.strip_prefix(prefix).ok_or_else(|| IdError::InvalidPrefix {
        value: full.to_string(),
        expected: prefix.to_string(),
    })?;
    Ulid::from_string(rest).map_err(|source| IdError::InvalidUlid {
        value: full.to_string(),
        source,
    })?;
    Ok(())
}

/// Principal ID with `usr_`, `agt_`, or `sys_` prefix.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PrincipalId(String);

impl PrincipalId {
    pub fn new_human() -> Self {
        Self(format!("usr_{}", Ulid::new()))
    }

    pub fn new_agent() -> Self {
        Self(format!("agt_{}", Ulid::new()))
    }

    pub fn new_system() -> Self {
        Self(format!("sys_{}", Ulid::new()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_human(&self) -> bool {
        self.0.starts_with("usr_")
    }

    pub fn is_agent(&self) -> bool {
        self.0.starts_with("agt_")
    }
}

impl fmt::Display for PrincipalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for PrincipalId {
    type Err = IdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        for prefix in ["usr_", "agt_", "sys_"] {
            if let Some(rest) = s.strip_prefix(prefix) {
                Ulid::from_string(rest).map_err(|source| IdError::InvalidUlid {
                    value: s.to_string(),
                    source,
                })?;
                return Ok(Self(s.to_string()));
            }
        }
        Err(IdError::InvalidPrefix {
            value: s.to_string(),
            expected: "usr_ | agt_ | sys_".to_string(),
        })
    }
}

impl Serialize for PrincipalId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PrincipalId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

macro_rules! define_prefixed_id {
    ($name:ident, $prefix:literal) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(String);

        impl $name {
            pub fn new() -> Self {
                Self(format!("{}{}", $prefix, Ulid::new()))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl FromStr for $name {
            type Err = IdError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                validate_ulid_part(s, $prefix)?;
                Ok(Self(s.to_string()))
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let s = String::deserialize(deserializer)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}

define_prefixed_id!(ChannelId, "chn_");
define_prefixed_id!(MessageId, "msg_");
define_prefixed_id!(PromptId, "prm_");
define_prefixed_id!(AttachmentId, "att_");
define_prefixed_id!(TokenId, "tok_");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn principal_id_prefixes() {
        let h = PrincipalId::new_human();
        let a = PrincipalId::new_agent();
        let s = PrincipalId::new_system();
        assert!(h.is_human());
        assert!(a.is_agent());
        assert!(s.as_str().starts_with("sys_"));
        assert_eq!(h.to_string().parse::<PrincipalId>().unwrap(), h);
        assert!("bad_01ARZ3NDEKTSV4RRFFQ69G5FAV".parse::<PrincipalId>().is_err());
    }

    #[test]
    fn channel_and_message_ids_round_trip() {
        let chn = ChannelId::new();
        let msg = MessageId::new();
        assert!(chn.as_str().starts_with("chn_"));
        assert!(msg.as_str().starts_with("msg_"));
        assert_eq!(chn.to_string().parse::<ChannelId>().unwrap(), chn);
        assert_eq!(msg.to_string().parse::<MessageId>().unwrap(), msg);
        assert!(chn.as_str().parse::<MessageId>().is_err());
    }
}
