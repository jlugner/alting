mod ios_sim;

use crate::password::{password_input, resolve_password};
use clap::{Args, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Args)]
pub struct UiArgs {
    /// Automation HTTP port exposed by AltingMac
    #[arg(
        long,
        global = true,
        env = "ALTING_AUTOMATION_PORT",
        default_value_t = 18088
    )]
    pub port: u16,

    #[command(subcommand)]
    pub command: UiCommand,
}

#[derive(Debug, Subcommand)]
pub enum UiCommand {
    /// Launch AltingMac (or AltingIOS with --ios) with the automation server enabled and wait until healthy
    Launch {
        /// Path to the AltingMac binary (or the AltingIOS .app bundle with --ios)
        #[arg(long)]
        app_bin: Option<PathBuf>,
        /// Optional data directory passed as --data-dir
        #[arg(long)]
        data_dir: Option<PathBuf>,
        /// Launch without --background (macOS only)
        #[arg(long)]
        foreground: bool,
        /// Launch the iOS app in a headless iOS Simulator instead of AltingMac
        #[arg(long)]
        ios: bool,
        /// Simulator name or UDID (default: the booted simulator, else the newest available iPhone)
        #[arg(long, requires = "ios")]
        simulator: Option<String>,
    },
    /// Query GET /ui/health
    Health,
    /// Query GET /ui/state
    State,
    /// List on-screen accessibility elements via GET /ui/elements (iOS)
    Elements {
        /// Only buttons, links, text inputs and other controls
        #[arg(long)]
        interactive: bool,
    },
    /// Capture a window screenshot via GET /ui/screenshot
    Screenshot {
        /// Destination image path
        #[arg(long)]
        out: PathBuf,
        /// Optional appearance override (dark or light)
        #[arg(long, value_enum)]
        appearance: Option<ScreenshotAppearance>,
        /// Target window width in points
        #[arg(long, default_value_t = 1320)]
        width: u32,
        /// Target window height in points
        #[arg(long, default_value_t = 840)]
        height: u32,
    },
    /// Trigger performance measurement via POST /ui/perf
    Perf,
    /// Dispatch a UI automation action via POST /ui/act
    Act {
        #[command(subcommand)]
        action: UiActCommand,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenshotAppearance {
    Dark,
    Light,
}

impl ScreenshotAppearance {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum SheetTarget {
    Onboarding,
    #[value(alias = "connect-bot")]
    ConnectBot,
    #[value(alias = "quick-switcher")]
    QuickSwitcher,
    /// iOS only
    Profile,
    /// iOS only
    #[value(alias = "create-channel")]
    CreateChannel,
    /// iOS only
    #[value(alias = "new-dm")]
    NewDm,
    /// iOS only
    #[value(alias = "channel-invite")]
    ChannelInvite,
    /// iOS only
    Workspaces,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceMode {
    Dark,
    Light,
    System,
}

#[derive(Debug, Subcommand)]
pub enum UiActCommand {
    /// Bootstrap a new server owner account in the app
    Bootstrap {
        #[arg(long)]
        url: String,
        #[arg(long)]
        username: String,
        /// Password (this value lands in shell history; omit it to be prompted)
        #[arg(long, conflicts_with = "password_stdin")]
        password: Option<String>,
        /// Read the password from the first line of stdin
        #[arg(long)]
        password_stdin: bool,
        #[arg(long)]
        display_name: Option<String>,
    },
    /// Log in to an existing server in the app
    Login {
        #[arg(long)]
        url: String,
        #[arg(long)]
        username: String,
        /// Password (this value lands in shell history; omit it to be prompted)
        #[arg(long, conflicts_with = "password_stdin")]
        password: Option<String>,
        /// Read the password from the first line of stdin
        #[arg(long)]
        password_stdin: bool,
    },
    /// Select a workspace by id
    SelectWorkspace { id: String },
    /// Select a channel by name or id
    SelectChannel { channel: String },
    /// Open the thread inspector for a message
    OpenThread { message_id: String },
    /// Open the pinned messages inspector
    OpenPins,
    /// Close the right-hand inspector drawer
    CloseInspector,
    /// Present or dismiss a modal sheet
    OpenSheet {
        #[arg(value_enum)]
        sheet: SheetTarget,
    },
    /// Open/run quick switcher search
    QuickSearch { query: String },
    /// Send a message in the active channel (or thread)
    Send {
        #[arg(long)]
        body: String,
        #[arg(long)]
        thread: Option<String>,
    },
    /// Toggle/add a reaction on a message
    React {
        #[arg(long)]
        message: String,
        #[arg(long)]
        emoji: String,
    },
    /// Pin a message
    Pin { message_id: String },
    /// Resolve an interactive prompt card
    ResolvePrompt {
        #[arg(long)]
        prompt_id: String,
        #[arg(long = "option")]
        options: Vec<String>,
        #[arg(long)]
        comment: Option<String>,
    },
    /// Set window appearance
    Appearance {
        #[arg(value_enum)]
        mode: AppearanceMode,
    },
    /// Resize the main app window (macOS only)
    Resize { width: u32, height: u32 },
    /// Go back one step (iOS): dismiss the sheet, cancel a delete prompt or edit, close the inspector, or return to the sidebar
    Back,
    /// Activate an on-screen control by accessibility label or identifier (iOS)
    Tap {
        /// Accessibility label (exact match first, then substring)
        label: Option<String>,
        #[arg(long)]
        identifier: Option<String>,
        /// Which match to activate when several share a label
        #[arg(long, default_value_t = 0)]
        index: u32,
    },
    /// Override Dynamic Type (system, xSmall … xxxLarge, accessibility1 … accessibility5) (iOS)
    DynamicType { size: String },
    /// Quit AltingMac cleanly
    Quit,
    /// Send a raw JSON action payload directly to POST /ui/act
    Raw { json: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum UiActionPayload {
    Bootstrap {
        url: String,
        username: String,
        password: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        display_name: Option<String>,
    },
    Login {
        url: String,
        username: String,
        password: String,
    },
    SelectWorkspace {
        id: String,
    },
    SelectChannel {
        channel: String,
    },
    OpenThread {
        message_id: String,
    },
    OpenPins,
    CloseInspector,
    OpenSheet {
        sheet: SheetTarget,
    },
    QuickSearch {
        query: String,
    },
    Send {
        body: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        thread_root_id: Option<String>,
    },
    React {
        message_id: String,
        emoji: String,
    },
    Pin {
        message_id: String,
    },
    ResolvePrompt {
        prompt_id: String,
        options: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        comment: Option<String>,
    },
    Appearance {
        appearance: AppearanceMode,
    },
    Resize {
        width: u32,
        height: u32,
    },
    Back,
    Tap {
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        identifier: Option<String>,
        index: u32,
    },
    DynamicType {
        size: String,
    },
    Quit,
}

/// Converts a `UiActCommand` into the JSON body sent to `POST /ui/act`.
pub fn build_action_json(cmd: &UiActCommand) -> Result<Value, Box<dyn std::error::Error>> {
    if let UiActCommand::Raw { json } = cmd {
        let parsed: Value = serde_json::from_str(json)
            .map_err(|e| format!("invalid JSON for `alting ui act raw`: {e}"))?;
        if !parsed.is_object() {
            return Err("raw action JSON must be a JSON object".into());
        }
        return Ok(parsed);
    }

    let payload = match cmd {
        UiActCommand::Bootstrap {
            url,
            username,
            password,
            display_name,
            ..
        } => UiActionPayload::Bootstrap {
            url: url.clone(),
            username: username.clone(),
            password: password.clone().ok_or("missing password")?,
            display_name: display_name.clone(),
        },
        UiActCommand::Login {
            url,
            username,
            password,
            ..
        } => UiActionPayload::Login {
            url: url.clone(),
            username: username.clone(),
            password: password.clone().ok_or("missing password")?,
        },
        UiActCommand::SelectWorkspace { id } => {
            UiActionPayload::SelectWorkspace { id: id.clone() }
        }
        UiActCommand::SelectChannel { channel } => UiActionPayload::SelectChannel {
            channel: channel.clone(),
        },
        UiActCommand::OpenThread { message_id } => UiActionPayload::OpenThread {
            message_id: message_id.clone(),
        },
        UiActCommand::OpenPins => UiActionPayload::OpenPins,
        UiActCommand::CloseInspector => UiActionPayload::CloseInspector,
        UiActCommand::OpenSheet { sheet } => UiActionPayload::OpenSheet { sheet: *sheet },
        UiActCommand::QuickSearch { query } => UiActionPayload::QuickSearch {
            query: query.clone(),
        },
        UiActCommand::Send { body, thread } => UiActionPayload::Send {
            body: body.clone(),
            thread_root_id: thread.clone(),
        },
        UiActCommand::React { message, emoji } => UiActionPayload::React {
            message_id: message.clone(),
            emoji: emoji.clone(),
        },
        UiActCommand::Pin { message_id } => UiActionPayload::Pin {
            message_id: message_id.clone(),
        },
        UiActCommand::ResolvePrompt {
            prompt_id,
            options,
            comment,
        } => UiActionPayload::ResolvePrompt {
            prompt_id: prompt_id.clone(),
            options: options.clone(),
            comment: comment.clone(),
        },
        UiActCommand::Appearance { mode } => UiActionPayload::Appearance { appearance: *mode },
        UiActCommand::Resize { width, height } => UiActionPayload::Resize {
            width: *width,
            height: *height,
        },
        UiActCommand::Back => UiActionPayload::Back,
        UiActCommand::Tap {
            label,
            identifier,
            index,
        } => {
            if label.is_none() && identifier.is_none() {
                return Err("`alting ui act tap` needs a label or --identifier".into());
            }
            UiActionPayload::Tap {
                label: label.clone(),
                identifier: identifier.clone(),
                index: *index,
            }
        }
        UiActCommand::DynamicType { size } => UiActionPayload::DynamicType { size: size.clone() },
        UiActCommand::Quit => UiActionPayload::Quit,
        UiActCommand::Raw { .. } => unreachable!(),
    };

    Ok(serde_json::to_value(payload)?)
}

fn default_app_bin() -> PathBuf {
    PathBuf::from("target/Alting.app/Contents/MacOS/AltingMac")
}

fn automation_base_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

fn resolve_output_path(out: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let abs = if out.is_absolute() {
        out.to_path_buf()
    } else {
        std::env::current_dir()?.join(out)
    };
    if let Some(parent) = abs.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(abs)
}

pub async fn run_ui_command(args: UiArgs) -> Result<(), Box<dyn std::error::Error>> {
    let port = args.port;
    let base_url = automation_base_url(port);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;

    match args.command {
        UiCommand::Launch {
            app_bin,
            data_dir,
            foreground,
            ios,
            simulator,
        } => {
            let log_path = PathBuf::from(format!("/tmp/alting-ui-{port}.log"));
            let mut child = if ios {
                let app = app_bin.unwrap_or_else(|| PathBuf::from(ios_sim::DEFAULT_APP));
                ios_sim::launch(&app, port, data_dir.as_deref(), simulator.as_deref(), &log_path)?;
                None
            } else {
                Some(spawn_mac_app(app_bin, port, data_dir, foreground, &log_path)?)
            };
            let timeout = if ios { 30 } else { 10 };
            wait_for_health(&base_url, &log_path, child.as_mut(), timeout).await?;
        }
        UiCommand::Health => {
            let resp = client.get(format!("{base_url}/ui/health")).send().await?;
            print_json_response(resp).await?;
        }
        UiCommand::State => {
            let resp = client.get(format!("{base_url}/ui/state")).send().await?;
            print_json_response(resp).await?;
        }
        UiCommand::Elements { interactive } => {
            let resp = client
                .get(format!("{base_url}/ui/elements"))
                .query(&[("interactive", if interactive { "1" } else { "0" })])
                .send()
                .await?;
            print_json_response(resp).await?;
        }
        UiCommand::Screenshot {
            out,
            appearance,
            width,
            height,
        } => {
            let resolved_out = resolve_output_path(&out)?;
            let mut params: Vec<(&str, String)> = vec![
                ("path", resolved_out.to_string_lossy().into_owned()),
                ("width", width.to_string()),
                ("height", height.to_string()),
            ];
            if let Some(app) = appearance {
                params.push(("appearance", app.as_str().to_string()));
            }
            let resp = client
                .get(format!("{base_url}/ui/screenshot"))
                .query(&params)
                .send()
                .await?;
            print_json_response(resp).await?;
        }
        UiCommand::Perf => {
            let resp = client.post(format!("{base_url}/ui/perf")).send().await?;
            print_json_response(resp).await?;
        }
        UiCommand::Act { mut action } => {
            resolve_action_password(&mut action)?;
            let body = build_action_json(&action)?;
            let resp = client
                .post(format!("{base_url}/ui/act"))
                .json(&body)
                .send()
                .await?;
            print_json_response(resp).await?;
        }
    }

    Ok(())
}

fn resolve_action_password(action: &mut UiActCommand) -> Result<(), String> {
    let (password, password_stdin, confirm) = match action {
        UiActCommand::Bootstrap {
            password,
            password_stdin,
            ..
        } => (password, *password_stdin, true),
        UiActCommand::Login {
            password,
            password_stdin,
            ..
        } => (password, *password_stdin, false),
        _ => return Ok(()),
    };
    *password = Some(resolve_password(
        password_input(password.take(), password_stdin),
        confirm,
    )?);
    Ok(())
}

fn spawn_mac_app(
    app_bin: Option<PathBuf>,
    port: u16,
    data_dir: Option<PathBuf>,
    foreground: bool,
    log_path: &Path,
) -> Result<Child, Box<dyn std::error::Error>> {
    let bin_path = app_bin.unwrap_or_else(default_app_bin);
    if !bin_path.exists() {
        return Err(format!(
            "AltingMac binary not found at '{}' (pass --app-bin or build the macOS app)",
            bin_path.display()
        )
        .into());
    }

    let stdout_file = File::create(log_path)?;
    let stderr_file = stdout_file.try_clone()?;

    let mut cmd = Command::new(&bin_path);
    cmd.arg("--automation-port").arg(port.to_string());
    if let Some(dir) = data_dir {
        cmd.arg("--data-dir").arg(dir);
    }
    if !foreground {
        cmd.arg("--background");
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file));

    Ok(cmd.spawn().map_err(|e| {
        format!(
            "failed to spawn '{}' on port {port}: {e}",
            bin_path.display()
        )
    })?)
}

/// Polls GET /ui/health until it answers, the app exits early, or `timeout_secs` passes.
async fn wait_for_health(
    base_url: &str,
    log_path: &Path,
    mut child: Option<&mut Child>,
    timeout_secs: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let health_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()?;
    let health_url = format!("{base_url}/ui/health");
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);

    loop {
        if let Some(child) = child.as_deref_mut() {
            if let Some(status) = child.try_wait()? {
                let log_contents = std::fs::read_to_string(log_path).unwrap_or_default();
                return Err(format!(
                    "app exited early with status {status} (log: {}):\n{}",
                    log_path.display(),
                    log_contents
                )
                .into());
            }
        }

        if let Ok(resp) = health_client.get(&health_url).send().await {
            if resp.status().is_success() {
                return print_json_response(resp).await;
            }
        }

        if Instant::now() >= deadline {
            let log_contents = std::fs::read_to_string(log_path).unwrap_or_default();
            return Err(format!(
                "timed out after {timeout_secs}s waiting for {health_url} (log: {}):\n{}",
                log_path.display(),
                log_contents
            )
            .into());
        }

        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn print_json_response(resp: reqwest::Response) -> Result<(), Box<dyn std::error::Error>> {
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        return Err(format!("UI automation endpoint returned HTTP {status}: {text}").into());
    }
    if text.trim().is_empty() {
        println!("{{}}");
        return Ok(());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(val) => println!("{}", serde_json::to_string_pretty(&val)?),
        Err(_) => println!("{text}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use serde_json::json;

    #[derive(Debug, Parser)]
    struct TestCli {
        #[command(flatten)]
        ui: UiArgs,
    }

    #[test]
    fn port_flag_accepted_before_and_after_subcommand() {
        let before = TestCli::try_parse_from(["ui", "--port", "19001", "health"]).unwrap();
        assert_eq!(before.ui.port, 19001);

        let after = TestCli::try_parse_from(["ui", "launch", "--port", "19002"]).unwrap();
        assert_eq!(after.ui.port, 19002);
    }

    #[test]
    fn action_json_building_matches_expected_schema() {
        let bootstrap = build_action_json(&UiActCommand::Bootstrap {
            url: "http://127.0.0.1:8080".into(),
            username: "jesper".into(),
            password: Some("secret".into()),
            password_stdin: false,
            display_name: Some("Jesper".into()),
        })
        .unwrap();
        assert_eq!(
            bootstrap,
            json!({
                "action": "bootstrap",
                "url": "http://127.0.0.1:8080",
                "username": "jesper",
                "password": "secret",
                "display_name": "Jesper"
            })
        );

        let send = build_action_json(&UiActCommand::Send {
            body: "hello world".into(),
            thread: Some("msg_01ABC".into()),
        })
        .unwrap();
        assert_eq!(
            send,
            json!({
                "action": "send",
                "body": "hello world",
                "thread_root_id": "msg_01ABC"
            })
        );

        let send_no_thread = build_action_json(&UiActCommand::Send {
            body: "top level".into(),
            thread: None,
        })
        .unwrap();
        assert_eq!(
            send_no_thread,
            json!({
                "action": "send",
                "body": "top level"
            })
        );

        let sheet = build_action_json(&UiActCommand::OpenSheet {
            sheet: SheetTarget::ConnectBot,
        })
        .unwrap();
        assert_eq!(
            sheet,
            json!({
                "action": "open_sheet",
                "sheet": "connect_bot"
            })
        );

        let resolve = build_action_json(&UiActCommand::ResolvePrompt {
            prompt_id: "prm_01XYZ".into(),
            options: vec!["approve".into()],
            comment: Some("LGTM".into()),
        })
        .unwrap();
        assert_eq!(
            resolve,
            json!({
                "action": "resolve_prompt",
                "prompt_id": "prm_01XYZ",
                "options": ["approve"],
                "comment": "LGTM"
            })
        );

        let resize = build_action_json(&UiActCommand::Resize {
            width: 1440,
            height: 900,
        })
        .unwrap();
        assert_eq!(
            resize,
            json!({
                "action": "resize",
                "width": 1440,
                "height": 900
            })
        );

        let raw = build_action_json(&UiActCommand::Raw {
            json: r#"{"action":"custom","flag":true}"#.into(),
        })
        .unwrap();
        assert_eq!(raw, json!({"action": "custom", "flag": true}));
    }

    #[test]
    fn raw_action_rejects_invalid_or_non_object_json() {
        assert!(build_action_json(&UiActCommand::Raw {
            json: "not json".into(),
        })
        .is_err());
        assert!(build_action_json(&UiActCommand::Raw {
            json: "[1, 2, 3]".into(),
        })
        .is_err());
    }

    #[test]
    fn open_sheet_parses_snake_case_values() {
        let parsed =
            TestCli::try_parse_from(["ui", "act", "open-sheet", "quick_switcher"]).unwrap();
        match parsed.ui.command {
            UiCommand::Act {
                action: UiActCommand::OpenSheet { sheet },
            } => assert_eq!(sheet, SheetTarget::QuickSwitcher),
            other => panic!("unexpected parsed command: {other:?}"),
        }
    }
}
