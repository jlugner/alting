mod bench;
mod bridge;
mod config;
mod invite_link;
mod mcp_stdio;
mod tui;
mod ui_cmd;
mod update_check;

use alting_core::AltingClient;
use alting_protocol::{
    AgentInvokePolicy, AgentReadScope, BootstrapOwnerRequest, ChannelKind, CreateAgentRequest,
    CreateChannelRequest, CreateInviteRequest, ListMessagesQuery, LoginRequest, MessageId,
    PromptId, RegisterRequest, ResolvePromptRequest, SearchQuery, SendMessageRequest, ServerFrame,
    UpdateAgentRequest,
};
use clap::{Parser, Subcommand, ValueEnum};
use config::{default_config_path, load_config, save_config, CliConfig};
use std::io::{BufRead, IsTerminal};
use std::path::PathBuf;

const PASSWORD_HELP: &str =
    "Password. Saved in shell history. Omit to prompt with no echo, or pass --password-stdin";
const PASSWORD_STDIN_HELP: &str =
    "Read one password line from stdin. Skips the confirmation prompt";

#[derive(Debug, clap::Args)]
struct PasswordArgs {
    #[arg(long, help = PASSWORD_HELP)]
    password: Option<String>,
    #[arg(long, conflicts_with = "password", help = PASSWORD_STDIN_HELP)]
    password_stdin: bool,
}

impl PasswordArgs {
    fn resolve(&self, confirm: bool) -> Result<String, Box<dyn std::error::Error>> {
        resolve_password(self.password.clone(), self.password_stdin, confirm)
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "alting",
    about = "Alting CLI for humans and agents",
    version = env!("CARGO_PKG_VERSION")
)]
struct Cli {
    #[arg(long, global = true, env = "ALTING_URL")]
    url: Option<String>,

    #[arg(long, global = true, env = "ALTING_TOKEN")]
    token: Option<String>,

    #[arg(long, env = "ALTING_CONFIG")]
    config: Option<PathBuf>,

    /// Shortcut to register & join a server via an invite link (`https://<server>/join/<code>`)
    #[arg(long, value_name = "INVITE_URL")]
    register: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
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
            password,
            display_name,
            email,
        } => {
            let password = password.resolve(true)?;
            let res = client
                .bootstrap_owner(&BootstrapOwnerRequest {
                    username: username.clone(),
                    password,
                    display_name,
                    email,
                })
                .await?;
            save_auth(&cfg_path, &mut cfg, &server_url, &res.principal.handle, &res.token)?;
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
            password,
            display_name,
            email,
        } => {
            let password = password.resolve(true)?;
            let res = client
                .register(&RegisterRequest {
                    invite_code: invite,
                    username,
                    password,
                    display_name,
                    email,
                })
                .await?;
            save_auth(&cfg_path, &mut cfg, &server_url, &res.principal.handle, &res.token)?;
            println!(
                "Registered @{} ({}) — token saved to {}",
                res.principal.handle,
                res.principal.id,
                cfg_path.display()
            );
        }
        Command::Login { username, password } => {
            let password = password.resolve(false)?;
            let res = client
                .login(&LoginRequest {
                    username,
                    password,
                    token_name: Some("alting-cli".to_string()),
                })
                .await?;
            save_auth(&cfg_path, &mut cfg, &server_url, &res.principal.handle, &res.token)?;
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

fn strip_deleted_exe_suffix(path: PathBuf) -> PathBuf {
    const SUFFIX: &str = " (deleted)";
    if let Some(text) = path.to_str() {
        if let Some(stripped) = text.strip_suffix(SUFFIX) {
            return PathBuf::from(stripped);
        }
        return path;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes = path.as_os_str().as_bytes();
        if let Some(stripped) = bytes.strip_suffix(SUFFIX.as_bytes()) {
            return PathBuf::from(std::ffi::OsStr::from_bytes(stripped));
        }
    }
    path
}

fn run_self_update_and_restart() -> Result<(), Box<dyn std::error::Error>> {
    // install(1) unlinks the running binary. Resolve the on-disk path first.
    // After that, /proc/self/exe ends in " (deleted)" and exec returns ENOENT.
    let exe = strip_deleted_exe_suffix(std::env::current_exe()?);
    run_self_update(None, false)?;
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

    let mut script_args = vec![
        "--dir".to_string(),
        exe_dir.to_string_lossy().to_string(),
    ];
    if let Some(tag) = version {
        script_args.push("--version".to_string());
        script_args.push(tag.to_string());
    }
    if from_source {
        script_args.push("--from-source".to_string());
    }

    let installer_url =
        "https://raw.githubusercontent.com/jlugner/alting/main/scripts/install.sh";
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

fn resolve_password(
    flag: Option<String>,
    from_stdin: bool,
    confirm: bool,
) -> Result<String, Box<dyn std::error::Error>> {
    if let Some(password) = flag {
        return non_empty_password(password);
    }
    if from_stdin {
        return read_password_line(&mut std::io::stdin().lock());
    }
    if !std::io::stdin().is_terminal() {
        return Err(
            "no password given. Run in a terminal to be prompted, or pass --password-stdin".into(),
        );
    }
    let password = non_empty_password(prompt_password_tty("Password: ")?)?;
    if confirm {
        let again = prompt_password_tty("Confirm password: ")?;
        if again != password {
            return Err("passwords do not match".into());
        }
    }
    Ok(password)
}

fn prompt_password_tty(prompt: &str) -> Result<String, Box<dyn std::error::Error>> {
    use std::io::Write;
    use std::os::fd::AsRawFd;

    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .map_err(|_| {
            std::io::Error::other(
                "no password given. Run in a terminal to be prompted, or pass --password-stdin",
            )
        })?;
    write!(tty, "{prompt}")?;
    tty.flush()?;

    let fd = tty.as_raw_fd();
    let mut orig: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut orig) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut hidden = orig;
    hidden.c_lflag &= !libc::ECHO;
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &hidden) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let _guard = EchoRestore { fd, orig };

    let mut line = String::new();
    std::io::BufReader::new(tty.try_clone()?).read_line(&mut line)?;
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    drop(_guard);
    writeln!(tty)?;
    Ok(line)
}

struct EchoRestore {
    fd: i32,
    orig: libc::termios,
}

impl Drop for EchoRestore {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.orig);
        }
    }
}

fn non_empty_password(password: String) -> Result<String, Box<dyn std::error::Error>> {
    if password.is_empty() {
        Err("password must not be empty".into())
    } else {
        Ok(password)
    }
}

fn read_password_line(reader: &mut impl BufRead) -> Result<String, Box<dyn std::error::Error>> {
    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    if n == 0 {
        return Err("no password on stdin".into());
    }
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    non_empty_password(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{CommandFactory, Parser};

    fn subcommand_long_help(name: &str) -> String {
        let mut cmd = Cli::command();
        let sub = cmd.find_subcommand_mut(name).unwrap();
        let mut buf = Vec::new();
        sub.write_long_help(&mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }

    #[test]
    fn url_and_token_parse_before_and_after_subcommand() {
        let before = Cli::try_parse_from([
            "alting",
            "--url",
            "http://127.0.0.1:9",
            "--token",
            "alt_tok_x",
            "me",
        ])
        .unwrap();
        assert_eq!(before.url.as_deref(), Some("http://127.0.0.1:9"));
        assert_eq!(before.token.as_deref(), Some("alt_tok_x"));
        assert!(matches!(before.command, Some(Command::Me)));

        let after = Cli::try_parse_from([
            "alting",
            "bootstrap",
            "--url",
            "http://127.0.0.1:9",
            "--token",
            "alt_tok_y",
            "--username",
            "dev",
        ])
        .unwrap();
        assert_eq!(after.url.as_deref(), Some("http://127.0.0.1:9"));
        assert_eq!(after.token.as_deref(), Some("alt_tok_y"));
        match after.command {
            Some(Command::Bootstrap {
                username, password, ..
            }) => {
                assert_eq!(username, "dev");
                assert!(password.password.is_none());
                assert!(!password.password_stdin);
            }
            other => panic!("expected bootstrap, got {other:?}"),
        }
    }

    #[test]
    fn password_flag_remains_optional_and_help_mentions_shell_history() {
        for name in ["bootstrap", "login", "register"] {
            let help = subcommand_long_help(name);
            assert!(
                help.contains("shell history"),
                "{name} help missing shell history note:\n{help}"
            );
            assert!(
                help.contains("--password-stdin"),
                "{name} help missing --password-stdin:\n{help}"
            );
        }

        let login = Cli::try_parse_from([
            "alting",
            "login",
            "--username",
            "dev",
            "--password",
            "secret",
        ])
        .unwrap();
        match login.command {
            Some(Command::Login { password, .. }) => {
                assert_eq!(password.password.as_deref(), Some("secret"));
            }
            other => panic!("expected login, got {other:?}"),
        }
    }

    #[test]
    fn password_and_stdin_conflict() {
        let err = Cli::try_parse_from([
            "alting",
            "login",
            "--username",
            "dev",
            "--password",
            "secret",
            "--password-stdin",
        ])
        .unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn ui_bootstrap_url_still_parses_with_global_url() {
        let cli = Cli::try_parse_from([
            "alting",
            "ui",
            "act",
            "bootstrap",
            "--url",
            "http://127.0.0.1:8080",
            "--username",
            "dev",
            "--password",
            "secret",
        ])
        .unwrap();
        assert!(matches!(cli.command, Some(Command::Ui(_))));
    }

    #[test]
    fn read_password_line_strips_newline_and_rejects_empty() {
        assert_eq!(read_password_line(&mut &b"secret\n"[..]).unwrap(), "secret");
        assert_eq!(
            read_password_line(&mut &b"secret\r\n"[..]).unwrap(),
            "secret"
        );
        assert!(read_password_line(&mut &b"\n"[..]).is_err());
        assert!(read_password_line(&mut &b""[..]).is_err());
    }

    #[test]
    fn flag_password_is_used_as_given() {
        assert_eq!(
            resolve_password(Some("secret".into()), false, true).unwrap(),
            "secret"
        );
        assert!(resolve_password(Some(String::new()), false, false).is_err());
    }

    #[test]
    fn relaunch_path_drops_linux_deleted_suffix() {
        let deleted = PathBuf::from("/home/dev/.local/bin/alting (deleted)");
        assert_eq!(
            strip_deleted_exe_suffix(deleted),
            PathBuf::from("/home/dev/.local/bin/alting")
        );
    }

    #[test]
    fn relaunch_path_keeps_a_live_exe_path() {
        let live = PathBuf::from("/home/dev/.local/bin/alting");
        assert_eq!(strip_deleted_exe_suffix(live.clone()), live);
    }

    #[test]
    fn relaunch_path_keeps_deleted_marker_inside_a_directory() {
        let path = PathBuf::from("/tmp/alting (deleted)/alting");
        assert_eq!(strip_deleted_exe_suffix(path.clone()), path);
    }

    #[cfg(unix)]
    #[test]
    fn relaunch_path_drops_deleted_suffix_on_non_utf8_bytes() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let mut bytes = b"/tmp/alting".to_vec();
        bytes.push(0xff);
        bytes.extend_from_slice(b" (deleted)");
        let path = PathBuf::from(std::ffi::OsString::from_vec(bytes));
        let got = strip_deleted_exe_suffix(path);
        assert_eq!(got.as_os_str().as_bytes(), b"/tmp/alting\xff");
    }

    #[test]
    fn version_flag_prints_cargo_pkg_version() {
        let err = Cli::try_parse_from(["alting", "--version"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::DisplayVersion);
        assert_eq!(
            err.to_string(),
            format!("alting {}\n", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn update_version_option_still_selects_a_release_tag() {
        let cli = Cli::try_parse_from(["alting", "update", "--version", "v0.1.6"]).unwrap();
        match cli.command {
            Some(Command::Update {
                version,
                from_source,
            }) => {
                assert_eq!(version.as_deref(), Some("v0.1.6"));
                assert!(!from_source);
            }
            other => panic!("expected update, got {other:?}"),
        }
    }
}
