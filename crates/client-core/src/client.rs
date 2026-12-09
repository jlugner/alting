use alting_protocol::{
    AckEventsRequest, AckEventsResponse, AgentConfigView, AttachmentView, AuthResponse,
    BootstrapOwnerRequest, ChannelId, ChannelView, ClientFrame, CreateAgentRequest,
    CreateAgentResponse, CreateChannelRequest, CreateInviteRequest, CreateInviteResponse,
    CreatePromptRequest, InteractivePromptView, ListAgentsResponse, ListChannelsResponse,
    ListMessagesQuery, ListMessagesResponse, ListPinsResponse, ListPrincipalsResponse,
    LoginRequest, MarkReadResponse, MessageId, MessageView, OpenDmRequest, PrincipalId,
    PrincipalView, PromptId, ReactionRequest, RegisterRequest, ResolvePromptRequest,
    SearchQuery, SearchResponse,
    SendMessageRequest, ServerFrame, SetActivityRequest, ThreadResponse, TokenScope,
    UpdateAgentRequest, UpdateMessageRequest, UpdateProfileRequest, WaitEventsQuery,
    WaitEventsResponse,
};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use url::Url;

#[derive(Debug, Error)]
pub enum ClientError {
    #[error("invalid server URL '{0}': {1}")]
    InvalidUrl(String, String),
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("WebSocket error: {0}")]
    Ws(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("server returned {status} ({code}): {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    #[error("missing auth token; run `alting login` or pass --token")]
    MissingToken,
}

#[derive(Debug, Deserialize)]
struct ApiErrorEnvelope {
    error: ApiErrorBody,
}

#[derive(Debug, Deserialize)]
struct ApiErrorBody {
    code: String,
    message: String,
}

#[derive(Debug, Deserialize)]
pub struct MeResponse {
    pub principal: PrincipalView,
    pub scopes: Vec<TokenScope>,
}

#[derive(Debug, Clone)]
pub struct AltingClient {
    base_url: Url,
    token: Option<String>,
    http: reqwest::Client,
}

impl AltingClient {
    pub fn new(base_url: &str, token: Option<String>) -> Result<Self, ClientError> {
        let mut parsed =
            Url::parse(base_url).map_err(|e| ClientError::InvalidUrl(base_url.to_string(), e.to_string()))?;
        if !parsed.path().ends_with('/') {
            let new_path = format!("{}/", parsed.path());
            parsed.set_path(&new_path);
        }
        Ok(Self {
            base_url: parsed,
            token,
            http: reqwest::Client::new(),
        })
    }

    pub fn with_token(&self, token: impl Into<String>) -> Self {
        let mut clone = self.clone();
        clone.token = Some(token.into());
        clone
    }

    fn endpoint(&self, path: &str) -> Result<Url, ClientError> {
        let trimmed = path.trim_start_matches('/');
        self.base_url
            .join(trimmed)
            .map_err(|e| ClientError::InvalidUrl(path.to_string(), e.to_string()))
    }

    fn require_token(&self) -> Result<&str, ClientError> {
        self.token.as_deref().ok_or(ClientError::MissingToken)
    }

    async fn parse_api_error(resp: reqwest::Response) -> ClientError {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if let Ok(env) = serde_json::from_str::<ApiErrorEnvelope>(&text) {
            ClientError::Api {
                status: status.as_u16(),
                code: env.error.code,
                message: env.error.message,
            }
        } else {
            ClientError::Api {
                status: status.as_u16(),
                code: status
                    .canonical_reason()
                    .unwrap_or("http_error")
                    .to_string(),
                message: text,
            }
        }
    }

    async fn parse_response<T: DeserializeOwned>(resp: reqwest::Response) -> Result<T, ClientError> {
        if resp.status().is_success() {
            Ok(resp.json::<T>().await?)
        } else {
            Err(Self::parse_api_error(resp).await)
        }
    }

    pub async fn health(&self) -> Result<serde_json::Value, ClientError> {
        let url = self.endpoint("health")?;
        let resp = self.http.get(url).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn bootstrap_owner(
        &self,
        req: &BootstrapOwnerRequest,
    ) -> Result<AuthResponse, ClientError> {
        let url = self.endpoint("api/v1/auth/bootstrap")?;
        let resp = self.http.post(url).json(req).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn register(&self, req: &RegisterRequest) -> Result<AuthResponse, ClientError> {
        let url = self.endpoint("api/v1/auth/register")?;
        let resp = self.http.post(url).json(req).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn login(&self, req: &LoginRequest) -> Result<AuthResponse, ClientError> {
        let url = self.endpoint("api/v1/auth/login")?;
        let resp = self.http.post(url).json(req).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn me(&self) -> Result<MeResponse, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/auth/me")?;
        let resp = self.http.get(url).bearer_auth(token).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn update_my_profile(
        &self,
        req: &UpdateProfileRequest,
    ) -> Result<PrincipalView, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/auth/me")?;
        let resp = self
            .http
            .patch(url)
            .bearer_auth(token)
            .json(req)
            .send()
            .await?;
        Self::parse_response(resp).await
    }

    pub async fn upload_attachment(
        &self,
        filename: &str,
        mime_type: &str,
        data: Vec<u8>,
        channel_id: Option<&str>,
        purpose: &str,
    ) -> Result<AttachmentView, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/attachments")?;
        let mut query = vec![("filename", filename), ("purpose", purpose)];
        if let Some(cid) = channel_id {
            query.push(("channel_id", cid));
        }
        let ct = if mime_type.trim().is_empty() {
            "application/octet-stream"
        } else {
            mime_type
        };
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .query(&query)
            .header(reqwest::header::CONTENT_TYPE, ct)
            .body(data)
            .send()
            .await?;
        Self::parse_response(resp).await
    }

    pub async fn download_attachment(&self, attachment_id: &str) -> Result<Vec<u8>, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint(&format!("api/v1/attachments/{attachment_id}"))?;
        let resp = self.http.get(url).bearer_auth(token).send().await?;
        if resp.status().is_success() {
            Ok(resp.bytes().await?.to_vec())
        } else {
            Err(Self::parse_api_error(resp).await)
        }
    }

    pub async fn create_invite(
        &self,
        req: &CreateInviteRequest,
    ) -> Result<CreateInviteResponse, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/invites")?;
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .json(req)
            .send()
            .await?;
        Self::parse_response(resp).await
    }

    pub async fn create_agent(
        &self,
        req: &CreateAgentRequest,
    ) -> Result<CreateAgentResponse, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/agents")?;
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .json(req)
            .send()
            .await?;
        Self::parse_response(resp).await
    }

    pub async fn list_agents(&self) -> Result<ListAgentsResponse, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/agents")?;
        let resp = self.http.get(url).bearer_auth(token).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn list_principals(&self) -> Result<ListPrincipalsResponse, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/principals")?;
        let resp = self.http.get(url).bearer_auth(token).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn open_dm(&self, target_principal: &str) -> Result<ChannelView, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/dms")?;
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .json(&OpenDmRequest {
                target_principal: target_principal.to_string(),
            })
            .send()
            .await?;
        Self::parse_response(resp).await
    }

    pub async fn list_channels(&self) -> Result<ListChannelsResponse, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/channels")?;
        let resp = self.http.get(url).bearer_auth(token).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn mark_channel_read(
        &self,
        channel_ref: &str,
    ) -> Result<MarkReadResponse, ClientError> {
        let token = self.require_token()?;
        let slug = channel_ref.trim_start_matches('#');
        let url = self.endpoint(&format!("api/v1/channels/{slug}/read"))?;
        let resp = self.http.post(url).bearer_auth(token).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn create_channel(
        &self,
        req: &CreateChannelRequest,
    ) -> Result<ChannelView, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/channels")?;
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .json(req)
            .send()
            .await?;
        Self::parse_response(resp).await
    }

    pub async fn join_channel(&self, channel_ref: &str) -> Result<ChannelView, ClientError> {
        let token = self.require_token()?;
        let slug = channel_ref.trim_start_matches('#');
        let url = self.endpoint(&format!("api/v1/channels/{slug}/join"))?;
        let resp = self.http.post(url).bearer_auth(token).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn invite_member(
        &self,
        channel_ref: &str,
        principal_id: &PrincipalId,
    ) -> Result<(), ClientError> {
        #[derive(Serialize)]
        struct Body<'a> {
            principal_id: &'a PrincipalId,
        }
        let token = self.require_token()?;
        let slug = channel_ref.trim_start_matches('#');
        let url = self.endpoint(&format!("api/v1/channels/{slug}/members"))?;
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .json(&Body { principal_id })
            .send()
            .await?;
        if resp.status() == StatusCode::OK {
            Ok(())
        } else {
            let _: serde_json::Value = Self::parse_response(resp).await?;
            Ok(())
        }
    }

    pub async fn send_message(
        &self,
        channel_ref: &str,
        req: &SendMessageRequest,
    ) -> Result<MessageView, ClientError> {
        let token = self.require_token()?;
        let slug = channel_ref.trim_start_matches('#');
        let url = self.endpoint(&format!("api/v1/channels/{slug}/messages"))?;
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .json(req)
            .send()
            .await?;
        Self::parse_response(resp).await
    }

    pub async fn list_messages(
        &self,
        channel_ref: &str,
        query: &ListMessagesQuery,
    ) -> Result<ListMessagesResponse, ClientError> {
        let token = self.require_token()?;
        let slug = channel_ref.trim_start_matches('#');
        let url = self.endpoint(&format!("api/v1/channels/{slug}/messages"))?;
        let resp = self
            .http
            .get(url)
            .bearer_auth(token)
            .query(query)
            .send()
            .await?;
        Self::parse_response(resp).await
    }

    pub async fn search_messages(&self, query: &SearchQuery) -> Result<SearchResponse, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/search")?;
        let resp = self
            .http
            .get(url)
            .bearer_auth(token)
            .query(query)
            .send()
            .await?;
        Self::parse_response(resp).await
    }

    pub async fn update_agent(
        &self,
        agent_ref: &str,
        req: &UpdateAgentRequest,
    ) -> Result<AgentConfigView, ClientError> {
        let token = self.require_token()?;
        let slug = agent_ref.trim_start_matches('@');
        let url = self.endpoint(&format!("api/v1/agents/{slug}"))?;
        let resp = self.http.patch(url).bearer_auth(token).json(req).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn update_message(
        &self,
        message_id: &MessageId,
        req: &UpdateMessageRequest,
    ) -> Result<MessageView, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint(&format!("api/v1/messages/{message_id}"))?;
        let resp = self.http.patch(url).bearer_auth(token).json(req).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn delete_message(&self, message_id: &MessageId) -> Result<(), ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint(&format!("api/v1/messages/{message_id}"))?;
        let resp = self.http.delete(url).bearer_auth(token).send().await?;
        let _: serde_json::Value = Self::parse_response(resp).await?;
        Ok(())
    }

    pub async fn add_reaction(
        &self,
        message_id: &MessageId,
        emoji: &str,
    ) -> Result<MessageView, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint(&format!("api/v1/messages/{message_id}/reactions"))?;
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .json(&ReactionRequest {
                emoji: emoji.to_string(),
            })
            .send()
            .await?;
        Self::parse_response(resp).await
    }

    pub async fn remove_reaction(
        &self,
        message_id: &MessageId,
        emoji: &str,
    ) -> Result<MessageView, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint(&format!("api/v1/messages/{message_id}/reactions/{emoji}"))?;
        let resp = self.http.delete(url).bearer_auth(token).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn pin_message(&self, message_id: &MessageId) -> Result<(), ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint(&format!("api/v1/messages/{message_id}/pin"))?;
        let resp = self.http.post(url).bearer_auth(token).send().await?;
        let _: serde_json::Value = Self::parse_response(resp).await?;
        Ok(())
    }

    pub async fn unpin_message(&self, message_id: &MessageId) -> Result<(), ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint(&format!("api/v1/messages/{message_id}/pin"))?;
        let resp = self.http.delete(url).bearer_auth(token).send().await?;
        let _: serde_json::Value = Self::parse_response(resp).await?;
        Ok(())
    }

    pub async fn list_pins(&self, channel_ref: &str) -> Result<ListPinsResponse, ClientError> {
        let token = self.require_token()?;
        let slug = channel_ref.trim_start_matches('#');
        let url = self.endpoint(&format!("api/v1/channels/{slug}/pins"))?;
        let resp = self.http.get(url).bearer_auth(token).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn get_thread(
        &self,
        root_id: &MessageId,
        limit: Option<u32>,
    ) -> Result<ThreadResponse, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint(&format!("api/v1/threads/{root_id}"))?;
        let mut req = self.http.get(url).bearer_auth(token);
        if let Some(l) = limit {
            req = req.query(&[("limit", l)]);
        }
        let resp = req.send().await?;
        Self::parse_response(resp).await
    }

    pub async fn set_activity(
        &self,
        channel_ref: &str,
        thread_root_id: Option<MessageId>,
        status: Option<String>,
    ) -> Result<(), ClientError> {
        let token = self.require_token()?;
        let slug = channel_ref.trim_start_matches('#');
        let url = self.endpoint(&format!("api/v1/channels/{slug}/activity"))?;
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .json(&SetActivityRequest {
                thread_root_id,
                status,
            })
            .send()
            .await?;
        let _: serde_json::Value = Self::parse_response(resp).await?;
        Ok(())
    }

    pub async fn create_prompt(
        &self,
        req: &CreatePromptRequest,
    ) -> Result<InteractivePromptView, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/prompts")?;
        let resp = self.http.post(url).bearer_auth(token).json(req).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn get_prompt(
        &self,
        prompt_id: &PromptId,
    ) -> Result<InteractivePromptView, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint(&format!("api/v1/prompts/{prompt_id}"))?;
        let resp = self.http.get(url).bearer_auth(token).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn resolve_prompt(
        &self,
        prompt_id: &PromptId,
        req: &ResolvePromptRequest,
    ) -> Result<InteractivePromptView, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint(&format!("api/v1/prompts/{prompt_id}/resolve"))?;
        let resp = self.http.post(url).bearer_auth(token).json(req).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn wait_events(
        &self,
        query: &WaitEventsQuery,
    ) -> Result<WaitEventsResponse, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/events/wait")?;
        let resp = self.http.get(url).bearer_auth(token).query(query).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn ack_events(
        &self,
        req: &AckEventsRequest,
    ) -> Result<AckEventsResponse, ClientError> {
        let token = self.require_token()?;
        let url = self.endpoint("api/v1/events/ack")?;
        let resp = self.http.post(url).bearer_auth(token).json(req).send().await?;
        Self::parse_response(resp).await
    }

    pub async fn connect_ws(&self, last_seq: i64) -> Result<WsConnection, ClientError> {
        let token = self.require_token()?.to_string();
        let mut ws_url = self.endpoint("api/v1/ws")?;
        let scheme = match ws_url.scheme() {
            "https" => "wss",
            _ => "ws",
        };
        ws_url
            .set_scheme(scheme)
            .map_err(|_| ClientError::InvalidUrl(ws_url.to_string(), "ws scheme".to_string()))?;

        let (mut stream, _) = connect_async(ws_url.as_str()).await?;
        let hello = serde_json::to_string(&ClientFrame::Hello { token, last_seq })?;
        stream.send(WsMessage::Text(hello.into())).await?;

        Ok(WsConnection { stream })
    }
}

pub struct WsConnection {
    stream: WsStream,
}

type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct WsSender {
    sink: SplitSink<WsStream, WsMessage>,
}

pub struct WsReceiver {
    stream: SplitStream<WsStream>,
}

async fn read_server_frame<S>(stream: &mut S) -> Result<Option<ServerFrame>, ClientError>
where
    S: Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    while let Some(msg) = stream.next().await {
        match msg? {
            WsMessage::Text(text) => {
                let frame: ServerFrame = serde_json::from_str(&text)?;
                match alting_protocol::accepted_server_frame(frame) {
                    None => {
                        tracing::debug!("skipping unknown server frame");
                        continue;
                    }
                    Some(frame) => return Ok(Some(frame)),
                }
            }
            WsMessage::Close(_) => return Ok(None),
            WsMessage::Ping(_)
            | WsMessage::Pong(_)
            | WsMessage::Binary(_)
            | WsMessage::Frame(_) => {}
        }
    }
    Ok(None)
}

async fn write_client_frame<S>(sink: &mut S, frame: &ClientFrame) -> Result<(), ClientError>
where
    S: Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let text = serde_json::to_string(frame)?;
    sink.send(WsMessage::Text(text.into())).await?;
    Ok(())
}

impl WsConnection {
    pub async fn next_frame(&mut self) -> Result<Option<ServerFrame>, ClientError> {
        read_server_frame(&mut self.stream).await
    }

    pub async fn send_frame(&mut self, frame: &ClientFrame) -> Result<(), ClientError> {
        write_client_frame(&mut self.stream, frame).await
    }

    pub async fn set_activity(
        &mut self,
        channel_id: ChannelId,
        thread_root_id: Option<MessageId>,
        status: Option<String>,
    ) -> Result<(), ClientError> {
        self.send_frame(&ClientFrame::SetActivity {
            channel_id,
            thread_root_id,
            status,
        })
        .await
    }

    pub async fn close(mut self) -> Result<(), ClientError> {
        self.stream.close(None).await?;
        Ok(())
    }

    pub fn split(self) -> (WsSender, WsReceiver) {
        let (sink, stream) = self.stream.split();
        (WsSender { sink }, WsReceiver { stream })
    }
}

impl WsSender {
    pub async fn send_frame(&mut self, frame: &ClientFrame) -> Result<(), ClientError> {
        write_client_frame(&mut self.sink, frame).await
    }

    pub async fn close(mut self) -> Result<(), ClientError> {
        self.sink.close().await?;
        Ok(())
    }
}

impl WsReceiver {
    pub async fn next_frame(&mut self) -> Result<Option<ServerFrame>, ClientError> {
        read_server_frame(&mut self.stream).await
    }
}
