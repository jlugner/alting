use clap::Args;
use std::fmt;
use std::io;

/// Where a password comes from. Argument and stdin never ask the caller to confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretSource {
    Argument(String),
    Stdin,
    Prompt { confirm: bool },
}

/// Shared flags for `bootstrap`, `login`, and `register`.
#[derive(Debug, Clone, Args)]
pub struct PasswordArgs {
    /// Password. Appears in shell history. Omit it to prompt on the TTY with no echo, or pass `--password-stdin`.
    #[arg(long)]
    pub password: Option<String>,

    /// Read one line from stdin. For scripts.
    #[arg(long, conflicts_with = "password")]
    pub password_stdin: bool,
}

pub enum SecretError {
    Empty,
    Mismatch,
    Both,
    NoTerminal,
    Read(io::Error),
}

impl PasswordArgs {
    pub fn into_source(self, confirm: bool) -> Result<SecretSource, SecretError> {
        match (self.password, self.password_stdin) {
            (Some(_), true) => Err(SecretError::Both),
            (Some(password), false) => Ok(SecretSource::Argument(password)),
            (None, true) => Ok(SecretSource::Stdin),
            (None, false) => Ok(SecretSource::Prompt { confirm }),
        }
    }
}

pub fn read_password(args: PasswordArgs, confirm: bool) -> Result<String, SecretError> {
    let source = args.into_source(confirm)?;
    resolve_secret(source, read_stdin_line, |prompt| {
        rpassword::prompt_password(prompt)
    })
}

fn read_stdin_line() -> io::Result<String> {
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line)
}

/// Resolve a password without opening a TTY. `read_stdin` returns one line.
/// `prompt` is called once per masked prompt, including the confirm prompt.
pub fn resolve_secret<R, P>(
    source: SecretSource,
    read_stdin: R,
    mut prompt: P,
) -> Result<String, SecretError>
where
    R: FnOnce() -> io::Result<String>,
    P: FnMut(&str) -> io::Result<String>,
{
    let password = match source {
        SecretSource::Argument(password) => password,
        SecretSource::Stdin => {
            let line = read_stdin().map_err(SecretError::Read)?;
            strip_trailing_newline(&line).to_string()
        }
        SecretSource::Prompt { confirm } => {
            let first = prompt("Password: ").map_err(classify_prompt_error)?;
            if confirm {
                let second = prompt("Confirm password: ").map_err(classify_prompt_error)?;
                if first != second {
                    return Err(SecretError::Mismatch);
                }
            }
            first
        }
    };
    if password.is_empty() {
        return Err(SecretError::Empty);
    }
    Ok(password)
}

fn strip_trailing_newline(line: &str) -> &str {
    match line.strip_suffix("\r\n") {
        Some(rest) => rest,
        None => line.strip_suffix('\n').unwrap_or(line),
    }
}

fn classify_prompt_error(err: io::Error) -> SecretError {
    if missing_terminal(&err) {
        SecretError::NoTerminal
    } else {
        SecretError::Read(err)
    }
}

fn missing_terminal(err: &io::Error) -> bool {
    // Linux/macOS: ENXIO 6, ENODEV 19, ENOTTY 25. rpassword also says tty/terminal.
    matches!(
        err.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::Unsupported
    ) || matches!(err.raw_os_error(), Some(6 | 19 | 25))
        || {
            let message = err.to_string().to_ascii_lowercase();
            message.contains("tty") || message.contains("terminal")
        }
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "password cannot be empty"),
            Self::Mismatch => write!(f, "passwords do not match"),
            Self::Both => write!(f, "pass only one of --password or --password-stdin"),
            Self::NoTerminal => write!(
                f,
                "no terminal available to prompt for a password; use --password-stdin"
            ),
            Self::Read(err) => write!(f, "failed to read password: {err}"),
        }
    }
}

impl fmt::Debug for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for SecretError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read(err) => Some(err),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_secret_returns_argument_unchanged() {
        let password = resolve_secret(
            SecretSource::Argument("s3cret \n".to_string()),
            || panic!("stdin"),
            |_| panic!("prompt"),
        )
        .unwrap();
        assert_eq!(password, "s3cret \n");
    }

    #[test]
    fn resolve_secret_strips_only_the_stdin_newline() {
        let password = resolve_secret(
            SecretSource::Stdin,
            || Ok("s3cret \r\n".to_string()),
            |_| panic!("prompt"),
        )
        .unwrap();
        assert_eq!(password, "s3cret ");
    }

    #[test]
    fn resolve_secret_confirm_accepts_a_match() {
        let mut prompts = Vec::new();
        let password = resolve_secret(
            SecretSource::Prompt { confirm: true },
            || panic!("stdin"),
            |prompt| {
                prompts.push(prompt.to_string());
                Ok("horse".to_string())
            },
        )
        .unwrap();
        assert_eq!(password, "horse");
        assert_eq!(
            prompts,
            vec!["Password: ".to_string(), "Confirm password: ".to_string()]
        );
    }

    #[test]
    fn resolve_secret_confirm_mismatch_hides_the_password() {
        let mut n = 0;
        let err = resolve_secret(
            SecretSource::Prompt { confirm: true },
            || panic!("stdin"),
            |_| {
                n += 1;
                Ok(if n == 1 {
                    "alpha".to_string()
                } else {
                    "beta".to_string()
                })
            },
        )
        .unwrap_err();
        let rendered = err.to_string();
        assert_eq!(rendered, "passwords do not match");
        assert!(!rendered.contains("alpha"));
        assert!(!rendered.contains("beta"));
    }

    #[test]
    fn resolve_secret_rejects_empty_from_every_source() {
        let argument = resolve_secret(
            SecretSource::Argument(String::new()),
            || panic!("stdin"),
            |_| panic!("prompt"),
        )
        .unwrap_err();
        let stdin = resolve_secret(
            SecretSource::Stdin,
            || Ok("\n".to_string()),
            |_| panic!("prompt"),
        )
        .unwrap_err();
        let prompt = resolve_secret(
            SecretSource::Prompt { confirm: false },
            || panic!("stdin"),
            |_| Ok(String::new()),
        )
        .unwrap_err();
        for err in [argument, stdin, prompt] {
            assert_eq!(err.to_string(), "password cannot be empty");
        }
    }

    #[test]
    fn resolve_secret_login_prompt_reads_the_tty_once() {
        let mut calls = 0;
        let password = resolve_secret(
            SecretSource::Prompt { confirm: false },
            || panic!("stdin"),
            |_| {
                calls += 1;
                Ok("once".to_string())
            },
        )
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(password, "once");
    }

    #[test]
    fn resolve_secret_missing_terminal_names_password_stdin() {
        let err = resolve_secret(
            SecretSource::Prompt { confirm: true },
            || panic!("stdin"),
            |_| Err(io::Error::new(io::ErrorKind::NotFound, "No such device")),
        )
        .unwrap_err();
        let rendered = err.to_string();
        assert!(rendered.contains("--password-stdin"), "{rendered}");
    }

    #[test]
    fn into_source_rejects_both_flags_without_the_password() {
        let err = PasswordArgs {
            password: Some("secret".to_string()),
            password_stdin: true,
        }
        .into_source(true)
        .unwrap_err();
        assert!(!err.to_string().contains("secret"));
    }

    #[test]
    fn into_source_sets_confirm_only_for_the_prompt() {
        let prompt = PasswordArgs {
            password: None,
            password_stdin: false,
        }
        .into_source(false)
        .unwrap();
        assert_eq!(prompt, SecretSource::Prompt { confirm: false });

        let confirmed = PasswordArgs {
            password: None,
            password_stdin: false,
        }
        .into_source(true)
        .unwrap();
        assert_eq!(confirmed, SecretSource::Prompt { confirm: true });
    }
}
