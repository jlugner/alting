use std::io::{self, BufRead, IsTerminal, Write};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordInput {
    Flag(String),
    Stdin,
    Prompt,
}

pub fn password_input(password: Option<String>, password_stdin: bool) -> PasswordInput {
    match password {
        Some(password) => PasswordInput::Flag(password),
        None if password_stdin => PasswordInput::Stdin,
        None => PasswordInput::Prompt,
    }
}

pub fn resolve_password(input: PasswordInput, confirm: bool) -> Result<String, String> {
    if input == PasswordInput::Prompt && !io::stderr().is_terminal() {
        return Err(
            "no terminal to prompt for a password; pipe it with --password-stdin".to_string(),
        );
    }
    resolve_password_with(input, confirm, read_stdin_line, prompt_secret)
}

pub fn resolve_password_with<R, S>(
    input: PasswordInput,
    confirm: bool,
    read_line: R,
    mut read_secret: S,
) -> Result<String, String>
where
    R: FnOnce() -> io::Result<String>,
    S: FnMut(&str) -> io::Result<String>,
{
    let read_error = |e: io::Error| format!("failed to read password: {e}");
    let password = match input {
        PasswordInput::Flag(password) => password,
        PasswordInput::Stdin => {
            let line = read_line().map_err(read_error)?;
            let line = line.strip_suffix('\n').unwrap_or(&line);
            line.strip_suffix('\r').unwrap_or(line).to_string()
        }
        PasswordInput::Prompt => {
            let password = read_secret("Password: ").map_err(read_error)?;
            if confirm && read_secret("Confirm password: ").map_err(read_error)? != password {
                return Err("passwords do not match".to_string());
            }
            password
        }
    };
    if password.is_empty() {
        return Err("password must not be empty".to_string());
    }
    Ok(password)
}

fn read_stdin_line() -> io::Result<String> {
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line)
}

fn prompt_secret(prompt: &str) -> io::Result<String> {
    eprint!("{prompt}");
    io::stderr().flush()?;
    rpassword::read_password()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_line() -> io::Result<String> {
        panic!("stdin must not be read")
    }

    fn no_secret(_: &str) -> io::Result<String> {
        panic!("terminal must not be prompted")
    }

    fn secrets(answers: &[&str]) -> impl FnMut(&str) -> io::Result<String> {
        let mut answers: Vec<String> = answers.iter().rev().map(|s| s.to_string()).collect();
        move |_| Ok(answers.pop().expect("prompted more times than expected"))
    }

    #[test]
    fn password_input_prefers_flag_then_stdin_then_prompt() {
        assert_eq!(
            password_input(Some("hunter22".into()), false),
            PasswordInput::Flag("hunter22".into())
        );
        assert_eq!(password_input(None, true), PasswordInput::Stdin);
        assert_eq!(password_input(None, false), PasswordInput::Prompt);
    }

    #[test]
    fn flag_and_stdin_are_never_confirmed() {
        let flag = resolve_password_with(
            PasswordInput::Flag("hunter22".into()),
            true,
            no_line,
            no_secret,
        );
        assert_eq!(flag, Ok("hunter22".to_string()));

        let stdin = resolve_password_with(
            PasswordInput::Stdin,
            true,
            || Ok(" two words \n".to_string()),
            no_secret,
        );
        assert_eq!(stdin, Ok(" two words ".to_string()));

        let crlf = resolve_password_with(
            PasswordInput::Stdin,
            true,
            || Ok("pw\r\n".into()),
            no_secret,
        );
        assert_eq!(crlf, Ok("pw".to_string()));
    }

    #[test]
    fn prompt_confirms_only_when_asked() {
        let login = resolve_password_with(PasswordInput::Prompt, false, no_line, secrets(&["pw1"]));
        assert_eq!(login, Ok("pw1".to_string()));

        let bootstrap = resolve_password_with(
            PasswordInput::Prompt,
            true,
            no_line,
            secrets(&["pw1", "pw1"]),
        );
        assert_eq!(bootstrap, Ok("pw1".to_string()));

        let mismatch = resolve_password_with(
            PasswordInput::Prompt,
            true,
            no_line,
            secrets(&["pw1", "pw2"]),
        );
        assert!(mismatch.is_err());
    }

    #[test]
    fn empty_password_is_rejected_from_every_source() {
        assert!(resolve_password_with(
            PasswordInput::Flag(String::new()),
            false,
            no_line,
            no_secret
        )
        .is_err());
        assert!(
            resolve_password_with(PasswordInput::Stdin, false, || Ok("\n".into()), no_secret)
                .is_err()
        );
        assert!(
            resolve_password_with(PasswordInput::Prompt, true, no_line, secrets(&["", ""]))
                .is_err()
        );
    }
}
