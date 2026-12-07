use std::error::Error;
use std::io::{self, BufRead, IsTerminal};

pub enum PasswordSource {
    Flag(String),
    Stdin,
    Prompt,
}

pub fn password_source(password: Option<String>, from_stdin: bool) -> PasswordSource {
    match (password, from_stdin) {
        (Some(password), _) => PasswordSource::Flag(password),
        (None, true) => PasswordSource::Stdin,
        (None, false) => PasswordSource::Prompt,
    }
}

pub fn accept_password(password: &str, confirm: Option<&str>) -> Result<String, String> {
    if password.is_empty() {
        return Err("password must not be empty".to_string());
    }
    if confirm.is_some_and(|confirm| confirm != password) {
        return Err("passwords do not match".to_string());
    }
    Ok(password.to_string())
}

pub fn read_password_line(mut reader: impl BufRead) -> Result<String, String> {
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|err| format!("could not read password from stdin: {err}"))?;
    let line = match line.strip_suffix('\n') {
        Some(rest) => rest.strip_suffix('\r').unwrap_or(rest),
        None => &line,
    };
    Ok(line.to_string())
}

pub fn resolve_password(source: PasswordSource, confirm: bool) -> Result<String, Box<dyn Error>> {
    let password = match source {
        PasswordSource::Flag(password) => accept_password(&password, None)?,
        PasswordSource::Stdin => accept_password(&read_password_line(io::stdin().lock())?, None)?,
        PasswordSource::Prompt => {
            if !io::stdin().is_terminal() {
                return Err(
                    "stdin is not a terminal; pipe the password with --password-stdin".into(),
                );
            }
            let password = rpassword::prompt_password("Password: ")?;
            let confirmation = if confirm {
                Some(rpassword::prompt_password("Confirm password: ")?)
            } else {
                None
            };
            accept_password(&password, confirmation.as_deref())?
        }
    };
    Ok(password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdin_line_drops_only_the_line_ending() {
        assert_eq!(read_password_line("secret\n".as_bytes()).unwrap(), "secret");
        assert_eq!(
            read_password_line("secret\r\n".as_bytes()).unwrap(),
            "secret"
        );
        assert_eq!(
            read_password_line(" spaced \n".as_bytes()).unwrap(),
            " spaced "
        );
    }

    #[test]
    fn accepts_matching_confirmation_and_rejects_mismatch_or_empty() {
        assert_eq!(accept_password("secret", Some("secret")).unwrap(), "secret");
        assert!(accept_password("secret", Some("nope")).is_err());
        assert!(accept_password("", None).is_err());
    }
}
