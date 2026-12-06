import Foundation

public struct SavedServer: Identifiable, Codable, Equatable, Hashable, Sendable {
    public var id: String
    public var url: String
    public var username: String
    public var displayName: String
    public var token: String
    public var principalId: String

    public init(
        id: String,
        url: String,
        username: String,
        displayName: String,
        token: String,
        principalId: String
    ) {
        self.id = id
        self.url = url
        self.username = username
        self.displayName = displayName
        self.token = token
        self.principalId = principalId
    }
}

public enum SavedServerStore {
    public static func appSupportDirectory() -> URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true).appendingPathComponent("Library/Application Support", isDirectory: true)
        return base.appendingPathComponent("Alting", isDirectory: true)
    }

    public static func serversFileURL(baseDirectory: URL? = nil) -> URL {
        (baseDirectory ?? appSupportDirectory()).appendingPathComponent("servers.json", isDirectory: false)
    }

    public static func cacheDirectoryURL(baseDirectory: URL? = nil) -> URL {
        (baseDirectory ?? appSupportDirectory()).appendingPathComponent("cache", isDirectory: true)
    }

    public static func load(baseDirectory: URL? = nil) -> [SavedServer] {
        let fileURL = serversFileURL(baseDirectory: baseDirectory)
        guard FileManager.default.fileExists(atPath: fileURL.path) else {
            return []
        }
        do {
            let data = try Data(contentsOf: fileURL)
            return try JSONDecoder().decode([SavedServer].self, from: data)
        } catch {
            return []
        }
    }

    public static func save(_ servers: [SavedServer], baseDirectory: URL? = nil) throws {
        let directory = baseDirectory ?? appSupportDirectory()
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(servers)
        try data.write(to: serversFileURL(baseDirectory: baseDirectory), options: [.atomic])
    }
}

internal func formatAltingError(_ error: Error) -> String {
    if let ffiError = error as? FfiError {
        switch ffiError {
        case .Network(let message):
            return message
        case .Api(let status, let code, let message):
            if message.isEmpty {
                return "\(code) (HTTP \(status))"
            }
            return message
        case .InvalidInput(let message):
            return message
        case .Storage(let message):
            return message
        }
    }
    return error.localizedDescription
}
