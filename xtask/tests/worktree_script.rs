use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn script_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../bin/worktree")
}

fn git(dir: &Path, args: &[&str]) -> std::process::Output {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn worktree(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("sh")
        .arg(script_path())
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn env_value(text: &str, key: &str) -> String {
    let prefix = format!("{key}=");
    text.lines()
        .find(|line| line.starts_with(&prefix))
        .unwrap_or_else(|| panic!("missing {key}"))
        .trim_start_matches(&prefix)
        .trim_matches('\'')
        .to_string()
}

fn init_repo(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-b", "main"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "user.name", "test"]);
    fs::write(dir.join("README"), "test\n").unwrap();
    git(dir, &["add", "README"]);
    git(dir, &["commit", "-m", "init"]);
}

#[test]
fn worktree_script_creates_lists_and_removes() {
    let mode = fs::metadata(script_path()).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(mode.mode() & 0o111, 0);
    }

    let help = worktree(Path::new("."), &["help"]);
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout).unwrap();
    assert!(help_text.contains("CARGO_TARGET_DIR"));
    assert!(help_text.contains(".worktree-env"));

    let root = TempDir(
        std::env::temp_dir().join(format!("alting-worktree-test-{}", std::process::id())),
    );
    let _ = fs::remove_dir_all(&root.0);
    init_repo(&root.0);

    let created = worktree(&root.0, &["create", "feature/demo"]);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let created_text = String::from_utf8(created.stdout).unwrap();
    let path = created_text.trim();
    assert_eq!(path.lines().count(), 1);
    assert!(path.ends_with(".worktrees/feature/demo"));
    assert!(Path::new(path).is_dir());

    let again = worktree(&root.0, &["create", "feature/demo"]);
    assert!(again.status.success());
    assert_eq!(String::from_utf8(again.stdout).unwrap(), created_text);

    let env_text = fs::read_to_string(Path::new(path).join(".worktree-env")).unwrap();
    let target = env_value(&env_text, "CARGO_TARGET_DIR");
    assert_eq!(target, format!("{path}/target"));
    assert_eq!(env_value(&env_text, "ALTING_DB"), format!("{path}/alting.db"));
    assert!(env_value(&env_text, "ALTING_CONFIG").starts_with(path));
    let bind = env_value(&env_text, "ALTING_BIND");
    let port: u16 = bind.rsplit(':').next().unwrap().parse().unwrap();
    assert!((20000..30000).contains(&port));
    assert!(env_value(&env_text, "ALTING_URL").ends_with(&format!(":{port}")));
    let ui_port: u16 = env_value(&env_text, "ALTING_AUTOMATION_PORT")
        .parse()
        .unwrap();
    assert!((30000..40000).contains(&ui_port));
    assert_ne!(ui_port, 18088);
    let cargo_config = fs::read_to_string(Path::new(path).join(".cargo/config.toml")).unwrap();
    assert!(cargo_config.contains(&target));

    let listed = worktree(&root.0, &["list"]);
    assert!(listed.status.success());
    let listed_text = String::from_utf8(listed.stdout).unwrap();
    assert!(listed_text.contains("feature/demo"));
    assert!(listed_text.contains(path));

    let removed = worktree(&root.0, &["remove", "feature/demo"]);
    assert!(
        removed.status.success(),
        "{}",
        String::from_utf8_lossy(&removed.stderr)
    );
    assert!(!Path::new(path).exists());
    let branch_still = git(&root.0, &["show-ref", "--verify", "refs/heads/feature/demo"]);
    assert!(branch_still.status.success());

    let removed_again = worktree(&root.0, &["remove", "feature/demo"]);
    assert!(removed_again.status.success());

    let listed_after = worktree(&root.0, &["list"]);
    assert!(listed_after.status.success());
    let listed_after_text = String::from_utf8(listed_after.stdout).unwrap();
    assert!(!listed_after_text.contains("feature/demo"));

    let main_checkout = worktree(&root.0, &["create", "main"]);
    assert!(
        main_checkout.status.success(),
        "{}",
        String::from_utf8_lossy(&main_checkout.stderr)
    );
    let main_path = String::from_utf8(main_checkout.stdout).unwrap();
    let main_path = main_path.trim();
    assert_eq!(
        fs::canonicalize(main_path).unwrap(),
        fs::canonicalize(&root.0).unwrap()
    );
    assert!(!root.0.join(".worktrees/main").exists());

    let remove_main = worktree(&root.0, &["remove", "main"]);
    assert!(!remove_main.status.success());
    assert!(root.0.join("README").exists());
}
