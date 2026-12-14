use std::env;
use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};

mod comments;
mod ios;

const DEVELOPER_DIR: &str = "/Applications/Xcode.app/Contents/Developer";
const SWIFT_BINDINGS: &str = "apps/apple/Sources/AltingFFI/alting_core.swift";
const SWIFT_OUT: &str = "target/uniffi-swift";
const USAGE: &str = "Usage: cargo run -p xtask -- <build-xcframework|build-mac-app|build-dmg|build-ios-app|generate-bindings|check-bindings|check-comments> [--release] [--disable-sandbox] [--ios] [--device]";

#[derive(Debug, Clone, Copy, Default)]
struct BuildOptions {
    release: bool,
    disable_sandbox: bool,
    ios: bool,
    device: bool,
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask manifest should live in workspace root")
        .to_path_buf()
}

fn cargo_bin() -> String {
    env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}

fn run_cmd(cmd: &mut Command, label: &str) -> Result<(), String> {
    let status = cmd
        .status()
        .map_err(|e| format!("failed to launch {label}: {e}"))?;
    if !status.success() {
        return Err(format!("{label} exited with status {status}"));
    }
    Ok(())
}

fn run_cmd_capture(cmd: &mut Command, label: &str) -> Result<String, String> {
    let output = cmd
        .output()
        .map_err(|e| format!("failed to launch {label}: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "{label} exited with status {}: {stderr}",
            output.status
        ));
    }
    String::from_utf8(output.stdout)
        .map(|s| s.trim().to_string())
        .map_err(|e| format!("invalid UTF-8 output from {label}: {e}"))
}

fn configure_swift_env(cmd: &mut Command) {
    if env::var_os("DEVELOPER_DIR").is_none() {
        cmd.env("DEVELOPER_DIR", DEVELOPER_DIR);
    }
    if env::var_os("TMPDIR").is_none() {
        cmd.env("TMPDIR", "/tmp");
    }
    if env::var_os("CLANG_MODULE_CACHE_PATH").is_none() {
        let _ = fs::create_dir_all("/tmp/clang-cache");
        cmd.env("CLANG_MODULE_CACHE_PATH", "/tmp/clang-cache");
    }
    if env::var_os("SWIFT_MODULECACHE_PATH").is_none() {
        let _ = fs::create_dir_all("/tmp/swift-module-cache");
        cmd.env("SWIFT_MODULECACHE_PATH", "/tmp/swift-module-cache");
    }
}

fn resolve_version(root: &Path) -> String {
    if let Ok(raw) = env::var("ALTING_RELEASE_VERSION") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    let cargo_toml = root.join("Cargo.toml");
    if let Ok(contents) = fs::read_to_string(cargo_toml) {
        let mut in_workspace_package = false;
        for line in contents.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                in_workspace_package = trimmed == "[workspace.package]";
                continue;
            }
            if !in_workspace_package || trimmed.starts_with('#') {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("version") {
                let rest = rest.trim_start();
                if let Some(val) = rest.strip_prefix('=') {
                    let val = val.trim();
                    if let Some(unquoted) = val
                        .strip_prefix('"')
                        .and_then(|s| s.split('"').next())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        return unquoted.to_string();
                    }
                }
            }
        }
    }

    "0.1.0".to_string()
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn generate_swift_bindings(root: &Path, release: bool, out_dir: &Path) -> Result<PathBuf, String> {
    let mut build_cmd = Command::new(cargo_bin());
    build_cmd
        .current_dir(root)
        .args(["build", "-p", "alting-core", "--locked"]);
    if release {
        build_cmd.arg("--release");
    }
    run_cmd(&mut build_cmd, "cargo build -p alting-core")?;

    let profile_dir = if release { "release" } else { "debug" };
    let target_dir = root.join("target").join(profile_dir);
    let library_path = target_dir.join(format!("{DLL_PREFIX}alting_core{DLL_SUFFIX}"));
    let bindgen_bin = target_dir.join("uniffi-bindgen");

    if !library_path.exists() {
        return Err(format!("missing {}", library_path.display()));
    }
    if !bindgen_bin.exists() {
        return Err(format!("missing {}", bindgen_bin.display()));
    }

    if out_dir.exists() {
        fs::remove_dir_all(out_dir)
            .map_err(|e| format!("failed to clean {}: {e}", out_dir.display()))?;
    }
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("failed to create {}: {e}", out_dir.display()))?;

    let mut bindgen_cmd = Command::new(&bindgen_bin);
    bindgen_cmd.current_dir(root).args([
        "generate",
        "--library",
        library_path.to_str().ok_or("non-UTF8 library path")?,
        "--language",
        "swift",
        "--no-format",
        "--out-dir",
        out_dir.to_str().ok_or("non-UTF8 out_dir path")?,
    ]);
    run_cmd(&mut bindgen_cmd, "uniffi-bindgen generate")?;
    Ok(target_dir)
}

fn regenerate_bindings(root: &Path, release: bool) -> Result<PathBuf, String> {
    let swift_out = root.join(SWIFT_OUT);
    let target_dir = generate_swift_bindings(root, release, &swift_out)?;
    let swift_dest = root.join(SWIFT_BINDINGS);
    if let Some(parent) = swift_dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    fs::copy(swift_out.join("alting_core.swift"), &swift_dest)
        .map_err(|e| format!("failed to copy {}: {e}", swift_dest.display()))?;
    println!("Generated {}", swift_dest.display());
    Ok(target_dir)
}

fn bindings_drift(committed: &str, generated: &str) -> Option<String> {
    if committed == generated {
        return None;
    }
    let mut committed_lines = committed.lines();
    let mut generated_lines = generated.lines();
    let mut line = 1;
    loop {
        match (committed_lines.next(), generated_lines.next()) {
            (Some(c), Some(g)) if c == g => line += 1,
            (Some(c), Some(g)) => {
                return Some(format!(
                    "line {line} differs\n  committed: {c}\n  generated: {g}"
                ))
            }
            (Some(c), None) => {
                return Some(format!("line {line} is only in the committed file: {c}"))
            }
            (None, Some(g)) => {
                return Some(format!("line {line} is only in the generated file: {g}"))
            }
            (None, None) => return Some("line endings differ".to_string()),
        }
    }
}

fn check_bindings(root: &Path) -> Result<(), String> {
    let check_out = root.join("target/uniffi-swift-check");
    generate_swift_bindings(root, false, &check_out)?;
    let generated_path = check_out.join("alting_core.swift");
    let generated = fs::read_to_string(&generated_path)
        .map_err(|e| format!("failed to read {}: {e}", generated_path.display()))?;
    let committed_path = root.join(SWIFT_BINDINGS);
    let committed = fs::read_to_string(&committed_path)
        .map_err(|e| format!("failed to read {}: {e}", committed_path.display()))?;
    match bindings_drift(&committed, &generated) {
        None => {
            println!("{SWIFT_BINDINGS} matches alting-core");
            Ok(())
        }
        Some(detail) => Err(format!(
            "{SWIFT_BINDINGS} is stale against alting-core: {detail}\nRegenerate it with `cargo run -p xtask -- generate-bindings` and commit the result."
        )),
    }
}

fn build_xcframework(root: &Path, release: bool, include_ios: bool) -> Result<(), String> {
    let target_dir = regenerate_bindings(root, release)?;
    let swift_out = root.join(SWIFT_OUT);
    let staticlib_path = target_dir.join("libalting_core.a");
    if !staticlib_path.exists() {
        return Err(format!("missing {}", staticlib_path.display()));
    }

    let headers_dir = root.join("target/uniffi-headers");
    if headers_dir.exists() {
        fs::remove_dir_all(&headers_dir)
            .map_err(|e| format!("failed to clean {}: {e}", headers_dir.display()))?;
    }
    fs::create_dir_all(&headers_dir)
        .map_err(|e| format!("failed to create {}: {e}", headers_dir.display()))?;

    let generated_header = swift_out.join("alting_coreFFI.h");
    let generated_modulemap = swift_out.join("alting_coreFFI.modulemap");

    fs::copy(&generated_header, headers_dir.join("alting_coreFFI.h"))
        .map_err(|e| format!("failed to copy header: {e}"))?;
    fs::copy(&generated_modulemap, headers_dir.join("module.modulemap"))
        .map_err(|e| format!("failed to copy modulemap: {e}"))?;

    let artifacts_dir = root.join("apps/apple/Artifacts");
    fs::create_dir_all(&artifacts_dir)
        .map_err(|e| format!("failed to create {}: {e}", artifacts_dir.display()))?;
    let xcframework_path = artifacts_dir.join("AltingCoreFFI.xcframework");
    if xcframework_path.exists() {
        fs::remove_dir_all(&xcframework_path)
            .map_err(|e| format!("failed to remove {}: {e}", xcframework_path.display()))?;
    }

    let mut libraries = vec![staticlib_path.clone()];
    if include_ios {
        for target in ios::RUST_TARGETS {
            libraries.push(ios::build_core_staticlib(root, target, release)?);
        }
    }

    let headers_str = headers_dir.to_str().ok_or("non-UTF8 headers_dir path")?;
    let mut xcb_cmd = Command::new("xcodebuild");
    xcb_cmd.current_dir(root);
    if env::var_os("DEVELOPER_DIR").is_none() {
        xcb_cmd.env("DEVELOPER_DIR", DEVELOPER_DIR);
    }
    xcb_cmd.arg("-create-xcframework");
    for library in &libraries {
        xcb_cmd.args([
            "-library",
            library.to_str().ok_or("non-UTF8 staticlib path")?,
            "-headers",
            headers_str,
        ]);
    }
    xcb_cmd.args([
        "-output",
        xcframework_path
            .to_str()
            .ok_or("non-UTF8 xcframework path")?,
    ]);
    run_cmd(&mut xcb_cmd, "xcodebuild -create-xcframework")?;

    println!("Generated {}", xcframework_path.display());
    Ok(())
}

fn swift_build_args(package_str: &str, opts: BuildOptions, show_bin_path: bool) -> Vec<String> {
    let mut args = vec![
        "build".to_string(),
        "--package-path".to_string(),
        package_str.to_string(),
        "--product".to_string(),
        "AltingMac".to_string(),
    ];
    if opts.release {
        args.push("-c".to_string());
        args.push("release".to_string());
    }
    if opts.disable_sandbox {
        args.push("--disable-sandbox".to_string());
    }
    if show_bin_path {
        args.push("--show-bin-path".to_string());
    }
    args
}

fn build_mac_app(root: &Path, opts: BuildOptions) -> Result<(), String> {
    build_xcframework(root, opts.release, opts.ios)?;

    let package_path = root.join("apps/apple");
    let package_str = package_path.to_str().ok_or("non-UTF8 package path")?;

    let mut swift_build = Command::new("swift");
    swift_build.current_dir(root);
    configure_swift_env(&mut swift_build);
    swift_build.args(swift_build_args(package_str, opts, false));
    run_cmd(&mut swift_build, "swift build AltingMac")?;

    let mut bin_path_cmd = Command::new("swift");
    bin_path_cmd.current_dir(root);
    configure_swift_env(&mut bin_path_cmd);
    bin_path_cmd.args(swift_build_args(package_str, opts, true));
    let bin_dir = run_cmd_capture(&mut bin_path_cmd, "swift build --show-bin-path")?;
    let built_binary = PathBuf::from(bin_dir).join("AltingMac");
    if !built_binary.exists() {
        return Err(format!(
            "built binary missing at {}",
            built_binary.display()
        ));
    }

    let app_bundle = root.join("target/Alting.app");
    if app_bundle.exists() {
        fs::remove_dir_all(&app_bundle)
            .map_err(|e| format!("failed to clean {}: {e}", app_bundle.display()))?;
    }
    let contents_dir = app_bundle.join("Contents");
    let macos_dir = contents_dir.join("MacOS");
    let resources_dir = contents_dir.join("Resources");
    fs::create_dir_all(&macos_dir)
        .map_err(|e| format!("failed to create {}: {e}", macos_dir.display()))?;
    fs::create_dir_all(&resources_dir)
        .map_err(|e| format!("failed to create {}: {e}", resources_dir.display()))?;

    fs::copy(&built_binary, macos_dir.join("AltingMac"))
        .map_err(|e| format!("failed to copy AltingMac binary: {e}"))?;

    let icns_src = root.join("apps/apple/Resources/AppIcon.icns");
    let icon_script = root.join("scripts/generate-icon.swift");
    if !icns_src.exists() && icon_script.exists() {
        let mut gen_icon = Command::new("swift");
        gen_icon.current_dir(root);
        configure_swift_env(&mut gen_icon);
        gen_icon.arg(icon_script.to_str().ok_or("non-UTF8 icon script path")?);
        run_cmd(&mut gen_icon, "swift scripts/generate-icon.swift")?;
    }
    if icns_src.exists() {
        fs::copy(&icns_src, resources_dir.join("AppIcon.icns"))
            .map_err(|e| format!("failed to copy AppIcon.icns: {e}"))?;
    }

    let version = resolve_version(root);
    let escaped_version = xml_escape(&version);
    let info_plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Alting</string>
    <key>CFBundleExecutable</key>
    <string>AltingMac</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>dev.alting.mac</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Alting</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>{escaped_version}</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSPrincipalClass</key>
    <string>NSApplication</string>
</dict>
</plist>
"#
    );
    fs::write(contents_dir.join("Info.plist"), info_plist)
        .map_err(|e| format!("failed to write Info.plist: {e}"))?;

    let app_bundle_str = app_bundle.to_str().ok_or("non-UTF8 app_bundle path")?;
    let signing_identity = env::var("APPLE_SIGNING_IDENTITY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "-");

    let mut codesign = Command::new("codesign");
    codesign.current_dir(root);
    if let Some(identity) = signing_identity {
        codesign.args([
            "--force",
            "--deep",
            "--options",
            "runtime",
            "--sign",
            &identity,
            app_bundle_str,
        ]);
    } else {
        codesign.args(["--force", "--deep", "--sign", "-", app_bundle_str]);
    }
    run_cmd(&mut codesign, "codesign")?;

    println!("Built {}", app_bundle.display());
    Ok(())
}

fn build_dmg(root: &Path, opts: BuildOptions) -> Result<(), String> {
    build_mac_app(root, opts)?;

    let version = resolve_version(root);
    let app_bundle = root.join("target/Alting.app");
    let releases_dir = root.join("target/releases");
    fs::create_dir_all(&releases_dir)
        .map_err(|e| format!("failed to create {}: {e}", releases_dir.display()))?;

    let zip_filename = format!("Alting-{version}-macos.zip");
    let zip_path = releases_dir.join(&zip_filename);
    if zip_path.exists() {
        fs::remove_file(&zip_path)
            .map_err(|e| format!("failed to remove old {}: {e}", zip_path.display()))?;
    }

    let mut ditto_zip = Command::new("/usr/bin/ditto");
    ditto_zip.current_dir(root).args([
        "-c",
        "-k",
        "--sequesterRsrc",
        "--keepParent",
        app_bundle.to_str().ok_or("non-UTF8 app_bundle path")?,
        zip_path.to_str().ok_or("non-UTF8 zip_path")?,
    ]);
    run_cmd(&mut ditto_zip, "/usr/bin/ditto (zip)")?;

    let mut shasum_cmd = Command::new("/usr/bin/shasum");
    shasum_cmd
        .current_dir(root)
        .args(["-a", "256", zip_path.to_str().ok_or("non-UTF8 zip_path")?]);
    let shasum_out = run_cmd_capture(&mut shasum_cmd, "/usr/bin/shasum -a 256")?;
    let zip_sha256 = shasum_out
        .split_whitespace()
        .next()
        .filter(|s| s.len() == 64)
        .ok_or_else(|| format!("unexpected shasum output: {shasum_out}"))?
        .to_string();

    let staging_dir = root.join("target/dmg-staging");
    if staging_dir.exists() {
        fs::remove_dir_all(&staging_dir)
            .map_err(|e| format!("failed to clean {}: {e}", staging_dir.display()))?;
    }
    fs::create_dir_all(&staging_dir)
        .map_err(|e| format!("failed to create {}: {e}", staging_dir.display()))?;

    let staged_app = staging_dir.join("Alting.app");
    let mut ditto_stage = Command::new("/usr/bin/ditto");
    ditto_stage.current_dir(root).args([
        app_bundle.to_str().ok_or("non-UTF8 app_bundle path")?,
        staged_app.to_str().ok_or("non-UTF8 staged_app path")?,
    ]);
    run_cmd(&mut ditto_stage, "/usr/bin/ditto (dmg staging)")?;

    symlink("/Applications", staging_dir.join("Applications"))
        .map_err(|e| format!("failed to create /Applications symlink: {e}"))?;

    let dmg_filename = format!("Alting-{version}.dmg");
    let dmg_path = releases_dir.join(&dmg_filename);
    let mut hdiutil = Command::new("/usr/bin/hdiutil");
    hdiutil.current_dir(root).args([
        "create",
        "-volname",
        "Alting",
        "-srcfolder",
        staging_dir.to_str().ok_or("non-UTF8 staging_dir path")?,
        "-ov",
        "-format",
        "UDZO",
        dmg_path.to_str().ok_or("non-UTF8 dmg_path")?,
    ]);
    let hdiutil_res = run_cmd(&mut hdiutil, "/usr/bin/hdiutil create");
    let _ = fs::remove_dir_all(&staging_dir);
    hdiutil_res?;

    let latest_dmg_path = releases_dir.join("Alting-latest.dmg");
    fs::copy(&dmg_path, &latest_dmg_path)
        .map_err(|e| format!("failed to copy {}: {e}", latest_dmg_path.display()))?;

    let pub_date = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let notes = format!("Alting macOS Desktop Client ({version})");
    let zip_url = format!("/api/v1/releases/download/{zip_filename}");
    let dmg_url = format!("/api/v1/releases/download/{dmg_filename}");

    let manifest_json = format!(
        "{{\n  \"version\": {},\n  \"notes\": {},\n  \"pub_date\": {},\n  \"sha256\": {},\n  \"zip_filename\": {},\n  \"dmg_filename\": {},\n  \"zip_url\": {},\n  \"dmg_url\": {}\n}}\n",
        json_escape(&version),
        json_escape(&notes),
        pub_date,
        json_escape(&zip_sha256),
        json_escape(&zip_filename),
        json_escape(&dmg_filename),
        json_escape(&zip_url),
        json_escape(&dmg_url),
    );
    let manifest_path = releases_dir.join("latest.json");
    fs::write(&manifest_path, manifest_json)
        .map_err(|e| format!("failed to write {}: {e}", manifest_path.display()))?;

    println!("Packaged {}", zip_path.display());
    println!("Packaged {}", dmg_path.display());
    println!("Wrote {}", manifest_path.display());
    Ok(())
}

fn parse_flags(flags: &[String]) -> Result<BuildOptions, String> {
    let mut opts = BuildOptions::default();
    for flag in flags {
        match flag.as_str() {
            "--release" => opts.release = true,
            "--disable-sandbox" => opts.disable_sandbox = true,
            "--ios" => opts.ios = true,
            "--device" => opts.device = true,
            other => return Err(format!("unknown flag: {other}")),
        }
    }
    Ok(opts)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let root = workspace_root();

    if args.first().map(String::as_str) == Some("check-comments") {
        if args.len() != 1 {
            eprintln!("Usage: cargo run -p xtask -- check-comments");
            return ExitCode::from(2);
        }
        return comments::run(&root);
    }

    let Some(subcommand) = args.first().map(|s| s.as_str()) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    let opts = match parse_flags(&args[1..]) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("xtask error: {err}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    let result = match subcommand {
        "build-xcframework" => build_xcframework(&root, opts.release, opts.ios),
        "build-mac-app" => build_mac_app(&root, opts),
        "build-dmg" => build_dmg(&root, opts),
        "build-ios-app" => ios::build_ios_app(&root, opts.release, opts.device),
        "generate-bindings" => regenerate_bindings(&root, opts.release).map(|_| ()),
        "check-bindings" => check_bindings(&root),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    if let Err(err) = result {
        eprintln!("xtask error: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::bindings_drift;

    #[test]
    fn identical_bindings_have_no_drift() {
        assert_eq!(bindings_drift("a\nb\n", "a\nb\n"), None);
    }

    #[test]
    fn changed_line_is_reported_with_both_sides() {
        assert_eq!(
            bindings_drift("a\nold\nc\n", "a\nnew\nc\n").as_deref(),
            Some("line 2 differs\n  committed: old\n  generated: new")
        );
    }

    #[test]
    fn missing_and_extra_lines_are_reported() {
        assert_eq!(
            bindings_drift("a\n", "a\nadded\n").as_deref(),
            Some("line 2 is only in the generated file: added")
        );
        assert_eq!(
            bindings_drift("a\nremoved\n", "a\n").as_deref(),
            Some("line 2 is only in the committed file: removed")
        );
    }

    #[test]
    fn line_ending_only_drift_is_still_drift() {
        assert_eq!(
            bindings_drift("a\n", "a").as_deref(),
            Some("line endings differ")
        );
    }
}
