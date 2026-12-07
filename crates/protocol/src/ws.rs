use crate::ids::{ChannelId, MessageId, PrincipalId};
use crate::models::WakeTrigger;
use crate::rest::EventEnvelope;
use serde::{Deserialize, Serialize};

pub const CLIENT_RELEASE_PUSH: &str = "client_release_push";

pub fn wants_client_release_push(caps: &[String]) -> bool {
    caps.iter().any(|cap| cap == CLIENT_RELEASE_PUSH)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
    Hello {
        token: String,
        #[serde(default)]
        last_seq: i64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        caps: Vec<String>,
    },
    Ping,
    SetActivity {
        channel_id: ChannelId,
        thread_root_id: Option<MessageId>,
        status: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    Welcome {
        principal_id: PrincipalId,
        head_seq: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_release: Option<String>,
    },
    Event {
        event: EventEnvelope,
    },
    CaughtUp {
        head_seq: i64,
    },
    ResyncRequired {
        head_seq: i64,
    },
    Activity {
        principal_id: PrincipalId,
        channel_id: ChannelId,
        thread_root_id: Option<MessageId>,
        status: Option<String>,
    },
    WakeTrigger {
        trigger: WakeTrigger,
    },
    Pong,
    Error {
        code: String,
        message: String,
    },
    ClientReleaseAvailable {
        tag: String,
    },
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ws_frames_round_trip() {
        let hello = ClientFrame::Hello {
            token: "alt_tok_test".to_string(),
            last_seq: 42,
            caps: Vec::new(),
        };
        let encoded = serde_json::to_string(&hello).unwrap();
        let decoded: ClientFrame = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, hello);

        let caught_up = ServerFrame::CaughtUp { head_seq: 100 };
        let encoded = serde_json::to_string(&caught_up).unwrap();
        let decoded: ServerFrame = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, caught_up);
    }

    #[test]
    fn welcome_client_release_is_optional() {
        let principal_id = PrincipalId::new_human();
        let missing = serde_json::json!({
            "type": "welcome",
            "principal_id": principal_id.as_str(),
            "head_seq": 7,
        });
        let decoded: ServerFrame = serde_json::from_value(missing).unwrap();
        assert_eq!(
            decoded,
            ServerFrame::Welcome {
                principal_id: principal_id.clone(),
                head_seq: 7,
                client_release: None,
            }
        );

        let present = ServerFrame::Welcome {
            principal_id,
            head_seq: 7,
            client_release: Some("v0.1.12".to_string()),
        };
        let encoded = serde_json::to_value(&present).unwrap();
        assert_eq!(encoded["client_release"], "v0.1.12");
        let decoded: ServerFrame = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, present);

        let omitted = ServerFrame::Welcome {
            principal_id: PrincipalId::new_human(),
            head_seq: 1,
            client_release: None,
        };
        let encoded = serde_json::to_value(&omitted).unwrap();
        assert!(encoded.get("client_release").is_none());
        let decoded: ServerFrame = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, omitted);
    }

    #[test]
    fn unknown_server_frame_is_skipped_not_an_error() {
        let decoded: ServerFrame =
            serde_json::from_str(r#"{"type":"from_the_future","payload":{"n":1}}"#).unwrap();
        assert_eq!(decoded, ServerFrame::Unknown);
        assert_eq!(accepted_server_frame(decoded), None);

        let known = ServerFrame::ClientReleaseAvailable {
            tag: "v0.1.12".to_string(),
        };
        assert_eq!(
            accepted_server_frame(known.clone()),
            Some(known)
        );
    }

    #[test]
    fn hello_capability_round_trips_and_old_hello_still_parses() {
        let old = serde_json::json!({
            "type": "hello",
            "token": "alt_tok_test",
            "last_seq": 3,
        });
        let decoded: ClientFrame = serde_json::from_value(old).unwrap();
        assert_eq!(
            decoded,
            ClientFrame::Hello {
                token: "alt_tok_test".to_string(),
                last_seq: 3,
                caps: Vec::new(),
            }
        );
        assert!(!wants_client_release_push(&[]));

        let hello = ClientFrame::Hello {
            token: "alt_tok_test".to_string(),
            last_seq: 3,
            caps: vec![CLIENT_RELEASE_PUSH.to_string()],
        };
        let encoded = serde_json::to_value(&hello).unwrap();
        assert_eq!(encoded["caps"][0], CLIENT_RELEASE_PUSH);
        let decoded: ClientFrame = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, hello);
        match decoded {
            ClientFrame::Hello { caps, .. } => assert!(wants_client_release_push(&caps)),
            other => panic!("expected hello, got {other:?}"),
        }
    }
}

pub fn accepted_server_frame(frame: ServerFrame) -> Option<ServerFrame> {
    match frame {
        ServerFrame::Unknown => None,
        other => Some(other),
    }
}
