import Foundation
import Observation

@MainActor
@Observable
public final class AppModel {
    public var workspaces: [WorkspaceStore] = []
    public var selectedWorkspaceId: String?
    public var activeWorkspace: WorkspaceStore? {
        if let selectedWorkspaceId, let match = workspaces.first(where: { $0.id == selectedWorkspaceId }) {
            return match
        }
        return workspaces.first
    }

    public var showOnboardingSheet: Bool = false
    public var showConnectBotSheet: Bool = false
    public var showQuickSwitcher: Bool = false
    public var quickSwitcherQuery: String = ""

    private let engine: FfiClientEngine?
    private let dataDirectory: URL?

    public static func resolveLaunchDataDirectory() -> URL? {
        let args = CommandLine.arguments
        if let index = args.firstIndex(of: "--data-dir"), index + 1 < args.count {
            let raw = args[index + 1].trimmingCharacters(in: .whitespacesAndNewlines)
            if !raw.isEmpty {
                return URL(fileURLWithPath: raw, isDirectory: true)
            }
        }
        if let prefixed = args.first(where: { $0.hasPrefix("--data-dir=") }) {
            let raw = String(prefixed.dropFirst("--data-dir=".count)).trimmingCharacters(in: .whitespacesAndNewlines)
            if !raw.isEmpty {
                return URL(fileURLWithPath: raw, isDirectory: true)
            }
        }
        if let envPath = ProcessInfo.processInfo.environment["ALTING_DATA_DIR"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
           !envPath.isEmpty {
            return URL(fileURLWithPath: envPath, isDirectory: true)
        }
        return nil
    }

    public init(dataDir: URL? = nil) {
        let resolvedDir = dataDir ?? Self.resolveLaunchDataDirectory()
        self.dataDirectory = resolvedDir
        let cacheURL = SavedServerStore.cacheDirectoryURL(baseDirectory: resolvedDir)
        try? FileManager.default.createDirectory(at: cacheURL, withIntermediateDirectories: true)
        let clientEngine = try? FfiClientEngine(dataDir: cacheURL.path)
        self.engine = clientEngine

        let savedServers = SavedServerStore.load(baseDirectory: resolvedDir)
        let attachmentCacheDir = (resolvedDir ?? SavedServerStore.appSupportDirectory())
            .appendingPathComponent("attachment-cache", isDirectory: true)
        if let clientEngine {
            self.workspaces = savedServers.map { server in
                WorkspaceStore(
                    server: server,
                    engine: clientEngine,
                    attachmentCacheDirectory: attachmentCacheDir
                )
            }
        } else {
            self.workspaces = []
        }

        self.selectedWorkspaceId = self.workspaces.first?.id
        self.showOnboardingSheet = self.workspaces.isEmpty

        for workspace in self.workspaces {
            workspace.startConnectInBackground()
        }
    }

    public func bootstrapServer(
        url: String,
        username: String,
        password: String,
        displayName: String?
    ) async throws {
        let engine = try requireEngine()
        let normalizedUrl = normalizeServerURL(url)
        let trimmedDisplayName = displayName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let auth = try await engine.bootstrapOwner(
            serverUrl: normalizedUrl,
            username: username.trimmingCharacters(in: .whitespacesAndNewlines),
            password: password,
            displayName: (trimmedDisplayName?.isEmpty == false) ? trimmedDisplayName : nil,
            email: nil
        )
        try await addOrUpdateWorkspace(serverUrl: normalizedUrl, auth: auth, engine: engine)
    }

    public func registerOnServer(
        url: String,
        inviteCode: String,
        username: String,
        password: String,
        displayName: String?
    ) async throws {
        let engine = try requireEngine()
        let normalizedUrl = normalizeServerURL(url)
        let trimmedDisplayName = displayName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let auth = try await engine.register(
            serverUrl: normalizedUrl,
            inviteCode: inviteCode.trimmingCharacters(in: .whitespacesAndNewlines),
            username: username.trimmingCharacters(in: .whitespacesAndNewlines),
            password: password,
            displayName: (trimmedDisplayName?.isEmpty == false) ? trimmedDisplayName : nil,
            email: nil
        )
        try await addOrUpdateWorkspace(serverUrl: normalizedUrl, auth: auth, engine: engine)
    }

    public func loginToServer(
        url: String,
        username: String,
        password: String
    ) async throws {
        let engine = try requireEngine()
        let normalizedUrl = normalizeServerURL(url)
        let auth = try await engine.login(
            serverUrl: normalizedUrl,
            username: username.trimmingCharacters(in: .whitespacesAndNewlines),
            password: password,
            tokenName: "AltingMac"
        )
        try await addOrUpdateWorkspace(serverUrl: normalizedUrl, auth: auth, engine: engine)
    }

    public func selectWorkspace(_ id: String) {
        guard workspaces.contains(where: { $0.id == id }) else { return }
        selectedWorkspaceId = id
    }

    public func removeWorkspace(_ id: String) {
        guard let index = workspaces.firstIndex(where: { $0.id == id }) else { return }
        let removed = workspaces.remove(at: index)
        removed.disconnect()

        if selectedWorkspaceId == id {
            selectedWorkspaceId = workspaces.first?.id
        }
        if workspaces.isEmpty {
            showOnboardingSheet = true
        }
        try? SavedServerStore.save(workspaces.map(\.server), baseDirectory: dataDirectory)
    }

    /// `true` when `GET /health` says `bootstrapped` is false.
    /// `nil` when the server cannot be asked, or the field is missing.
    public func serverNeedsOwner(url: String) async -> Bool? {
        let base = normalizeServerURL(url)
        guard !base.isEmpty, let healthURL = URL(string: base + "/health") else {
            return nil
        }
        var request = URLRequest(url: healthURL)
        request.timeoutInterval = 3
        guard
            let (data, response) = try? await URLSession.shared.data(for: request),
            let http = response as? HTTPURLResponse,
            (200..<300).contains(http.statusCode),
            let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return nil
        }
        let bootstrapped = (json["bootstrapped"] as? Bool)
            ?? (json["bootstrapped"] as? NSNumber)?.boolValue
        return bootstrapped.map { !$0 }
    }

    // MARK: - Private helpers

    private func requireEngine() throws -> FfiClientEngine {
        guard let engine else {
            throw WorkspaceError.engineUnavailable
        }
        return engine
    }

    private func normalizeServerURL(_ raw: String) -> String {
        var trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        while trimmed.hasSuffix("/") {
            trimmed.removeLast()
        }
        return trimmed
    }

    private func addOrUpdateWorkspace(
        serverUrl: String,
        auth: FfiAuthSession,
        engine: FfiClientEngine
    ) async throws {
        let existingIndex = workspaces.firstIndex {
            $0.server.url == serverUrl && $0.server.principalId == auth.principal.id
        }
        let existingId = existingIndex.map { workspaces[$0].id }

        let saved = SavedServer(
            id: existingId ?? UUID().uuidString,
            url: serverUrl,
            username: auth.principal.handle,
            displayName: auth.principal.displayName,
            token: auth.token,
            principalId: auth.principal.id
        )

        if let existingIndex {
            workspaces[existingIndex].disconnect()
            workspaces.remove(at: existingIndex)
        }

        let attachmentCacheDir = (dataDirectory ?? SavedServerStore.appSupportDirectory())
            .appendingPathComponent("attachment-cache", isDirectory: true)
        let store = WorkspaceStore(
            server: saved,
            engine: engine,
            attachmentCacheDirectory: attachmentCacheDir
        )
        workspaces.append(store)
        try SavedServerStore.save(workspaces.map(\.server), baseDirectory: dataDirectory)

        selectedWorkspaceId = saved.id
        showOnboardingSheet = false
        await store.connect()
    }
}
