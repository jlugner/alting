use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TokenScope {
    #[serde(rename = "messages:read")]
    MessagesRead,
    #[serde(rename = "messages:write")]
    MessagesWrite,
    #[serde(rename = "prompts:ask")]
    PromptsAsk,
    #[serde(rename = "files:read")]
    FilesRead,
    #[serde(rename = "files:write")]
    FilesWrite,
    #[serde(rename = "events:listen")]
    EventsListen,
    #[serde(rename = "channels:public:read")]
    ChannelsPublicRead,
    #[serde(rename = "channels:manage")]
    ChannelsManage,
}

impl TokenScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::MessagesRead => "messages:read",
            Self::MessagesWrite => "messages:write",
            Self::PromptsAsk => "prompts:ask",
            Self::FilesRead => "files:read",
            Self::FilesWrite => "files:write",
            Self::EventsListen => "events:listen",
            Self::ChannelsPublicRead => "channels:public:read",
            Self::ChannelsManage => "channels:manage",
        }
    }

    pub fn default_human_scopes() -> Vec<Self> {
        vec![
            Self::MessagesRead,
            Self::MessagesWrite,
            Self::PromptsAsk,
            Self::FilesRead,
            Self::FilesWrite,
            Self::EventsListen,
            Self::ChannelsPublicRead,
            Self::ChannelsManage,
        ]
    }

    pub fn default_agent_scopes() -> Vec<Self> {
        vec![
            Self::MessagesRead,
            Self::MessagesWrite,
            Self::PromptsAsk,
            Self::FilesRead,
            Self::FilesWrite,
            Self::EventsListen,
            Self::ChannelsPublicRead,
        ]
    }
}

impl fmt::Display for TokenScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TokenScope {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "messages:read" => Ok(Self::MessagesRead),
            "messages:write" => Ok(Self::MessagesWrite),
            "prompts:ask" => Ok(Self::PromptsAsk),
            "files:read" => Ok(Self::FilesRead),
            "files:write" => Ok(Self::FilesWrite),
            "events:listen" => Ok(Self::EventsListen),
            "channels:public:read" => Ok(Self::ChannelsPublicRead),
            "channels:manage" => Ok(Self::ChannelsManage),
            other => Err(format!("unknown token scope: {other}")),
        }
    }
}
