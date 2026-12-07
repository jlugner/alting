use alting_core::AltingClient;
use alting_protocol::{
    AckEventsRequest, ListMessagesQuery, SendMessageRequest, ServerFrame, WakeTrigger,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[derive(Debug, Clone, Deserialize)]
pub struct BridgeConfig {
    pub workspace: BridgeWorkspaceConfig,
    pub runner: BridgeRunnerConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BridgeWorkspaceConfig {
    pub url: Option<String>,
    pub token: Option<String>,
    pub token_env: Option<String>,
    pub session_store: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum BridgeRunnerConfig {
    Exec {
        command: Vec<String>,
    },
    Webhook {
        url: String,
        auth_header: Option<String>,
    },
    OpenaiCompat {
        api_base: String,
        api_key_env: String,
        model: String,
        system_prompt: Option<String>,
    },
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SessionStore {
    last_seq: i64,
    sessions: HashMap<String, String>,
}

fn load_store(path: &Path) -> SessionStore {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_store(path: &Path, store: &SessionStore) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(store) {
        let _ = fs::write(path, json);
    }
}

pub async fn run_bridge(
    config_path: &Path,
    cli_url: Option<String>,
    cli_token: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let raw = fs::read_to_string(config_path)?;
    let cfg: BridgeConfig = toml::from_str(&raw)?;

    let url = cli_url
        .or(cfg.workspace.url.clone())
        .unwrap_or_else(|| "http://127.0.0.1:8080".to_string());
    let token = cli_token
        .or(cfg.workspace.token.clone())
        .or_else(|| {
            cfg.workspace
                .token_env
                .as_deref()
                .and_then(|k| std::env::var(k).ok())
        })
        .ok_or("missing bridge bot token")?;

    let client = AltingClient::new(&url, Some(token))?;
    let store_path = cfg.workspace.session_store.clone().unwrap_or_else(|| {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("alting")
            .join("bridge_sessions.json")
    });

    let mut store = load_store(&store_path);
    let http = reqwest::Client::new();
    let mut backoff_secs = 1u64;

    loop {
        eprintln!("alting bridge connecting to {url} (last_seq={})", store.last_seq);
        match client.connect_ws(store.last_seq).await {
            Ok(mut ws) => {
                backoff_secs = 1;
                while let Ok(Some(frame)) = ws.next_frame().await {
                    match frame {
                        ServerFrame::Welcome {
                            principal_id,
                            head_seq,
                            ..
                        } => {
                            eprintln!("bridge online as {principal_id} (head_seq={head_seq})");
                        }
                        ServerFrame::CaughtUp { head_seq } => {
                            eprintln!("bridge caught up through seq={head_seq}");
                        }
                        ServerFrame::WakeTrigger { trigger } => {
                            let scope_key = match &trigger.thread_root_id {
                                Some(root) => format!("{}:{}", trigger.channel_id, root),
                                None => trigger.channel_id.to_string(),
                            };
                            let session_key = store
                                .sessions
                                .entry(scope_key)
                                .or_insert_with(|| format!("ses_{}", trigger.seq))
                                .clone();

                            let _ = ws
                                .set_activity(
                                    trigger.channel_id.clone(),
                                    trigger.thread_root_id.clone(),
                                    Some("thinking".to_string()),
                                )
                                .await;

                            if let Err(err) =
                                execute_runner(&client, &http, &cfg.runner, &trigger, &session_key)
                                    .await
                            {
                                eprintln!("runner error on seq={}: {err}", trigger.seq);
                            }

                            let _ = ws
                                .set_activity(
                                    trigger.channel_id.clone(),
                                    trigger.thread_root_id.clone(),
                                    None,
                                )
                                .await;

                            if trigger.seq > store.last_seq {
                                store.last_seq = trigger.seq;
                                save_store(&store_path, &store);
                                let _ = client
                                    .ack_events(&AckEventsRequest {
                                        up_to_seq: trigger.seq,
                                        consumer_name: Some("bridge".to_string()),
                                    })
                                    .await;
                            }
                        }
                        ServerFrame::Error { code, message } => {
                            eprintln!("bridge ws error ({code}): {message}");
                        }
                        _ => {}
                    }
                }
            }
            Err(err) => {
                eprintln!("bridge connect failed: {err}");
            }
        }

        tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
        backoff_secs = (backoff_secs * 2).min(30);
    }
}

async fn execute_runner(
    client: &AltingClient,
    http: &reqwest::Client,
    runner: &BridgeRunnerConfig,
    trigger: &WakeTrigger,
    session_key: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    match runner {
        BridgeRunnerConfig::Exec { command } => {
            let (bin, args) = command
                .split_first()
                .ok_or("exec runner command must not be empty")?;
            let payload = serde_json::to_string(trigger)?;

            let mut cmd = Command::new(bin);
            cmd.args(args)
                .stdin(Stdio::piped())
                .env("ALTING_CHANNEL_ID", trigger.channel_id.as_str())
                .env("ALTING_CALLER_HANDLE", &trigger.caller_handle)
                .env(
                    "ALTING_CALLER_TRUST_TIER",
                    format!("{:?}", trigger.caller_trust_tier).to_ascii_lowercase(),
                )
                .env("ALTING_SESSION_KEY", session_key);

            if let Some(root) = &trigger.thread_root_id {
                cmd.env("ALTING_THREAD_ROOT_ID", root.as_str());
            }

            let mut child = cmd.spawn()?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(payload.as_bytes()).await?;
            }
            let status = child.wait().await?;
            if !status.success() {
                return Err(format!("runner exited with {status}").into());
            }
            Ok(())
        }
        BridgeRunnerConfig::Webhook { url, auth_header } => {
            let mut req = http
                .post(url)
                .timeout(Duration::from_secs(15))
                .json(trigger);
            if let Some(auth) = auth_header {
                req = req.header("Authorization", auth);
            }
            let resp = req.send().await?;
            if !resp.status().is_success() {
                return Err(format!("webhook runner returned HTTP {}", resp.status()).into());
            }
            Ok(())
        }
        BridgeRunnerConfig::OpenaiCompat {
            api_base,
            api_key_env,
            model,
            system_prompt,
        } => {
            let api_key = std::env::var(api_key_env)
                .map_err(|_| format!("missing env var {api_key_env} for openai_compat runner"))?;

            let root_id = trigger
                .thread_root_id
                .clone()
                .or_else(|| trigger.message.as_ref().map(|m| m.id.clone()));

            let mut chat_messages = vec![json!({
                "role": "system",
                "content": system_prompt.as_deref().unwrap_or("You are a helpful bot participating in an Alting chat thread. Be concise and accurate.")
            })];

            if let Some(ref root) = root_id {
                if let Ok(thread) = client.get_thread(root, Some(20)).await {
                    chat_messages.push(json!({
                        "role": "user",
                        "content": format!("@{}: {}", thread.root_message.author.handle, thread.root_message.body)
                    }));
                    for reply in thread.replies {
                        chat_messages.push(json!({
                            "role": "user",
                            "content": format!("@{}: {}", reply.author.handle, reply.body)
                        }));
                    }
                }
            } else {
                let recent = client
                    .list_messages(
                        trigger.channel_id.as_str(),
                        &ListMessagesQuery {
                            limit: Some(15),
                            before: None,
                            thread_root_id: None,
                        },
                    )
                    .await?;
                for msg in recent.messages {
                    chat_messages.push(json!({
                        "role": "user",
                        "content": format!("@{}: {}", msg.author.handle, msg.body)
                    }));
                }
            }

            let endpoint = format!("{}/chat/completions", api_base.trim_end_matches('/'));
            let resp = http
                .post(&endpoint)
                .bearer_auth(api_key)
                .json(&json!({
                    "model": model,
                    "messages": chat_messages,
                }))
                .send()
                .await?;

            let status = resp.status();
            let body: serde_json::Value = resp.json().await?;
            if !status.is_success() {
                return Err(format!("LLM API error {status}: {body}").into());
            }

            let reply_text = body["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("(empty response)")
                .to_string();

            client
                .send_message(
                    trigger.channel_id.as_str(),
                    &SendMessageRequest {
                        body: reply_text,
                        thread_root_id: root_id,
                        client_nonce: Some(format!("bridge_seq_{}", trigger.seq)),
                        blocks: Vec::new(),
                    },
                )
                .await?;
            Ok(())
        }
    }
}
