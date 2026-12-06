import AltingKit
import AppKit
import SwiftUI
import UniformTypeIdentifiers

enum InspectorMode: Equatable {
    case hidden
    case thread
    case pins
}

enum AltingTheme {
    private static func dynamic(light: NSColor, dark: NSColor) -> NSColor {
        NSColor(name: nil) { appearance in
            appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
        }
    }

    private static func color(light: NSColor, dark: NSColor) -> Color {
        Color(nsColor: dynamic(light: light, dark: dark))
    }

    private static func srgb(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1.0) -> NSColor {
        NSColor(srgbRed: r / 255.0, green: g / 255.0, blue: b / 255.0, alpha: a)
    }

    static let accent = color(
        light: srgb(26, 109, 255),
        dark: srgb(76, 141, 255)
    )

    static let sidebarBackground = color(
        light: srgb(247, 248, 250),
        dark: srgb(18, 20, 26)
    )

    static let nsTimelineBackground = dynamic(
        light: srgb(255, 255, 255),
        dark: srgb(22, 25, 34)
    )
    static let timelineBackground = Color(nsColor: nsTimelineBackground)

    static let inspectorBackground = color(
        light: srgb(251, 251, 252),
        dark: srgb(20, 23, 31)
    )

    static let sheetBackground = color(
        light: srgb(250, 250, 251),
        dark: srgb(22, 25, 34)
    )

    static let elevatedCardBackground = color(
        light: srgb(255, 255, 255),
        dark: srgb(30, 34, 45)
    )

    static let subtlePillBackground = color(
        light: srgb(243, 244, 246),
        dark: NSColor.white.withAlphaComponent(0.05)
    )

    static let subtlePillHover = color(
        light: srgb(236, 238, 242),
        dark: NSColor.white.withAlphaComponent(0.08)
    )

    static let sidebarSelectionFill = color(
        light: srgb(236, 238, 242),
        dark: srgb(32, 37, 51)
    )

    static let sidebarHoverFill = color(
        light: srgb(240, 241, 244),
        dark: NSColor.white.withAlphaComponent(0.04)
    )

    static let composerBackground = color(
        light: srgb(255, 255, 255),
        dark: srgb(27, 31, 41)
    )

    static let composerBorder = color(
        light: srgb(228, 230, 234),
        dark: NSColor.white.withAlphaComponent(0.08)
    )

    static let composerFocusedBorder = color(
        light: srgb(206, 210, 217),
        dark: NSColor.white.withAlphaComponent(0.16)
    )

    static let hairline = color(
        light: srgb(234, 236, 239),
        dark: NSColor.white.withAlphaComponent(0.06)
    )

    static let primaryButtonFill = color(
        light: srgb(22, 24, 29),
        dark: srgb(242, 244, 248)
    )

    static let primaryButtonLabel = color(
        light: srgb(255, 255, 255),
        dark: srgb(18, 20, 26)
    )
}

enum AltingMotion {
    /// Silky critically-damped spring for sidebar, overlay drawer, and inspector transitions.
    static let panel = Animation.spring(response: 0.34, dampingFraction: 0.88, blendDuration: 0.12)
    /// Crisp micro-interaction spring for buttons and chrome transitions.
    static let quick = Animation.spring(response: 0.24, dampingFraction: 0.86)
}

struct AltingHairline: View {
    var axis: Axis = .horizontal

    var body: some View {
        Rectangle()
            .fill(AltingTheme.hairline)
            .frame(
                width: axis == .vertical ? 1 : nil,
                height: axis == .horizontal ? 1 : nil
            )
    }
}

/// Borderless 26pt icon button used for quiet chrome actions (header, sidebar, inspector).
struct GhostIconButton: View {
    let systemImage: String
    var isActive: Bool = false
    var trailingText: String? = nil
    var helpText: String = ""
    let action: () -> Void

    @State private var isHovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 3) {
                Image(systemName: systemImage)
                    .font(.system(size: 13, weight: .regular))
                if let trailingText, !trailingText.isEmpty {
                    Text(trailingText)
                        .font(.system(size: 11, weight: .medium).monospacedDigit())
                }
            }
            .foregroundStyle(isActive ? Color.primary : (isHovering ? Color.primary : Color.secondary))
            .padding(.horizontal, trailingText == nil ? 0 : 6)
            .frame(minWidth: 26, minHeight: 26)
            .background(
                (isActive || isHovering) ? AltingTheme.subtlePillHover : Color.clear,
                in: RoundedRectangle(cornerRadius: 6, style: .continuous)
            )
            .contentShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
        }
        .buttonStyle(.plain)
        .onHover { isHovering = $0 }
        .help(helpText)
    }
}

struct AltingPrimaryButtonStyle: ButtonStyle {
    var compact: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        ButtonBody(configuration: configuration, compact: compact)
    }

    private struct ButtonBody: View {
        let configuration: Configuration
        let compact: Bool

        @Environment(\.isEnabled) private var isEnabled
        @State private var isHovering = false

        var body: some View {
            configuration.label
                .font(.system(size: compact ? 12 : 13, weight: .medium))
                .foregroundStyle(AltingTheme.primaryButtonLabel)
                .padding(.horizontal, compact ? 10 : 14)
                .frame(height: compact ? 26 : 30)
                .background(
                    AltingTheme.primaryButtonFill,
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )
                .opacity(isEnabled ? (configuration.isPressed ? 0.80 : (isHovering ? 0.88 : 1.0)) : 0.38)
                .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .onHover { isHovering = $0 }
        }
    }
}

struct AltingSecondaryButtonStyle: ButtonStyle {
    var compact: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        ButtonBody(configuration: configuration, compact: compact)
    }

    private struct ButtonBody: View {
        let configuration: Configuration
        let compact: Bool

        @Environment(\.isEnabled) private var isEnabled
        @State private var isHovering = false

        var body: some View {
            configuration.label
                .font(.system(size: compact ? 12 : 13, weight: .regular))
                .foregroundStyle(.primary)
                .padding(.horizontal, compact ? 10 : 12)
                .frame(height: compact ? 26 : 30)
                .background(
                    isHovering || configuration.isPressed
                        ? AltingTheme.subtlePillHover
                        : AltingTheme.subtlePillBackground,
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .stroke(AltingTheme.hairline, lineWidth: 1)
                )
                .opacity(isEnabled ? (configuration.isPressed ? 0.82 : 1.0) : 0.40)
                .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .onHover { isHovering = $0 }
        }
    }
}

struct AltingDestructiveButtonStyle: ButtonStyle {
    var compact: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        ButtonBody(configuration: configuration, compact: compact)
    }

    private struct ButtonBody: View {
        let configuration: Configuration
        let compact: Bool

        @Environment(\.isEnabled) private var isEnabled
        @State private var isHovering = false

        var body: some View {
            configuration.label
                .font(.system(size: compact ? 12 : 12.5, weight: .medium))
                .foregroundStyle(.red)
                .padding(.horizontal, compact ? 9 : 11)
                .frame(height: compact ? 24 : 28)
                .background(
                    Color.red.opacity((isHovering || configuration.isPressed) ? 0.18 : 0.12),
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )
                .opacity(isEnabled ? 1.0 : 0.40)
                .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .onHover { isHovering = $0 }
        }
    }
}

struct AltingField<Content: View>: View {
    let label: String?
    @ViewBuilder let content: () -> Content

    init(_ label: String? = nil, @ViewBuilder content: @escaping () -> Content) {
        self.label = label
        self.content = content
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            if let label, !label.isEmpty {
                Text(label)
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(.secondary)
            }
            content()
        }
    }
}

struct AltingTextInput: View {
    let prompt: String
    @Binding var text: String
    var axis: Axis = .horizontal
    var lineLimit: ClosedRange<Int>? = nil

    @FocusState private var isFocused: Bool

    var body: some View {
        Group {
            if let lineLimit {
                TextField(prompt, text: $text, axis: axis)
                    .lineLimit(lineLimit)
            } else {
                TextField(prompt, text: $text, axis: axis)
            }
        }
        .textFieldStyle(.plain)
        .font(.system(size: 13))
        .focused($isFocused)
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .background(
            AltingTheme.elevatedCardBackground,
            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .stroke(
                    isFocused ? AltingTheme.composerFocusedBorder : AltingTheme.composerBorder,
                    lineWidth: 1
                )
        )
    }
}

struct AltingSecureInput: View {
    let prompt: String
    @Binding var text: String

    @FocusState private var isFocused: Bool

    var body: some View {
        SecureField(prompt, text: $text)
            .textFieldStyle(.plain)
            .font(.system(size: 13))
            .focused($isFocused)
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(
                AltingTheme.elevatedCardBackground,
                in: RoundedRectangle(cornerRadius: 8, style: .continuous)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .stroke(
                        isFocused ? AltingTheme.composerFocusedBorder : AltingTheme.composerBorder,
                        lineWidth: 1
                    )
            )
    }
}

struct AltingSegmentedTabs<Value: Hashable>: View {
    let options: [(Value, String)]
    @Binding var selection: Value

    var body: some View {
        HStack(spacing: 2) {
            ForEach(Array(options.enumerated()), id: \.offset) { _, option in
                let isSelected = option.0 == selection
                Button {
                    selection = option.0
                } label: {
                    Text(option.1)
                        .font(.system(size: 12, weight: isSelected ? .medium : .regular))
                        .foregroundStyle(isSelected ? Color.primary : Color.secondary)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity)
                        .frame(height: 24)
                        .background(
                            isSelected ? AltingTheme.elevatedCardBackground : Color.clear,
                            in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 6, style: .continuous)
                                .stroke(isSelected ? AltingTheme.hairline : Color.clear, lineWidth: 1)
                        )
                        .contentShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                }
                .buttonStyle(.plain)
            }
        }
        .padding(3)
        .background(
            AltingTheme.subtlePillBackground,
            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .stroke(AltingTheme.hairline, lineWidth: 1)
        )
    }
}

struct AltingSheetHeader<Trailing: View>: View {
    let title: String
    var subtitle: String? = nil
    let onClose: () -> Void
    @ViewBuilder let trailing: () -> Trailing

    init(
        title: String,
        subtitle: String? = nil,
        onClose: @escaping () -> Void,
        @ViewBuilder trailing: @escaping () -> Trailing
    ) {
        self.title = title
        self.subtitle = subtitle
        self.onClose = onClose
        self.trailing = trailing
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(.primary)
                if let subtitle, !subtitle.isEmpty {
                    Text(subtitle)
                        .font(.system(size: 12.5))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Spacer(minLength: 8)

            HStack(spacing: 4) {
                trailing()
                GhostIconButton(systemImage: "xmark", helpText: "Close", action: onClose)
            }
        }
    }
}

extension AltingSheetHeader where Trailing == EmptyView {
    init(
        title: String,
        subtitle: String? = nil,
        onClose: @escaping () -> Void
    ) {
        self.init(title: title, subtitle: subtitle, onClose: onClose) {
            EmptyView()
        }
    }
}

struct WindowChromeConfigurator: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView {
        let view = NSView(frame: .zero)
        DispatchQueue.main.async {
            Self.configure(view)
        }
        return view
    }

    func updateNSView(_ nsView: NSView, context: Context) {
        DispatchQueue.main.async {
            Self.configure(nsView)
        }
    }

    private static func configure(_ view: NSView) {
        guard let window = view.window else { return }
        if window.title.isEmpty {
            window.title = "Alting"
        }
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        if !window.styleMask.contains(.fullSizeContentView) {
            window.styleMask.insert(.fullSizeContentView)
        }
        if window.toolbar != nil {
            window.toolbar = nil
        }
        window.isMovableByWindowBackground = false
        window.backgroundColor = AltingTheme.nsTimelineBackground
    }
}

struct WindowDragRegion: NSViewRepresentable {
    final class DragView: NSView {
        override var mouseDownCanMoveWindow: Bool { true }
    }

    func makeNSView(context: Context) -> NSView {
        let view = DragView(frame: .zero)
        view.wantsLayer = false
        return view
    }

    func updateNSView(_ nsView: NSView, context: Context) {}
}

enum AltingFormatters {
    private static let timeOnlyFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateStyle = .none
        formatter.timeStyle = .short
        return formatter
    }()

    private static let dateTimeFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateStyle = .short
        formatter.timeStyle = .short
        return formatter
    }()

    static func timestamp(_ millis: Int64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(millis) / 1000.0)
        if Calendar.current.isDateInToday(date) {
            return timeOnlyFormatter.string(from: date)
        }
        return dateTimeFormatter.string(from: date)
    }

    static func shortTimeOnly(_ millis: Int64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(millis) / 1000.0)
        return timeOnlyFormatter.string(from: date)
    }

    static func initials(for name: String) -> String {
        let parts = name
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .split(whereSeparator: { $0.isWhitespace || $0 == "-" || $0 == "_" })
        if parts.isEmpty {
            return "A"
        }
        if parts.count == 1 {
            return String(parts[0].prefix(2)).uppercased()
        }
        let first = parts[0].prefix(1)
        let second = parts[1].prefix(1)
        return "\(first)\(second)".uppercased()
    }

    static func serverLabel(for server: SavedServer) -> String {
        if let url = URL(string: server.url), let host = url.host, !host.isEmpty {
            if let port = url.port {
                return "\(host):\(port)"
            }
            return host
        }
        return server.url
    }

    static func workspaceInitials(for server: SavedServer) -> String {
        if !server.displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return initials(for: server.displayName)
        }
        if !server.username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return initials(for: server.username)
        }
        return initials(for: serverLabel(for: server))
    }

    static func channelDisplayName(_ channel: FfiChannel) -> String {
        if let name = channel.name, !name.isEmpty {
            return name
        }
        return "channel-\(channel.id.prefix(6))"
    }

    static func channelPrefixedName(_ channel: FfiChannel) -> String {
        let name = channelDisplayName(channel)
        switch channel.kind {
        case .public, .private:
            return "#\(name)"
        case .dm, .groupDm:
            return name
        }
    }

    static func channelSymbol(_ kind: FfiChannelKind) -> String {
        switch kind {
        case .public:
            return "number"
        case .private:
            return "lock.fill"
        case .dm, .groupDm:
            return "bubble.left.and.bubble.right"
        }
    }

    static func channelSortRank(_ kind: FfiChannelKind) -> Int {
        switch kind {
        case .public: return 0
        case .private: return 1
        case .dm: return 2
        case .groupDm: return 3
        }
    }

    static func orderedActiveChannels(from channels: [FfiChannel]) -> [FfiChannel] {
        let standard = channels
            .filter { !$0.isArchived && ($0.kind == .public || $0.kind == .private) }
            .sorted { lhs, rhs in
                let lhsName = channelDisplayName(lhs)
                let rhsName = channelDisplayName(rhs)
                if lhsName == "general" && rhsName != "general" { return true }
                if rhsName == "general" && lhsName != "general" { return false }
                if lhs.kind != rhs.kind {
                    return channelSortRank(lhs.kind) < channelSortRank(rhs.kind)
                }
                return lhsName.localizedCaseInsensitiveCompare(rhsName) == .orderedAscending
            }
        let dms = channels
            .filter { !$0.isArchived && ($0.kind == .dm || $0.kind == .groupDm) }
            .sorted { lhs, rhs in
                channelDisplayName(lhs)
                    .localizedCaseInsensitiveCompare(channelDisplayName(rhs)) == .orderedAscending
            }
        return standard + dms
    }

    static func errorMessage(_ error: Error) -> String {
        if let ffiError = error as? FfiError {
            switch ffiError {
            case .Network(let message):
                return "Network error: \(message)"
            case .Api(let status, let code, let message):
                return "\(message) (\(code), HTTP \(status))"
            case .InvalidInput(let message):
                return message
            case .Storage(let message):
                return "Local storage error: \(message)"
            }
        }
        return error.localizedDescription
    }

    static func markdownText(_ text: String) -> Text {
        if let attributed = try? AttributedString(
            markdown: text,
            options: AttributedString.MarkdownParsingOptions(
                interpretedSyntax: .inlineOnlyPreservingWhitespace
            )
        ) {
            return Text(attributed)
        }
        return Text(text)
    }

    static func copyToClipboard(_ text: String) {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
    }

    static func inviteLink(serverUrl: String, code: String) -> String {
        let base = serverUrl.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "/+$", with: "", options: .regularExpression)
        let cleanCode = code.trimmingCharacters(in: .whitespacesAndNewlines)
        return "\(base)/join/\(cleanCode)"
    }

    static func parseInviteLink(_ raw: String) -> (serverUrl: String, inviteCode: String)? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let components = URLComponents(string: trimmed), let scheme = components.scheme?.lowercased() else {
            return nil
        }
        if scheme == "http" || scheme == "https" {
            guard let host = components.host, !host.isEmpty else { return nil }
            var origin = "\(scheme)://\(host)"
            if let port = components.port {
                origin += ":\(port)"
            }
            let segments = components.path.split(separator: "/").map(String.init)
            if segments.count >= 2 && segments[0].lowercased() == "join" && !segments[1].isEmpty {
                return (origin, segments[1])
            }
            if let code = components.queryItems?.first(where: { ($0.name == "invite" || $0.name == "code") && !($0.value ?? "").isEmpty })?.value {
                return (origin, code)
            }
            return nil
        }
        if scheme == "alting" {
            let server = components.queryItems?.first(where: { $0.name == "server" || $0.name == "url" })?.value?
                .trimmingCharacters(in: .whitespacesAndNewlines)
                .replacingOccurrences(of: "/+$", with: "", options: .regularExpression)
            let code = components.queryItems?.first(where: { $0.name == "invite" || $0.name == "code" })?.value?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if let server, !server.isEmpty, let code, !code.isEmpty {
                return (server, code)
            }
        }
        return nil
    }

    static func policyShortLabel(_ policy: FfiAgentInvokePolicy) -> String {
        switch policy {
        case .ownerOnly:
            return "Owner"
        case .trusted:
            return "Trusted"
        case .everyone:
            return "Everyone"
        }
    }

    static func readScopeLabel(_ scope: FfiAgentReadScope) -> String {
        switch scope {
        case .allPublic:
            return "All Public Channels"
        case .invitedOnly:
            return "Invited Channels Only"
        }
    }

    static func connectionLabel(_ status: FfiConnectionStatus) -> String {
        switch status {
        case .connecting:
            return "Connecting…"
        case .connected:
            return "Connected"
        case .reconnecting:
            return "Reconnecting…"
        case .disconnected:
            return "Disconnected"
        }
    }

    static func connectionColor(_ status: FfiConnectionStatus) -> Color {
        switch status {
        case .connected:
            return .green
        case .connecting, .reconnecting:
            return .orange
        case .disconnected:
            return .red
        }
    }
}

struct PendingAttachment: Identifiable {
    let id: UUID
    let filename: String
    let mimeType: String
    let data: Data
    let thumbnail: NSImage?

    var isImage: Bool {
        mimeType.lowercased().hasPrefix("image/")
    }

    var formattedSize: String {
        ByteCountFormatter.string(fromByteCount: Int64(data.count), countStyle: .file)
    }
}

enum AttachmentPicker {
    private static let timestampFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyyMMdd-HHmmss"
        return formatter
    }()

    @MainActor
    static func pickFiles(
        allowMultiple: Bool = true,
        allowedContentTypes: [UTType]? = nil
    ) -> [PendingAttachment] {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = allowMultiple
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.resolvesAliases = true
        if let allowedContentTypes {
            panel.allowedContentTypes = allowedContentTypes
        }
        guard panel.runModal() == .OK else {
            return []
        }
        return panel.urls.compactMap(loadFileURL)
    }

    @MainActor
    static func loadFileURL(_ url: URL) -> PendingAttachment? {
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
        let mimeType = AttachmentCache.inferMimeType(forFilename: filename, data: data)
        let thumbnail = mimeType.hasPrefix("image/") ? NSImage(data: data) : nil
        return PendingAttachment(
            id: UUID(),
            filename: filename,
            mimeType: mimeType,
            data: data,
            thumbnail: thumbnail
        )
    }

    @MainActor
    static func readPasteboardAttachments() -> [PendingAttachment] {
        let pasteboard = NSPasteboard.general

        if let urls = pasteboard.readObjects(
            forClasses: [NSURL.self],
            options: [.urlReadingFileURLsOnly: true]
        ) as? [URL], !urls.isEmpty {
            let loaded = urls.compactMap(loadFileURL)
            if !loaded.isEmpty {
                return loaded
            }
        }

        if let pngData = pasteboard.data(forType: .png), !pngData.isEmpty {
            let stamp = timestampFormatter.string(from: Date())
            return [
                PendingAttachment(
                    id: UUID(),
                    filename: "pasted-image-\(stamp).png",
                    mimeType: "image/png",
                    data: pngData,
                    thumbnail: NSImage(data: pngData)
                )
            ]
        }

        if let tiffData = pasteboard.data(forType: .tiff),
           !tiffData.isEmpty,
           let rep = NSBitmapImageRep(data: tiffData),
           let pngData = rep.representation(using: .png, properties: [:]) {
            let stamp = timestampFormatter.string(from: Date())
            return [
                PendingAttachment(
                    id: UUID(),
                    filename: "screenshot-\(stamp).png",
                    mimeType: "image/png",
                    data: pngData,
                    thumbnail: NSImage(data: pngData)
                )
            ]
        }

        return []
    }

    @MainActor
    static func fromImageData(_ data: Data, filenamePrefix: String = "dropped-image") -> PendingAttachment? {
        guard !data.isEmpty else { return nil }
        let sniffed = AttachmentCache.inferMimeType(forFilename: "\(filenamePrefix).png", data: data)
        let stamp = timestampFormatter.string(from: Date())

        if sniffed == "image/png" || sniffed == "image/jpeg" || sniffed == "image/gif" || sniffed == "image/webp" {
            let ext: String
            switch sniffed {
            case "image/jpeg": ext = "jpg"
            case "image/gif": ext = "gif"
            case "image/webp": ext = "webp"
            default: ext = "png"
            }
            return PendingAttachment(
                id: UUID(),
                filename: "\(filenamePrefix)-\(stamp).\(ext)",
                mimeType: sniffed,
                data: data,
                thumbnail: NSImage(data: data)
            )
        }

        if let rep = NSBitmapImageRep(data: data),
           let pngData = rep.representation(using: .png, properties: [:]) {
            return PendingAttachment(
                id: UUID(),
                filename: "\(filenamePrefix)-\(stamp).png",
                mimeType: "image/png",
                data: pngData,
                thumbnail: NSImage(data: pngData)
            )
        }

        return nil
    }

    @MainActor
    static func handleDrop(
        providers: [NSItemProvider],
        onLoaded: @escaping @MainActor ([PendingAttachment]) -> Void
    ) -> Bool {
        var accepted = false
        for provider in providers {
            if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                accepted = true
                provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
                    let resolvedURL: URL?
                    if let url = item as? URL {
                        resolvedURL = url
                    } else if let data = item as? Data {
                        resolvedURL = URL(dataRepresentation: data, relativeTo: nil)
                    } else {
                        resolvedURL = nil
                    }
                    guard let resolvedURL else { return }
                    Task { @MainActor in
                        if let attachment = AttachmentPicker.loadFileURL(resolvedURL) {
                            onLoaded([attachment])
                        }
                    }
                }
            } else if provider.hasItemConformingToTypeIdentifier(UTType.image.identifier) {
                accepted = true
                provider.loadDataRepresentation(forTypeIdentifier: UTType.image.identifier) { data, _ in
                    guard let data else { return }
                    Task { @MainActor in
                        if let attachment = AttachmentPicker.fromImageData(data) {
                            onLoaded([attachment])
                        }
                    }
                }
            }
        }
        return accepted
    }

    @MainActor
    static func uploadAttachments(
        _ attachments: [PendingAttachment],
        workspace: WorkspaceStore,
        channelId: String
    ) async throws -> [FfiMessageBlock] {
        var blocks: [FfiMessageBlock] = []
        blocks.reserveCapacity(attachments.count)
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
}

struct PrincipalAvatarView: View {
    let principal: FfiPrincipal
    var size: CGFloat = 32
    var workspace: WorkspaceStore? = nil
    var overrideImage: NSImage? = nil

    private static let humanGradients: [(Color, Color)] = [
        (Color(red: 0.30, green: 0.66, blue: 0.98), Color(red: 0.14, green: 0.44, blue: 0.88)),
        (Color(red: 0.24, green: 0.78, blue: 0.67), Color(red: 0.10, green: 0.56, blue: 0.49)),
        (Color(red: 0.54, green: 0.44, blue: 0.97), Color(red: 0.35, green: 0.24, blue: 0.81)),
        (Color(red: 0.98, green: 0.56, blue: 0.24), Color(red: 0.85, green: 0.35, blue: 0.14)),
        (Color(red: 0.95, green: 0.38, blue: 0.55), Color(red: 0.78, green: 0.20, blue: 0.42)),
        (Color(red: 0.34, green: 0.78, blue: 0.44), Color(red: 0.16, green: 0.57, blue: 0.28)),
    ]

    private var gradient: LinearGradient {
        let pair: (Color, Color)
        switch principal.kind {
        case .agent:
            pair = (Color(red: 0.65, green: 0.42, blue: 0.98), Color(red: 0.44, green: 0.23, blue: 0.84))
        case .system:
            pair = (Color(red: 0.55, green: 0.59, blue: 0.65), Color(red: 0.36, green: 0.40, blue: 0.46))
        case .human:
            let hash = Self.stableHash(principal.handle.isEmpty ? principal.id : principal.handle)
            pair = Self.humanGradients[hash % Self.humanGradients.count]
        }
        return LinearGradient(
            colors: [pair.0, pair.1],
            startPoint: .topLeading,
            endPoint: .bottomTrailing
        )
    }

    private static func stableHash(_ text: String) -> Int {
        var hash: UInt64 = 5381
        for byte in text.utf8 {
            hash = ((hash &<< 5) &+ hash) &+ UInt64(byte)
        }
        return Int(hash % UInt64(Int.max))
    }

    private var resolvedImage: NSImage? {
        overrideImage ?? workspace?.avatarImage(for: principal)
    }

    var body: some View {
        Group {
            if let resolvedImage {
                if principal.kind == .human {
                    Image(nsImage: resolvedImage)
                        .resizable()
                        .scaledToFill()
                        .frame(width: size, height: size)
                        .clipShape(Circle())
                        .overlay(
                            Circle()
                                .stroke(Color.primary.opacity(0.10), lineWidth: 1)
                        )
                } else {
                    let shape = RoundedRectangle(cornerRadius: size * 0.30, style: .continuous)
                    Image(nsImage: resolvedImage)
                        .resizable()
                        .scaledToFill()
                        .frame(width: size, height: size)
                        .clipShape(shape)
                        .overlay(
                            shape
                                .stroke(Color.primary.opacity(0.10), lineWidth: 1)
                        )
                }
            } else {
                ZStack {
                    if principal.kind == .human {
                        Circle()
                            .fill(gradient)
                    } else {
                        RoundedRectangle(cornerRadius: size * 0.30, style: .continuous)
                            .fill(gradient)
                    }

                    if principal.kind == .agent {
                        Image(systemName: "cpu")
                            .font(.system(size: size * 0.44, weight: .semibold))
                            .foregroundStyle(.white)
                    } else if principal.kind == .system {
                        Image(systemName: "gearshape.fill")
                            .font(.system(size: size * 0.44, weight: .semibold))
                            .foregroundStyle(.white)
                    } else {
                        Text(AltingFormatters.initials(for: principal.displayName.isEmpty ? principal.handle : principal.displayName))
                            .font(.system(size: size * 0.38, weight: .bold, design: .rounded))
                            .foregroundStyle(.white)
                    }
                }
            }
        }
        .frame(width: size, height: size)
    }
}

struct ReactionFlowLayout: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxWidth = proposal.width ?? .infinity
        var currentX: CGFloat = 0
        var currentY: CGFloat = 0
        var rowHeight: CGFloat = 0
        var maxRowWidth: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if currentX > 0 && currentX + size.width > maxWidth {
                maxRowWidth = max(maxRowWidth, currentX - spacing)
                currentX = 0
                currentY += rowHeight + spacing
                rowHeight = 0
            }
            currentX += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }

        maxRowWidth = max(maxRowWidth, max(0, currentX - spacing))
        let totalHeight = currentY + rowHeight
        return CGSize(width: proposal.width ?? maxRowWidth, height: totalHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var currentX = bounds.minX
        var currentY = bounds.minY
        var rowHeight: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if currentX > bounds.minX && currentX + size.width > bounds.maxX {
                currentX = bounds.minX
                currentY += rowHeight + spacing
                rowHeight = 0
            }
            subview.place(at: CGPoint(x: currentX, y: currentY), proposal: ProposedViewSize(size))
            currentX += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
    }
}

struct PrincipalKindBadge: View {
    let kind: FfiPrincipalKind

    var body: some View {
        switch kind {
        case .agent:
            label("BOT")
        case .system:
            label("SYS")
        case .human:
            EmptyView()
        }
    }

    private func label(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 9, weight: .semibold))
            .tracking(0.6)
            .foregroundStyle(.secondary)
            .padding(.horizontal, 4)
            .padding(.vertical, 1)
            .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: 3, style: .continuous))
    }
}

struct MessageComposerView: View {
    let placeholder: String
    let isDisabled: Bool
    let isSending: Bool
    @Binding var text: String
    @Binding var attachments: [PendingAttachment]
    var focusTick: UInt64 = 0
    var hasActiveMentions: Bool = false
    var onMoveMentionSelection: ((Int) -> Void)? = nil
    var onAcceptMention: (() -> Void)? = nil
    var onDismissMentions: (() -> Void)? = nil
    var onPickFiles: (() -> Void)? = nil
    var onPasteAttachments: (() -> Bool)? = nil
    var onExitUpToMessages: (() -> Void)? = nil
    var onFocusEntered: (() -> Void)? = nil
    let onSend: () -> Void

    @FocusState private var isInputFocused: Bool
    @State private var isAttachHovering = false

    init(
        placeholder: String,
        isDisabled: Bool,
        isSending: Bool,
        text: Binding<String>,
        attachments: Binding<[PendingAttachment]> = .constant([]),
        focusTick: UInt64 = 0,
        hasActiveMentions: Bool = false,
        onMoveMentionSelection: ((Int) -> Void)? = nil,
        onAcceptMention: (() -> Void)? = nil,
        onDismissMentions: (() -> Void)? = nil,
        onPickFiles: (() -> Void)? = nil,
        onPasteAttachments: (() -> Bool)? = nil,
        onExitUpToMessages: (() -> Void)? = nil,
        onFocusEntered: (() -> Void)? = nil,
        onSend: @escaping () -> Void
    ) {
        self.placeholder = placeholder
        self.isDisabled = isDisabled
        self.isSending = isSending
        self._text = text
        self._attachments = attachments
        self.focusTick = focusTick
        self.hasActiveMentions = hasActiveMentions
        self.onMoveMentionSelection = onMoveMentionSelection
        self.onAcceptMention = onAcceptMention
        self.onDismissMentions = onDismissMentions
        self.onPickFiles = onPickFiles
        self.onPasteAttachments = onPasteAttachments
        self.onExitUpToMessages = onExitUpToMessages
        self.onFocusEntered = onFocusEntered
        self.onSend = onSend
    }

    static func isCaretOnTopLine(text: String) -> Bool {
        if !text.contains("\n") {
            return true
        }
        if let tv = NSApp.keyWindow?.firstResponder as? NSTextView {
            let nsText = text as NSString
            let firstNewline = nsText.range(of: "\n")
            if firstNewline.location != NSNotFound {
                return tv.selectedRange().location <= firstNewline.location
            }
        }
        return false
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !attachments.isEmpty {
                ReactionFlowLayout(spacing: 8) {
                    ForEach(attachments) { item in
                        pendingAttachmentPreview(item)
                    }
                }
                .padding(.top, 2)

                Divider()
                    .opacity(0.45)
            }

            HStack(alignment: text.contains("\n") ? .bottom : .center, spacing: 10) {
                if let onPickFiles {
                    Button(action: onPickFiles) {
                        Image(systemName: "paperclip")
                            .font(.system(size: 13.5, weight: .regular))
                            .foregroundStyle(isAttachHovering ? Color.primary : Color.secondary)
                            .frame(width: 26, height: 26)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .onHover { hovering in
                        isAttachHovering = hovering
                    }
                    .disabled(isDisabled || isSending)
                    .help("Attach files or images")
                }

                TextField(placeholder, text: $text, axis: .vertical)
                    .textFieldStyle(.plain)
                    .font(.body)
                    .lineLimit(1...6)
                    .frame(maxWidth: .infinity, minHeight: 24, alignment: .leading)
                    .focused($isInputFocused)
                    .disabled(isDisabled)
                    .onKeyPress(.upArrow, phases: .down) { _ in
                        if hasActiveMentions {
                            onMoveMentionSelection?(-1)
                            return .handled
                        }
                        if let onExitUpToMessages, Self.isCaretOnTopLine(text: text) {
                            isInputFocused = false
                            NSApp.keyWindow?.makeFirstResponder(nil)
                            onExitUpToMessages()
                            return .handled
                        }
                        return .ignored
                    }
                    .onKeyPress(.downArrow, phases: .down) { _ in
                        if hasActiveMentions {
                            onMoveMentionSelection?(1)
                            return .handled
                        }
                        return .ignored
                    }
                    .onKeyPress(.tab, phases: .down) { _ in
                        if hasActiveMentions {
                            onAcceptMention?()
                            return .handled
                        }
                        return .ignored
                    }
                    .onKeyPress(.escape, phases: .down) { _ in
                        if hasActiveMentions {
                            onDismissMentions?()
                            return .handled
                        }
                        isInputFocused = false
                        NSApp.keyWindow?.makeFirstResponder(nil)
                        return .handled
                    }
                    .onKeyPress("v", phases: .down) { press in
                        if press.modifiers.contains(.command), onPasteAttachments?() == true {
                            return .handled
                        }
                        return .ignored
                    }
                    .onKeyPress(.return, phases: .down) { press in
                        if press.modifiers.contains(.shift) {
                            text.append("\n")
                            return .handled
                        } else if hasActiveMentions {
                            onAcceptMention?()
                            return .handled
                        } else if canSend {
                            onSend()
                            return .handled
                        } else {
                            return .handled
                        }
                    }
                    .onSubmit {
                        if hasActiveMentions {
                            onAcceptMention?()
                        } else if canSend {
                            onSend()
                        }
                    }

                Button(action: onSend) {
                    ZStack {
                        Circle()
                            .fill(canSend ? AltingTheme.accent : Color.clear)
                            .frame(width: 26, height: 26)

                        if isSending {
                            ProgressView()
                                .controlSize(.mini)
                        } else {
                            Image(systemName: "arrow.up")
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(canSend ? Color.white : Color.secondary.opacity(0.45))
                        }
                    }
                    .frame(width: 26, height: 26)
                    .contentShape(Circle())
                    .animation(.easeOut(duration: 0.12), value: canSend)
                }
                .buttonStyle(.plain)
                .disabled(!canSend)
                .help("Send message (Return). Shift+Return for a new line.")
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .background(
            AltingTheme.composerBackground,
            in: RoundedRectangle(cornerRadius: 14, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(
                    isInputFocused ? AltingTheme.composerFocusedBorder : AltingTheme.composerBorder,
                    lineWidth: 1
                )
        )
        .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .onTapGesture {
            if !isDisabled {
                isInputFocused = true
            }
        }
        .onChange(of: isInputFocused) { _, focused in
            if focused {
                onFocusEntered?()
            }
        }
        .onChange(of: focusTick) { _, _ in
            guard !isDisabled else { return }
            isInputFocused = true
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(40))
                isInputFocused = true
            }
        }
    }

    @ViewBuilder
    private func pendingAttachmentPreview(_ item: PendingAttachment) -> some View {
        HStack(spacing: 8) {
            if item.isImage, let thumbnail = item.thumbnail {
                Image(nsImage: thumbnail)
                    .resizable()
                    .scaledToFill()
                    .frame(width: 28, height: 28)
                    .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .stroke(Color.primary.opacity(0.14), lineWidth: 0.75)
                    )
            } else {
                Image(systemName: attachmentIconName(for: item))
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(Color.accentColor)
                    .frame(width: 28, height: 28)
                    .background(Color.accentColor.opacity(0.14), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            }

            VStack(alignment: .leading, spacing: 1) {
                Text(item.filename)
                    .font(.caption.weight(.medium))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .frame(maxWidth: 165, alignment: .leading)
                Text(isSending ? "Uploading…" : item.formattedSize)
                    .font(.caption2)
                    .foregroundStyle(isSending ? Color.accentColor : Color.secondary)
            }

            if isSending {
                ProgressView()
                    .controlSize(.mini)
                    .frame(width: 20, height: 20)
            } else {
                Button {
                    attachments.removeAll { $0.id == item.id }
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 9, weight: .bold))
                        .foregroundStyle(.secondary)
                        .frame(width: 20, height: 20)
                        .background(Color.primary.opacity(0.08), in: Circle())
                        .opacity(0.85)
                }
                .buttonStyle(.plain)
                .help("Remove \(item.filename)")
            }
        }
        .padding(.leading, 6)
        .padding(.trailing, 8)
        .frame(height: 40)
        .background(Color.primary.opacity(0.055), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .stroke(Color.primary.opacity(0.11), lineWidth: 1)
        )
    }

    private func attachmentIconName(for item: PendingAttachment) -> String {
        let lowerName = item.filename.lowercased()
        let lowerMime = item.mimeType.lowercased()
        if lowerMime == "text/csv" || lowerName.hasSuffix(".csv") {
            return "tablecells"
        }
        if lowerMime == "application/pdf" || lowerName.hasSuffix(".pdf") {
            return "doc.richtext"
        }
        if lowerMime.contains("zip") || lowerMime.contains("tar") || lowerMime.contains("gzip")
            || lowerName.hasSuffix(".zip") || lowerName.hasSuffix(".gz") || lowerName.hasSuffix(".tar") {
            return "doc.zipper"
        }
        return "doc.text"
    }

    private var canSend: Bool {
        !isDisabled && !isSending && (
            !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ||
            !attachments.isEmpty
        )
    }
}

struct MentionSuggestionsPopupView: View {
    let suggestions: [FfiPrincipal]
    let selectedIndex: Int
    var workspace: WorkspaceStore? = nil
    let onSelect: (FfiPrincipal) -> Void

    private var clampedIndex: Int {
        guard !suggestions.isEmpty else { return 0 }
        return max(0, min(selectedIndex, suggestions.count - 1))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Mention teammate or bot")
                .font(.caption2.weight(.semibold))
                .foregroundStyle(.secondary)
                .padding(.horizontal, 8)
                .padding(.top, 2)

            if suggestions.count > 6 {
                ScrollView(.vertical, showsIndicators: true) {
                    suggestionRows
                }
                .frame(height: 210)
            } else {
                suggestionRows
            }
        }
        .padding(6)
        .frame(maxWidth: 340, alignment: .leading)
        .background(
            AltingTheme.elevatedCardBackground,
            in: RoundedRectangle(cornerRadius: 12, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .stroke(AltingTheme.composerBorder, lineWidth: 1)
        )
        .shadow(color: Color.black.opacity(0.07), radius: 8, x: 0, y: 2)
    }

    private var suggestionRows: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(Array(suggestions.enumerated()), id: \.element.id) { idx, principal in
                let isSelected = idx == clampedIndex
                let displayName = principal.displayName.isEmpty ? principal.handle : principal.displayName

                Button {
                    onSelect(principal)
                } label: {
                    HStack(spacing: 8) {
                        PrincipalAvatarView(principal: principal, size: 22, workspace: workspace)

                        Text(displayName)
                            .font(.callout.weight(.medium))
                            .lineLimit(1)

                        PrincipalKindBadge(kind: principal.kind)

                        Text("@\(principal.handle)")
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                            .lineLimit(1)

                        Spacer(minLength: 6)

                        if isSelected {
                            Text("Tab ↵")
                                .font(.caption2.monospaced())
                                .foregroundStyle(.secondary)
                                .padding(.horizontal, 5)
                                .padding(.vertical, 2)
                                .background(
                                    Color.primary.opacity(0.08),
                                    in: RoundedRectangle(cornerRadius: 4, style: .continuous)
                                )
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 5)
                    .background(
                        isSelected ? Color.accentColor.opacity(0.16) : Color.clear,
                        in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                    )
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }
}

struct InlineMessageEditorView: View {
    let initialBody: String
    let allowsEmptyBody: Bool
    let onSave: (String) async throws -> Void
    let onCancel: () -> Void

    @State private var draft: String
    @State private var isSaving = false
    @State private var errorMessage: String?
    @FocusState private var isFocused: Bool

    init(
        initialBody: String,
        allowsEmptyBody: Bool = false,
        onSave: @escaping (String) async throws -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.initialBody = initialBody
        self.allowsEmptyBody = allowsEmptyBody
        self.onSave = onSave
        self.onCancel = onCancel
        self._draft = State(initialValue: initialBody)
    }

    private var canSave: Bool {
        !isSaving && (!draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || allowsEmptyBody)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField("Edit message…", text: $draft, axis: .vertical)
                .textFieldStyle(.plain)
                .font(.body)
                .lineLimit(1...8)
                .focused($isFocused)
                .disabled(isSaving)
                .padding(.horizontal, 10)
                .padding(.vertical, 7)
                .background(AltingTheme.composerBackground, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .stroke(Color.accentColor.opacity(0.5), lineWidth: 1)
                )
                .onKeyPress(.escape, phases: .down) { _ in
                    onCancel()
                    return .handled
                }
                .onKeyPress(.return, phases: .down) { press in
                    if press.modifiers.contains(.shift) {
                        draft.append("\n")
                        return .handled
                    }
                    save()
                    return .handled
                }
                .onSubmit {
                    save()
                }

            if let errorMessage {
                Text(errorMessage)
                    .font(.caption)
                    .foregroundStyle(.red)
            }

            HStack(spacing: 8) {
                Text("Shift+↵ for newline")
                    .font(.caption2)
                    .foregroundStyle(.secondary)

                Spacer()

                Button("Cancel (Esc)") {
                    onCancel()
                }
                .buttonStyle(AltingSecondaryButtonStyle(compact: true))
                .disabled(isSaving)

                Button("Save (↵)") {
                    save()
                }
                .buttonStyle(AltingPrimaryButtonStyle(compact: true))
                .disabled(!canSave)
            }
        }
        .padding(.vertical, 4)
        .onAppear {
            isFocused = true
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(30))
                isFocused = true
            }
        }
    }

    private func save() {
        guard canSave else { return }
        isSaving = true
        errorMessage = nil
        let targetBody = draft
        Task {
            do {
                try await onSave(targetBody)
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isSaving = false
        }
    }
}

struct KeyboardShortcutsSheet: View {
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            AltingSheetHeader(title: "Keyboard Shortcuts") {
                dismiss()
            }

            AltingHairline()

            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    shortcutSection(title: "Navigation", items: [
                        (["↑", "↓"], "Move between messages (also K / J)"),
                        (["I", "/"], "Focus message composer"),
                        (["←", "→"], "Switch between channel and thread pane"),
                        (["⌥↑", "⌥↓"], "Previous / next channel"),
                        (["Esc"], "Clear selection or close inspector"),
                        (["⌘K"], "Quick switcher & search"),
                        (["?", "⌘/"], "Show keyboard shortcuts"),
                    ])

                    shortcutSection(title: "Selected Message", items: [
                        (["R", "T", "↵"], "Reply in thread"),
                        (["E"], "Edit your message"),
                        (["P"], "Pin or unpin message"),
                        (["C"], "Copy message text"),
                        (["1", "2", "3", "4"], "Quick react (👀 ✅ 👍 🚀)"),
                        (["⌫"], "Delete your message (press twice or ↵ to confirm)"),
                    ])

                    shortcutSection(title: "Composer", items: [
                        (["↑"], "Exit top line into message navigation"),
                        (["Esc"], "Unfocus composer"),
                        (["⇧↵"], "Insert newline"),
                        (["↵"], "Send message"),
                        (["⌘V"], "Paste image or file"),
                    ])
                }
                .padding(.vertical, 2)
            }
        }
        .padding(20)
        .frame(width: 460, height: 480)
        .background(AltingTheme.sheetBackground)
    }

    private func shortcutSection(title: String, items: [([String], String)]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title)
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
                .textCase(.uppercase)

            VStack(spacing: 6) {
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    HStack(spacing: 12) {
                        Text(item.1)
                            .font(.callout)
                            .foregroundStyle(.primary)

                        Spacer(minLength: 8)

                        HStack(spacing: 4) {
                            ForEach(item.0, id: \.self) { key in
                                Text(key)
                                    .font(.caption.monospaced().weight(.medium))
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 3)
                                    .background(
                                        Color.primary.opacity(0.08),
                                        in: RoundedRectangle(cornerRadius: 5, style: .continuous)
                                    )
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 5, style: .continuous)
                                            .stroke(Color.primary.opacity(0.12), lineWidth: 0.75)
                                    )
                            }
                        }
                    }
                    .padding(.vertical, 2)
                }
            }
        }
    }
}

struct PrincipalProfilePopover: View {
    let principal: FfiPrincipal
    let workspace: WorkspaceStore
    let onInspectBot: ((FfiAgentConfig) -> Void)?
    let onDismiss: () -> Void

    @State private var isOpeningDm = false
    @State private var errorMessage: String?

    private var agentConfig: FfiAgentConfig? {
        workspace.agents.first(where: { $0.principal.id == principal.id })
    }

    private var isSelf: Bool {
        principal.id == workspace.server.principalId
    }

    private var isBotOwner: Bool {
        guard let agent = agentConfig else { return false }
        return agent.ownerHumanId == workspace.server.principalId
    }

    private var ownerDisplayLabel: String? {
        guard principal.kind == .agent else { return nil }
        guard let ownerId = agentConfig?.ownerHumanId ?? principal.ownerHumanId else { return nil }
        let handle = workspace.handleForPrincipal(ownerId).map { "@\($0)" } ?? ownerId
        return ownerId == workspace.server.principalId ? "\(handle) (You)" : handle
    }

    private var displayTitle: String {
        principal.displayName.isEmpty ? principal.handle : principal.displayName
    }

    private var subtitleBio: String? {
        let desc = (agentConfig?.description ?? principal.bio).trimmingCharacters(in: .whitespacesAndNewlines)
        return desc.isEmpty ? nil : desc
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .center, spacing: 11) {
                PrincipalAvatarView(principal: principal, size: 42, workspace: workspace)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(displayTitle)
                            .font(.system(size: 14, weight: .semibold))
                            .lineLimit(1)
                        PrincipalKindBadge(kind: principal.kind)
                    }
                    Text("@\(principal.handle)")
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
            }

            if let ownerDisplayLabel {
                HStack(spacing: 6) {
                    Text("Owner")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text(ownerDisplayLabel)
                        .font(.system(size: 11.5, weight: .medium))
                }
            }

            if let agent = agentConfig {
                HStack(spacing: 6) {
                    Text("Access")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text("\(AltingFormatters.policyShortLabel(agent.invokePolicy)) · \(agent.isActive ? "Active" : "Paused")")
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(agent.isActive ? .primary : .secondary)
                }
            }

            if let subtitleBio {
                Text(subtitleBio)
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let errorMessage {
                Text(errorMessage)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.red)
            }

            if !isSelf || agentConfig != nil {
                AltingHairline()

                HStack(spacing: 8) {
                    if !isSelf {
                        Button {
                            openDirectMessage()
                        } label: {
                            Label(isOpeningDm ? "Opening…" : "Message", systemImage: "bubble.left")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(AltingSecondaryButtonStyle(compact: true))
                        .disabled(isOpeningDm)
                    }

                    if let agent = agentConfig, let onInspectBot {
                        Button {
                            onDismiss()
                            onInspectBot(agent)
                        } label: {
                            Label(isBotOwner ? "Configure Bot" : "Bot Info", systemImage: isBotOwner ? "slider.horizontal.3" : "info.circle")
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(AltingPrimaryButtonStyle(compact: true))
                    }
                }
            }
        }
        .padding(14)
        .frame(width: 280)
    }

    private func openDirectMessage() {
        isOpeningDm = true
        errorMessage = nil
        Task {
            do {
                let channel = try await workspace.openDm(targetPrincipal: principal.id)
                if workspace.selectedChannelId != channel.id {
                    await workspace.selectChannel(channel.id)
                }
                onDismiss()
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isOpeningDm = false
        }
    }
}
