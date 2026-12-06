import AltingKit
import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

struct PendingAttachment: Identifiable {
    let id = UUID()
    let filename: String
    let mimeType: String
    let data: Data
    let thumbnail: UIImage?

    var isImage: Bool {
        mimeType.lowercased().hasPrefix("image/")
    }

    var formattedSize: String {
        ByteCountFormatter.string(fromByteCount: Int64(data.count), countStyle: .file)
    }

    @MainActor
    init(filename: String, data: Data, mimeType: String? = nil) {
        let resolvedMime = mimeType ?? AttachmentCache.inferMimeType(forFilename: filename, data: data)
        self.filename = filename
        self.mimeType = resolvedMime
        self.data = data
        self.thumbnail = resolvedMime.hasPrefix("image/") ? UIImage(data: data)?.preparingThumbnail(of: CGSize(width: 240, height: 240)) : nil
    }
}

@MainActor
enum AttachmentIntake {
    private static let stampFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyyMMdd-HHmmss"
        return formatter
    }()

    static func fromFileURL(_ url: URL) -> PendingAttachment? {
        let didAccess = url.startAccessingSecurityScopedResource()
        defer {
            if didAccess {
                url.stopAccessingSecurityScopedResource()
            }
        }
        guard let data = try? Data(contentsOf: url), !data.isEmpty else {
            return nil
        }
        let filename = url.lastPathComponent.isEmpty ? "attachment" : url.lastPathComponent
        return PendingAttachment(filename: filename, data: data)
    }

    /// Loads a photo-library pick, re-encoding HEIC and friends as JPEG so every client can render it.
    static func fromPhotoItem(_ item: PhotosPickerItem) async -> PendingAttachment? {
        guard let data = try? await item.loadTransferable(type: Data.self), !data.isEmpty else {
            return nil
        }
        let stamp = stampFormatter.string(from: Date())
        let type = item.supportedContentTypes.first
        if let type, type.conforms(to: .png) {
            return PendingAttachment(filename: "photo-\(stamp).png", data: data, mimeType: "image/png")
        }
        if let type, type.conforms(to: .gif) {
            return PendingAttachment(filename: "photo-\(stamp).gif", data: data, mimeType: "image/gif")
        }
        if let type, type.conforms(to: .jpeg) {
            return PendingAttachment(filename: "photo-\(stamp).jpg", data: data, mimeType: "image/jpeg")
        }
        if let image = UIImage(data: data), let jpeg = image.jpegData(compressionQuality: 0.88) {
            return PendingAttachment(filename: "photo-\(stamp).jpg", data: jpeg, mimeType: "image/jpeg")
        }
        let ext = type?.preferredFilenameExtension ?? "bin"
        return PendingAttachment(filename: "media-\(stamp).\(ext)", data: data)
    }

    static func fromPasteboard() -> [PendingAttachment] {
        let pasteboard = UIPasteboard.general
        guard pasteboard.hasImages else { return [] }
        let stamp = stampFormatter.string(from: Date())
        return (pasteboard.images ?? []).enumerated().compactMap { index, image in
            guard let png = image.pngData() else { return nil }
            let suffix = index == 0 ? "" : "-\(index + 1)"
            return PendingAttachment(filename: "pasted-image-\(stamp)\(suffix).png", data: png, mimeType: "image/png")
        }
    }

    static func upload(
        _ attachments: [PendingAttachment],
        workspace: WorkspaceStore,
        channelId: String
    ) async throws -> [FfiMessageBlock] {
        var blocks: [FfiMessageBlock] = []
        for item in attachments {
            let uploaded = try await workspace.uploadAttachment(
                filename: item.filename,
                mimeType: item.mimeType,
                data: item.data,
                channelId: channelId,
                purpose: "channel"
            )
            blocks.append(
                .attachmentRef(
                    attachmentId: uploaded.id,
                    filename: uploaded.filename,
                    mimeType: uploaded.mimeType,
                    sizeBytes: uploaded.sizeBytes
                )
            )
        }
        return blocks
    }

    static func iconName(for item: PendingAttachment) -> String {
        let mime = item.mimeType.lowercased()
        let ext = (item.filename as NSString).pathExtension.lowercased()
        if mime == "application/pdf" || ext == "pdf" { return "doc.richtext" }
        if mime.contains("zip") || ["zip", "tar", "gz"].contains(ext) { return "doc.zipper" }
        if mime.hasPrefix("text/") || mime == "application/json" { return "doc.text" }
        if mime.hasPrefix("video/") { return "film" }
        if mime.hasPrefix("audio/") { return "waveform" }
        return "doc"
    }
}
