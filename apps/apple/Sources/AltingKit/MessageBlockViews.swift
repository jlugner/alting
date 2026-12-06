import SwiftUI
#if os(macOS)
import AppKit
import QuickLook
#elseif canImport(UIKit)
import QuickLook
import UIKit
#endif

private enum BlockCardStyle {
    #if os(macOS)
    private static func dynamicColor(light: NSColor, dark: NSColor) -> Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
        })
    }

    private static func srgb(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1.0) -> NSColor {
        NSColor(srgbRed: r / 255.0, green: g / 255.0, blue: b / 255.0, alpha: a)
    }
    #endif

    static var cardBackground: Color {
        #if os(macOS)
        dynamicColor(light: srgb(250, 250, 251), dark: srgb(26, 29, 39))
        #else
        Color.secondary.opacity(0.08)
        #endif
    }

    static var headerBackground: Color {
        #if os(macOS)
        dynamicColor(light: srgb(250, 250, 251), dark: srgb(26, 29, 39))
        #else
        Color.secondary.opacity(0.12)
        #endif
    }

    static var cardBorder: Color {
        #if os(macOS)
        dynamicColor(light: srgb(234, 236, 239), dark: NSColor.white.withAlphaComponent(0.07))
        #else
        Color.secondary.opacity(0.22)
        #endif
    }
}

public struct MessageBlocksListView: View {
    public let blocks: [FfiMessageBlock]
    public let currentPrincipalId: String
    public let handleLookup: (String) -> String?
    public let onResolvePrompt: (String, [String], String?) async -> Void
    public let cachedAttachmentImage: (String) -> AltingPlatformImage?
    public let loadAttachmentData: ((String) async throws -> Data)?

    public init(
        blocks: [FfiMessageBlock],
        currentPrincipalId: String,
        handleLookup: @escaping (String) -> String? = { _ in nil },
        onResolvePrompt: @escaping (String, [String], String?) async -> Void,
        cachedAttachmentImage: @escaping (String) -> AltingPlatformImage? = { _ in nil },
        loadAttachmentData: ((String) async throws -> Data)? = nil
    ) {
        self.blocks = blocks
        self.currentPrincipalId = currentPrincipalId
        self.handleLookup = handleLookup
        self.onResolvePrompt = onResolvePrompt
        self.cachedAttachmentImage = cachedAttachmentImage
        self.loadAttachmentData = loadAttachmentData
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                switch block {
                case let .toolTrace(title, status, steps):
                    ToolTraceBlockView(title: title, status: status, steps: steps)

                case let .codeArtifact(title, path, language, content, isDiff, lineStart):
                    CodeArtifactBlockView(
                        title: title,
                        path: path,
                        language: language,
                        content: content,
                        isDiff: isDiff,
                        lineStart: lineStart
                    )

                case let .taskChecklist(title, steps):
                    TaskChecklistBlockView(title: title, steps: steps)

                case let .interactivePrompt(
                    promptId,
                    question,
                    style,
                    options,
                    allowComment,
                    targetPrincipalId,
                    resolution
                ):
                    InteractivePromptBlockView(
                        promptId: promptId,
                        question: question,
                        style: style,
                        options: options,
                        allowComment: allowComment,
                        targetPrincipalId: targetPrincipalId,
                        resolution: resolution,
                        currentPrincipalId: currentPrincipalId,
                        handleLookup: handleLookup,
                        onResolve: onResolvePrompt
                    )

                case let .attachmentRef(attachmentId, filename, mimeType, sizeBytes):
                    AttachmentRefBlockView(
                        attachmentId: attachmentId,
                        filename: filename,
                        mimeType: mimeType,
                        sizeBytes: sizeBytes,
                        cachedAttachmentImage: cachedAttachmentImage,
                        loadAttachmentData: loadAttachmentData
                    )
                }
            }
        }
    }
}

// MARK: - Tool Trace

private struct ToolTraceBlockView: View {
    let title: String
    let status: FfiTraceStatus
    let steps: [FfiToolTraceStep]

    @State private var isExpanded = false

    var body: some View {
        DisclosureGroup(isExpanded: $isExpanded) {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(steps.enumerated()), id: \.offset) { _, step in
                    HStack(alignment: .top, spacing: 8) {
                        TraceStatusIcon(status: step.status)
                            .padding(.top, 2)
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 6) {
                                Text(step.name)
                                    .font(.caption.weight(.semibold))
                                if let durationMs = step.durationMs {
                                    Text(formatDuration(durationMs))
                                        .font(.caption2.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                }
                            }
                            if !step.summary.isEmpty {
                                Text(step.summary)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .textSelection(.enabled)
                            }
                        }
                        Spacer(minLength: 0)
                    }
                    .padding(.vertical, 2)
                }
            }
            .padding(.top, 6)
        } label: {
            HStack(spacing: 8) {
                TraceStatusIcon(status: status)
                Text(title)
                    .font(.caption.weight(.medium))
                Spacer(minLength: 4)
                Text("\(steps.count) \(steps.count == 1 ? "step" : "steps")")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .background(BlockCardStyle.cardBackground, in: RoundedRectangle(cornerRadius: 10))
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(BlockCardStyle.cardBorder, lineWidth: 1)
        )
    }

    private func formatDuration(_ ms: UInt64) -> String {
        if ms < 1000 {
            return "\(ms) ms"
        }
        let seconds = Double(ms) / 1000.0
        return String(format: "%.1f s", seconds)
    }
}

private struct TraceStatusIcon: View {
    let status: FfiTraceStatus

    var body: some View {
        switch status {
        case .running:
            Image(systemName: "arrow.triangle.2.circlepath")
                .font(.caption)
                .foregroundStyle(.blue)
        case .completed:
            Image(systemName: "checkmark.circle.fill")
                .font(.caption)
                .foregroundStyle(.green)
        case .failed:
            Image(systemName: "xmark.circle.fill")
                .font(.caption)
                .foregroundStyle(.red)
        }
    }
}

// MARK: - Code Artifact

private struct CodeArtifactBlockView: View {
    let title: String?
    let path: String?
    let language: String?
    let content: String
    let isDiff: Bool
    let lineStart: UInt32?

    @State private var copied = false

    private var headerTitle: String {
        if let title, !title.isEmpty {
            return title
        }
        if let path, !path.isEmpty {
            return path
        }
        if let language, !language.isEmpty {
            return language
        }
        return isDiff ? "Diff" : "Code"
    }

    private var lines: [String] {
        content.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Text(headerTitle)
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                if let path, !path.isEmpty, path != headerTitle {
                    Text(path)
                        .font(.caption2.monospaced())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                if let language, !language.isEmpty, language != headerTitle {
                    Text(language)
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                        .lineLimit(1)
                        .fixedSize()
                }
                Spacer()
                Button {
                    copyToPasteboard(content)
                    copied = true
                    Task {
                        try? await Task.sleep(for: .seconds(1.5))
                        copied = false
                    }
                } label: {
                    Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
                        .font(.caption2)
                        .labelStyle(AdaptiveHeaderLabelStyle())
                }
                .buttonStyle(.borderless)
                .expandedTouchTarget()
            }
            .padding(.horizontal, 10)
            .padding(.top, 7)
            .padding(.bottom, 2)

            ScrollView(.horizontal, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 0) {
                    let start = Int(lineStart ?? 1)
                    ForEach(Array(lines.enumerated()), id: \.offset) { idx, line in
                        HStack(alignment: .top, spacing: 10) {
                            if !isDiff {
                                Text("\(start + idx)")
                                    .font(.system(.caption2, design: .monospaced))
                                    .foregroundStyle(.tertiary)
                                    .frame(minWidth: 28, alignment: .trailing)
                            }
                            Text(line.isEmpty ? " " : line)
                                .font(.system(.caption, design: .monospaced))
                                .foregroundStyle(diffTextColor(for: line))
                                .textSelection(.enabled)
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 10)
                        .padding(.vertical, 1.5)
                        .background(diffBackgroundColor(for: line))
                    }
                }
                .padding(.vertical, 6)
            }
        }
        .background(BlockCardStyle.cardBackground, in: RoundedRectangle(cornerRadius: 10))
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(BlockCardStyle.cardBorder, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10))
    }

    private func diffBackgroundColor(for line: String) -> Color {
        guard isDiff else { return .clear }
        if line.hasPrefix("+") && !line.hasPrefix("+++") {
            return Color.green.opacity(0.16)
        }
        if line.hasPrefix("-") && !line.hasPrefix("---") {
            return Color.red.opacity(0.16)
        }
        if line.hasPrefix("@@") {
            return Color.blue.opacity(0.12)
        }
        return .clear
    }

    private func diffTextColor(for line: String) -> Color {
        guard isDiff else { return .primary }
        if line.hasPrefix("+") && !line.hasPrefix("+++") {
            return .green
        }
        if line.hasPrefix("-") && !line.hasPrefix("---") {
            return .red
        }
        if line.hasPrefix("@@") {
            return .blue
        }
        return .primary
    }

    private func copyToPasteboard(_ text: String) {
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #elseif canImport(UIKit)
        UIPasteboard.general.string = text
        #endif
    }
}

// MARK: - Task Checklist

private struct TaskChecklistBlockView: View {
    let title: String?
    let steps: [FfiChecklistItem]

    private var completedCount: Int {
        steps.filter { $0.status == .done }.count
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Image(systemName: "checklist")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Text(title?.isEmpty == false ? title! : "Checklist")
                    .font(.caption.weight(.semibold))
                Spacer()
                Text("\(completedCount)/\(steps.count)")
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.secondary)
            }

            VStack(alignment: .leading, spacing: 5) {
                ForEach(steps, id: \.id) { item in
                    HStack(alignment: .top, spacing: 8) {
                        checklistIcon(for: item.status)
                            .font(.caption)
                            .padding(.top, 1)
                        Text(item.label)
                            .font(.caption)
                            .strikethrough(item.status == .done, color: .secondary)
                            .foregroundStyle(item.status == .done ? .secondary : .primary)
                            .textSelection(.enabled)
                    }
                }
            }
        }
        .padding(10)
        .background(BlockCardStyle.cardBackground, in: RoundedRectangle(cornerRadius: 10))
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(BlockCardStyle.cardBorder, lineWidth: 1)
        )
    }

    @ViewBuilder
    private func checklistIcon(for status: FfiChecklistStatus) -> some View {
        switch status {
        case .pending:
            Image(systemName: "circle")
                .foregroundStyle(.secondary)
        case .inProgress:
            Image(systemName: "circle.dotted.and.circle")
                .foregroundStyle(.blue)
        case .done:
            Image(systemName: "checkmark.circle.fill")
                .foregroundStyle(.green)
        case .failed:
            Image(systemName: "xmark.circle.fill")
                .foregroundStyle(.red)
        }
    }
}

// MARK: - Interactive Prompt

private struct InteractivePromptBlockView: View {
    let promptId: String
    let question: String
    let style: FfiPromptStyle
    let options: [FfiPromptOption]
    let allowComment: Bool
    let targetPrincipalId: String?
    let resolution: FfiPromptResolution?
    let currentPrincipalId: String
    let handleLookup: (String) -> String?
    let onResolve: (String, [String], String?) async -> Void

    @State private var selectedIds: Set<String> = []
    @State private var commentText = ""
    @State private var isSubmitting = false

    private var isLockedForCurrentUser: Bool {
        guard let targetPrincipalId, !targetPrincipalId.isEmpty else {
            return false
        }
        return targetPrincipalId != currentPrincipalId
    }

    private var lockedOwnerLabel: String {
        if let targetPrincipalId,
           let rawHandle = handleLookup(targetPrincipalId)?.trimmingCharacters(in: .whitespacesAndNewlines),
           !rawHandle.isEmpty {
            let handle = rawHandle.hasPrefix("@") ? String(rawHandle.dropFirst()) : rawHandle
            return "🔒 Only @\(handle) can approve"
        }
        return "🔒 Locked to owner"
    }

    private var isResolved: Bool {
        resolution != nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: isResolved ? "checkmark.circle" : "questionmark.circle")
                    .foregroundStyle(isResolved ? Color.green : Color.secondary)
                Text(question)
                    .font(.subheadline.weight(.medium))
                    .textSelection(.enabled)
                Spacer(minLength: 4)
                if let resolution {
                    Text("Resolved")
                        .font(.caption2.weight(.medium))
                        .foregroundStyle(.tertiary)
                        .accessibilityLabel("Resolved by \(resolution.resolvedBy)")
                } else if isLockedForCurrentUser {
                    Text(lockedOwnerLabel)
                        .font(.caption2.weight(.medium))
                        .foregroundStyle(.secondary)
                }
            }

            if let resolution {
                resolvedSummaryView(resolution)
            } else {
                unresolvedControlsView
            }
        }
        .padding(12)
        .background(BlockCardStyle.cardBackground, in: RoundedRectangle(cornerRadius: 10))
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(BlockCardStyle.cardBorder, lineWidth: 1)
        )
    }

    @ViewBuilder
    private func resolvedSummaryView(_ resolution: FfiPromptResolution) -> some View {
        let selectedLabels = resolution.selectedOptions.map { optionId in
            options.first(where: { $0.id == optionId })?.label ?? optionId
        }
        VStack(alignment: .leading, spacing: 6) {
            if !selectedLabels.isEmpty {
                HStack(spacing: 6) {
                    Text("Selected:")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    ForEach(selectedLabels, id: \.self) { label in
                        Text(label)
                            .font(.caption.weight(.medium))
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(Color.primary.opacity(0.06), in: Capsule())
                    }
                }
            }
            if let comment = resolution.comment, !comment.isEmpty {
                Text("\"\(comment)\"")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
            }
        }
    }

    @ViewBuilder
    private var unresolvedControlsView: some View {
        VStack(alignment: .leading, spacing: 8) {
            if allowComment {
                TextField("Optional comment…", text: $commentText, axis: .vertical)
                    .textFieldStyle(.roundedBorder)
                    .font(.caption)
                    .disabled(isLockedForCurrentUser || isSubmitting)
            }

            switch style {
            case .buttons, .approveDeny:
                HStack(spacing: 8) {
                    ForEach(options, id: \.id) { option in
                        Button {
                            submit([option.id])
                        } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(option.label)
                                    .font(.caption.weight(.medium))
                                if let description = option.description, !description.isEmpty {
                                    Text(description)
                                        .font(.caption2)
                                        .opacity(0.85)
                                }
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        .tint(buttonTint(for: option))
                        .disabled(isLockedForCurrentUser || isSubmitting)
                    }
                    if isSubmitting {
                        ProgressView()
                            .controlSize(.small)
                    }
                }

            case .singleSelect:
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(options, id: \.id) { option in
                        let isSelected = selectedIds.contains(option.id)
                        Button {
                            selectedIds = [option.id]
                        } label: {
                            HStack(spacing: 8) {
                                Image(systemName: isSelected ? "largecircle.fill.circle" : "circle")
                                    .foregroundStyle(isSelected ? Color.accentColor : .secondary)
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(option.label)
                                        .font(.caption.weight(.medium))
                                    if let description = option.description, !description.isEmpty {
                                        Text(description)
                                            .font(.caption2)
                                            .foregroundStyle(.secondary)
                                    }
                                }
                                Spacer()
                            }
                        }
                        .buttonStyle(.plain)
                        .disabled(isLockedForCurrentUser || isSubmitting)
                    }
                    HStack {
                        Button("Submit") {
                            submit(Array(selectedIds))
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        .disabled(isLockedForCurrentUser || isSubmitting || selectedIds.isEmpty)
                        if isSubmitting {
                            ProgressView()
                                .controlSize(.small)
                        }
                    }
                }

            case .multiSelect:
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(options, id: \.id) { option in
                        let isSelected = selectedIds.contains(option.id)
                        Button {
                            if isSelected {
                                selectedIds.remove(option.id)
                            } else {
                                selectedIds.insert(option.id)
                            }
                        } label: {
                            HStack(spacing: 8) {
                                Image(systemName: isSelected ? "checkmark.square.fill" : "square")
                                    .foregroundStyle(isSelected ? Color.accentColor : .secondary)
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(option.label)
                                        .font(.caption.weight(.medium))
                                    if let description = option.description, !description.isEmpty {
                                        Text(description)
                                            .font(.caption2)
                                            .foregroundStyle(.secondary)
                                    }
                                }
                                Spacer()
                            }
                        }
                        .buttonStyle(.plain)
                        .disabled(isLockedForCurrentUser || isSubmitting)
                    }
                    HStack {
                        Button("Submit") {
                            let orderedSelection = options.map(\.id).filter { selectedIds.contains($0) }
                            submit(orderedSelection)
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        .disabled(isLockedForCurrentUser || isSubmitting || selectedIds.isEmpty)
                        if isSubmitting {
                            ProgressView()
                                .controlSize(.small)
                        }
                    }
                }
            }
        }
    }

    private func buttonTint(for option: FfiPromptOption) -> Color? {
        let styleHint = (option.style ?? "").lowercased()
        let idHint = option.id.lowercased()
        if styleHint == "danger" || styleHint == "destructive" || idHint == "deny" || idHint == "reject" {
            return .red
        }
        if styleHint == "primary" || idHint == "approve" || idHint == "accept" {
            return .accentColor
        }
        return nil
    }

    private func submit(_ chosenIds: [String]) {
        guard !isLockedForCurrentUser, !isSubmitting, !chosenIds.isEmpty else { return }
        isSubmitting = true
        let comment = commentText.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            await onResolve(promptId, chosenIds, comment.isEmpty ? nil : comment)
            isSubmitting = false
        }
    }
}

// MARK: - Attachment Ref

private struct AttachmentRefBlockView: View {
    let attachmentId: String
    let filename: String
    let mimeType: String
    let sizeBytes: UInt64
    let cachedAttachmentImage: (String) -> AltingPlatformImage?
    let loadAttachmentData: ((String) async throws -> Data)?

    @State private var loadedImage: AltingPlatformImage?
    @State private var isLoadingPreview = false
    @State private var loadFailed = false
    @State private var isPerformingAction = false
    @State private var actionError: String?
    @State private var quickLookURL: URL?

    private var isImage: Bool {
        mimeType.lowercased().hasPrefix("image/")
    }

    private var formattedSize: String {
        ByteCountFormatter.string(fromByteCount: Int64(sizeBytes), countStyle: .file)
    }

    private var displayImage: AltingPlatformImage? {
        loadedImage ?? cachedAttachmentImage(attachmentId)
    }

    var body: some View {
        #if os(macOS)
        Group {
            if isImage {
                imagePreviewCard
            } else {
                genericFileCard
            }
        }
        .quickLookPreview($quickLookURL)
        #else
        Group {
            if isImage {
                touchImagePreviewCard
            } else {
                touchFileCard
            }
        }
        .quickLookPreview($quickLookURL)
        #endif
    }

    #if os(macOS)
    private var imagePreviewCard: some View {
        VStack(alignment: .leading, spacing: 0) {
            ZStack {
                if let image = displayImage {
                    Image(nsImage: image)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .frame(maxWidth: 360, maxHeight: 260)
                        .contentShape(Rectangle())
                        .onTapGesture {
                            triggerQuickLook()
                        }
                        .help("Click to Quick Look \(filename)")
                } else if isLoadingPreview {
                    HStack(spacing: 8) {
                        ProgressView()
                            .controlSize(.small)
                        Text("Loading image…")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    .frame(width: 240, height: 120)
                } else {
                    VStack(spacing: 6) {
                        Image(systemName: loadFailed ? "exclamationmark.triangle" : "photo")
                            .font(.title3)
                            .foregroundStyle(.secondary)
                        Text(loadFailed ? "Unable to load preview" : filename)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                    .frame(width: 240, height: 100)
                }
            }
            .frame(maxWidth: 360, alignment: .leading)

            HStack(spacing: 8) {
                Image(systemName: "photo")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Text(filename)
                    .font(.caption.weight(.medium))
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(formattedSize)
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .fixedSize()
                Spacer(minLength: 8)

                if isPerformingAction {
                    ProgressView()
                        .controlSize(.mini)
                }

                Button {
                    triggerQuickLook()
                } label: {
                    Image(systemName: "eye")
                        .font(.caption)
                }
                .buttonStyle(.borderless)
                .disabled(loadAttachmentData == nil || isPerformingAction)
                .help("Quick Look")

                Button("Open") {
                    openInExternalApp()
                }
                .buttonStyle(.borderless)
                .font(.caption.weight(.medium))
                .disabled(loadAttachmentData == nil || isPerformingAction)
                .help("Open in Preview")

                Button("Save…") {
                    saveWithPanel()
                }
                .buttonStyle(.borderless)
                .font(.caption.weight(.medium))
                .disabled(loadAttachmentData == nil || isPerformingAction)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)

            if let actionError {
                Text(actionError)
                    .font(.caption2)
                    .foregroundStyle(.red)
                    .padding(.horizontal, 10)
                    .padding(.bottom, 6)
            }
        }
        .frame(maxWidth: 360, alignment: .leading)
        .background(BlockCardStyle.cardBackground, in: RoundedRectangle(cornerRadius: 10))
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(BlockCardStyle.cardBorder, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .task(id: attachmentId) {
            await loadPreviewImageIfNeeded()
        }
    }

    private var genericFileCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                Image(systemName: fileIconName)
                    .font(.title3.weight(.light))
                    .foregroundStyle(.secondary)
                    .frame(width: 28, height: 28)

                VStack(alignment: .leading, spacing: 2) {
                    Text(filename)
                        .font(.caption.weight(.semibold))
                        .lineLimit(1)
                        .truncationMode(.middle)

                    HStack(spacing: 6) {
                        Text(fileBadgeLabel)
                            .font(.caption2.weight(.medium))
                            .foregroundStyle(.tertiary)

                        Text(formattedSize)
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }

                Spacer(minLength: 6)

                if isPerformingAction {
                    ProgressView()
                        .controlSize(.small)
                }

                Button("Open") {
                    openInExternalApp()
                }
                .buttonStyle(.bordered)
                .controlSize(.mini)
                .disabled(loadAttachmentData == nil || isPerformingAction)

                Button("Save…") {
                    saveWithPanel()
                }
                .buttonStyle(.bordered)
                .controlSize(.mini)
                .disabled(loadAttachmentData == nil || isPerformingAction)
            }

            if let actionError {
                Text(actionError)
                    .font(.caption2)
                    .foregroundStyle(.red)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .frame(maxWidth: 380, alignment: .leading)
        .background(BlockCardStyle.cardBackground, in: RoundedRectangle(cornerRadius: 10))
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(BlockCardStyle.cardBorder, lineWidth: 1)
        )
    }

    #endif

    private var fileIconName: String {
        let lowerMime = mimeType.lowercased()
        let ext = (filename as NSString).pathExtension.lowercased()
        if lowerMime == "application/pdf" || ext == "pdf" {
            return "doc.richtext"
        }
        if lowerMime.contains("zip") || lowerMime.contains("tar") || lowerMime.contains("gzip") ||
            ext == "zip" || ext == "tar" || ext == "gz" {
            return "doc.zipper"
        }
        if lowerMime.hasPrefix("text/") || lowerMime == "application/json" ||
            ["txt", "md", "markdown", "json", "csv", "rs", "swift", "py", "ts", "js", "html", "htm", "log"].contains(ext) {
            return "doc.text"
        }
        return "paperclip"
    }

    private var fileBadgeLabel: String {
        let ext = (filename as NSString).pathExtension.trimmingCharacters(in: .whitespacesAndNewlines)
        if !ext.isEmpty {
            return ext.uppercased()
        }
        if let subtype = mimeType.split(separator: "/").last, !subtype.isEmpty {
            return String(subtype).uppercased()
        }
        return "FILE"
    }

    private func loadPreviewImageIfNeeded() async {
        guard isImage, displayImage == nil, !isLoadingPreview, let loadAttachmentData else {
            return
        }
        isLoadingPreview = true
        loadFailed = false
        defer { isLoadingPreview = false }
        do {
            let data = try await loadAttachmentData(attachmentId)
            if let decoded = AltingPlatformImage(data: data) {
                loadedImage = decoded
            } else {
                loadFailed = true
            }
        } catch {
            loadFailed = true
        }
    }

    private func writeTempAttachmentFile() async throws -> URL {
        guard let loadAttachmentData else {
            throw NSError(domain: "AltingAttachment", code: 1, userInfo: [NSLocalizedDescriptionKey: "Attachment loader unavailable"])
        }
        let data = try await loadAttachmentData(attachmentId)
        let safeFilename = URL(fileURLWithPath: filename).lastPathComponent
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("alting-attachments", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let tempURL = dir.appendingPathComponent("\(attachmentId)-\(safeFilename.isEmpty ? "file" : safeFilename)")
        try data.write(to: tempURL, options: [.atomic])
        return tempURL
    }

    private func triggerQuickLook() {
        guard !isPerformingAction else { return }
        isPerformingAction = true
        actionError = nil
        Task {
            do {
                let url = try await writeTempAttachmentFile()
                quickLookURL = url
            } catch {
                actionError = error.localizedDescription
            }
            isPerformingAction = false
        }
    }

    #if os(macOS)
    private func openInExternalApp() {
        guard !isPerformingAction else { return }
        isPerformingAction = true
        actionError = nil
        Task {
            do {
                let url = try await writeTempAttachmentFile()
                NSWorkspace.shared.open(url)
            } catch {
                actionError = error.localizedDescription
            }
            isPerformingAction = false
        }
    }

    private func saveWithPanel() {
        guard !isPerformingAction, let loadAttachmentData else { return }
        isPerformingAction = true
        actionError = nil
        Task {
            do {
                let data = try await loadAttachmentData(attachmentId)
                let panel = NSSavePanel()
                panel.canCreateDirectories = true
                panel.nameFieldStringValue = filename.isEmpty ? "attachment" : filename
                if panel.runModal() == .OK, let destination = panel.url {
                    try data.write(to: destination, options: [.atomic])
                }
            } catch {
                actionError = error.localizedDescription
            }
            isPerformingAction = false
        }
    }
    #endif

    #if !os(macOS)
    private var touchImagePreviewCard: some View {
        VStack(alignment: .leading, spacing: 0) {
            ZStack {
                if let image = displayImage {
                    Image(uiImage: image)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .frame(maxWidth: 300, maxHeight: 260)
                } else if isLoadingPreview {
                    ProgressView()
                        .frame(width: 220, height: 140)
                } else {
                    VStack(spacing: 6) {
                        Image(systemName: loadFailed ? "exclamationmark.triangle" : "photo")
                            .font(.title3)
                            .foregroundStyle(.secondary)
                        Text(loadFailed ? "Unable to load preview" : filename)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                    .frame(width: 220, height: 110)
                }
            }
            .frame(maxWidth: 300, alignment: .leading)
            .background(Color.primary.opacity(0.03))
            .contentShape(Rectangle())
            .onTapGesture { triggerQuickLook() }

            HStack(spacing: 6) {
                Image(systemName: "photo")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                Text(filename)
                    .font(.caption2.weight(.medium))
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 6)
                Text(formattedSize)
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .fixedSize()
                if isPerformingAction {
                    ProgressView()
                        .controlSize(.mini)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(BlockCardStyle.headerBackground)
        }
        .frame(maxWidth: 300, alignment: .leading)
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(BlockCardStyle.cardBorder, lineWidth: 0.5)
        )
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Image attachment \(filename)")
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { triggerQuickLook() }
        .task(id: attachmentId) {
            await loadPreviewImageIfNeeded()
        }
    }

    private var touchFileCard: some View {
        Button {
            triggerQuickLook()
        } label: {
            HStack(spacing: 10) {
                Image(systemName: fileIconName)
                    .font(.title3)
                    .foregroundStyle(Color.accentColor)
                    .frame(width: 36, height: 36)
                    .background(Color.accentColor.opacity(0.12), in: RoundedRectangle(cornerRadius: 9, style: .continuous))

                VStack(alignment: .leading, spacing: 3) {
                    Text(filename)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    HStack(spacing: 6) {
                        Text(fileBadgeLabel)
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 5)
                            .padding(.vertical, 1)
                            .background(Color.secondary.opacity(0.14), in: Capsule())
                        Text(formattedSize)
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                    if let actionError {
                        Text(actionError)
                            .font(.caption2)
                            .foregroundStyle(.red)
                            .lineLimit(2)
                    }
                }

                Spacer(minLength: 6)

                if isPerformingAction {
                    ProgressView()
                } else {
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
            }
            .padding(10)
            .frame(maxWidth: 340, alignment: .leading)
            .background(BlockCardStyle.cardBackground, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .stroke(BlockCardStyle.cardBorder, lineWidth: 0.5)
            )
        }
        .buttonStyle(.plain)
        .disabled(loadAttachmentData == nil || isPerformingAction)
        .accessibilityLabel("File attachment \(filename), \(formattedSize)")
    }
    #endif
}
