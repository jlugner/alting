use std::fmt;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl Version {
    pub fn parse(text: &str) -> Result<Self, String> {
        let parts: Vec<&str> = text.split('.').collect();
        let [major, minor, patch] = parts.as_slice() else {
            return Err(format!("invalid version {text:?}: expected X.Y.Z"));
        };
        let component = |part: &str| -> Result<u64, String> {
            let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            if !digits || (part.len() > 1 && part.starts_with('0')) {
                return Err(format!(
                    "invalid version {text:?}: expected X.Y.Z with plain numeric parts"
                ));
            }
            part.parse()
                .map_err(|_| format!("invalid version {text:?}: component {part} is too large"))
        };
        Ok(Self {
            major: component(major)?,
            minor: component(minor)?,
            patch: component(patch)?,
        })
    }

    pub fn bump(self, spec: &str) -> Result<Self, String> {
        let overflow = || format!("cannot bump {self}: component overflow");
        let next = match spec {
            "patch" => Self {
                patch: self.patch.checked_add(1).ok_or_else(overflow)?,
                ..self
            },
            "minor" => Self {
                minor: self.minor.checked_add(1).ok_or_else(overflow)?,
                patch: 0,
                ..self
            },
            "major" => Self {
                major: self.major.checked_add(1).ok_or_else(overflow)?,
                minor: 0,
                patch: 0,
            },
            explicit => Self::parse(explicit)
                .map_err(|err| format!("{err}, or one of patch, minor, major"))?,
        };
        if next <= self {
            return Err(format!(
                "new version {next} must be greater than current version {self}"
            ));
        }
        Ok(next)
    }
}

fn workspace_version_span(manifest: &str) -> Option<(usize, usize)> {
    let mut in_workspace_package = false;
    let mut offset = 0;
    for line in manifest.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_workspace_package = trimmed == "[workspace.package]";
            continue;
        }
        if !in_workspace_package || trimmed.starts_with('#') {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("version") else {
            continue;
        };
        let Some(value) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let Some(quoted) = value.trim_start().strip_prefix('"') else {
            continue;
        };
        let Some(len) = quoted.find('"') else {
            continue;
        };
        let start = line_start + (quoted.as_ptr() as usize - line.as_ptr() as usize);
        return Some((start, start + len));
    }
    None
}

pub fn workspace_version(manifest: &str) -> Option<&str> {
    let (start, end) = workspace_version_span(manifest)?;
    let value = manifest[start..end].trim();
    (!value.is_empty()).then_some(value)
}

pub fn set_workspace_version(manifest: &str, version: Version) -> Result<String, String> {
    let (start, end) = workspace_version_span(manifest)
        .ok_or("Cargo.toml has no version in [workspace.package]")?;
    Ok(format!(
        "{}{version}{}",
        &manifest[..start],
        &manifest[end..]
    ))
}

struct LockPackage<'a> {
    name: &'a str,
    local: bool,
    body: &'a str,
}

fn lock_packages(lock: &str) -> Vec<LockPackage<'_>> {
    lock.split("[[package]]")
        .skip(1)
        .map(|body| {
            let name = body
                .lines()
                .find_map(|line| line.strip_prefix("name = "))
                .unwrap_or("")
                .trim_matches('"');
            let local = !body.lines().any(|line| line.starts_with("source = "));
            LockPackage { name, local, body }
        })
        .collect()
}

pub fn check_lock_diff(
    before: &str,
    after: &str,
    from: Version,
    to: Version,
) -> Result<(), String> {
    let old = lock_packages(before);
    let new = lock_packages(after);
    if old.len() != new.len() {
        return Err(format!(
            "Cargo.lock package count changed from {} to {}",
            old.len(),
            new.len()
        ));
    }
    let old_line = format!("version = \"{from}\"\n");
    let new_line = format!("version = \"{to}\"\n");
    for (old_pkg, new_pkg) in old.iter().zip(&new) {
        if old_pkg.name != new_pkg.name {
            return Err(format!(
                "Cargo.lock package order changed at {} / {}",
                old_pkg.name, new_pkg.name
            ));
        }
        let expected = if old_pkg.local {
            old_pkg.body.replacen(&old_line, &new_line, 1)
        } else {
            old_pkg.body.to_string()
        };
        if new_pkg.body != expected {
            return Err(format!(
                "Cargo.lock entry {} changed beyond the workspace version",
                new_pkg.name
            ));
        }
    }
    Ok(())
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("failed to read {}: {e}", path.display()))
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    fs::write(path, contents).map_err(|e| format!("failed to write {}: {e}", path.display()))
}

pub fn bump_version(root: &Path, cargo: &str, spec: &str) -> Result<(), String> {
    let manifest_path = root.join("Cargo.toml");
    let lock_path = root.join("Cargo.lock");
    let manifest = read(&manifest_path)?;
    let lock = read(&lock_path)?;
    let current = Version::parse(
        workspace_version(&manifest).ok_or("Cargo.toml has no version in [workspace.package]")?,
    )?;
    let next = current.bump(spec)?;

    write(&manifest_path, &set_workspace_version(&manifest, next)?)?;
    let refreshed = Command::new(cargo)
        .current_dir(root)
        .args(["update", "--workspace"])
        .status()
        .map_err(|e| format!("failed to launch cargo update --workspace: {e}"))
        .and_then(|status| {
            if status.success() {
                Ok(())
            } else {
                Err(format!(
                    "cargo update --workspace exited with status {status}"
                ))
            }
        })
        .and_then(|()| read(&lock_path))
        .and_then(|new_lock| check_lock_diff(&lock, &new_lock, current, next));

    if let Err(err) = refreshed {
        write(&manifest_path, &manifest)?;
        write(&lock_path, &lock)?;
        return Err(format!("{err}; restored Cargo.toml and Cargo.lock"));
    }
    println!("Bumped workspace version {current} -> {next}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{check_lock_diff, set_workspace_version, workspace_version, Version};

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn bump_specs() {
        assert_eq!(v("0.1.21").bump("patch").unwrap(), v("0.1.22"));
        assert_eq!(v("0.1.21").bump("minor").unwrap(), v("0.2.0"));
        assert_eq!(v("0.1.21").bump("major").unwrap(), v("1.0.0"));
        assert_eq!(v("0.1.21").bump("0.3.0").unwrap(), v("0.3.0"));
    }

    #[test]
    fn bump_rejects_bad_args() {
        for spec in [
            "",
            "pach",
            "v0.1.22",
            "0.1",
            "0.1.22.1",
            "0.1.x",
            "0.01.22",
            "0.1.22-rc1",
            "+1.0.0",
            " 0.1.22",
        ] {
            assert!(v("0.1.21").bump(spec).is_err(), "{spec:?}");
        }
        assert!(v("0.1.21").bump("0.1.21").is_err());
        assert!(v("0.1.21").bump("0.1.20").is_err());
        assert!(v("0.1.21").bump("99999999999999999999.0.0").is_err());
    }

    const MANIFEST: &str = "[package]\nversion = \"9.9.9\"\n\n[workspace.package]\nedition = \"2021\"\nversion = \"0.1.21\"\nlicense = \"MIT\"\n\n[workspace.dependencies]\nversion = \"1\"\n";

    #[test]
    fn manifest_version_round_trip() {
        assert_eq!(workspace_version(MANIFEST), Some("0.1.21"));
        let bumped = set_workspace_version(MANIFEST, v("0.1.22")).unwrap();
        assert_eq!(bumped, MANIFEST.replace("\"0.1.21\"", "\"0.1.22\""));
        assert_eq!(workspace_version(&bumped), Some("0.1.22"));
        assert!(set_workspace_version("[package]\nversion = \"1.0.0\"\n", v("1.0.1")).is_err());
        assert_eq!(
            workspace_version("[workspace.package]\nversion = \"\"\n"),
            None
        );
    }

    const LOCK: &str = "version = 4\n\n[[package]]\nname = \"alting\"\nversion = \"0.1.21\"\ndependencies = [\n \"tokio-stream\",\n]\n\n[[package]]\nname = \"tokio-stream\"\nversion = \"0.1.17\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";

    #[test]
    fn lock_diff_accepts_only_workspace_versions() {
        let from = v("0.1.21");
        let to = v("0.1.22");
        let bumped = LOCK.replacen("0.1.21", "0.1.22", 1);
        assert!(check_lock_diff(LOCK, &bumped, from, to).is_ok());
        let registry = bumped.replace("0.1.17", "0.1.18");
        assert!(check_lock_diff(LOCK, &registry, from, to).is_err());
        assert!(check_lock_diff(LOCK, LOCK, from, to).is_err());
        let extra = format!("{bumped}\n[[package]]\nname = \"new\"\nversion = \"1.0.0\"\n");
        assert!(check_lock_diff(LOCK, &extra, from, to).is_err());
    }
}
