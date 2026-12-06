import Foundation
import Observation
#if os(macOS)
import AppKit
public typealias AltingPlatformImage = NSImage
#elseif canImport(UIKit)
import UIKit
public typealias AltingPlatformImage = UIImage
#endif

@MainActor
@Observable
public final class AttachmentCache {
    public private(set) var loadedAttachmentIds: Set<String> = []

    private let dataCache = NSCache<NSString, NSData>()
    private let imageCache = NSCache<NSString, AltingPlatformImage>()
    private let diskCacheDirectory: URL?

    @ObservationIgnored
    private var inFlightTasks: [String: Task<Data, Error>] = [:]

    public init(diskCacheDirectory: URL? = nil) {
        self.diskCacheDirectory = diskCacheDirectory
        self.dataCache.totalCostLimit = 64 * 1024 * 1024
        self.imageCache.totalCostLimit = 64 * 1024 * 1024
        if let diskCacheDirectory {
            try? FileManager.default.createDirectory(at: diskCacheDirectory, withIntermediateDirectories: true)
        }
    }

    public static func attachmentId(from urlOrId: String) -> String? {
        let trimmed = urlOrId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        let withoutFragment = trimmed.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? trimmed
        let withoutQuery = withoutFragment.split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? withoutFragment

        if withoutQuery.hasPrefix("att_") && !withoutQuery.contains("/") {
            return withoutQuery
        }

        if let range = withoutQuery.range(of: "/attachments/", options: .backwards) {
            let suffix = String(withoutQuery[range.upperBound...])
            let candidate = suffix.split(separator: "/", maxSplits: 1, omittingEmptySubsequences: true).first.map(String.init) ?? ""
            if candidate.hasPrefix("att_") {
                return candidate
            }
        }

        return nil
    }

    public static func inferMimeType(forFilename filename: String, data: Data?) -> String {
        if let data, let sniffed = sniffMimeType(data: data) {
            return sniffed
        }

        let ext = (filename as NSString).pathExtension.lowercased()
        switch ext {
        case "png":
            return "image/png"
        case "jpg", "jpeg":
            return "image/jpeg"
        case "gif":
            return "image/gif"
        case "webp":
            return "image/webp"
        case "heic":
            return "image/heic"
        case "pdf":
            return "application/pdf"
        case "txt":
            return "text/plain"
        case "md", "markdown":
            return "text/markdown"
        case "json":
            return "application/json"
        case "csv":
            return "text/csv"
        case "zip":
            return "application/zip"
        case "tar":
            return "application/x-tar"
        case "gz", "gzip":
            return "application/gzip"
        case "rs":
            return "text/x-rust"
        case "swift":
            return "text/x-swift"
        case "py":
            return "text/x-python"
        case "ts":
            return "text/typescript"
        case "js":
            return "text/javascript"
        case "html", "htm":
            return "text/html"
        default:
            return "application/octet-stream"
        }
    }

    private static func sniffMimeType(data: Data) -> String? {
        let bytes = [UInt8](data.prefix(12))
        if bytes.count >= 4, bytes[0] == 0x89, bytes[1] == 0x50, bytes[2] == 0x4E, bytes[3] == 0x47 {
            return "image/png"
        }
        if bytes.count >= 3, bytes[0] == 0xFF, bytes[1] == 0xD8, bytes[2] == 0xFF {
            return "image/jpeg"
        }
        if bytes.count >= 4, bytes[0] == 0x47, bytes[1] == 0x49, bytes[2] == 0x46, bytes[3] == 0x38 {
            return "image/gif"
        }
        if bytes.count >= 12,
           bytes[0] == 0x52, bytes[1] == 0x49, bytes[2] == 0x46, bytes[3] == 0x46,
           bytes[8] == 0x57, bytes[9] == 0x45, bytes[10] == 0x42, bytes[11] == 0x50 {
            return "image/webp"
        }
        if bytes.count >= 4, bytes[0] == 0x25, bytes[1] == 0x50, bytes[2] == 0x44, bytes[3] == 0x46 {
            return "application/pdf"
        }
        if bytes.count >= 4, bytes[0] == 0x50, bytes[1] == 0x4B, bytes[2] == 0x03, bytes[3] == 0x04 {
            return "application/zip"
        }
        return nil
    }

    public func cachedImage(for attachmentId: String) -> AltingPlatformImage? {
        _ = loadedAttachmentIds.contains(attachmentId)
        let key = attachmentId as NSString
        if let image = imageCache.object(forKey: key) {
            return image
        }
        if let data = dataCache.object(forKey: key) as Data?,
           let decoded = AltingPlatformImage(data: data) {
            imageCache.setObject(decoded, forKey: key, cost: data.count)
            return decoded
        }
        return nil
    }

    public func cachedData(for attachmentId: String) -> Data? {
        _ = loadedAttachmentIds.contains(attachmentId)
        return dataCache.object(forKey: attachmentId as NSString) as Data?
    }

    public func isLoading(_ attachmentId: String) -> Bool {
        inFlightTasks[attachmentId] != nil
    }

    public func store(data: Data, for attachmentId: String) {
        let key = attachmentId as NSString
        dataCache.setObject(data as NSData, forKey: key, cost: data.count)
        if let decoded = AltingPlatformImage(data: data) {
            imageCache.setObject(decoded, forKey: key, cost: data.count)
        }
        loadedAttachmentIds.insert(attachmentId)

        if let fileURL = diskFileURL(for: attachmentId) {
            Task.detached(priority: .utility) {
                let dir = fileURL.deletingLastPathComponent()
                try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                try? data.write(to: fileURL, options: [.atomic])
            }
        }
    }

    public func loadData(
        attachmentId: String,
        fetcher: @escaping () async throws -> Data
    ) async throws -> Data {
        if let cached = dataCache.object(forKey: attachmentId as NSString) as Data? {
            if imageCache.object(forKey: attachmentId as NSString) == nil,
               let decoded = AltingPlatformImage(data: cached) {
                imageCache.setObject(decoded, forKey: attachmentId as NSString, cost: cached.count)
            }
            loadedAttachmentIds.insert(attachmentId)
            return cached
        }

        if let existingTask = inFlightTasks[attachmentId] {
            return try await existingTask.value
        }

        let diskURL = diskFileURL(for: attachmentId)
        let task = Task<Data, Error> {
            if let diskURL {
                let diskData: Data? = await Task.detached(priority: .userInitiated) {
                    guard FileManager.default.fileExists(atPath: diskURL.path) else { return nil }
                    return try? Data(contentsOf: diskURL)
                }.value
                if let diskData, !diskData.isEmpty {
                    return diskData
                }
            }
            return try await fetcher()
        }

        inFlightTasks[attachmentId] = task
        do {
            let data = try await task.value
            inFlightTasks.removeValue(forKey: attachmentId)
            store(data: data, for: attachmentId)
            return data
        } catch {
            inFlightTasks.removeValue(forKey: attachmentId)
            throw error
        }
    }

    private func diskFileURL(for attachmentId: String) -> URL? {
        guard let diskCacheDirectory else { return nil }
        let sanitized = attachmentId
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "..", with: "_")
        guard !sanitized.isEmpty else { return nil }
        return diskCacheDirectory.appendingPathComponent(sanitized, isDirectory: false)
    }
}
