use std::path::PathBuf;
use std::time::{Duration, Instant};

use unicode_width::UnicodeWidthStr;

#[rustfmt::skip]
pub const LOGO: &[&str] = &[
    "██▄",
    "██ ▀▄",
    "██   ▀▄",
    "██▄    ▀",
    "██ ▀▄",
    "██   ▀▄",
    "██     ▀",
    "██",
    "██",
];

pub const AMBER: (u8, u8, u8) = (232, 170, 80);

pub fn supports_truecolor(colorterm: Option<&str>) -> bool {
    colorterm.is_some_and(|value| {
        let value = value.trim();
        value.eq_ignore_ascii_case("truecolor") || value.eq_ignore_ascii_case("24bit")
    })
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
pub const SUCCESS_HOLD: Duration = Duration::from_millis(1500);
const LOG_LIMIT: usize = 200;
const FAILURE_TAIL: usize = 8;

pub const INSTALLER_URL: &str =
    "https://raw.githubusercontent.com/jlugner/alting/main/scripts/install.sh";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallerInvocation {
    pub program: &'static str,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdatePhase {
    Running {
        step: String,
    },
    Succeeded {
        version: Option<String>,
        hold_until: Instant,
    },
    Failed {
        message: String,
        tail: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateSession {
    pub phase: UpdatePhase,
    pub relaunch_exe: PathBuf,
    pub frame: u16,
    log: Vec<String>,
}

pub fn logo_fits(width: u16, height: u16) -> bool {
    width >= 40 && height >= 20
}

pub fn logo_width() -> usize {
    LOGO.iter().map(|line| line.width()).max().unwrap_or(0)
}

pub fn spinner_frame(frame: u16) -> &'static str {
    SPINNER[(frame as usize) % SPINNER.len()]
}

pub fn indeterminate_bar(frame: u16, width: usize) -> String {
    let width = width.max(1);
    let slider = 3.min(width);
    let span = (width - slider).max(1);
    let pos = (frame as usize) % span;
    let mut bar = String::with_capacity(width);
    for index in 0..width {
        if index >= pos && index < pos + slider {
            bar.push('█');
        } else {
            bar.push('░');
        }
    }
    bar
}

pub fn reloading_message(version: Option<&str>) -> String {
    match version {
        Some(version) => format!("updated to {version}, reloading..."),
        None => "updated, reloading...".to_string(),
    }
}

pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

pub fn installer_step(line: &str) -> Option<String> {
    let clean = strip_ansi(line);
    let rest = clean.split_once("==>")?.1.trim();
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

pub fn version_from_installer_output(output: &str) -> Option<String> {
    let mut found = None;
    for line in output.lines() {
        let clean = strip_ansi(line);
        if !clean.contains("Installed") {
            continue;
        }
        if let Some(version) = version_on_line(&clean) {
            found = Some(version);
        }
    }
    found
}

pub fn installer_invocation(
    version: Option<&str>,
    from_source: bool,
) -> Result<InstallerInvocation, String> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|dir| dir.to_path_buf()))
        .or_else(|| dirs::home_dir().map(|home| home.join(".local/bin")))
        .ok_or_else(|| "could not determine install directory".to_string())?;

    let mut args = vec![
        "-c".to_string(),
        "curl -fsSL \"$1\" | bash -s -- \"${@:2}\"".to_string(),
        "alting-update".to_string(),
        INSTALLER_URL.to_string(),
        "--dir".to_string(),
        exe_dir.to_string_lossy().to_string(),
    ];
    if let Some(tag) = version {
        args.push("--version".to_string());
        args.push(tag.to_string());
    }
    if from_source {
        args.push("--from-source".to_string());
    }
    Ok(InstallerInvocation {
        program: "bash",
        args,
    })
}

impl UpdateSession {
    pub fn start(relaunch_exe: PathBuf) -> Self {
        Self {
            phase: UpdatePhase::Running {
                step: "Starting installer".to_string(),
            },
            relaunch_exe,
            frame: 0,
            log: Vec::new(),
        }
    }

    pub fn failed_immediate(relaunch_exe: PathBuf, message: String) -> Self {
        Self {
            phase: UpdatePhase::Failed {
                message,
                tail: Vec::new(),
            },
            relaunch_exe,
            frame: 0,
            log: Vec::new(),
        }
    }

    pub fn is_failed(&self) -> bool {
        matches!(self.phase, UpdatePhase::Failed { .. })
    }

    pub fn push_line(&mut self, line: String) {
        if !matches!(self.phase, UpdatePhase::Running { .. }) {
            return;
        }
        if let Some(step) = installer_step(&line) {
            self.phase = UpdatePhase::Running { step };
        }
        self.log.push(line);
        if self.log.len() > LOG_LIMIT {
            let overflow = self.log.len() - LOG_LIMIT;
            self.log.drain(0..overflow);
        }
    }

    pub fn finish(&mut self, ok: bool, detail: String) {
        self.finish_at(ok, detail, Instant::now());
    }

    pub fn finish_at(&mut self, ok: bool, detail: String, now: Instant) {
        if !matches!(self.phase, UpdatePhase::Running { .. }) {
            return;
        }
        if ok {
            let output = self.log.join("\n");
            self.phase = UpdatePhase::Succeeded {
                version: version_from_installer_output(&output),
                hold_until: now + SUCCESS_HOLD,
            };
        } else {
            self.phase = UpdatePhase::Failed {
                message: detail,
                tail: recent_lines(&self.log, FAILURE_TAIL),
            };
        }
    }

    pub fn tick(&mut self) -> bool {
        self.tick_at(Instant::now())
    }

    pub fn tick_at(&mut self, now: Instant) -> bool {
        self.frame = self.frame.wrapping_add(1);
        self.relaunch_due(now)
    }

    pub fn relaunch_due(&self, now: Instant) -> bool {
        match self.phase {
            UpdatePhase::Succeeded { hold_until, .. } => now >= hold_until,
            _ => false,
        }
    }
}

fn version_on_line(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let index = lower.find("alting ")?;
    let rest = line[index + "alting ".len()..].trim();
    let token = rest.split_whitespace().next()?;
    version_token(token)
}

fn version_token(token: &str) -> Option<String> {
    let token = token.trim_matches(|ch: char| matches!(ch, '"' | '\'' | ',' | ')' | '('));
    let bare = token
        .strip_prefix('v')
        .or_else(|| token.strip_prefix('V'))
        .unwrap_or(token);
    let core = bare.split_once('-').map(|(head, _)| head).unwrap_or(bare);
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next()?.parse().ok()?;
    let patch: u64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(format!("v{major}.{minor}.{patch}"))
}

fn recent_lines(log: &[String], count: usize) -> Vec<String> {
    let cleaned: Vec<String> = log
        .iter()
        .filter_map(|line| {
            let clean = strip_ansi(line).trim().to_string();
            if clean.is_empty() {
                None
            } else {
                Some(clean)
            }
        })
        .collect();
    let start = cleaned.len().saturating_sub(count);
    cleaned[start..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_is_ansuz_and_hides_on_a_short_terminal() {
        assert_eq!(LOGO.len(), 9);
        assert!(logo_width() <= 12);
        assert_eq!(LOGO[3].width(), LOGO[6].width());
        assert!(LOGO[0].starts_with("██"));
        assert!(LOGO[3].starts_with("██▄"));
        assert_eq!(LOGO.last().copied(), Some("██"));
        assert_eq!(AMBER, (232, 170, 80));
        assert!(supports_truecolor(Some("truecolor")));
        assert!(supports_truecolor(Some(" 24bit ")));
        assert!(!supports_truecolor(Some("256color")));
        assert!(!supports_truecolor(None));
        assert!(logo_fits(40, 20));
        assert!(!logo_fits(39, 20));
        assert!(!logo_fits(80, 19));
    }

    #[test]
    fn installer_step_reads_the_arrow_line() {
        let line = "\u{1b}[1;36m==>\u{1b}[0m Checking for prebuilt binary (alting-x.tar.gz)...";
        assert_eq!(
            installer_step(line).as_deref(),
            Some("Checking for prebuilt binary (alting-x.tar.gz)...")
        );
        assert_eq!(installer_step("plain output"), None);
        assert_eq!(installer_step("==>   "), None);
    }

    #[test]
    fn version_from_installer_output_reads_the_done_line() {
        let output = "\
\u{1b}[1;36m==>\u{1b}[0m Installed prebuilt alting to /home/dev/.local/bin/alting
\u{1b}[1;36m==>\u{1b}[0m Done! Installed: alting 0.1.11
Compiling alting v0.1.10
";
        assert_eq!(
            version_from_installer_output(output).as_deref(),
            Some("v0.1.11")
        );
        assert_eq!(version_from_installer_output("nothing here"), None);
    }

    #[test]
    fn installer_invocation_keeps_the_script_and_dir_flag() {
        let invoked = installer_invocation(Some("v0.1.6"), false).unwrap();
        assert_eq!(invoked.program, "bash");
        assert_eq!(
            &invoked.args[..4],
            [
                "-c",
                "curl -fsSL \"$1\" | bash -s -- \"${@:2}\"",
                "alting-update",
                INSTALLER_URL,
            ]
        );
        let dir = invoked
            .args
            .iter()
            .position(|arg| arg == "--dir")
            .expect("dir");
        assert!(!invoked.args[dir + 1].is_empty());
        assert!(invoked
            .args
            .windows(2)
            .any(|pair| pair == ["--version", "v0.1.6"]));
        assert!(!invoked.args.iter().any(|arg| arg == "--from-source"));

        let source = installer_invocation(None, true).unwrap();
        assert!(source.args.iter().any(|arg| arg == "--from-source"));
        assert!(!source.args.iter().any(|arg| arg == "--version"));
    }

    #[test]
    fn indeterminate_bar_slides() {
        let first = indeterminate_bar(0, 10);
        let second = indeterminate_bar(1, 10);
        assert_eq!(first.chars().count(), 10);
        assert_ne!(first, second);
        assert!(first.contains('█'));
        assert!(first.contains('░'));
        assert_eq!(spinner_frame(0), "⠋");
        assert_ne!(spinner_frame(0), spinner_frame(1));
    }

    #[test]
    fn update_session_shows_the_latest_step_then_holds_success() {
        let mut session = UpdateSession::start(PathBuf::from("/home/dev/.local/bin/alting"));
        session.push_line(
            "\u{1b}[1;36m==>\u{1b}[0m Checking for prebuilt binary (alting-x.tar.gz)...".into(),
        );
        assert_eq!(
            session.phase,
            UpdatePhase::Running {
                step: "Checking for prebuilt binary (alting-x.tar.gz)...".into(),
            }
        );
        session.push_line("cargo noise".into());
        session.push_line("==> Done! Installed: alting 0.1.11".into());
        let finished = Instant::now();
        session.finish_at(true, String::new(), finished);
        assert_eq!(
            session.phase,
            UpdatePhase::Succeeded {
                version: Some("v0.1.11".into()),
                hold_until: finished + SUCCESS_HOLD,
            }
        );
        assert_eq!(SUCCESS_HOLD, Duration::from_millis(1500));
        assert_eq!(
            reloading_message(Some("v0.1.11")).as_str(),
            "updated to v0.1.11, reloading..."
        );
        assert!(!session.tick_at(finished + Duration::from_millis(1499)));
        assert!(session.tick_at(finished + SUCCESS_HOLD));
        assert!(session.relaunch_due(finished + SUCCESS_HOLD));
    }

    #[test]
    fn update_session_failure_keeps_the_last_output_lines() {
        let mut session = UpdateSession::start(PathBuf::from("/tmp/alting"));
        for index in 0..12 {
            session.push_line(format!("line {index}"));
        }
        session.finish(false, "update failed with status exit status: 1".into());
        match &session.phase {
            UpdatePhase::Failed { message, tail } => {
                assert_eq!(message, "update failed with status exit status: 1");
                assert_eq!(tail.first().map(String::as_str), Some("line 4"));
                assert_eq!(tail.last().map(String::as_str), Some("line 11"));
                assert_eq!(tail.len(), 8);
            }
            other => panic!("expected failure, got {other:?}"),
        }
        session.push_line("==> ignored".into());
        assert!(session.is_failed());
    }
}
