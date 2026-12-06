use crate::backend::{ChatBackend, McpError};
use crate::jsonrpc::{JsonRpcRequest, JsonRpcResponse};
use alting_protocol::{
    AckEventsRequest, ChannelId, ChannelKind, CreateChannelRequest, CreatePromptRequest,
    ListMessagesQuery, MessageBlock, MessageId, PromptOption, PromptStyle, SearchQuery,
    SendMessageRequest, UpdateMessageRequest, WaitEventsQuery,
};
use serde_json::{json, Value};

pub struct McpServer<B> {
    backend: B,
}

impl<B: ChatBackend> McpServer<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }

    pub async fn handle_request(&self, req: JsonRpcRequest) -> Option<JsonRpcResponse> {
        let id = match req.id {
            Some(id) => id,
            None => return None, // Notification (e.g. notifications/initialized)
        };

        let params = req.params.unwrap_or_else(|| json!({}));

        let resp = match req.method.as_str() {
            "initialize" => JsonRpcResponse::ok(
                id,
                json!({
                    "protocolVersion": "2025-03-26",
                    "capabilities": {
                        "tools": {},
                        "resources": {},
                        "prompts": {}
                    },
                    "serverInfo": {
                        "name": "alting",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            ),
            "ping" => JsonRpcResponse::ok(id, json!({})),
            "tools/list" => JsonRpcResponse::ok(id, json!({ "tools": tool_definitions() })),
            "tools/call" => self.handle_tool_call(id, params).await,
            "resources/list" => JsonRpcResponse::ok(id, json!({ "resources": resource_definitions() })),
            "resources/read" => self.handle_resource_read(id, params).await,
            "prompts/list" => JsonRpcResponse::ok(id, json!({ "prompts": prompt_definitions() })),
            "prompts/get" => self.handle_prompt_get(id, params).await,
            other => JsonRpcResponse::err(id, -32601, format!("method not found: {other}")),
        };

        Some(resp)
    }

    async fn handle_tool_call(&self, id: Value, params: Value) -> JsonRpcResponse {
        let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
            return JsonRpcResponse::err(id, -32602, "missing 'name' in tools/call");
        };
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

        let result = self.dispatch_tool(name, args).await;
        match result {
            Ok(val) => {
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                JsonRpcResponse::ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": false
                    }),
                )
            }
            Err(err) => JsonRpcResponse::ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": err.to_string() }],
                    "isError": true
                }),
            ),
        }
    }

    async fn dispatch_tool(&self, name: &str, args: Value) -> Result<Value, McpError> {
        match name {
            "whoami" => {
                let info = self.backend.whoami().await?;
                Ok(serde_json::to_value(info).map_err(ser_err)?)
            }
            "list_channels" => {
                let channels = self.backend.list_channels().await?;
                Ok(json!({ "channels": channels }))
            }
            "list_agents" => {
                let agents = self.backend.list_agents().await?;
                Ok(json!({ "agents": agents }))
            }
            "list_principals" => {
                let principals = self.backend.list_principals().await?;
                Ok(json!({ "principals": principals }))
            }
            "open_dm" => {
                let target_principal = req_str(&args, "target_principal")?;
                let ch = self.backend.open_dm(target_principal).await?;
                Ok(json!({ "channel": ch }))
            }
            "create_channel" => {
                let ch_name = req_str(&args, "name")?;
                let kind = match args.get("kind").and_then(|v| v.as_str()) {
                    Some("private") => ChannelKind::Private,
                    _ => ChannelKind::Public,
                };
                let topic = opt_str(&args, "topic");
                let description = opt_str(&args, "description");
                let ch = self
                    .backend
                    .create_channel(CreateChannelRequest {
                        name: ch_name,
                        kind,
                        topic,
                        description,
                    })
                    .await?;
                Ok(json!({ "channel": ch }))
            }
            "read_messages" => {
                let channel = req_str(&args, "channel")?;
                let limit = args.get("limit").and_then(|v| v.as_u64()).map(|n| n as u32);
                let before = opt_parse::<MessageId>(&args, "before")?;
                let thread_root_id = opt_parse::<MessageId>(&args, "thread_root_id")?;
                let res = self
                    .backend
                    .read_messages(
                        channel,
                        ListMessagesQuery {
                            limit,
                            before,
                            thread_root_id,
                        },
                    )
                    .await?;
                Ok(serde_json::to_value(res).map_err(ser_err)?)
            }
            "read_thread" => {
                let root_id = req_parse::<MessageId>(&args, "thread_root_id")?;
                let limit = args.get("limit").and_then(|v| v.as_u64()).map(|n| n as u32);
                let (root_message, replies) = self.backend.read_thread(root_id, limit).await?;
                Ok(json!({
                    "root_message": root_message,
                    "replies": replies,
                }))
            }
            "search_messages" => {
                let q = req_str(&args, "query")?;
                let channel_id = opt_parse::<ChannelId>(&args, "channel_id")?;
                let limit = args.get("limit").and_then(|v| v.as_u64()).map(|n| n as u32);
                let res = self
                    .backend
                    .search_messages(SearchQuery {
                        q,
                        channel_id,
                        limit,
                    })
                    .await?;
                Ok(serde_json::to_value(res).map_err(ser_err)?)
            }
            "send_message" => {
                let channel = req_str(&args, "channel")?;
                let body = req_str(&args, "body")?;
                let thread_root_id = opt_parse::<MessageId>(&args, "thread_root_id")?;
                let client_nonce = opt_str(&args, "idempotency_key");
                let blocks: Vec<MessageBlock> = match args.get("blocks") {
                    Some(v) if !v.is_null() => serde_json::from_value(v.clone())
                        .map_err(|e| McpError::BadRequest(format!("invalid blocks: {e}")))?,
                    _ => Vec::new(),
                };
                let msg = self
                    .backend
                    .send_message(
                        channel,
                        SendMessageRequest {
                            body,
                            thread_root_id,
                            client_nonce,
                            blocks,
                        },
                    )
                    .await?;
                Ok(json!({ "message": msg }))
            }
            "update_message" => {
                let message_id = req_parse::<MessageId>(&args, "message_id")?;
                let body = opt_str(&args, "body");
                let blocks: Option<Vec<MessageBlock>> = match args.get("blocks") {
                    Some(v) if !v.is_null() => Some(
                        serde_json::from_value(v.clone())
                            .map_err(|e| McpError::BadRequest(format!("invalid blocks: {e}")))?,
                    ),
                    _ => None,
                };
                let msg = self
                    .backend
                    .update_message(message_id, UpdateMessageRequest { body, blocks })
                    .await?;
                Ok(json!({ "message": msg }))
            }
            "delete_message" => {
                let message_id = req_parse::<MessageId>(&args, "message_id")?;
                self.backend.delete_message(message_id.clone()).await?;
                Ok(json!({ "deleted": true, "message_id": message_id }))
            }
            "add_reaction" => {
                let message_id = req_parse::<MessageId>(&args, "message_id")?;
                let emoji = req_str(&args, "emoji")?;
                self.backend.add_reaction(message_id, emoji).await?;
                Ok(json!({ "ok": true }))
            }
            "remove_reaction" => {
                let message_id = req_parse::<MessageId>(&args, "message_id")?;
                let emoji = req_str(&args, "emoji")?;
                self.backend.remove_reaction(message_id, emoji).await?;
                Ok(json!({ "ok": true }))
            }
            "pin_message" => {
                let message_id = req_parse::<MessageId>(&args, "message_id")?;
                self.backend.pin_message(message_id).await?;
                Ok(json!({ "pinned": true }))
            }
            "unpin_message" => {
                let message_id = req_parse::<MessageId>(&args, "message_id")?;
                self.backend.unpin_message(message_id).await?;
                Ok(json!({ "pinned": false }))
            }
            "set_activity_status" => {
                let channel = req_str(&args, "channel")?;
                let thread_root_id = opt_parse::<MessageId>(&args, "thread_root_id")?;
                let status = opt_str(&args, "status").filter(|s| !s.trim().is_empty());
                self.backend
                    .set_activity_status(channel, thread_root_id, status)
                    .await?;
                Ok(json!({ "ok": true }))
            }
            "ask_human" => {
                let channel = req_str(&args, "channel")?;
                let thread_root_id = opt_parse::<MessageId>(&args, "thread_root_id")?;
                let question = req_str(&args, "question")?;
                let style: PromptStyle = match args.get("style") {
                    Some(v) if !v.is_null() => serde_json::from_value(v.clone())
                        .map_err(|e| McpError::BadRequest(format!("invalid style: {e}")))?,
                    _ => PromptStyle::ApproveDeny,
                };
                let options: Vec<PromptOption> = match args.get("options") {
                    Some(v) if !v.is_null() => serde_json::from_value(v.clone())
                        .map_err(|e| McpError::BadRequest(format!("invalid options: {e}")))?,
                    _ => vec![
                        PromptOption {
                            id: "approve".to_string(),
                            label: "Approve".to_string(),
                            description: None,
                            style: Some("primary".to_string()),
                        },
                        PromptOption {
                            id: "deny".to_string(),
                            label: "Deny".to_string(),
                            description: None,
                            style: Some("danger".to_string()),
                        },
                    ],
                };
                let allow_comment = args
                    .get("allow_comment")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let target_principal = opt_str(&args, "target_principal");
                let wait = args.get("wait").and_then(|v| v.as_bool()).unwrap_or(true);
                let timeout_secs = args
                    .get("timeout_secs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(120)
                    .min(300);

                let prompt = self
                    .backend
                    .ask_human(
                        CreatePromptRequest {
                            channel,
                            thread_root_id,
                            question,
                            style,
                            options,
                            allow_comment,
                            target_principal,
                            expires_in_secs: Some(timeout_secs.max(60)),
                        },
                        wait,
                        timeout_secs,
                    )
                    .await?;
                Ok(serde_json::to_value(prompt).map_err(ser_err)?)
            }
            "wait_for_events" => {
                let after_seq = args.get("after_seq").and_then(|v| v.as_i64());
                let consumer_name = opt_str(&args, "consumer_name");
                let timeout_secs = args
                    .get("timeout_secs")
                    .and_then(|v| v.as_u64())
                    .map(|n| n.min(120) as u32);
                let res = self
                    .backend
                    .wait_for_events(WaitEventsQuery {
                        after_seq,
                        consumer_name,
                        timeout_secs,
                    })
                    .await?;
                Ok(serde_json::to_value(res).map_err(ser_err)?)
            }
            "ack_events" => {
                let up_to_seq = args
                    .get("up_to_seq")
                    .and_then(|v| v.as_i64())
                    .ok_or_else(|| McpError::BadRequest("missing 'up_to_seq'".to_string()))?;
                let consumer_name = opt_str(&args, "consumer_name");
                let res = self
                    .backend
                    .ack_events(AckEventsRequest {
                        up_to_seq,
                        consumer_name,
                    })
                    .await?;
                Ok(serde_json::to_value(res).map_err(ser_err)?)
            }
            other => Err(McpError::BadRequest(format!("unknown tool: {other}"))),
        }
    }

    async fn handle_resource_read(&self, id: Value, params: Value) -> JsonRpcResponse {
        let Some(uri) = params.get("uri").and_then(|v| v.as_str()) else {
            return JsonRpcResponse::err(id, -32602, "missing 'uri' in resources/read");
        };

        let content_res = self.read_resource_uri(uri).await;
        match content_res {
            Ok(val) => {
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                JsonRpcResponse::ok(
                    id,
                    json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": text
                        }]
                    }),
                )
            }
            Err(err) => JsonRpcResponse::err(id, -32000, err.to_string()),
        }
    }

    async fn read_resource_uri(&self, uri: &str) -> Result<Value, McpError> {
        if uri == "chat://workspace/info" {
            let info = self.backend.whoami().await?;
            let channels = self.backend.list_channels().await?;
            return Ok(json!({
                "whoami": info,
                "channel_count": channels.len(),
            }));
        }
        if uri == "chat://channels" {
            let channels = self.backend.list_channels().await?;
            return Ok(json!({ "channels": channels }));
        }
        if let Some(rest) = uri.strip_prefix("chat://channels/") {
            if let Some(ch) = rest.strip_suffix("/recent") {
                let res = self
                    .backend
                    .read_messages(
                        ch.to_string(),
                        ListMessagesQuery {
                            limit: Some(30),
                            before: None,
                            thread_root_id: None,
                        },
                    )
                    .await?;
                return Ok(serde_json::to_value(res).map_err(ser_err)?);
            }
            if let Some(ch) = rest.strip_suffix("/pins") {
                let (channel_id, pins) = self.backend.list_pins(ch.to_string()).await?;
                return Ok(json!({
                    "channel_id": channel_id,
                    "pins": pins,
                }));
            }
        }
        if let Some(thread_id) = uri.strip_prefix("chat://threads/") {
            let root_id: MessageId = thread_id
                .parse()
                .map_err(|e| McpError::BadRequest(format!("invalid thread id: {e}")))?;
            let (root, replies) = self.backend.read_thread(root_id, Some(100)).await?;
            return Ok(json!({
                "root_message": root,
                "replies": replies,
            }));
        }

        Err(McpError::NotFound(format!("unknown resource URI: {uri}")))
    }

    async fn handle_prompt_get(&self, id: Value, params: Value) -> JsonRpcResponse {
        let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
            return JsonRpcResponse::err(id, -32602, "missing 'name' in prompts/get");
        };
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

        match name {
            "catch_up_channel" => {
                let channel = args
                    .get("channel")
                    .and_then(|v| v.as_str())
                    .unwrap_or("general");
                JsonRpcResponse::ok(
                    id,
                    json!({
                        "description": "Catch up on recent activity in a channel",
                        "messages": [{
                            "role": "user",
                            "content": {
                                "type": "text",
                                "text": format!("Read recent messages and pinned runbooks in #{channel} using read_messages and chat://channels/{channel}/pins, then summarize key discussions, unanswered questions, and action items.")
                            }
                        }]
                    }),
                )
            }
            "respond_to_thread" => {
                let root = args
                    .get("thread_root_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("<thread_root_id>");
                JsonRpcResponse::ok(
                    id,
                    json!({
                        "description": "Respond to a chat thread with full context",
                        "messages": [{
                            "role": "user",
                            "content": {
                                "type": "text",
                                "text": format!("Call read_thread for {root}, check any pinned channel runbooks, and reply in-thread with thread_root_id={root}. Before mutating external infrastructure, call ask_human targeting your owner.")
                            }
                        }]
                    }),
                )
            }
            "incident_triage" => {
                let channel = args
                    .get("channel")
                    .and_then(|v| v.as_str())
                    .unwrap_or("general");
                let summary = args
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Investigate alert");
                JsonRpcResponse::ok(
                    id,
                    json!({
                        "description": "Triage an incident with checklist and owner approval gates",
                        "messages": [{
                            "role": "user",
                            "content": {
                                "type": "text",
                                "text": format!("In #{channel}, triage: {summary}. Post a TaskChecklist block summarizing investigation steps, attach ToolTrace findings, and gate any production mitigation behind ask_human.")
                            }
                        }]
                    }),
                )
            }
            other => JsonRpcResponse::err(id, -32602, format!("unknown prompt: {other}")),
        }
    }
}

fn ser_err(e: serde_json::Error) -> McpError {
    McpError::Internal(format!("serialization error: {e}"))
}

fn req_str(args: &Value, key: &str) -> Result<String, McpError> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| McpError::BadRequest(format!("missing required string '{key}'")))
}

fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn req_parse<T: std::str::FromStr>(args: &Value, key: &str) -> Result<T, McpError>
where
    <T as std::str::FromStr>::Err: std::fmt::Display,
{
    let raw = req_str(args, key)?;
    raw.parse::<T>()
        .map_err(|e| McpError::BadRequest(format!("invalid '{key}': {e}")))
}

fn opt_parse<T: std::str::FromStr>(args: &Value, key: &str) -> Result<Option<T>, McpError>
where
    <T as std::str::FromStr>::Err: std::fmt::Display,
{
    match opt_str(args, key) {
        Some(raw) => raw
            .parse::<T>()
            .map(Some)
            .map_err(|e| McpError::BadRequest(format!("invalid '{key}': {e}"))),
        None => Ok(None),
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "whoami",
            "description": "Inspect the authenticated bot/human identity, owner, permission policies, and token scopes.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_channels",
            "description": "List accessible channels and DMs.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_agents",
            "description": "List configured bots in the workspace along with their owners and policies.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_principals",
            "description": "List all human users and bots in the workspace.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "open_dm",
            "description": "Open or retrieve a 1:1 direct message channel with a user or bot (accepts principal ID or @handle).",
            "inputSchema": {
                "type": "object",
                "required": ["target_principal"],
                "properties": {
                    "target_principal": { "type": "string" }
                }
            }
        },
        {
            "name": "create_channel",
            "description": "Create a new public or private channel (requires channels:manage scope).",
            "inputSchema": {
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string" },
                    "kind": { "type": "string", "enum": ["public", "private"] },
                    "topic": { "type": "string" },
                    "description": { "type": "string" }
                }
            }
        },
        {
            "name": "read_messages",
            "description": "Read recent top-level messages in a channel (accepts channel ID or #name).",
            "inputSchema": {
                "type": "object",
                "required": ["channel"],
                "properties": {
                    "channel": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 },
                    "before": { "type": "string" },
                    "thread_root_id": { "type": "string" }
                }
            }
        },
        {
            "name": "read_thread",
            "description": "Read a thread root message and its replies.",
            "inputSchema": {
                "type": "object",
                "required": ["thread_root_id"],
                "properties": {
                    "thread_root_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                }
            }
        },
        {
            "name": "search_messages",
            "description": "Full-text search across authorized channels using FTS5.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "channel_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                }
            }
        },
        {
            "name": "send_message",
            "description": "Post a Markdown message (optionally in a thread and/or with structured MessageBlocks).",
            "inputSchema": {
                "type": "object",
                "required": ["channel", "body"],
                "properties": {
                    "channel": { "type": "string" },
                    "body": { "type": "string" },
                    "thread_root_id": { "type": "string" },
                    "blocks": { "type": "array", "items": { "type": "object" } },
                    "idempotency_key": { "type": "string" }
                }
            }
        },
        {
            "name": "update_message",
            "description": "Edit an existing message authored by this principal.",
            "inputSchema": {
                "type": "object",
                "required": ["message_id"],
                "properties": {
                    "message_id": { "type": "string" },
                    "body": { "type": "string" },
                    "blocks": { "type": "array", "items": { "type": "object" } }
                }
            }
        },
        {
            "name": "delete_message",
            "description": "Soft-delete a message authored by this principal.",
            "inputSchema": {
                "type": "object",
                "required": ["message_id"],
                "properties": { "message_id": { "type": "string" } }
            }
        },
        {
            "name": "add_reaction",
            "description": "Add an emoji reaction to a message (e.g. 👀, ✅).",
            "inputSchema": {
                "type": "object",
                "required": ["message_id", "emoji"],
                "properties": {
                    "message_id": { "type": "string" },
                    "emoji": { "type": "string" }
                }
            }
        },
        {
            "name": "remove_reaction",
            "description": "Remove your emoji reaction from a message.",
            "inputSchema": {
                "type": "object",
                "required": ["message_id", "emoji"],
                "properties": {
                    "message_id": { "type": "string" },
                    "emoji": { "type": "string" }
                }
            }
        },
        {
            "name": "pin_message",
            "description": "Pin a message or runbook to its channel.",
            "inputSchema": {
                "type": "object",
                "required": ["message_id"],
                "properties": { "message_id": { "type": "string" } }
            }
        },
        {
            "name": "unpin_message",
            "description": "Unpin a message from its channel.",
            "inputSchema": {
                "type": "object",
                "required": ["message_id"],
                "properties": { "message_id": { "type": "string" } }
            }
        },
        {
            "name": "set_activity_status",
            "description": "Broadcast an ephemeral activity indicator (e.g. 'checking GCP logs'); omit or pass empty string to clear.",
            "inputSchema": {
                "type": "object",
                "required": ["channel"],
                "properties": {
                    "channel": { "type": "string" },
                    "thread_root_id": { "type": "string" },
                    "status": {
                        "type": "string",
                        "description": "Activity text (omit or pass empty string to clear)."
                    }
                }
            }
        },
        {
            "name": "ask_human",
            "description": "Post an interactive approval/question card in chat. Optionally lock resolution to target_principal (e.g. '@owner') and wait synchronously for the answer.",
            "inputSchema": {
                "type": "object",
                "required": ["channel", "question"],
                "properties": {
                    "channel": { "type": "string" },
                    "thread_root_id": { "type": "string" },
                    "question": { "type": "string" },
                    "style": { "type": "string", "enum": ["buttons", "single_select", "multi_select", "approve_deny"] },
                    "options": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["id", "label"],
                            "properties": {
                                "id": { "type": "string" },
                                "label": { "type": "string" },
                                "description": { "type": "string" },
                                "style": { "type": "string" }
                            }
                        }
                    },
                    "allow_comment": { "type": "boolean" },
                    "target_principal": { "type": "string" },
                    "wait": { "type": "boolean" },
                    "timeout_secs": { "type": "integer", "minimum": 1, "maximum": 300 }
                }
            }
        },
        {
            "name": "wait_for_events",
            "description": "Long-poll for actionable wake events (mentions, DMs, thread replies, resolved prompts).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "after_seq": { "type": "integer" },
                    "consumer_name": { "type": "string" },
                    "timeout_secs": { "type": "integer", "minimum": 1, "maximum": 120 }
                }
            }
        },
        {
            "name": "ack_events",
            "description": "Acknowledge processed event sequence numbers for this bot consumer.",
            "inputSchema": {
                "type": "object",
                "required": ["up_to_seq"],
                "properties": {
                    "up_to_seq": { "type": "integer" },
                    "consumer_name": { "type": "string" }
                }
            }
        }
    ])
}

fn resource_definitions() -> Value {
    json!([
        {
            "uri": "chat://workspace/info",
            "name": "Workspace Info",
            "mimeType": "application/json"
        },
        {
            "uri": "chat://channels",
            "name": "Authorized Channels",
            "mimeType": "application/json"
        }
    ])
}

fn prompt_definitions() -> Value {
    json!([
        {
            "name": "catch_up_channel",
            "description": "Summarize recent messages and pinned runbooks in a channel.",
            "arguments": [{ "name": "channel", "required": true }]
        },
        {
            "name": "respond_to_thread",
            "description": "Load thread context and reply following Alting thread etiquette.",
            "arguments": [{ "name": "thread_root_id", "required": true }]
        },
        {
            "name": "incident_triage",
            "description": "Triage an incident with structured checklists and owner approvals.",
            "arguments": [
                { "name": "channel", "required": true },
                { "name": "summary", "required": true }
            ]
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::WhoAmIInfo;
    use alting_protocol::{
        AckEventsResponse, AgentConfigView, ChannelView, InteractivePromptView,
        ListMessagesResponse, MessageView, PrincipalId, PrincipalKind, PrincipalView, PromptId,
        PromptStatus, SearchResponse, TokenScope, WaitEventsResponse,
    };

    struct DummyBackend;

    impl ChatBackend for DummyBackend {
        fn whoami(&self) -> crate::backend::BoxFuture<'_, WhoAmIInfo> {
            Box::pin(async {
                Ok(WhoAmIInfo {
                    principal: PrincipalView {
                        id: PrincipalId::new_agent(),
                        kind: PrincipalKind::Agent,
                        handle: "grok".to_string(),
                        display_name: "Grok".to_string(),
                        avatar_url: None,
                        bio: String::new(),
                        owner_human_id: Some(PrincipalId::new_human()),
                        created_at: 0,
                    },
                    scopes: vec![TokenScope::MessagesRead],
                    read_scope: None,
                    invoke_policy: None,
                    workspace_name: "alting".to_string(),
                })
            })
        }
        fn list_channels(&self) -> crate::backend::BoxFuture<'_, Vec<ChannelView>> {
            Box::pin(async { Ok(vec![]) })
        }
        fn list_agents(&self) -> crate::backend::BoxFuture<'_, Vec<AgentConfigView>> {
            Box::pin(async { Ok(vec![]) })
        }
        fn list_principals(&self) -> crate::backend::BoxFuture<'_, Vec<PrincipalView>> {
            Box::pin(async { Ok(vec![]) })
        }
        fn open_dm(&self, _: String) -> crate::backend::BoxFuture<'_, ChannelView> {
            Box::pin(async { Err(McpError::Forbidden("stub".into())) })
        }
        fn create_channel(&self, _: CreateChannelRequest) -> crate::backend::BoxFuture<'_, ChannelView> {
            Box::pin(async { Err(McpError::Forbidden("stub".into())) })
        }
        fn read_messages(&self, _: String, _: ListMessagesQuery) -> crate::backend::BoxFuture<'_, ListMessagesResponse> {
            Box::pin(async { Err(McpError::NotFound("stub".into())) })
        }
        fn read_thread(&self, _: MessageId, _: Option<u32>) -> crate::backend::BoxFuture<'_, (MessageView, Vec<MessageView>)> {
            Box::pin(async { Err(McpError::NotFound("stub".into())) })
        }
        fn search_messages(&self, _: SearchQuery) -> crate::backend::BoxFuture<'_, SearchResponse> {
            Box::pin(async { Ok(SearchResponse { hits: vec![] }) })
        }
        fn send_message(&self, _: String, _: SendMessageRequest) -> crate::backend::BoxFuture<'_, MessageView> {
            Box::pin(async { Err(McpError::Forbidden("stub".into())) })
        }
        fn update_message(&self, _: MessageId, _: UpdateMessageRequest) -> crate::backend::BoxFuture<'_, MessageView> {
            Box::pin(async { Err(McpError::Forbidden("stub".into())) })
        }
        fn delete_message(&self, _: MessageId) -> crate::backend::BoxFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn add_reaction(&self, _: MessageId, _: String) -> crate::backend::BoxFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn remove_reaction(&self, _: MessageId, _: String) -> crate::backend::BoxFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn pin_message(&self, _: MessageId) -> crate::backend::BoxFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn unpin_message(&self, _: MessageId) -> crate::backend::BoxFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn list_pins(&self, _: String) -> crate::backend::BoxFuture<'_, (ChannelId, Vec<MessageView>)> {
            Box::pin(async { Ok((ChannelId::new(), vec![])) })
        }
        fn set_activity_status(&self, _: String, _: Option<MessageId>, _: Option<String>) -> crate::backend::BoxFuture<'_, ()> {
            Box::pin(async { Ok(()) })
        }
        fn ask_human(&self, req: CreatePromptRequest, _: bool, _: u64) -> crate::backend::BoxFuture<'_, InteractivePromptView> {
            Box::pin(async move {
                Ok(InteractivePromptView {
                    id: PromptId::new(),
                    message_id: MessageId::new(),
                    channel_id: ChannelId::new(),
                    thread_root_id: req.thread_root_id,
                    creator_id: PrincipalId::new_agent(),
                    target_principal_id: None,
                    status: PromptStatus::Pending,
                    question: req.question,
                    style: req.style,
                    options: req.options,
                    allow_comment: req.allow_comment,
                    resolution: None,
                    created_at: 0,
                })
            })
        }
        fn wait_for_events(&self, _: WaitEventsQuery) -> crate::backend::BoxFuture<'_, WaitEventsResponse> {
            Box::pin(async { Ok(WaitEventsResponse { events: vec![], head_seq: 0, timed_out: true }) })
        }
        fn ack_events(&self, req: AckEventsRequest) -> crate::backend::BoxFuture<'_, AckEventsResponse> {
            Box::pin(async move { Ok(AckEventsResponse { last_acked_seq: req.up_to_seq }) })
        }
    }

    #[tokio::test]
    async fn mcp_initialize_and_tools_list() {
        let server = McpServer::new(DummyBackend);
        let init_resp = server
            .handle_request(JsonRpcRequest {
                jsonrpc: Some("2.0".to_string()),
                id: Some(json!(1)),
                method: "initialize".to_string(),
                params: None,
            })
            .await
            .unwrap();
        assert_eq!(init_resp.result.unwrap()["serverInfo"]["name"], "alting");

        let list_resp = server
            .handle_request(JsonRpcRequest {
                jsonrpc: Some("2.0".to_string()),
                id: Some(json!(2)),
                method: "tools/list".to_string(),
                params: None,
            })
            .await
            .unwrap();
        let tools = list_resp.result.unwrap()["tools"].as_array().unwrap().len();
        assert_eq!(tools, 20);

        let whoami_resp = server
            .handle_request(JsonRpcRequest {
                jsonrpc: Some("2.0".to_string()),
                id: Some(json!(3)),
                method: "tools/call".to_string(),
                params: Some(json!({ "name": "whoami", "arguments": {} })),
            })
            .await
            .unwrap();
        let content_text = whoami_resp.result.unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(content_text.contains("\"handle\": \"grok\""));
    }
}
