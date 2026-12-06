//! Boots an iOS Simulator headlessly (no Simulator.app window), installs AltingIOS, and launches
//! it with the automation server enabled. The Simulator shares the host loopback interface, so
//! the app's automation server is reachable at 127.0.0.1:<port> just like AltingMac's.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

pub const DEFAULT_APP: &str = "target/AltingIOS.app";
const BUNDLE_ID: &str = "dev.alting.ios";
const DEVELOPER_DIR: &str = "/Applications/Xcode.app/Contents/Developer";

struct Simulator {
    udid: String,
    name: String,
    runtime: String,
    booted: bool,
}

pub fn launch(
    app: &Path,
    port: u16,
    data_dir: Option<&Path>,
    requested: Option<&str>,
    log_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    if !app.join("Info.plist").exists() {
        return Err(format!(
            "AltingIOS app bundle not found at '{}' (run `cargo run -p xtask -- build-ios-app` or pass --app-bin)",
            app.display()
        )
        .into());
    }

    let simulator = resolve_simulator(requested)?;
    eprintln!(
        "Using simulator {} ({}, {})",
        simulator.name, simulator.runtime, simulator.udid
    );
    if !simulator.booted {
        simctl(&["bootstatus", &simulator.udid, "-b"])?;
    }
    simctl(&["install", &simulator.udid, &app.to_string_lossy()])?;

    // simctl's --stdout/--stderr don't capture reliably, so the app appends to --log-file itself.
    std::fs::File::create(log_path)?;
    let log = absolute(log_path).to_string_lossy().into_owned();
    let port_arg = port.to_string();
    let mut args = vec![
        "launch",
        "--terminate-running-process",
        &simulator.udid,
        BUNDLE_ID,
        "--automation-port",
        &port_arg,
        "--log-file",
        &log,
    ];
    let data_dir_arg = data_dir.map(|dir| absolute(dir).to_string_lossy().into_owned());
    if let Some(dir) = &data_dir_arg {
        std::fs::create_dir_all(dir)?;
        args.extend(["--data-dir", dir]);
    }
    simctl(&args)?;
    Ok(())
}

fn resolve_simulator(requested: Option<&str>) -> Result<Simulator, Box<dyn std::error::Error>> {
    let output = simctl(&["list", "devices", "available", "--json"])?;
    let parsed: Value = serde_json::from_str(&output)?;
    let mut simulators = Vec::new();
    if let Some(runtimes) = parsed.get("devices").and_then(Value::as_object) {
        for (runtime, devices) in runtimes {
            if !runtime.contains("iOS") {
                continue;
            }
            for device in devices.as_array().into_iter().flatten() {
                let field = |key: &str| device.get(key).and_then(Value::as_str).unwrap_or_default();
                simulators.push(Simulator {
                    udid: field("udid").to_string(),
                    name: field("name").to_string(),
                    runtime: runtime.rsplit('.').next().unwrap_or(runtime).to_string(),
                    booted: field("state") == "Booted",
                });
            }
        }
    }
    // Newest runtime first so the default lands on the latest iPhone.
    simulators.sort_by(|a, b| b.runtime.cmp(&a.runtime));

    let found = match requested {
        Some(wanted) => simulators
            .iter()
            .filter(|sim| sim.udid == wanted || sim.name.eq_ignore_ascii_case(wanted))
            .max_by_key(|sim| sim.booted),
        None => simulators
            .iter()
            .find(|sim| sim.booted)
            .or_else(|| simulators.iter().find(|sim| sim.name.starts_with("iPhone"))),
    };
    let Some(found) = found else {
        let names: Vec<_> = simulators.iter().map(|sim| sim.name.as_str()).collect();
        return Err(format!(
            "no iOS simulator matches {} (available: {})",
            requested.unwrap_or("the default"),
            names.join(", ")
        )
        .into());
    };
    Ok(Simulator {
        udid: found.udid.clone(),
        name: found.name.clone(),
        runtime: found.runtime.clone(),
        booted: found.booted,
    })
}

fn simctl(args: &[&str]) -> Result<String, Box<dyn std::error::Error>> {
    let mut cmd = Command::new("xcrun");
    cmd.arg("simctl").args(args);
    if std::env::var_os("DEVELOPER_DIR").is_none() {
        cmd.env("DEVELOPER_DIR", DEVELOPER_DIR);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("failed to run xcrun simctl: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "xcrun simctl {} failed: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn absolute(path: &Path) -> std::path::PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}
