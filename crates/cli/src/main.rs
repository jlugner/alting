mod bench;
mod bridge;
mod config;
mod invite_link;
mod mcp_stdio;
mod password;
mod tui;
mod ui_cmd;

use alting_core::AltingClient;
use alting_protocol::{
    AgentInvokePolicy, AgentReadScope, BootstrapOwnerRequest, ChannelKind, CreateAgentRequest,
    CreateChannelRequest, CreateInviteRequest, ListMessagesQuery, LoginRequest, MessageId,
    PromptId, RegisterRequest, ResolvePromptRequest, SearchQuery, SendMessageRequest, ServerFrame,
    UpdateAgentRequest,
};
use clap::{Args, Parser, Subcommand, ValueEnum};
use config::{default_config_path, load_config, save_config, CliConfig};
use password::{password_source, resolve_password};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(name = "alting", about = "Alting CLI for humans and agents")]
struct Cli {
    #[arg(long, env = "ALTING_URL", global = true)]
    url: Option<String>,

    #[arg(long, env = "ALTING_TOKEN", global = true)]
    token: Option<String>,

    #[arg(long, env = "ALTING_CONFIG")]
    config: Option<PathBuf>,

    /// Shortcut to register & join a server via an invite link (`https://<server>/join/<code>`)
    #[arg(long, value_name = "INVITE_URL")]
    register: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Args)]
struct PasswordArgs {
    /// Password. Omit this flag to type it with no echo.
    /// Passing --password stores the secret in shell history.
    #[arg(long, conflicts_with = "password_stdin")]
    password: Option<String>,

    /// Read one password line from stdin. For scripts.
    #[arg(long, conflicts_with = "password")]
    password_stdin: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Bootstrap the first workspace owner account and #general
    Bootstrap {
        #[arg(long)]
        username: String,
        #[command(flatten)]
        password: PasswordArgs,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long)]
        email: Option<String>,
    },
    /// Manage workspace invite codes
    Invite {
        #[command(subcommand)]
        action: InviteCommand,
    },
    /// Register a human account using a server invite code
    Register {
        #[arg(long)]
        invite: String,
        #[arg(long)]
        username: String,
        #[command(flatten)]
        password: PasswordArgs,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long)]
        email: Option<String>,
    },
    /// Log in with username and password
    Login {
        #[arg(long)]
        username: String,
        #[command(flatten)]
        password: PasswordArgs,
    },
    /// Show the currently authenticated principal
    Me,
    /// Manage bot/agent principals
    Agent {
        #[command(subcommand)]
        action: AgentCommand,
    },
    /// Manage channels
    Channel {
        #[command(subcommand)]
        action: ChannelCommand,
    },
    /// Send a message to a channel (or thread)
    Send {
        channel: String,
        #[arg(long)]
        thread: Option<MessageId>,
        #[arg(required = true)]
        body: Vec<String>,
    },
    /// Fetch recent messages from a channel or thread
    History {
        channel: String,
        #[arg(long, default_value_t = 30)]
        limit: u32,
        #[arg(long)]
        thread: Option<MessageId>,
    },
    /// Stream real-time events over WebSocket
    Tail {
        #[arg(long, default_value_t = 0)]
        since_seq: i64,
    },
    /// Search messages using SQLite FTS5
    Search {
        query: String,
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Resolve an interactive approval prompt
    Prompt {
        #[command(subcommand)]
        action: PromptCommand,
    },
    /// Run the local stdio MCP server
    Mcp,
    /// Run the always-on outbound WebSocket wakeup bridge daemon
    Bridge {
        #[arg(long)]
        config_file: PathBuf,
    },
    /// Launch, inspect, and automate the AltingMac desktop app
    Ui(ui_cmd::UiArgs),
    /// Seed realistic channels/messages and run throughput benchmarks
    Bench(bench::BenchArgs),
    /// Launch the minimalist interactive terminal UI (TUI)
    Tui(tui::TuiArgs),
    /// Join a server using a shareable invite link (`https://<server>/join/<code>`)
    Join {
        /// Invite link (`https://<server>/join/<code>`) or raw invite code
        invite: String,
    },
    /// Update the `alting` CLI + TUI binary to the latest GitHub release
    Update {
        /// Specific release tag to install (e.g. v0.1.6); defaults to latest
        #[arg(long)]
        version: Option<String>,
        /// Build from source with Cargo instead of downloading a release binary
        #[arg(long)]
        from_source: bool,
    },
}

#[derive(Debug, Subcommand)]
enum InviteCommand {
    Create {
        #[arg(long)]
        max_uses: Option<i64>,
        #[arg(long)]
        expires_in_hours: Option<i64>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliReadScope {
    AllPublic,
    InvitedOnly,
}

impl From<CliReadScope> for AgentReadScope {
    fn from(value: CliReadScope) -> Self {
        match value {
            CliReadScope::AllPublic => Self::AllPublic,
            CliReadScope::InvitedOnly => Self::InvitedOnly,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliInvokePolicy {
    OwnerOnly,
    Trusted,
    Everyone,
}

impl From<CliInvokePolicy> for AgentInvokePolicy {
    fn from(value: CliInvokePolicy) -> Self {
        match value {
            CliInvokePolicy::OwnerOnly => Self::OwnerOnly,
            CliInvokePolicy::Trusted => Self::Trusted,
            CliInvokePolicy::Everyone => Self::Everyone,
        }
    }
}

#[derive(Debug, Subcommand)]
enum AgentCommand {
    Create {
        #[arg(long)]
        handle: String,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, value_enum, default_value_t = CliReadScope::AllPublic)]
        read_scope: CliReadScope,
        #[arg(long, value_enum, default_value_t = CliInvokePolicy::Everyone)]
        invoke_policy: CliInvokePolicy,
    },
    List,
    Update {
        #[arg(long)]
        handle: String,
        #[arg(long, value_enum)]
        read_scope: Option<CliReadScope>,
        #[arg(long, value_enum)]
        invoke_policy: Option<CliInvokePolicy>,
        #[arg(long)]
        webhook_url: Option<String>,
        #[arg(long)]
        webhook_secret: Option<String>,
        #[arg(long)]
        active: Option<bool>,
    },
}

#[derive(Debug, Subcommand)]
enum PromptCommand {
    Resolve {
        prompt_id: PromptId,
        #[arg(long = "option")]
        options: Vec<String>,
        #[arg(long)]
        comment: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum ChannelCommand {
    List,
    Create {
        name: String,
        #[arg(long)]
        private: bool,
        #[arg(long)]
        topic: Option<String>,
        #[arg(long)]
        description: Option<String>,
    },
    Join {
        channel: String,
    },
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let cfg_path = cli.config.unwrap_or_else(default_config_path);
    let mut cfg = load_config(&cfg_path)?;

    let server_url = cli
        .url
        .clone()
        .or_else(|| cfg.url.clone())
        .unwrap_or_else(|| "http://127.0.0.1:8080".to_string());
    let token = cli.token.clone().or_else(|| cfg.token.clone());
    let has_token = token.is_some();

    let command = if let Some(invite_url) = cli.register {
        Command::Join { invite: invite_url }
    } else {
        cli.command
            .unwrap_or_else(|| Command::Tui(tui::TuiArgs::default()))
    };

    let client = AltingClient::new(&server_url, token)?;

    match command {
        Command::Bootstrap {
            username,
            password: password_args,
            display_name,
            email,
        } => {
            let password = resolve_password(
                password_source(password_args.password, password_args.password_stdin),
                true,
            )?;
            let res = client
                .bootstrap_owner(&BootstrapOwnerRequest {
                    username: username.clone(),
                    password,
                    display_name,
                    email,
                })
                .await?;
            save_auth(
                &cfg_path,
                &mut cfg,
                &server_url,
                &res.principal.handle,
                &res.token,
            )?;
            println!(
                "Bootstrapped owner @{} ({}) — token saved to {}",
                res.principal.handle,
                res.principal.id,
                cfg_path.display()
            );
        }
        Command::Invite { action } => match action {
            InviteCommand::Create {
                max_uses,
                expires_in_hours,
            } => {
                let res = client
                    .create_invite(&CreateInviteRequest {
                        max_uses,
                        expires_in_hours,
                    })
                    .await?;
                let link = invite_link::format_invite_link(&server_url, &res.invite.code);
                println!("Invite code: {}", res.invite.code);
                println!("Invite link: {}", link);
                println!("Join in TUI: alting join {}", link);
            }
        },
        Command::Register {
            invite,
            username,
            password: password_args,
            display_name,
            email,
        } => {
            let password = resolve_password(
                password_source(password_args.password, password_args.password_stdin),
                true,
            )?;
            let res = client
                .register(&RegisterRequest {
                    invite_code: invite,
                    username,
                    password,
                    display_name,
                    email,
                })
                .await?;
            save_auth(
                &cfg_path,
                &mut cfg,
                &server_url,
                &res.principal.handle,
                &res.token,
            )?;
            println!(
                "Registered @{} ({}) — token saved to {}",
                res.principal.handle,
                res.principal.id,
                cfg_path.display()
            );
        }
        Command::Login {
            username,
            password: password_args,
        } => {
            let password = resolve_password(
                password_source(password_args.password, password_args.password_stdin),
                false,
            )?;
            let res = client
                .login(&LoginRequest {
                    username,
                    password,
                    token_name: Some("alting-cli".to_string()),
                })
                .await?;
            save_auth(
                &cfg_path,
                &mut cfg,
                &server_url,
                &res.principal.handle,
                &res.token,
            )?;
            println!(
                "Logged in as @{} ({}) — token saved to {}",
                res.principal.handle,
                res.principal.id,
                cfg_path.display()
            );
        }
        Command::Me => {
            let me = client.me().await?;
            println!(
                "@{} ({}, {:?}) scopes={}",
                me.principal.handle,
                me.principal.id,
                me.principal.kind,
                me.scopes
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            );
        }
        Command::Agent { action } => match action {
            AgentCommand::Create {
                handle,
                display_name,
                description,
                read_scope,
                invoke_policy,
            } => {
                let res = client
                    .create_agent(&CreateAgentRequest {
                        handle,
                        display_name,
                        description,
                        read_scope: read_scope.into(),
                        invoke_policy: invoke_policy.into(),
                        trusted_callers: None,
                        scopes: None,
                    })
                    .await?;
                println!(
                    "Created bot @{} ({})\nRead scope: {:?} | Invoke policy: {:?}\nToken: {}",
                    res.agent.principal.handle,
                    res.agent.principal.id,
                    res.agent.read_scope,
                    res.agent.invoke_policy,
                    res.token
                );
            }
            AgentCommand::List => {
                let res = client.list_agents().await?;
                for a in res.agents {
                    println!(
                        "@{} ({}) owner={} read={:?} invoke={:?} active={}",
                        a.principal.handle,
                        a.principal.id,
                        a.owner_human_id,
                        a.read_scope,
                        a.invoke_policy,
                        a.is_active
                    );
                }
            }
            AgentCommand::Update {
                handle,
                read_scope,
                invoke_policy,
                webhook_url,
                webhook_secret,
                active,
            } => {
                let updated = client
                    .update_agent(
                        &handle,
                        &UpdateAgentRequest {
                            read_scope: read_scope.map(Into::into),
                            invoke_policy: invoke_policy.map(Into::into),
                            webhook_url: webhook_url.map(Some),
                            webhook_secret: webhook_secret.map(Some),
                            is_active: active,
                            ..Default::default()
                        },
                    )
                    .await?;
                println!(
                    "Updated bot @{} read={:?} invoke={:?} active={}",
                    updated.principal.handle,
                    updated.read_scope,
                    updated.invoke_policy,
                    updated.is_active
                );
            }
        },
        Command::Channel { action } => match action {
            ChannelCommand::List => {
                let res = client.list_channels().await?;
                for ch in res.channels {
                    let label = ch.name.unwrap_or_else(|| ch.id.to_string());
                    let joined = if ch.is_member { "joined" } else { "browse" };
                    println!("#{label} ({}, {:?}, {joined}) — {}", ch.id, ch.kind, ch.topic);
                }
            }
            ChannelCommand::Create {
                name,
                private,
                topic,
                description,
            } => {
                let kind = if private {
                    ChannelKind::Private
                } else {
                    ChannelKind::Public
                };
                let ch = client
                    .create_channel(&CreateChannelRequest {
                        name,
                        kind,
                        topic,
                        description,
                    })
                    .await?;
                println!(
                    "Created #{} ({}, {:?})",
                    ch.name.unwrap_or_default(),
                    ch.id,
                    ch.kind
                );
            }
            ChannelCommand::Join { channel } => {
                let ch = client.join_channel(&channel).await?;
                println!("Joined #{} ({})", ch.name.unwrap_or_default(), ch.id);
            }
        },
        Command::Send {
            channel,
            thread,
            body,
        } => {
            let text = body.join(" ");
            let msg = client
                .send_message(
                    &channel,
                    &SendMessageRequest {
                        body: text,
                        thread_root_id: thread,
                        client_nonce: None,
                        blocks: Vec::new(),
                    },
                )
                .await?;
            println!("[{}] @{}: {}", msg.id, msg.author.handle, msg.body);
        }
        Command::History {
            channel,
            limit,
            thread,
        } => {
            let res = client
                .list_messages(
                    &channel,
                    &ListMessagesQuery {
                        limit: Some(limit),
                        before: None,
                        thread_root_id: thread,
                    },
                )
                .await?;
            for msg in res.messages {
                let replies = if msg.reply_count > 0 {
                    format!(" ({} replies)", msg.reply_count)
                } else {
                    String::new()
                };
                println!("[{}] @{}: {}{}", msg.id, msg.author.handle, msg.body, replies);
            }
        }
        Command::Tail { since_seq } => {
            let mut ws = client.connect_ws(since_seq).await?;
            while let Some(frame) = ws.next_frame().await? {
                match frame {
                    ServerFrame::Welcome {
                        principal_id,
                        head_seq,
                    } => {
                        eprintln!("connected as {principal_id} (head_seq={head_seq})");
                    }
                    ServerFrame::CaughtUp { head_seq } => {
                        eprintln!("caught up through seq={head_seq}");
                    }
                    ServerFrame::Event { event } => {
                        println!(
                            "[seq={}] {} ({})",
                            event.seq,
                            event.event_type,
                            serde_json::to_string(&event.payload)?
                        );
                    }
                    ServerFrame::Activity {
                        principal_id,
                        channel_id,
                        status,
                        ..
                    } => {
                        eprintln!("[activity] {principal_id} in {channel_id}: {:?}", status);
                    }
                    ServerFrame::ResyncRequired { head_seq } => {
                        eprintln!("resync required (head_seq={head_seq})");
                    }
                    ServerFrame::Error { code, message } => {
                        eprintln!("ws error ({code}): {message}");
                    }
                    ServerFrame::WakeTrigger { trigger } => {
                        println!(
                            "[wake seq={}] reason={:?} caller=@{} tier={:?} ch={}",
                            trigger.seq,
                            trigger.reason,
                            trigger.caller_handle,
                            trigger.caller_trust_tier,
                            trigger.channel_id
                        );
                    }
                    ServerFrame::Pong => {}
                }
            }
        }
        Command::Search { query, limit } => {
            let res = client
                .search_messages(&SearchQuery {
                    q: query,
                    channel_id: None,
                    limit: Some(limit),
                })
                .await?;
            for hit in res.hits {
                let ch = hit.channel_name.unwrap_or_else(|| hit.message.channel_id.to_string());
                println!(
                    "[#{} {}] @{}: {}",
                    ch, hit.message.id, hit.message.author.handle, hit.message.body
                );
            }
        }
        Command::Prompt { action } => match action {
            PromptCommand::Resolve {
                prompt_id,
                options,
                comment,
            } => {
                let res = client
                    .resolve_prompt(
                        &prompt_id,
                        &ResolvePromptRequest {
                            selected_options: options,
                            comment,
                        },
                    )
                    .await?;
                println!("Resolved prompt {} -> {:?}", res.id, res.status);
            }
        },
        Command::Mcp => {
            mcp_stdio::run_mcp_stdio(client).await?;
        }
        Command::Bridge { config_file } => {
            bridge::run_bridge(&config_file, cli.url, cli.token).await?;
        }
        Command::Ui(args) => {
            ui_cmd::run_ui_command(args).await?;
        }
        Command::Bench(args) => {
            bench::run_bench_command(client, args).await?;
        }
        Command::Tui(args) => {
            if tui::run_tui(client, server_url, has_token, cfg_path, cfg, args).await?
                == tui::TuiExit::UpdateAndRestart
            {
                run_self_update_and_restart()?;
            }
        }
        Command::Join { invite } => {
            let mut tui_args = tui::TuiArgs::default();
            let resolved_url = invite_link::parse_invite_link(&invite)
                .map(|p| p.server_url)
                .unwrap_or_else(|| server_url.clone());
            tui_args.invite = Some(invite);
            let join_client = AltingClient::new(&resolved_url, None)?;
            if tui::run_tui(join_client, resolved_url, false, cfg_path, cfg, tui_args).await?
                == tui::TuiExit::UpdateAndRestart
            {
                run_self_update_and_restart()?;
            }
        }
        Command::Update {
            version,
            from_source,
        } => {
            run_self_update(version.as_deref(), from_source)?;
        }
    }

    Ok(())
}

fn run_self_update_and_restart() -> Result<(), Box<dyn std::error::Error>> {
    run_self_update(None, false)?;
    let exe = std::env::current_exe()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new(&exe).args(&args).exec();
        Err(Box::new(err))
    }
    #[cfg(not(unix))]
    {
        let status = std::process::Command::new(&exe).args(&args).status()?;
        if !status.success() {
            return Err(format!("relaunch exited with {status}").into());
        }
        Ok(())
    }
}

fn run_self_update(
    version: Option<&str>,
    from_source: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/bin")))
        .ok_or("could not determine install directory")?;

    let mut script_args = vec!["--dir".to_string(), exe_dir.to_string_lossy().to_string()];
    if let Some(tag) = version {
        script_args.push("--version".to_string());
        script_args.push(tag.to_string());
    }
    if from_source {
        script_args.push("--from-source".to_string());
    }

    let installer_url = "https://raw.githubusercontent.com/jlugner/alting/main/scripts/install.sh";
    let status = std::process::Command::new("bash")
        .arg("-c")
        .arg("curl -fsSL \"$1\" | bash -s -- \"${@:2}\"")
        .arg("alting-update")
        .arg(installer_url)
        .args(&script_args)
        .status()?;
    if !status.success() {
        return Err(format!("update failed with status {status}").into());
    }
    Ok(())
}

fn save_auth(
    cfg_path: &PathBuf,
    cfg: &mut CliConfig,
    url: &str,
    username: &str,
    token: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    cfg.url = Some(url.to_string());
    cfg.username = Some(username.to_string());
    cfg.token = Some(token.to_string());
    save_config(cfg_path, cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    fn bootstrap_password(cli: Cli) -> PasswordArgs {
        match cli.command {
            Some(Command::Bootstrap { password, .. }) => password,
            other => panic!("expected bootstrap, got {other:?}"),
        }
    }

    #[test]
    fn url_parses_after_the_subcommand() {
        let cli = Cli::try_parse_from([
            "alting",
            "bootstrap",
            "--url",
            "http://127.0.0.1:9",
            "--username",
            "ada",
        ])
        .unwrap();
        assert_eq!(cli.url.as_deref(), Some("http://127.0.0.1:9"));
        let password = bootstrap_password(cli);
        assert_eq!(password.password, None);
        assert!(!password.password_stdin);
    }

    #[test]
    fn url_still_parses_before_the_subcommand() {
        let cli = Cli::try_parse_from([
            "alting",
            "--url",
            "http://127.0.0.1:9",
            "bootstrap",
            "--username",
            "ada",
        ])
        .unwrap();
        assert_eq!(cli.url.as_deref(), Some("http://127.0.0.1:9"));
    }

    #[test]
    fn token_parses_after_the_subcommand() {
        let cli = Cli::try_parse_from([
            "alting",
            "login",
            "--token",
            "tok_test",
            "--username",
            "ada",
        ])
        .unwrap();
        assert_eq!(cli.token.as_deref(), Some("tok_test"));
    }

    #[test]
    fn password_comes_from_the_flag_or_stdin_but_not_both() {
        let stdin = Cli::try_parse_from([
            "alting",
            "bootstrap",
            "--username",
            "ada",
            "--password-stdin",
        ])
        .unwrap();
        assert!(bootstrap_password(stdin).password_stdin);

        let flag = Cli::try_parse_from([
            "alting",
            "bootstrap",
            "--username",
            "ada",
            "--password",
            "secret",
        ])
        .unwrap();
        assert_eq!(bootstrap_password(flag).password.as_deref(), Some("secret"));

        let both = Cli::try_parse_from([
            "alting",
            "bootstrap",
            "--username",
            "ada",
            "--password",
            "secret",
            "--password-stdin",
        ]);
        assert_eq!(both.unwrap_err().kind(), ErrorKind::ArgumentConflict);
    }

    #[test]
    fn bootstrap_help_warns_about_shell_history() {
        let err = Cli::try_parse_from(["alting", "bootstrap", "--help"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        assert!(err.to_string().contains("shell history"));
    }
}
