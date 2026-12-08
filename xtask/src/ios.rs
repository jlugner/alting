//! iOS build support: Rust static-library slices for the XCFramework and the
//! `build-ios-app` command that assembles `target/AltingIOS.app` for the iOS Simulator,
//! or (`--device`) a signed `target/AltingIOS-device.app` for a physical iPhone/iPad.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{
    build_xcframework, cargo_bin, DEVELOPER_DIR, configure_swift_env, resolve_version, run_cmd, xml_escape,
};

/// Rust targets bundled into the XCFramework next to the macOS slice.
pub const RUST_TARGETS: [&str; 2] = ["aarch64-apple-ios", "aarch64-apple-ios-sim"];

pub const BUNDLE_ID: &str = "dev.alting.ios";

/// Matches `.iOS(.v17)` in apps/apple/Package.swift.
const MINIMUM_IOS_VERSION: &str = "17.0";

/// Point sizes (and scales) rendered from the master icon into the app bundle.
const ICONS: [(&str, u32); 4] = [
    ("AppIcon60x60@2x.png", 120),
    ("AppIcon60x60@3x.png", 180),
    ("AppIcon76x76@2x~ipad.png", 152),
    ("AppIcon83.5x83.5@2x~ipad.png", 167),
];

pub fn build_core_staticlib(root: &Path, target: &str, release: bool) -> Result<PathBuf, String> {
    let mut cmd = Command::new(cargo_bin());
    cmd.current_dir(root).args([
        "build",
        "-p",
        "alting-core",
        "--lib",
        "--locked",
        "--target",
        target,
    ]);
    if release {
        cmd.arg("--release");
    }
    if std::env::var_os("DEVELOPER_DIR").is_none() {
        cmd.env("DEVELOPER_DIR", DEVELOPER_DIR);
    }
    if std::env::var_os("IPHONEOS_DEPLOYMENT_TARGET").is_none() {
        cmd.env("IPHONEOS_DEPLOYMENT_TARGET", MINIMUM_IOS_VERSION);
    }
    run_cmd(&mut cmd, &format!("cargo build -p alting-core --target {target}"))
        .map_err(|e| format!("{e} (is the target installed? `rustup target add {target}`)"))?;

    let profile_dir = if release { "release" } else { "debug" };
    let lib = root
        .join("target")
        .join(target)
        .join(profile_dir)
        .join("libalting_core.a");
    if !lib.exists() {
        return Err(format!("missing {}", lib.display()));
    }
    Ok(lib)
}

pub fn build_ios_app(root: &Path, release: bool, device: bool) -> Result<(), String> {
    let signing = if device { Some(DeviceSigning::resolve()?) } else { None };
    build_xcframework(root, release, true)?;

    let configuration = if release { "Release" } else { "Debug" };
    let derived_data = root.join("target/ios-derived-data");
    let mut xcodebuild = Command::new("xcodebuild");
    xcodebuild.current_dir(root.join("apps/apple"));
    configure_swift_env(&mut xcodebuild);
    xcodebuild.args([
        "-scheme",
        "AltingIOS",
        "-destination",
        if device { "generic/platform=iOS" } else { "generic/platform=iOS Simulator" },
        "-configuration",
        configuration,
        "-derivedDataPath",
        derived_data.to_str().ok_or("non-UTF8 derived data path")?,
        "ARCHS=arm64",
        "-quiet",
        "build",
    ]);
    run_cmd(&mut xcodebuild, "xcodebuild AltingIOS")?;

    let built_binary = derived_data
        .join("Build/Products")
        .join(format!("{configuration}-{}", if device { "iphoneos" } else { "iphonesimulator" }))
        .join("AltingIOS");
    if !built_binary.exists() {
        return Err(format!("built binary missing at {}", built_binary.display()));
    }

    let app_bundle = root.join(if device { "target/AltingIOS-device.app" } else { "target/AltingIOS.app" });
    if app_bundle.exists() {
        fs::remove_dir_all(&app_bundle)
            .map_err(|e| format!("failed to clean {}: {e}", app_bundle.display()))?;
    }
    fs::create_dir_all(&app_bundle)
        .map_err(|e| format!("failed to create {}: {e}", app_bundle.display()))?;
    fs::copy(&built_binary, app_bundle.join("AltingIOS"))
        .map_err(|e| format!("failed to copy AltingIOS binary: {e}"))?;

    render_icons(root, &app_bundle)?;

    let version = xml_escape(&resolve_version(root));
    let platform = if device { "iPhoneOS" } else { "iPhoneSimulator" };
    fs::write(app_bundle.join("Info.plist"), info_plist(&version, platform))
        .map_err(|e| format!("failed to write Info.plist: {e}"))?;

    let mut codesign = Command::new("codesign");
    codesign.current_dir(root).arg("--force");
    if let Some(signing) = &signing {
        fs::copy(&signing.profile, app_bundle.join("embedded.mobileprovision"))
            .map_err(|e| format!("failed to embed provisioning profile: {e}"))?;
        codesign.args([
            "--sign",
            &signing.identity,
            "--entitlements",
            signing.entitlements.to_str().ok_or("non-UTF8 entitlements path")?,
            "--timestamp=none",
            "--generate-entitlement-der",
        ]);
    } else {
        codesign.args(["--sign", "-"]);
    }
    codesign.arg(app_bundle.to_str().ok_or("non-UTF8 app bundle path")?);
    run_cmd(&mut codesign, "codesign")?;

    if let Some(signing) = &signing {
        println!("Signed with \"{}\" using {}", signing.identity, signing.profile.display());
        println!(
            "Install: xcrun devicectl device install app --device <udid> {}",
            app_bundle.display()
        );
    }

    println!("Built {}", app_bundle.display());
    Ok(())
}

fn render_icons(root: &Path, app_bundle: &Path) -> Result<(), String> {
    let master = root.join("apps/apple/Resources/AppIcon-ios.png");
    if !master.exists() {
        return Err(format!(
            "missing master icon {} (run `swift scripts/generate-icon.swift`; \
             the master icon must be a full-bleed square because iOS applies the mask)",
            master.display()
        ));
    }
    for (name, pixels) in ICONS {
        let mut sips = Command::new("sips");
        sips.args([
            "-z",
            &pixels.to_string(),
            &pixels.to_string(),
            master.to_str().ok_or("non-UTF8 icon path")?,
            "--out",
            app_bundle.join(name).to_str().ok_or("non-UTF8 icon out path")?,
        ]);
        sips.stdout(std::process::Stdio::null());
        run_cmd(&mut sips, "sips (app icon)")?;
    }
    Ok(())
}

/// Signing inputs for a device build: an Apple Development identity and a provisioning profile
/// whose app ID covers `BUNDLE_ID`. Create the profile once by building any Xcode app target with
/// this bundle ID and automatic signing (Xcode stores it under UserData/Provisioning Profiles).
struct DeviceSigning {
    identity: String,
    profile: PathBuf,
    entitlements: PathBuf,
}

impl DeviceSigning {
    fn resolve() -> Result<Self, String> {
        let identity = std::env::var("ALTING_IOS_SIGN_IDENTITY").unwrap_or_else(|_| "Apple Development".into());
        let scratch = std::env::temp_dir().join(format!("alting-ios-signing-{}", std::process::id()));
        fs::create_dir_all(&scratch).map_err(|e| format!("failed to create {}: {e}", scratch.display()))?;

        let candidates: Vec<PathBuf> = match std::env::var_os("ALTING_IOS_PROFILE") {
            Some(path) => vec![PathBuf::from(path)],
            None => {
                let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?);
                [
                    "Library/Developer/Xcode/UserData/Provisioning Profiles",
                    "Library/MobileDevice/Provisioning Profiles",
                ]
                .iter()
                .filter_map(|dir| fs::read_dir(home.join(dir)).ok())
                .flatten()
                .filter_map(|entry| entry.ok().map(|e| e.path()))
                .filter(|path| path.extension().is_some_and(|ext| ext == "mobileprovision"))
                .collect()
            }
        };

        let mut best: Option<(bool, String, PathBuf, PathBuf)> = None;
        for (index, profile) in candidates.iter().enumerate() {
            let decoded = scratch.join(format!("profile-{index}.plist"));
            let mut cms = Command::new("security");
            cms.args(["cms", "-D", "-i"]).arg(profile).arg("-o").arg(&decoded);
            cms.stderr(std::process::Stdio::null());
            if !cms.status().is_ok_and(|s| s.success()) {
                continue;
            }
            let Some(app_id) = plist_raw(&decoded, "Entitlements.application-identifier") else { continue };
            let Some(expires) = plist_raw(&decoded, "ExpirationDate") else { continue };
            let (_, id) = app_id.split_once('.').unwrap_or(("", &app_id));
            let exact = id == BUNDLE_ID;
            if !(exact || id == "*") || expires.as_str() < now_iso8601().as_str() {
                continue;
            }
            let entitlements = scratch.join(format!("entitlements-{index}.plist"));
            let mut extract = Command::new("plutil");
            extract.args(["-extract", "Entitlements", "xml1", "-o"]).arg(&entitlements).arg(&decoded);
            if !extract.status().is_ok_and(|s| s.success()) {
                continue;
            }
            let better = match &best {
                None => true,
                Some((best_exact, best_expires, _, _)) => prefer_exact_bundle_id_then_latest_expiry(
                    exact,
                    &expires,
                    *best_exact,
                    best_expires,
                ),
            };
            if better {
                best = Some((exact, expires, profile.clone(), entitlements));
            }
        }

        let (_, _, profile, entitlements) = best.ok_or_else(|| {
            format!(
                "no valid provisioning profile for {BUNDLE_ID}. Build any Xcode app target with bundle ID \
                 {BUNDLE_ID} and automatic signing once (or set ALTING_IOS_PROFILE=<path>)."
            )
        })?;
        Ok(Self { identity, profile, entitlements })
    }
}

fn prefer_exact_bundle_id_then_latest_expiry(
    exact: bool,
    expires: &str,
    best_exact: bool,
    best_expires: &str,
) -> bool {
    (exact, expires) > (best_exact, best_expires)
}

fn plist_raw(plist: &Path, key_path: &str) -> Option<String> {
    let output = Command::new("plutil").args(["-extract", key_path, "raw", "-o", "-"]).arg(plist).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn now_iso8601() -> String {
    Command::new("date")
        .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn info_plist(version: &str, platform: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Alting</string>
    <key>CFBundleExecutable</key>
    <string>AltingIOS</string>
    <key>CFBundleIdentifier</key>
    <string>{BUNDLE_ID}</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Alting</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>{version}</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>CFBundleSupportedPlatforms</key>
    <array>
        <string>{platform}</string>
    </array>
    <key>CFBundleIcons</key>
    <dict>
        <key>CFBundlePrimaryIcon</key>
        <dict>
            <key>CFBundleIconFiles</key>
            <array>
                <string>AppIcon60x60</string>
            </array>
            <key>CFBundleIconName</key>
            <string>AppIcon</string>
        </dict>
    </dict>
    <key>CFBundleIcons~ipad</key>
    <dict>
        <key>CFBundlePrimaryIcon</key>
        <dict>
            <key>CFBundleIconFiles</key>
            <array>
                <string>AppIcon60x60</string>
                <string>AppIcon76x76</string>
                <string>AppIcon83.5x83.5</string>
            </array>
            <key>CFBundleIconName</key>
            <string>AppIcon</string>
        </dict>
    </dict>
    <key>LSRequiresIPhoneOS</key>
    <true/>
    <key>MinimumOSVersion</key>
    <string>{MINIMUM_IOS_VERSION}</string>
    <key>UIDeviceFamily</key>
    <array>
        <integer>1</integer>
        <integer>2</integer>
    </array>
    <key>UILaunchScreen</key>
    <dict/>
    <key>UIApplicationSupportsIndirectInputEvents</key>
    <true/>
    <key>UISupportedInterfaceOrientations</key>
    <array>
        <string>UIInterfaceOrientationPortrait</string>
        <string>UIInterfaceOrientationLandscapeLeft</string>
        <string>UIInterfaceOrientationLandscapeRight</string>
    </array>
    <key>UISupportedInterfaceOrientations~ipad</key>
    <array>
        <string>UIInterfaceOrientationPortrait</string>
        <string>UIInterfaceOrientationPortraitUpsideDown</string>
        <string>UIInterfaceOrientationLandscapeLeft</string>
        <string>UIInterfaceOrientationLandscapeRight</string>
    </array>
    <key>NSAppTransportSecurity</key>
    <dict>
        <key>NSAllowsArbitraryLoads</key>
        <true/>
        <key>NSAllowsLocalNetworking</key>
        <true/>
    </dict>
    <key>NSLocalNetworkUsageDescription</key>
    <string>Alting connects to self-hosted team servers on your local network.</string>
    <key>NSPhotoLibraryAddUsageDescription</key>
    <string>Alting saves shared images to your photo library when you ask it to.</string>
</dict>
</plist>
"#
    )
}
