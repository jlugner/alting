use crate::ids::{ChannelId, MessageId, PrincipalId};
use crate::models::WakeTrigger;
use crate::rest::EventEnvelope;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
    Hello {
        token: String,
        #[serde(default)]
        last_seq: i64,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ws_frames_round_trip() {
        let hello = ClientFrame::Hello {
            token: "alt_tok_test".to_string(),
            last_seq: 42,
        };
        let encoded = serde_json::to_string(&hello).unwrap();
        let decoded: ClientFrame = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, hello);

        let caught_up = ServerFrame::CaughtUp { head_seq: 100 };
        let encoded = serde_json::to_string(&caught_up).unwrap();
        let decoded: ServerFrame = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, caught_up);
    }
}
