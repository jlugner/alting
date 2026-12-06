import AltingKit
import SwiftUI
import UniformTypeIdentifiers

struct InspectorDrawerView: View {
    @Bindable var workspace: WorkspaceStore
    @Bindable var uiState: MacUiState

    private var inspectorMode: InspectorMode {
        uiState.inspectorMode
    }

    private var hoveredMessageId: String? {
        uiState.hoveredMessageId
    }

    @State private var lastVisibleMode: InspectorMode = .thread
    @State private var isSendingReply = false
    @State private var replyError: String?
    @State private var pendingThreadAttachments: [PendingAttachment] = []
    @State private var isThreadDropTargeted = false
    @State private var selectedMentionIndex = 0
    @State private var dismissedMentionToken: String?

    private var activeThreadMention: ActiveMentionQuery? {
        MentionAutocomplete.detectActiveMention(in: workspace.activeThreadReplyDraft)
    }

    private var threadMentionSuggestions: [FfiPrincipal] {
        guard let activeThreadMention, dismissedMentionToken != activeThreadMention.tokenText else {
            return []
        }
        return workspace.mentionCandidates(matching: activeThreadMention.query)
    }

    private var effectiveMode: InspectorMode {
        inspectorMode == .hidden ? lastVisibleMode : inspectorMode
    }

    var body: some View {
        VStack(spacing: 0) {
            headerBar

            AltingHairline()

            switch effectiveMode {
            case .thread:
                threadContent
            case .pins:
                pinsContent
            case .hidden:
                EmptyView()
            }
        }
        .background(AltingTheme.inspectorBackground)
        .onChange(of: inspectorMode) { _, newValue in
            if newValue != .hidden {
                lastVisibleMode = newValue
            }
        }
    }

    private var headerBar: some View {
        ZStack {
            WindowDragRegion()

            HStack(spacing: 4) {
                Text(effectiveMode == .thread ? "Thread" : "Pinned")
                    .font(.system(size: 14, weight: .semibold))

                Spacer()

                if effectiveMode == .pins && workspace.activeThreadRoot != nil {
                    GhostIconButton(systemImage: "arrow.uturn.backward", helpText: "Back to Thread") {
                        uiState.selectedMessageId = nil
                        uiState.activePane = .thread
                        withAnimation(AltingMotion.panel) {
                            uiState.inspectorMode = .thread
                        }
                        uiState.threadComposerFocusTick &+= 1
                    }
                } else if effectiveMode == .pins {
                    GhostIconButton(systemImage: "arrow.clockwise", helpText: "Reload Pins") {
                        Task { await workspace.loadPins() }
                    }
                }

                GhostIconButton(systemImage: "xmark", helpText: "Close (Esc)") {
                    withAnimation(AltingMotion.panel) {
                        if inspectorMode == .thread {
                            workspace.closeThread()
                        }
                        uiState.inspectorMode = .hidden
                    }
                }
            }
            .padding(.leading, 16)
            .padding(.trailing, 10)
        }
        .frame(height: 52)
        .background(AltingTheme.inspectorBackground)
    }

    @ViewBuilder
    private var threadContent: some View {
        if let root = workspace.activeThreadRoot {
            ZStack(alignment: .bottomLeading) {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 4) {
                            MessageRowView(
                                message: root,
                                currentPrincipalId: workspace.server.principalId,
                                isPinned: workspace.pinnedMessageIds.contains(root.id),
                                showThreadPill: false,
                                isCompact: true,
                                isForceHovered: hoveredMessageId == root.id,
                                isSelected: uiState.activePane == .thread && uiState.selectedMessageId == root.id,
                                isEditing: uiState.editingMessageId == root.id,
                                isPendingDelete: uiState.pendingDeleteMessageId == root.id,
                                workspace: workspace,
                                handleLookup: { workspace.handleForPrincipal($0) },
                                onInspectBot: { uiState.inspectedBot = InspectedBotSelection(agent: $0) },
                                onOpenThread: nil,
                                onTogglePin: {
                                    Task { await workspace.togglePin(root) }
                                },
                                onToggleReaction: { emoji in
                                    Task { await workspace.toggleReaction(message: root, emoji: emoji) }
                                },
                                onResolvePrompt: resolvePrompt,
                                onStartEdit: {
                                    uiState.pendingDeleteMessageId = nil
                                    uiState.editingMessageId = root.id
                                },
                                onSaveEdit: { newBody in
                                    try await workspace.editMessage(messageId: root.id, body: newBody)
                                    if uiState.editingMessageId == root.id {
                                        uiState.editingMessageId = nil
                                    }
                                },
                                onCancelEdit: {
                                    if uiState.editingMessageId == root.id {
                                        uiState.editingMessageId = nil
                                    }
                                },
                                onRequestDelete: {
                                    uiState.pendingDeleteMessageId = root.id
                                },
                                onConfirmDelete: {
                                    confirmDeleteThreadMessage(root)
                                },
                                onCancelDelete: {
                                    if uiState.pendingDeleteMessageId == root.id {
                                        uiState.pendingDeleteMessageId = nil
                                    }
                                }
                            )
                            .id(root.id)

                            HStack(spacing: 8) {
                                Text("\(workspace.threadReplies.count) \(workspace.threadReplies.count == 1 ? "reply" : "replies")")
                                    .font(.system(size: 11, weight: .medium))
                                    .foregroundStyle(.tertiary)
                                AltingHairline()
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 6)

                            ForEach(workspace.threadReplies, id: \.id) { reply in
                                MessageRowView(
                                    message: reply,
                                    currentPrincipalId: workspace.server.principalId,
                                    isPinned: workspace.pinnedMessageIds.contains(reply.id),
                                    showThreadPill: false,
                                    isCompact: true,
                                    isForceHovered: hoveredMessageId == reply.id,
                                    isSelected: uiState.activePane == .thread && uiState.selectedMessageId == reply.id,
                                    isEditing: uiState.editingMessageId == reply.id,
                                    isPendingDelete: uiState.pendingDeleteMessageId == reply.id,
                                    workspace: workspace,
                                    handleLookup: { workspace.handleForPrincipal($0) },
                                    onInspectBot: { uiState.inspectedBot = InspectedBotSelection(agent: $0) },
                                    onOpenThread: nil,
                                    onTogglePin: {
                                        Task { await workspace.togglePin(reply) }
                                    },
                                    onToggleReaction: { emoji in
                                        Task { await workspace.toggleReaction(message: reply, emoji: emoji) }
                                    },
                                    onResolvePrompt: resolvePrompt,
                                    onStartEdit: {
                                        uiState.pendingDeleteMessageId = nil
                                        uiState.editingMessageId = reply.id
                                    },
                                    onSaveEdit: { newBody in
                                        try await workspace.editMessage(messageId: reply.id, body: newBody)
                                        if uiState.editingMessageId == reply.id {
                                            uiState.editingMessageId = nil
                                        }
                                    },
                                    onCancelEdit: {
                                        if uiState.editingMessageId == reply.id {
                                            uiState.editingMessageId = nil
                                        }
                                    },
                                    onRequestDelete: {
                                        uiState.pendingDeleteMessageId = reply.id
                                    },
                                    onConfirmDelete: {
                                        confirmDeleteThreadMessage(reply)
                                    },
                                    onCancelDelete: {
                                        if uiState.pendingDeleteMessageId == reply.id {
                                            uiState.pendingDeleteMessageId = nil
                                        }
                                    }
                                )
                                .id(reply.id)
                            }
                        }
                        .padding(.vertical, 8)
                    }
                    .onChange(of: workspace.threadReplies.last?.id) { _, lastId in
                        guard let lastId else { return }
                        withAnimation(.easeOut(duration: 0.15)) {
                            proxy.scrollTo(lastId, anchor: .bottom)
                        }
                    }
                    .onChange(of: uiState.selectedMessageId) { _, newId in
                        guard let newId, uiState.activePane == .thread else { return }
                        withAnimation(.easeOut(duration: 0.12)) {
                            proxy.scrollTo(newId)
                        }
                    }
                }

                if !threadMentionSuggestions.isEmpty {
                    MentionSuggestionsPopupView(
                        suggestions: threadMentionSuggestions,
                        selectedIndex: selectedMentionIndex,
                        workspace: workspace,
                        onSelect: { principal in
                            acceptThreadMention(principal: principal)
                        }
                    )
                    .padding(.horizontal, 12)
                    .padding(.bottom, 6)
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                if let replyError {
                    Text(replyError)
                        .font(.caption)
                        .foregroundStyle(.red)
                }

                MessageComposerView(
                    placeholder: "Reply in thread…",
                    isDisabled: false,
                    isSending: isSendingReply,
                    text: $workspace.activeThreadReplyDraft,
                    attachments: $pendingThreadAttachments,
                    focusTick: uiState.threadComposerFocusTick,
                    hasActiveMentions: !threadMentionSuggestions.isEmpty,
                    onMoveMentionSelection: { delta in
                        moveThreadMentionSelection(delta: delta)
                    },
                    onAcceptMention: {
                        acceptThreadMention()
                    },
                    onDismissMentions: {
                        dismissedMentionToken = activeThreadMention?.tokenText
                    },
                    onPickFiles: pickThreadFiles,
                    onPasteAttachments: pasteThreadAttachments,
                    onExitUpToMessages: {
                        uiState.activePane = .thread
                        uiState.selectedMessageId = (workspace.threadReplies.last ?? workspace.activeThreadRoot)?.id
                    },
                    onFocusEntered: {
                        uiState.activePane = .thread
                        uiState.selectedMessageId = nil
                        uiState.pendingDeleteMessageId = nil
                    },
                    onSend: { sendThreadReply(rootId: root.id) }
                )
            }
            .padding(12)
            .onAppear {
                if uiState.selectedMessageId == nil {
                    uiState.threadComposerFocusTick &+= 1
                }
            }
            .overlay {
                if isThreadDropTargeted {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(.ultraThinMaterial)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(Color.accentColor.opacity(0.6), style: StrokeStyle(lineWidth: 2, dash: [6, 4]))
                        )
                        .overlay {
                            Label("Drop files to attach to thread", systemImage: "tray.and.arrow.down.fill")
                                .font(.callout.weight(.medium))
                                .foregroundStyle(Color.accentColor)
                        }
                        .padding(8)
                        .allowsHitTesting(false)
                }
            }
            .onDrop(of: [.fileURL, .image], isTargeted: $isThreadDropTargeted) { providers in
                AttachmentPicker.handleDrop(providers: providers) { loaded in
                    pendingThreadAttachments.append(contentsOf: loaded)
                    uiState.threadComposerFocusTick &+= 1
                }
            }
            .onChange(of: activeThreadMention?.tokenText) { _, newValue in
                selectedMentionIndex = 0
                if newValue != dismissedMentionToken {
                    dismissedMentionToken = nil
                }
            }
        } else {
            ContentUnavailableView(
                "No Thread Open",
                systemImage: "bubble.left.and.bubble.right",
                description: Text("Select a message reply pill to inspect its thread.")
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private var pinsContent: some View {
        if workspace.pinnedMessages.isEmpty {
            ContentUnavailableView(
                "No Pinned Runbooks",
                systemImage: "pin",
                description: Text("Pin important runbooks, checklists, or decisions from the channel timeline.")
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 10) {
                    ForEach(workspace.pinnedMessages, id: \.id) { message in
                        VStack(alignment: .leading, spacing: 0) {
                            MessageRowView(
                                message: message,
                                currentPrincipalId: workspace.server.principalId,
                                isPinned: workspace.pinnedMessageIds.contains(message.id),
                                showThreadPill: true,
                                isCompact: true,
                                isForceHovered: hoveredMessageId == message.id,
                                isSelected: false,
                                isEditing: uiState.editingMessageId == message.id,
                                isPendingDelete: uiState.pendingDeleteMessageId == message.id,
                                workspace: workspace,
                                handleLookup: { workspace.handleForPrincipal($0) },
                                onInspectBot: { uiState.inspectedBot = InspectedBotSelection(agent: $0) },
                                onOpenThread: {
                                    uiState.selectedMessageId = nil
                                    uiState.pendingDeleteMessageId = nil
                                    uiState.activePane = .thread
                                    uiState.inspectorMode = .thread
                                    uiState.threadComposerFocusTick &+= 1
                                    Task {
                                        await workspace.openThread(message)
                                        uiState.inspectorMode = .thread
                                        uiState.threadComposerFocusTick &+= 1
                                    }
                                },
                                onTogglePin: {
                                    Task { await workspace.togglePin(message) }
                                },
                                onToggleReaction: { emoji in
                                    Task { await workspace.toggleReaction(message: message, emoji: emoji) }
                                },
                                onResolvePrompt: resolvePrompt,
                                onStartEdit: {
                                    uiState.pendingDeleteMessageId = nil
                                    uiState.editingMessageId = message.id
                                },
                                onSaveEdit: { newBody in
                                    try await workspace.editMessage(messageId: message.id, body: newBody)
                                    if uiState.editingMessageId == message.id {
                                        uiState.editingMessageId = nil
                                    }
                                },
                                onCancelEdit: {
                                    if uiState.editingMessageId == message.id {
                                        uiState.editingMessageId = nil
                                    }
                                },
                                onRequestDelete: {
                                    uiState.pendingDeleteMessageId = message.id
                                },
                                onConfirmDelete: {
                                    confirmDeletePinnedMessage(message)
                                },
                                onCancelDelete: {
                                    if uiState.pendingDeleteMessageId == message.id {
                                        uiState.pendingDeleteMessageId = nil
                                    }
                                }
                            )
                        }
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .stroke(AltingTheme.hairline, lineWidth: 1)
                        )
                    }
                }
                .padding(12)
            }
        }
    }

    private func moveThreadMentionSelection(delta: Int) {
        let count = threadMentionSuggestions.count
        guard count > 0 else { return }
        let clamped = max(0, min(selectedMentionIndex, count - 1))
        selectedMentionIndex = (clamped + delta + count) % count
    }

    private func acceptThreadMention(principal: FfiPrincipal? = nil) {
        guard let activeThreadMention else { return }
        let suggestions = threadMentionSuggestions
        guard !suggestions.isEmpty else { return }
        let chosen: FfiPrincipal
        if let principal {
            chosen = principal
        } else {
            let clamped = max(0, min(selectedMentionIndex, suggestions.count - 1))
            chosen = suggestions[clamped]
        }
        workspace.activeThreadReplyDraft = MentionAutocomplete.applyMention(
            handle: chosen.handle,
            to: workspace.activeThreadReplyDraft,
            mention: activeThreadMention
        )
        selectedMentionIndex = 0
        dismissedMentionToken = nil
    }

    private func pickThreadFiles() {
        let picked = AttachmentPicker.pickFiles(allowMultiple: true)
        if !picked.isEmpty {
            pendingThreadAttachments.append(contentsOf: picked)
            uiState.threadComposerFocusTick &+= 1
        }
    }

    private func pasteThreadAttachments() -> Bool {
        let pasted = AttachmentPicker.readPasteboardAttachments()
        guard !pasted.isEmpty else { return false }
        pendingThreadAttachments.append(contentsOf: pasted)
        uiState.threadComposerFocusTick &+= 1
        return true
    }

    private func sendThreadReply(rootId: String) {
        let body = workspace.activeThreadReplyDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let attachmentsToSend = pendingThreadAttachments
        guard !body.isEmpty || !attachmentsToSend.isEmpty,
              let channelId = workspace.selectedChannelId else {
            return
        }
        workspace.activeThreadReplyDraft = ""
        selectedMentionIndex = 0
        dismissedMentionToken = nil
        isSendingReply = true
        replyError = nil
        Task {
            do {
                let blocks = try await AttachmentPicker.uploadAttachments(
                    attachmentsToSend,
                    workspace: workspace,
                    channelId: channelId
                )
                try await workspace.sendMessage(body: body, threadRootId: rootId, blocks: blocks)
                pendingThreadAttachments.removeAll { sent in
                    attachmentsToSend.contains(where: { $0.id == sent.id })
                }
            } catch {
                replyError = AltingFormatters.errorMessage(error)
                if workspace.activeThreadReplyDraft.isEmpty {
                    workspace.activeThreadReplyDraft = body
                }
            }
            isSendingReply = false
        }
    }

    private func resolvePrompt(promptId: String, selectedOptions: [String], comment: String?) async {
        try? await workspace.resolvePrompt(
            promptId: promptId,
            selectedOptions: selectedOptions,
            comment: comment
        )
    }

    private func confirmDeleteThreadMessage(_ message: FfiMessage) {
        let list: [FfiMessage]
        if let root = workspace.activeThreadRoot {
            list = [root] + workspace.threadReplies
        } else {
            list = workspace.threadReplies
        }
        if uiState.selectedMessageId == message.id,
           let idx = list.firstIndex(where: { $0.id == message.id }) {
            if idx + 1 < list.count {
                uiState.selectedMessageId = list[idx + 1].id
            } else if idx > 0 {
                uiState.selectedMessageId = list[idx - 1].id
            } else {
                uiState.selectedMessageId = nil
            }
        }
        if uiState.pendingDeleteMessageId == message.id {
            uiState.pendingDeleteMessageId = nil
        }
        Task {
            try? await workspace.deleteMessage(message: message)
        }
    }

    private func confirmDeletePinnedMessage(_ message: FfiMessage) {
        if uiState.pendingDeleteMessageId == message.id {
            uiState.pendingDeleteMessageId = nil
        }
        if uiState.selectedMessageId == message.id {
            uiState.selectedMessageId = nil
        }
        Task {
            try? await workspace.deleteMessage(message: message)
        }
    }
}
