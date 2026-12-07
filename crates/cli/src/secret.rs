use clap::Args;
use std::fmt;
use std::io::{self, BufRead, IsTerminal, Write};
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

/// CLI error whose debug text is the sentence, so `main`'s printer does not add quotes.
#[derive(Clone)]
pub struct PasswordError(String);

impl PasswordError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Debug for PasswordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for PasswordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PasswordError {}

pub enum PasswordSource {
    Provided(String),
    Stdin,
    Prompt,
}

#[derive(Debug, Clone, Default, Args)]
pub struct PasswordArgs {
    /// Account password. Passing it here stores the password in your shell history;
    /// omit it to be prompted with no echo.
    #[arg(long)]
    pub password: Option<String>,

    /// Read the password from the first line of stdin
    #[arg(long, conflicts_with = "password")]
    pub password_stdin: bool,
}

impl PasswordArgs {
    pub fn source(&self) -> PasswordSource {
        match (&self.password, self.password_stdin) {
            (Some(value), _) => PasswordSource::Provided(value.clone()),
            (None, true) => PasswordSource::Stdin,
            (None, false) => PasswordSource::Prompt,
        }
    }

    pub fn resolve(&self, confirm: bool) -> Result<String, PasswordError> {
        resolve_password(self.source(), confirm, read_stdin_line, prompt_without_echo)
            .map_err(PasswordError::new)
    }
}

pub fn resolve_password<R, P>(
    source: PasswordSource,
    confirm: bool,
    mut read_stdin_line: R,
    mut prompt: P,
) -> Result<String, String>
where
    R: FnMut() -> Result<String, String>,
    P: FnMut(&str) -> Result<String, String>,
{
    let password = match source {
        PasswordSource::Provided(value) => value,
        PasswordSource::Stdin => strip_newline(read_stdin_line()?),
        PasswordSource::Prompt => {
            let first = strip_newline(prompt("Password: ")?);
            if confirm && !first.is_empty() {
                let second = strip_newline(prompt("Confirm password: ")?);
                if first != second {
                    return Err("Those passwords do not match.".to_string());
                }
            }
            first
        }
    };
    if password.is_empty() {
        return Err("Password must not be empty.".to_string());
    }
    Ok(password)
}

fn strip_newline(mut line: String) -> String {
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    line
}

fn read_stdin_line() -> Result<String, String> {
    let mut line = String::new();
    io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| format!("Could not read the password from stdin: {e}"))?;
    Ok(line)
}

const NO_TERMINAL: &str =
    "No terminal to prompt for a password. Pass --password-stdin or run in a terminal.";

#[cfg(unix)]
fn prompt_without_echo(label: &str) -> Result<String, String> {
    let stdin = io::stdin();
    if !stdin.is_terminal() {
        return Err(NO_TERMINAL.to_string());
    }
    let mut stderr = io::stderr();
    write!(stderr, "{label}").map_err(|e| format!("Could not prompt for a password: {e}"))?;
    stderr
        .flush()
        .map_err(|e| format!("Could not prompt for a password: {e}"))?;

    let mut echo = EchoGuard::disable(libc::STDIN_FILENO)
        .map_err(|e| format!("Could not turn off terminal echo: {e}"))?;
    echo.arm();
    let mut line = String::new();
    stdin
        .lock()
        .read_line(&mut line)
        .map_err(|e| format!("Could not read the password: {e}"))?;
    Ok(line)
}

#[cfg(not(unix))]
fn prompt_without_echo(_label: &str) -> Result<String, String> {
    Err(NO_TERMINAL.to_string())
}

#[cfg(unix)]
static ECHO_FD: AtomicI32 = AtomicI32::new(-1);
#[cfg(unix)]
static ECHO_ORIG: AtomicPtr<libc::termios> = AtomicPtr::new(std::ptr::null_mut());

#[cfg(unix)]
extern "C" fn sigint_restore_echo(_: libc::c_int) {
    let original = ECHO_ORIG.swap(std::ptr::null_mut(), Ordering::Acquire);
    let fd = ECHO_FD.load(Ordering::Relaxed);
    unsafe {
        if !original.is_null() {
            libc::tcsetattr(fd, libc::TCSANOW, original);
        }
        libc::signal(libc::SIGINT, libc::SIG_DFL);
        libc::raise(libc::SIGINT);
    }
}

#[cfg(unix)]
struct EchoGuard {
    fd: libc::c_int,
    original: libc::termios,
    previous_sigint: libc::sighandler_t,
    armed: bool,
}

#[cfg(unix)]
impl EchoGuard {
    fn disable(fd: libc::c_int) -> io::Result<Self> {
        let mut original = std::mem::MaybeUninit::<libc::termios>::uninit();
        // SAFETY: tcgetattr fully initializes `original` when it returns 0.
        if unsafe { libc::tcgetattr(fd, original.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let original = unsafe { original.assume_init() };
        let mut hidden = original;
        hidden.c_lflag &= !libc::ECHO;
        hidden.c_lflag |= libc::ECHONL;
        // SAFETY: `hidden` is a valid termios copied from the terminal's current settings.
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &hidden) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            fd,
            original,
            previous_sigint: libc::SIG_DFL,
            armed: false,
        })
    }

    fn arm(&mut self) {
        ECHO_FD.store(self.fd, Ordering::Relaxed);
        ECHO_ORIG.store(&mut self.original, Ordering::Release);
        self.previous_sigint = unsafe {
            libc::signal(
                libc::SIGINT,
                sigint_restore_echo as *const () as libc::sighandler_t,
            )
        };
        self.armed = true;
    }
}

#[cfg(unix)]
impl Drop for EchoGuard {
    fn drop(&mut self) {
        if self.armed {
            ECHO_ORIG.store(std::ptr::null_mut(), Ordering::Release);
            unsafe {
                libc::signal(libc::SIGINT, self.previous_sigint);
            }
        }
        // SAFETY: restores the settings captured in `disable` on the same descriptor.
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.original);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_stdin() -> Result<String, String> {
        panic!("stdin should not be read")
    }

    fn no_prompt(_: &str) -> Result<String, String> {
        panic!("prompt should not be shown")
    }

    #[test]
    fn provided_value_is_returned_as_is() {
        let pw = resolve_password(
            PasswordSource::Provided("hunter2".into()),
            true,
            no_stdin,
            no_prompt,
        );
        assert_eq!(pw.unwrap(), "hunter2");
    }

    #[test]
    fn stdin_line_drops_one_trailing_newline() {
        let pw = resolve_password(
            PasswordSource::Stdin,
            true,
            || Ok("hunter2\n".to_string()),
            no_prompt,
        );
        assert_eq!(pw.unwrap(), "hunter2");
    }

    #[test]
    fn prompt_confirm_mismatch_is_rejected() {
        let mut answers = vec!["second".to_string(), "first".to_string()];
        let err = resolve_password(PasswordSource::Prompt, true, no_stdin, |_| {
            Ok(answers.pop().unwrap())
        })
        .unwrap_err();
        assert_eq!(err, "Those passwords do not match.");
    }

    #[test]
    fn prompt_confirm_match_returns_password() {
        let mut labels = Vec::new();
        let pw = resolve_password(PasswordSource::Prompt, true, no_stdin, |label| {
            labels.push(label.to_string());
            Ok("hunter2\n".to_string())
        });
        assert_eq!(pw.unwrap(), "hunter2");
        assert_eq!(labels.len(), 2);
    }

    #[test]
    fn prompt_without_confirm_asks_once() {
        let mut calls = 0;
        let pw = resolve_password(PasswordSource::Prompt, false, no_stdin, |_| {
            calls += 1;
            Ok("hunter2".to_string())
        });
        assert_eq!(pw.unwrap(), "hunter2");
        assert_eq!(calls, 1);
    }

    #[test]
    fn empty_password_is_rejected_from_every_source() {
        assert!(resolve_password(
            PasswordSource::Provided(String::new()),
            false,
            no_stdin,
            no_prompt
        )
        .is_err());
        assert!(resolve_password(
            PasswordSource::Stdin,
            false,
            || Ok("\n".to_string()),
            no_prompt
        )
        .is_err());
        assert!(resolve_password(
            PasswordSource::Stdin,
            false,
            || Ok(String::new()),
            no_prompt
        )
        .is_err());
        assert!(
            resolve_password(PasswordSource::Prompt, true, no_stdin, |_| Ok(
                "\n".to_string()
            ))
            .is_err()
        );
    }
}
