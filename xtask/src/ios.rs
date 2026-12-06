//! iOS build support: Rust static-library slices for the XCFramework and the
//! `build-ios-app` command that assembles `target/AltingIOS.app` for the iOS Simulator.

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
        "--offline",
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

pub fn build_ios_app(root: &Path, release: bool) -> Result<(), String> {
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
        "generic/platform=iOS Simulator",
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
        .join(format!("{configuration}-iphonesimulator"))
        .join("AltingIOS");
    if !built_binary.exists() {
        return Err(format!("built binary missing at {}", built_binary.display()));
    }

    let app_bundle = root.join("target/AltingIOS.app");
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
    fs::write(app_bundle.join("Info.plist"), info_plist(&version))
        .map_err(|e| format!("failed to write Info.plist: {e}"))?;

    let mut codesign = Command::new("codesign");
    codesign.current_dir(root).args([
        "--force",
        "--sign",
        "-",
        app_bundle.to_str().ok_or("non-UTF8 app bundle path")?,
    ]);
    run_cmd(&mut codesign, "codesign")?;

    println!("Built {}", app_bundle.display());
    Ok(())
}

fn render_icons(root: &Path, app_bundle: &Path) -> Result<(), String> {
    let master = root.join("apps/apple/Resources/AppIcon-preview.png");
    if !master.exists() {
        return Err(format!("missing master icon {}", master.display()));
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

fn info_plist(version: &str) -> String {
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
        <string>iPhoneSimulator</string>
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
