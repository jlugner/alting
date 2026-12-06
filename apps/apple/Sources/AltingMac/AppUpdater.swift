import AppKit
import CryptoKit
import Foundation
import Observation
import SwiftUI

struct ReleaseManifest: Codable, Sendable, Equatable {
    let version: String
    let notes: String
    let pubDate: Int64
    let sha256: String
    let zipUrl: String
    let dmgUrl: String?

    enum CodingKeys: String, CodingKey {
        case version
        case notes
        case pubDate = "pub_date"
        case sha256
        case zipUrl = "zip_url"
        case dmgUrl = "dmg_url"
    }
}

@MainActor
@Observable
final class AppUpdater {
    var currentVersion: String
    var isChecking = false
    var isInstalling = false
    var availableRelease: ReleaseManifest?
    var statusMessage: String?
    var errorMessage: String?

    @ObservationIgnored var onPrepareForRelaunch: (() -> Void)?
    private var lastCheckedFeedUrl: String?

    init() {
        let rawVersion = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String
        let trimmed = rawVersion?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        self.currentVersion = trimmed.isEmpty ? "0.1.0" : trimmed
    }

    static func isRemoteVersionNewer(remote: String, current: String) -> Bool {
        let remoteParts = normalizedVersionComponents(remote)
        let currentParts = normalizedVersionComponents(current)
        let count = max(remoteParts.count, currentParts.count)
        guard count > 0 else { return false }

        for index in 0..<count {
            let r = index < remoteParts.count ? remoteParts[index] : 0
            let c = index < currentParts.count ? currentParts[index] : 0
            if r > c { return true }
            if r < c { return false }
        }
        return false
    }

    private static func normalizedVersionComponents(_ raw: String) -> [Int] {
        var cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.hasPrefix("v") || cleaned.hasPrefix("V") {
            cleaned.removeFirst()
        }
        if let dashIndex = cleaned.firstIndex(of: "-") {
            cleaned = String(cleaned[..<dashIndex])
        }
        if let plusIndex = cleaned.firstIndex(of: "+") {
            cleaned = String(cleaned[..<plusIndex])
        }
        return cleaned
            .split(separator: ".", omittingEmptySubsequences: false)
            .map { Int($0.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 0 }
    }

    func resolvedFeedURL(serverUrl: String?) -> URL? {
        if let envFeed = ProcessInfo.processInfo.environment["ALTING_UPDATE_FEED_URL"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
           !envFeed.isEmpty {
            return URL(string: envFeed)
        }

        guard let rawServer = serverUrl?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServer.isEmpty else {
            return nil
        }

        let trimmedBase = rawServer.hasSuffix("/")
            ? String(rawServer.dropLast())
            : rawServer
        return URL(string: "\(trimmedBase)/api/v1/releases/latest")
    }

    func checkForUpdates(serverUrl: String?, userInitiated: Bool) async {
        guard !isChecking && !isInstalling else { return }

        guard let feedUrl = resolvedFeedURL(serverUrl: serverUrl) else {
            if userInitiated {
                statusMessage = nil
                errorMessage = "Connect to an Alting server to check for updates."
            }
            return
        }

        if !userInitiated && lastCheckedFeedUrl == feedUrl.absoluteString {
            return
        }

        isChecking = true
        defer { isChecking = false }

        if userInitiated {
            errorMessage = nil
            statusMessage = nil
        }

        var request = URLRequest(url: feedUrl, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 15)
        request.setValue("application/json", forHTTPHeaderField: "Accept")

        do {
            let (data, response) = try await URLSession.shared.data(for: request)
            if let http = response as? HTTPURLResponse {
                if http.statusCode == 404 {
                    lastCheckedFeedUrl = feedUrl.absoluteString
                    availableRelease = nil
                    if userInitiated {
                        errorMessage = nil
                        statusMessage = "Alting v\(currentVersion) is up to date."
                    }
                    return
                }
                guard (200..<300).contains(http.statusCode) else {
                    if userInitiated {
                        errorMessage = "Update check failed (HTTP \(http.statusCode))."
                    }
                    return
                }
            }

            let manifest = try JSONDecoder().decode(ReleaseManifest.self, from: data)
            lastCheckedFeedUrl = feedUrl.absoluteString

            let resolvedZip = Self.resolveAssetURL(manifest.zipUrl, relativeTo: feedUrl)
            let resolvedDmg = manifest.dmgUrl.map { Self.resolveAssetURL($0, relativeTo: feedUrl) }
            let resolvedManifest = ReleaseManifest(
                version: manifest.version,
                notes: manifest.notes,
                pubDate: manifest.pubDate,
                sha256: manifest.sha256,
                zipUrl: resolvedZip,
                dmgUrl: resolvedDmg
            )

            if Self.isRemoteVersionNewer(remote: resolvedManifest.version, current: currentVersion) {
                availableRelease = resolvedManifest
                errorMessage = nil
                statusMessage = nil
            } else {
                availableRelease = nil
                errorMessage = nil
                if userInitiated {
                    statusMessage = "Alting v\(currentVersion) is up to date."
                }
            }
        } catch {
            if userInitiated {
                statusMessage = nil
                errorMessage = "Update check failed: \(error.localizedDescription)"
            }
        }
    }

    func installAndRelaunch() async {
        guard !isInstalling else { return }
        guard let release = availableRelease,
              let url = URL(string: release.zipUrl) else {
            errorMessage = "No downloadable update archive is available."
            return
        }

        isInstalling = true
        errorMessage = nil
        statusMessage = "Downloading v\(release.version)…"

        do {
            let request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 120)
            let (data, response) = try await URLSession.shared.data(for: request)
            if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                throw UpdaterError.message("Download failed (HTTP \(http.statusCode)).")
            }

            let digest = SHA256.hash(data: data)
            let computedHex = digest.map { String(format: "%02x", $0) }.joined()
            let expectedHex = release.sha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard !expectedHex.isEmpty && computedHex == expectedHex else {
                throw UpdaterError.message("SHA-256 verification failed for v\(release.version).")
            }

            let tempDir = URL(fileURLWithPath: "/tmp", isDirectory: true)
                .appendingPathComponent("alting-update-\(UUID().uuidString)", isDirectory: true)
            let zipURL = tempDir.appendingPathComponent("update.zip")
            let extractedDir = tempDir.appendingPathComponent("extracted", isDirectory: true)

            try FileManager.default.createDirectory(at: extractedDir, withIntermediateDirectories: true)
            try data.write(to: zipURL, options: [.atomic])

            statusMessage = "Verifying signature…"
            let dittoResult = try await Self.runProcess(
                executablePath: "/usr/bin/ditto",
                arguments: ["-x", "-k", zipURL.path, extractedDir.path]
            )
            guard dittoResult.status == 0 else {
                let detail = dittoResult.stderr.isEmpty ? "ditto exited with \(dittoResult.status)" : dittoResult.stderr
                throw UpdaterError.message("Failed to extract update archive: \(detail)")
            }

            guard let newAppURL = Self.findAppBundle(in: extractedDir) else {
                throw UpdaterError.message("Update archive did not contain an Alting.app bundle.")
            }

            let codesignResult = try await Self.runProcess(
                executablePath: "/usr/bin/codesign",
                arguments: ["--verify", "--deep", newAppURL.path]
            )
            guard codesignResult.status == 0 else {
                let detail = codesignResult.stderr.isEmpty ? "codesign exited with \(codesignResult.status)" : codesignResult.stderr
                throw UpdaterError.message("Code signature verification failed: \(detail)")
            }

            let currentBundlePath = Bundle.main.bundlePath
            if currentBundlePath.hasSuffix(".app") {
                statusMessage = "Relaunching…"
                onPrepareForRelaunch?()
                for window in NSApplication.shared.windows {
                    if let sheet = window.attachedSheet {
                        window.endSheet(sheet)
                    }
                }
                try? await Task.sleep(for: .milliseconds(50))

                let pid = String(ProcessInfo.processInfo.processIdentifier)
                let disableOpen = ProcessInfo.processInfo.environment["ALTING_DISABLE_RELAUNCH_OPEN"] == "1" ? "1" : "0"
                let relaunchScript = """
                nohup /bin/sh -c 'PID="$1"; SRC="$2"; DST="$3"; TMP="$4"; SKIP_OPEN="$5"; i=0; while kill -0 "$PID" 2>/dev/null && [ "$i" -lt 40 ]; do sleep 0.1; i=$((i + 1)); done; if kill -0 "$PID" 2>/dev/null; then kill -TERM "$PID" 2>/dev/null || true; sleep 0.2; fi; if rm -rf "$DST" && mv "$SRC" "$DST"; then xattr -cr "$DST" 2>/dev/null || true; rm -rf "$TMP" 2>/dev/null || true; if [ "$SKIP_OPEN" != "1" ]; then open -n "$DST"; fi; fi' _ "$1" "$2" "$3" "$4" "$5" </dev/null >/dev/null 2>&1 &
                """
                let launchResult = try await Self.runProcess(
                    executablePath: "/bin/sh",
                    arguments: ["-c", relaunchScript, "_", pid, newAppURL.path, currentBundlePath, tempDir.path, disableOpen]
                )
                guard launchResult.status == 0 else {
                    throw UpdaterError.message("Failed to launch installer helper.")
                }
                NSApplication.shared.terminate(nil)
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
                    exit(0)
                }
            } else {
                NSWorkspace.shared.activateFileViewerSelecting([newAppURL])
                statusMessage = "Downloaded verified Alting v\(release.version) to temporary folder."
                isInstalling = false
            }
        } catch {
            statusMessage = nil
            errorMessage = error.localizedDescription
            isInstalling = false
        }
    }

    func openDmgInBrowser() {
        guard let raw = availableRelease?.dmgUrl,
              let url = URL(string: raw) else {
            return
        }
        NSWorkspace.shared.open(url)
    }

    private static func resolveAssetURL(_ raw: String, relativeTo baseURL: URL) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return raw }
        if let absolute = URL(string: trimmed, relativeTo: baseURL)?.absoluteURL {
            return absolute.absoluteString
        }
        return trimmed
    }

    private static func findAppBundle(in directory: URL) -> URL? {
        let preferred = directory.appendingPathComponent("Alting.app", isDirectory: true)
        if FileManager.default.fileExists(atPath: preferred.path) {
            return preferred
        }
        guard let enumerator = FileManager.default.enumerator(
            at: directory,
            includingPropertiesForKeys: [.isDirectoryKey],
            options: [.skipsHiddenFiles]
        ) else {
            return nil
        }
        for case let itemURL as URL in enumerator {
            if itemURL.lastPathComponent == "Alting.app" {
                return itemURL
            }
            if itemURL.pathExtension == "app" {
                return itemURL
            }
        }
        return nil
    }

    private nonisolated static func runProcess(
        executablePath: String,
        arguments: [String]
    ) async throws -> (status: Int32, stderr: String) {
        try await withCheckedThrowingContinuation { continuation in
            let process = Process()
            process.executableURL = URL(fileURLWithPath: executablePath)
            process.arguments = arguments
            let stderrPipe = Pipe()
            process.standardOutput = FileHandle.nullDevice
            process.standardError = stderrPipe
            process.standardInput = FileHandle.nullDevice

            process.terminationHandler = { terminated in
                let errData = stderrPipe.fileHandleForReading.readDataToEndOfFile()
                let errText = String(data: errData, encoding: .utf8)?
                    .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                continuation.resume(returning: (terminated.terminationStatus, errText))
            }

            do {
                try process.run()
            } catch {
                continuation.resume(throwing: error)
            }
        }
    }

    private enum UpdaterError: LocalizedError {
        case message(String)

        var errorDescription: String? {
            switch self {
            case .message(let text):
                return text
            }
        }
    }
}

struct AppUpdaterSheet: View {
    @Bindable var updater: AppUpdater
    let serverUrl: String?
    @Environment(\.dismiss) private var dismiss

    @State private var isDmgHovering = false

    private func nonBoilerplateNotes(for release: ReleaseManifest) -> String? {
        let trimmed = release.notes.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let boilerplate = "Alting macOS Desktop Client (\(release.version))"
        if trimmed == boilerplate {
            return nil
        }
        return trimmed
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            AltingSheetHeader(
                title: "Software Update",
                subtitle: "Current version v\(updater.currentVersion)",
                onClose: { dismiss() }
            ) {
                GhostIconButton(
                    systemImage: "arrow.clockwise",
                    helpText: "Check again"
                ) {
                    Task {
                        await updater.checkForUpdates(serverUrl: serverUrl, userInitiated: true)
                    }
                }
                .disabled(updater.isChecking || updater.isInstalling)
            }

            if let release = updater.availableRelease {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(alignment: .center, spacing: 8) {
                        Circle()
                            .fill(AltingTheme.accent)
                            .frame(width: 6.5, height: 6.5)

                        Text("Alting v\(release.version)")
                            .font(.system(size: 13.5, weight: .semibold))
                            .foregroundStyle(.primary)

                        Spacer(minLength: 8)

                        if release.pubDate > 0 {
                            Text(formattedDate(release.pubDate))
                                .font(.system(size: 11.5))
                                .foregroundStyle(.tertiary)
                        }
                    }

                    if let notes = nonBoilerplateNotes(for: release) {
                        ScrollView {
                            Text(notes)
                                .font(.system(size: 12.5))
                                .foregroundStyle(.secondary)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .textSelection(.enabled)
                        }
                        .frame(maxHeight: 130)
                    }
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    AltingTheme.elevatedCardBackground,
                    in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .stroke(AltingTheme.hairline, lineWidth: 1)
                )
            } else if !updater.isChecking {
                HStack(spacing: 8) {
                    Circle()
                        .fill(Color.green)
                        .frame(width: 6.5, height: 6.5)
                    Text("Alting is up to date")
                        .font(.system(size: 13))
                        .foregroundStyle(.secondary)
                }
                .padding(.vertical, 4)
            }

            if updater.isChecking || updater.isInstalling {
                HStack(spacing: 8) {
                    ProgressView()
                        .controlSize(.small)
                    Text(updater.statusMessage ?? (updater.isInstalling ? "Updating…" : "Checking for updates…"))
                        .font(.system(size: 12.5))
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
            } else if let statusMessage = updater.statusMessage,
                      !statusMessage.isEmpty,
                      updater.availableRelease != nil || statusMessage != "Alting v\(updater.currentVersion) is up to date." {
                Text(statusMessage)
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let errorMessage = updater.errorMessage, !errorMessage.isEmpty {
                Text(errorMessage)
                    .font(.system(size: 12.5))
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }

            HStack(spacing: 8) {
                if updater.availableRelease?.dmgUrl != nil && !updater.isInstalling {
                    Button {
                        updater.openDmgInBrowser()
                    } label: {
                        Text("Download .dmg")
                            .font(.system(size: 12))
                            .foregroundStyle(isDmgHovering ? Color.primary : Color.secondary)
                    }
                    .buttonStyle(.plain)
                    .onHover { isDmgHovering = $0 }
                }

                Spacer(minLength: 8)

                if !updater.isInstalling {
                    Button(updater.availableRelease != nil ? "Cancel" : "Close") {
                        dismiss()
                    }
                    .buttonStyle(AltingSecondaryButtonStyle())
                    .keyboardShortcut(.cancelAction)
                }

                if updater.availableRelease != nil {
                    Button(updater.isInstalling ? "Updating…" : "Update & Relaunch") {
                        Task {
                            await updater.installAndRelaunch()
                        }
                    }
                    .buttonStyle(AltingPrimaryButtonStyle())
                    .keyboardShortcut(.defaultAction)
                    .disabled(updater.isChecking || updater.isInstalling)
                }
            }
        }
        .padding(20)
        .frame(width: 380)
        .background(AltingTheme.sheetBackground)
    }

    private func formattedDate(_ timestamp: Int64) -> String {
        let seconds = timestamp > 10_000_000_000 ? TimeInterval(timestamp) / 1000.0 : TimeInterval(timestamp)
        let date = Date(timeIntervalSince1970: seconds)
        let formatter = DateFormatter()
        formatter.dateStyle = .medium
        formatter.timeStyle = .none
        return formatter.string(from: date)
    }
}
