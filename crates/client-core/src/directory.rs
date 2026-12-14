use alting_protocol::{AgentConfigView, ChannelView, PrincipalView, ServerFrame};

use crate::client::AltingClient;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirectorySnapshot {
    pub channels: Option<Vec<ChannelView>>,
    pub agents: Option<Vec<AgentConfigView>>,
    pub principals: Option<Vec<PrincipalView>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WelcomeFollowUp {
    pub last_seq: i64,
    pub resync_directory: bool,
}

pub fn follow_up_welcome(last_seq: i64, _head_seq: i64) -> WelcomeFollowUp {
    WelcomeFollowUp {
        last_seq,
        resync_directory: true,
    }
}

pub fn welcome_follow_up(frame: &ServerFrame, last_seq: i64) -> Option<WelcomeFollowUp> {
    match frame {
        ServerFrame::Welcome { head_seq, .. } => Some(follow_up_welcome(last_seq, *head_seq)),
        _ => None,
    }
}

impl AltingClient {
    pub async fn fetch_directory(&self) -> Option<DirectorySnapshot> {
        let channels = self
            .list_channels()
            .await
            .ok()
            .map(|listed| listed.channels);
        let agents = self.list_agents().await.ok().map(|listed| listed.agents);
        let principals = self
            .list_principals()
            .await
            .ok()
            .map(|listed| listed.principals);
        if channels.is_none() && agents.is_none() && principals.is_none() {
            return None;
        }
        Some(DirectorySnapshot {
            channels,
            agents,
            principals,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alting_protocol::PrincipalId;

    #[test]
    fn welcome_resyncs_the_directory_without_acking_unapplied_events() {
        let follow = follow_up_welcome(4, 9);
        assert!(follow.resync_directory);
        assert_eq!(follow.last_seq, 4);
    }

    #[test]
    fn only_welcome_frames_request_a_directory_resync() {
        let welcome = ServerFrame::Welcome {
            principal_id: PrincipalId::new_human(),
            head_seq: 9,
            client_release: None,
        };
        let follow = welcome_follow_up(&welcome, 4).expect("welcome");
        assert!(follow.resync_directory);
        assert_eq!(follow.last_seq, 4);

        let caught_up = ServerFrame::CaughtUp { head_seq: 9 };
        assert!(welcome_follow_up(&caught_up, 4).is_none());
    }
}
