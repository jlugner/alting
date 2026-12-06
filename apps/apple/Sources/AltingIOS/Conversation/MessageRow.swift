import AltingKit
import SwiftUI

/// One timeline message. Actions live in the long-press menu; reactions and threads are inline.
struct MessageRow: View {
    let message: FfiMessage
    let workspace: WorkspaceStore
    let uiState: IOSUiState
    var isGrouped = false
    var isCompact = false
    var showThreadPill = true
    var isThreadRoot = false

    static let quickEmojis = ["👀", "✅", "👍", "🚀"]

    private var isMine: Bool { message.author.id == workspace.server.principalId }
    private var isPinned: Bool { workspace.pinnedMessageIds.contains(message.id) }
    private var isEditing: Bool { uiState.editingMessageId == message.id }
    private var isOptimistic: Bool { message.id.hasPrefix("optimistic-") }
    private var isHighlighted: Bool {
        uiState.selectedMessageId == message.id || uiState.highlightedMessageId == message.id
    }
    private var avatarSize: CGFloat { isCompact ? 30 : 38 }

    private var ownerHandle: String? {
        guard message.author.kind == .agent, let ownerId = message.author.ownerHumanId, !ownerId.isEmpty else {
            return nil
        }
        return workspace.handleForPrincipal(ownerId)
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            if isGrouped {
                Color.clear.frame(width: avatarSize, height: 1)
            } else {
                PrincipalAvatarView(principal: message.author, size: avatarSize, workspace: workspace)
                    .padding(.top, 2)
            }

            VStack(alignment: .leading, spacing: 5) {
                if !isGrouped {
                    header
                }

                if isEditing {
                    InlineMessageEditor(
                        initialBody: message.body,
                        allowsEmptyBody: !message.blocks.isEmpty,
                        onSave: { newBody in
                            try await workspace.editMessage(messageId: message.id, body: newBody)
                            uiState.editingMessageId = nil
                        },
                        onCancel: { uiState.editingMessageId = nil }
                    )
                } else if !message.body.isEmpty {
                    RichMessageBodyView(message: message)
                        .fixedSize(horizontal: false, vertical: true)
                }

                if !message.blocks.isEmpty {
                    MessageBlocksListView(
                        blocks: message.blocks,
                        currentPrincipalId: workspace.server.principalId,
                        handleLookup: { workspace.handleForPrincipal($0) },
                        onResolvePrompt: { promptId, options, comment in
                            try? await workspace.resolvePrompt(promptId: promptId, selectedOptions: options, comment: comment)
                        },
                        cachedAttachmentImage: { workspace.attachmentCache.cachedImage(for: $0) },
                        loadAttachmentData: { try await workspace.downloadAttachmentData(attachmentId: $0) }
                    )
                    .padding(.top, 2)
                }

                if !message.reactions.isEmpty {
                    reactionsRow
                }

                if showThreadPill && message.replyCount > 0 {
                    threadPill
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, isCompact ? 14 : 16)
        .padding(.top, isGrouped ? 2 : (isCompact ? 8 : 10))
        .padding(.bottom, isGrouped ? 2 : 4)
        .opacity(isOptimistic ? 0.6 : 1)
        .background(rowBackground)
        .contentShape(.contextMenuPreview, RoundedRectangle(cornerRadius: 14, style: .continuous))
        .contextMenu {
            if !isOptimistic {
                contextMenuItems
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(accessibilitySummary)
        .accessibilityIdentifier("message.\(message.id)")
        .accessibilityAction(named: "Reply in Thread") { uiState.openThread(message, in: workspace) }
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(AltingFormatters.principalLabel(message.author))
                .font(.subheadline.weight(.semibold))
                .lineLimit(1)
                .layoutPriority(1)

            PrincipalKindBadge(kind: message.author.kind)

            if let ownerHandle {
                Text("by @\(ownerHandle)")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
            }

            Text(AltingFormatters.timestamp(message.createdAt))
                .font(.caption2.monospacedDigit())
                .foregroundStyle(.tertiary)
                .lineLimit(1)

            if message.editedAt != nil {
                Text("edited")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
            }

            if isPinned {
                Image(systemName: "pin.fill")
                    .font(.caption2)
                    .foregroundStyle(.orange)
                    .accessibilityLabel("Pinned")
            }

            Spacer(minLength: 0)
        }
    }

    @ViewBuilder
    private var rowBackground: some View {
        if isThreadRoot {
            Color.accentColor.opacity(0.06)
        } else if isHighlighted {
            Color.accentColor.opacity(0.10)
                .overlay(alignment: .leading) {
                    Rectangle().fill(Color.accentColor).frame(width: 3)
                }
        } else {
            Color.clear
        }
    }

    private var reactionsRow: some View {
        ReactionFlowLayout(spacing: 6) {
            ForEach(message.reactions, id: \.emoji) { group in
                let reactedByMe = group.principalIds.contains(workspace.server.principalId)
                Button {
                    Task { await workspace.toggleReaction(message: message, emoji: group.emoji) }
                } label: {
                    HStack(spacing: 4) {
                        Text(group.emoji).font(.subheadline)
                        Text("\(group.count)")
                            .font(.caption.weight(.semibold))
                            .monospacedDigit()
                            .contentTransition(.numericText())
                    }
                    .padding(.horizontal, 9)
                    .padding(.vertical, 4)
                    .background(
                        reactedByMe ? Color.accentColor.opacity(0.16) : Color(uiColor: .tertiarySystemFill),
                        in: Capsule()
                    )
                    .overlay(
                        Capsule().stroke(reactedByMe ? Color.accentColor.opacity(0.55) : Color.clear, lineWidth: 1)
                    )
                    .foregroundStyle(reactedByMe ? Color.accentColor : Color.primary)
                }
                .buttonStyle(.plain)
                .sensoryFeedback(.selection, trigger: group.count)
                .accessibilityLabel("\(group.emoji) \(group.count)\(reactedByMe ? ", including you" : "")")
            }

            Button {
                uiState.present(.reactionPicker(message.id))
            } label: {
                Image(systemName: "face.smiling")
                    .font(.subheadline)
                    .foregroundStyle(Color.secondary)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 4)
                    .background(Color(uiColor: .tertiarySystemFill), in: Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Add Reaction")
        }
        .padding(.top, 2)
    }

    private var threadPill: some View {
        Button {
            uiState.openThread(message, in: workspace)
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "bubble.left.and.bubble.right.fill")
                    .font(.caption2)
                Text("\(message.replyCount) \(message.replyCount == 1 ? "reply" : "replies")")
                    .font(.caption.weight(.semibold))
                if let lastReplyAt = message.lastReplyAt {
                    Text(AltingFormatters.timestamp(lastReplyAt))
                        .font(.caption2)
                        .foregroundStyle(Color.secondary)
                }
                Image(systemName: "chevron.right")
                    .font(.caption2.weight(.bold))
                    .foregroundStyle(.tertiary)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(Color.accentColor.opacity(0.10), in: Capsule())
            .foregroundStyle(Color.accentColor)
        }
        .buttonStyle(.plain)
        .padding(.top, 2)
    }

    @ViewBuilder
    private var contextMenuItems: some View {
        ControlGroup {
            ForEach(Self.quickEmojis, id: \.self) { emoji in
                Button(emoji) {
                    Task { await workspace.toggleReaction(message: message, emoji: emoji) }
                }
            }
        }
        .controlGroupStyle(.compactMenu)

        Button {
            uiState.present(.reactionPicker(message.id))
        } label: {
            Label("Add Reaction…", systemImage: "face.smiling")
        }

        if showThreadPill {
            Button {
                uiState.openThread(message, in: workspace)
            } label: {
                Label("Reply in Thread", systemImage: "arrowshape.turn.up.left")
            }
        }

        Button {
            AltingFormatters.copyToClipboard(message.body)
            uiState.showToast("Message copied")
        } label: {
            Label("Copy Text", systemImage: "doc.on.doc")
        }

        Button {
            Task { await workspace.togglePin(message) }
        } label: {
            Label(isPinned ? "Unpin" : "Pin to Channel", systemImage: isPinned ? "pin.slash" : "pin")
        }

        if isMine {
            Divider()
            Button {
                uiState.pendingDeleteMessageId = nil
                uiState.editingMessageId = message.id
            } label: {
                Label("Edit Message", systemImage: "pencil")
            }
            Button(role: .destructive) {
                uiState.pendingDeleteMessageId = message.id
            } label: {
                Label("Delete Message", systemImage: "trash")
            }
        }
    }

    private var accessibilitySummary: String {
        var parts = ["\(AltingFormatters.principalLabel(message.author))"]
        if message.author.kind == .agent { parts.append("bot") }
        parts.append(AltingFormatters.timestamp(message.createdAt))
        if !message.body.isEmpty { parts.append(message.body) }
        if message.replyCount > 0 { parts.append("\(message.replyCount) replies") }
        return parts.joined(separator: ", ")
    }
}

struct InlineMessageEditor: View {
    let initialBody: String
    let allowsEmptyBody: Bool
    let onSave: (String) async throws -> Void
    let onCancel: () -> Void

    @State private var draft: String
    @State private var isSaving = false
    @State private var errorMessage: String?
    @FocusState private var isFocused: Bool

    init(initialBody: String, allowsEmptyBody: Bool, onSave: @escaping (String) async throws -> Void, onCancel: @escaping () -> Void) {
        self.initialBody = initialBody
        self.allowsEmptyBody = allowsEmptyBody
        self.onSave = onSave
        self.onCancel = onCancel
        _draft = State(initialValue: initialBody)
    }

    private var canSave: Bool {
        let trimmed = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        return !isSaving && trimmed != initialBody.trimmingCharacters(in: .whitespacesAndNewlines)
            && (allowsEmptyBody || !trimmed.isEmpty)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField("Edit message", text: $draft, axis: .vertical)
                .lineLimit(1...10)
                .focused($isFocused)
                .padding(10)
                .background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .stroke(Color.accentColor.opacity(0.6), lineWidth: 1)
                )

            if let errorMessage {
                Text(errorMessage)
                    .font(.caption)
                    .foregroundStyle(.red)
            }

            HStack(spacing: 8) {
                Spacer()
                Button("Cancel", action: onCancel)
                    .buttonStyle(.bordered)
                    .buttonBorderShape(.capsule)
                    .controlSize(.small)
                Button {
                    save()
                } label: {
                    if isSaving {
                        ProgressView().controlSize(.small)
                    } else {
                        Text("Save")
                    }
                }
                .buttonStyle(.borderedProminent)
                .buttonBorderShape(.capsule)
                .controlSize(.small)
                .disabled(!canSave)
            }
        }
        .onAppear { isFocused = true }
    }

    private func save() {
        isSaving = true
        errorMessage = nil
        Task {
            do {
                try await onSave(draft.trimmingCharacters(in: .whitespacesAndNewlines))
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isSaving = false
        }
    }
}

/// Date divider between days in the timeline.
struct DateSeparator: View {
    let label: String

    var body: some View {
        HStack(spacing: 10) {
            Rectangle().fill(Color.primary.opacity(0.08)).frame(height: 0.5)
            Text(label)
                .font(.caption2.weight(.semibold))
                .foregroundStyle(Color.secondary)
                .fixedSize()
            Rectangle().fill(Color.primary.opacity(0.08)).frame(height: 0.5)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .accessibilityAddTraits(.isHeader)
    }
}
