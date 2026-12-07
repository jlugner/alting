import AltingKit
import SwiftUI
import UniformTypeIdentifiers

struct ChannelTimelineView: View {
    @Bindable var appModel: AppModel
    @Bindable var workspace: WorkspaceStore
    @Bindable var uiState: MacUiState

    @State private var isSending = false
    @State private var sendError: String?
    @State private var pendingAttachments: [PendingAttachment] = []
    @State private var isDropTargeted = false
    @State private var showInvitePopover = false
    @State private var showHeaderProfilePopover = false
    @State private var isCreatingWorkspaceInvite = false
    @State private var inviteStatusMessage: String?
    @State private var selectedMentionIndex = 0
    @State private var dismissedMentionToken: String?

    private var activeMention: ActiveMentionQuery? {
        MentionAutocomplete.detectActiveMention(in: workspace.activeComposerDraft)
    }

    private var mentionSuggestions: [FfiPrincipal] {
        guard let activeMention, dismissedMentionToken != activeMention.tokenText else {
            return []
        }
        return workspace.mentionCandidates(matching: activeMention.query)
    }

    private var activityText: String? {
        guard let selectedId = workspace.selectedChannelId else { return nil }
        if let status = workspace.channelActivities[selectedId], !status.isEmpty {
            return formatActivity(status, defaultActor: nil)
        }
        let channelIds = Set(workspace.channels.map(\.id))
        let nonChannelEntries = workspace.channelActivities
            .filter { !channelIds.contains($0.key) && !$0.value.isEmpty }
            .sorted(by: { $0.key < $1.key })
        guard !nonChannelEntries.isEmpty else { return nil }
        return nonChannelEntries
            .map { formatActivity($0.value, defaultActor: resolveActorHandle(for: $0.key)) }
            .joined(separator: " · ")
    }

    var body: some View {
        Group {
            if let channel = workspace.selectedChannel {
                VStack(spacing: 0) {
                    channelHeader(channel)

                    AltingHairline()

                    ZStack(alignment: .bottomLeading) {
                        messageList(channel)

                        if !mentionSuggestions.isEmpty {
                            MentionSuggestionsPopupView(
                                suggestions: mentionSuggestions,
                                selectedIndex: selectedMentionIndex,
                                workspace: workspace,
                                onSelect: { principal in
                                    acceptMention(principal: principal)
                                }
                            )
                            .padding(.horizontal, 16)
                            .padding(.bottom, 6)
                        }
                    }

                    VStack(alignment: .leading, spacing: 8) {
                        if let activityText {
                            activityBar(activityText)
                        }

                        if let sendError {
                            Text(sendError)
                                .font(.caption)
                                .foregroundStyle(.red)
                                .padding(.horizontal, 6)
                        }

                        MessageComposerView(
                            placeholder: "Message \(AltingFormatters.channelPrefixedName(channel))",
                            isDisabled: channel.isArchived,
                            isSending: isSending,
                            text: $workspace.activeComposerDraft,
                            attachments: $pendingAttachments,
                            focusTick: uiState.channelComposerFocusTick,
                            hasActiveMentions: !mentionSuggestions.isEmpty,
                            onMoveMentionSelection: { delta in
                                moveMentionSelection(delta: delta)
                            },
                            onAcceptMention: {
                                acceptMention()
                            },
                            onDismissMentions: {
                                dismissedMentionToken = activeMention?.tokenText
                            },
                            onPickFiles: pickFiles,
                            onPasteAttachments: pasteAttachments,
                            onExitUpToMessages: {
                                uiState.activePane = .channel
                                uiState.selectedMessageId = workspace.messages.last?.id
                            },
                            onFocusEntered: {
                                uiState.activePane = .channel
                                uiState.selectedMessageId = nil
                                uiState.pendingDeleteMessageId = nil
                            },
                            onSend: sendDraft
                        )
                    }
                    .padding(.horizontal, 20)
                    .padding(.top, 4)
                    .padding(.bottom, 16)
                }
                .overlay {
                    if isDropTargeted && !channel.isArchived {
                        dropOverlay(channel: channel)
                    }
                }
                .onDrop(of: [.fileURL, .image], isTargeted: $isDropTargeted) { providers in
                    guard !channel.isArchived else { return false }
                    return AttachmentPicker.handleDrop(providers: providers) { loaded in
                        pendingAttachments.append(contentsOf: loaded)
                        uiState.channelComposerFocusTick &+= 1
                    }
                }
                .onChange(of: activeMention?.tokenText) { _, newValue in
                    selectedMentionIndex = 0
                    if newValue != dismissedMentionToken {
                        dismissedMentionToken = nil
                    }
                }
            } else {
                ContentUnavailableView(
                    "No Channel Selected",
                    systemImage: "number",
                    description: Text("Select a channel from the sidebar or press ⌘K to jump anywhere.")
                )
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(AltingTheme.timelineBackground)
    }

    private func resolveDmPeer(for channel: FfiChannel) -> FfiPrincipal? {
        guard channel.kind == .dm, let rawName = channel.name else { return nil }
        let cleanHandle = rawName.hasPrefix("@") ? String(rawName.dropFirst()) : rawName
        return workspace.principals.first { $0.handle.caseInsensitiveCompare(cleanHandle) == .orderedSame }
            ?? workspace.agents.first { $0.principal.handle.caseInsensitiveCompare(cleanHandle) == .orderedSame }?.principal
    }

    private func channelHeader(_ channel: FfiChannel) -> some View {
        ZStack {
            WindowDragRegion()

            HStack(spacing: 8) {
                if !uiState.isInlineSidebarVisible {
                    GhostIconButton(
                        systemImage: "sidebar.left",
                        isActive: uiState.sidebarOverlayOpen,
                        helpText: uiState.sidebarOverlayOpen ? "Hide Sidebar (⌘⇧S)" : "Show Sidebar (⌘⇧S)"
                    ) {
                        uiState.toggleSidebar()
                    }
                    .transition(.opacity.combined(with: .scale(scale: 0.88)))
                }

                if let peer = resolveDmPeer(for: channel) {
                    let botConfig = workspace.agents.first(where: { $0.principal.id == peer.id })
                    Button {
                        showHeaderProfilePopover = true
                    } label: {
                        HStack(spacing: 8) {
                            PrincipalAvatarView(principal: peer, size: 20, workspace: workspace)
                            Text("@\(peer.handle)")
                                .font(.system(size: 14, weight: .semibold))
                                .lineLimit(1)
                                .truncationMode(.tail)
                            if peer.kind == .agent {
                                let ownerId = peer.ownerHumanId ?? botConfig?.ownerHumanId
                                let ownerHandle = ownerId.flatMap { workspace.handleForPrincipal($0) }
                                Text(ownerHandle.map { "BOT · owned by @\($0)" } ?? "BOT")
                                    .font(.system(size: 12))
                                    .foregroundStyle(.tertiary)
                                    .lineLimit(1)
                            }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(botConfig != nil ? "View & configure @\(peer.handle)" : "View @\(peer.handle)'s profile")
                    .popover(isPresented: $showHeaderProfilePopover, arrowEdge: .bottom) {
                        PrincipalProfilePopover(
                            principal: peer,
                            workspace: workspace,
                            onInspectBot: { uiState.inspectedBot = InspectedBotSelection(agent: $0) },
                            onDismiss: { showHeaderProfilePopover = false }
                        )
                    }
                } else {
                    HStack(spacing: 3) {
                        if channel.kind == .private {
                            Image(systemName: "lock")
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(.tertiary)
                        } else {
                            Text("#")
                                .font(.system(size: 14, weight: .regular))
                                .foregroundStyle(.tertiary)
                        }
                        Text(AltingFormatters.channelDisplayName(channel))
                            .font(.system(size: 14, weight: .semibold))
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                    .layoutPriority(1)
                }

                if !channel.topic.isEmpty {
                    Text(channel.topic)
                        .font(.system(size: 12.5))
                        .foregroundStyle(.tertiary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .padding(.leading, 4)
                        .layoutPriority(-1)
                }

                Spacer(minLength: 8)

                if let peer = resolveDmPeer(for: channel),
                   let botConfig = workspace.agents.first(where: { $0.principal.id == peer.id }) {
                    let isOwner = botConfig.ownerHumanId == workspace.server.principalId
                    GhostIconButton(
                        systemImage: isOwner ? "slider.horizontal.3" : "info.circle",
                        helpText: isOwner ? "Configure @\(peer.handle)" : "Bot Info"
                    ) {
                        uiState.inspectedBot = InspectedBotSelection(agent: botConfig)
                    }
                }

                if channel.kind == .private || ((channel.kind == .public) && !workspace.agents.isEmpty) {
                    GhostIconButton(
                        systemImage: "person.badge.plus",
                        isActive: showInvitePopover,
                        helpText: channel.kind == .private ? "Invite to channel" : "Add bot to channel"
                    ) {
                        inviteStatusMessage = nil
                        showInvitePopover = true
                    }
                    .popover(isPresented: $showInvitePopover, arrowEdge: .bottom) {
                        invitePopoverContent(channel)
                    }
                }

                GhostIconButton(
                    systemImage: "pin",
                    isActive: uiState.inspectorMode == .pins,
                    trailingText: workspace.pinnedMessageIds.isEmpty ? nil : "\(workspace.pinnedMessageIds.count)",
                    helpText: "Pinned Messages"
                ) {
                    togglePinsInspector()
                }
            }
            // Leave room for the traffic lights when the inline sidebar is hidden.
            .padding(.leading, uiState.isInlineSidebarVisible ? 18 : 78)
            .padding(.trailing, 12)
            .animation(AltingMotion.panel, value: uiState.isInlineSidebarVisible)
        }
        .frame(height: 52)
        .background(AltingTheme.timelineBackground)
    }

    private func invitePopoverContent(_ channel: FfiChannel) -> some View {
        let people = workspace.principals
            .filter { $0.kind == .human && $0.id != workspace.currentPrincipal?.id }
            .sorted { $0.handle.localizedCaseInsensitiveCompare($1.handle) == .orderedAscending }

        return VStack(alignment: .leading, spacing: 10) {
            Text("Invite to #\(AltingFormatters.channelDisplayName(channel))")
                .font(.system(size: 13.5, weight: .semibold))

            if !people.isEmpty {
                Text("People")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.secondary)

                ForEach(people, id: \.id) { person in
                    HStack(spacing: 8) {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(person.displayName.isEmpty ? "@\(person.handle)" : person.displayName)
                                .font(.system(size: 12.5, weight: .medium))
                                .lineLimit(1)
                            Text("@\(person.handle)")
                                .font(.system(size: 11))
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                        Spacer()
                        Button("Add") {
                            invitePrincipal(person.id, label: "@\(person.handle)", channelId: channel.id)
                        }
                        .buttonStyle(AltingSecondaryButtonStyle(compact: true))
                    }
                }

                AltingHairline()
            }

            if !workspace.agents.isEmpty {
                Text("Bots & Agents")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.secondary)

                ForEach(workspace.agents, id: \.principal.id) { agent in
                    HStack(spacing: 8) {
                        Text("@\(agent.principal.handle)")
                            .font(.system(size: 12.5))
                            .lineLimit(1)
                        Spacer()
                        Button("Add") {
                            invitePrincipal(agent.principal.id, label: "@\(agent.principal.handle)", channelId: channel.id)
                        }
                        .buttonStyle(AltingSecondaryButtonStyle(compact: true))
                    }
                }

                AltingHairline()
            }

            VStack(alignment: .leading, spacing: 6) {
                Text("Invite someone new to workspace")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.secondary)

                Button {
                    copyWorkspaceInviteLink()
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: isCreatingWorkspaceInvite ? "hourglass" : "link.badge.plus")
                            .font(.system(size: 11.5, weight: .medium))
                        Text(isCreatingWorkspaceInvite ? "Generating link…" : "Copy Workspace Invite Link")
                            .font(.system(size: 12.5, weight: .medium))
                    }
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(AltingPrimaryButtonStyle(compact: true))
                .disabled(isCreatingWorkspaceInvite)
            }

            if let inviteStatusMessage {
                Text(inviteStatusMessage)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
            }
        }
        .padding(14)
        .frame(width: 296)
    }

    private func copyWorkspaceInviteLink() {
        isCreatingWorkspaceInvite = true
        inviteStatusMessage = nil
        Task {
            do {
                let code = try await workspace.createInvite(maxUses: nil, expiresInHours: 72)
                let link = AltingFormatters.inviteLink(serverUrl: workspace.server.url, code: code)
                AltingFormatters.copyToClipboard(link)
                inviteStatusMessage = "Copied invite link (valid 72h)"
            } catch {
                inviteStatusMessage = AltingFormatters.errorMessage(error)
            }
            isCreatingWorkspaceInvite = false
        }
    }

    private func messageList(_ channel: FfiChannel) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                if workspace.timelineRows.isEmpty {
                    VStack(spacing: 10) {
                        Image(systemName: AltingFormatters.channelSymbol(channel.kind))
                            .font(.largeTitle)
                            .foregroundStyle(.secondary)
                        Text("This is the start of \(AltingFormatters.channelPrefixedName(channel))")
                            .font(.headline)
                        if !channel.description.isEmpty {
                            Text(channel.description)
                                .font(.callout)
                                .foregroundStyle(.secondary)
                                .multilineTextAlignment(.center)
                                .frame(maxWidth: 420)
                        }
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 60)
                } else {
                    LazyVStack(alignment: .leading, spacing: 1) {
                        ForEach(workspace.timelineRows) { row in
                            switch row {
                            case let .dateSeparator(_, label):
                                dateSeparatorPill(label)
                            case let .message(message, isGrouped):
                                MessageRowView(
                                    message: message,
                                    currentPrincipalId: workspace.server.principalId,
                                    isPinned: workspace.pinnedMessageIds.contains(message.id),
                                    showThreadPill: true,
                                    isGrouped: isGrouped,
                                    isForceHovered: uiState.hoveredMessageId == message.id,
                                    isSelected: uiState.activePane == .channel && uiState.selectedMessageId == message.id,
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
                                    onResolvePrompt: { promptId, selectedOptions, comment in
                                        try? await workspace.resolvePrompt(
                                            promptId: promptId,
                                            selectedOptions: selectedOptions,
                                            comment: comment
                                        )
                                    },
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
                                        confirmDeleteChannelMessage(message)
                                    },
                                    onCancelDelete: {
                                        if uiState.pendingDeleteMessageId == message.id {
                                            uiState.pendingDeleteMessageId = nil
                                        }
                                    }
                                )
                                .id(message.id)
                            }
                        }
                    }
                    .padding(.vertical, 12)
                }
            }
            .onChange(of: workspace.messages.last?.id) { _, lastId in
                guard let lastId else { return }
                withAnimation(.easeOut(duration: 0.18)) {
                    proxy.scrollTo(lastId, anchor: .bottom)
                }
            }
            .onChange(of: workspace.selectedChannelId) { _, _ in
                if let lastId = workspace.messages.last?.id {
                    proxy.scrollTo(lastId, anchor: .bottom)
                }
            }
            .onChange(of: uiState.selectedMessageId) { _, newId in
                guard let newId, uiState.activePane == .channel else { return }
                withAnimation(.easeOut(duration: 0.12)) {
                    proxy.scrollTo(newId)
                }
            }
        }
    }

    private func dateSeparatorPill(_ label: String) -> some View {
        HStack {
            Spacer()
            Text(label)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(.tertiary)
            Spacer()
        }
        .padding(.vertical, 10)
    }

    private func activityBar(_ text: String) -> some View {
        HStack(spacing: 6) {
            Image(systemName: "ellipsis")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.secondary)
                .symbolEffect(.pulse)
            Text(text)
                .font(.system(size: 11.5))
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .padding(.horizontal, 6)
    }

    private func togglePinsInspector() {
        withAnimation(AltingMotion.panel) {
            if uiState.inspectorMode == .pins {
                uiState.inspectorMode = workspace.activeThreadRoot != nil ? .thread : .hidden
            } else {
                uiState.inspectorMode = .pins
            }
        }
        if uiState.inspectorMode == .pins {
            Task {
                await workspace.loadPins()
            }
        }
    }

    private func invitePrincipal(_ principalId: String, label: String, channelId: String) {
        Task {
            do {
                try await workspace.inviteMemberToChannel(channelId: channelId, principalId: principalId)
                inviteStatusMessage = "Invited \(label)"
            } catch {
                inviteStatusMessage = AltingFormatters.errorMessage(error)
            }
        }
    }

    private func moveMentionSelection(delta: Int) {
        let count = mentionSuggestions.count
        guard count > 0 else { return }
        let clamped = max(0, min(selectedMentionIndex, count - 1))
        selectedMentionIndex = (clamped + delta + count) % count
    }

    private func acceptMention(principal: FfiPrincipal? = nil) {
        guard let activeMention else { return }
        let suggestions = mentionSuggestions
        guard !suggestions.isEmpty else { return }
        let chosen: FfiPrincipal
        if let principal {
            chosen = principal
        } else {
            let clamped = max(0, min(selectedMentionIndex, suggestions.count - 1))
            chosen = suggestions[clamped]
        }
        workspace.activeComposerDraft = MentionAutocomplete.applyMention(
            handle: chosen.handle,
            to: workspace.activeComposerDraft,
            mention: activeMention
        )
        selectedMentionIndex = 0
        dismissedMentionToken = nil
    }

    private func dropOverlay(channel: FfiChannel) -> some View {
        ZStack {
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .fill(.ultraThinMaterial)
                .overlay(
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .strokeBorder(Color.accentColor.opacity(0.6), style: StrokeStyle(lineWidth: 2, dash: [8, 6]))
                )
            VStack(spacing: 10) {
                Image(systemName: "tray.and.arrow.down.fill")
                    .font(.system(size: 30, weight: .semibold))
                    .foregroundStyle(Color.accentColor)
                Text("Drop files to share in \(AltingFormatters.channelPrefixedName(channel))")
                    .font(.headline)
            }
            .padding(24)
        }
        .padding(12)
        .allowsHitTesting(false)
    }

    private func pickFiles() {
        let picked = AttachmentPicker.pickFiles(allowMultiple: true)
        if !picked.isEmpty {
            pendingAttachments.append(contentsOf: picked)
            uiState.channelComposerFocusTick &+= 1
        }
    }

    private func pasteAttachments() -> Bool {
        let pasted = AttachmentPicker.readPasteboardAttachments()
        guard !pasted.isEmpty else { return false }
        pendingAttachments.append(contentsOf: pasted)
        uiState.channelComposerFocusTick &+= 1
        return true
    }

    private func sendDraft() {
        let body = workspace.activeComposerDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let attachmentsToSend = pendingAttachments
        guard !body.isEmpty || !attachmentsToSend.isEmpty,
              let channelId = workspace.selectedChannelId else {
            return
        }

        workspace.activeComposerDraft = ""
        selectedMentionIndex = 0
        dismissedMentionToken = nil
        isSending = true
        sendError = nil
        Task {
            do {
                let blocks = try await AttachmentPicker.uploadAttachments(
                    attachmentsToSend,
                    workspace: workspace,
                    channelId: channelId
                )
                try await workspace.sendMessage(body: body, threadRootId: nil, blocks: blocks)
                pendingAttachments.removeAll { sent in
                    attachmentsToSend.contains(where: { $0.id == sent.id })
                }
            } catch {
                sendError = AltingFormatters.errorMessage(error)
                if workspace.activeComposerDraft.isEmpty {
                    workspace.activeComposerDraft = body
                }
            }
            isSending = false
        }
    }

    private func resolveActorHandle(for key: String) -> String {
        if let agent = workspace.agents.first(where: { $0.principal.id == key }) {
            return "@\(agent.principal.handle)"
        }
        if let msg = workspace.messages.last(where: { $0.author.id == key }) {
            return "@\(msg.author.handle)"
        }
        return key.hasPrefix("@") ? key : "@\(key)"
    }

    private func formatActivity(_ raw: String, defaultActor: String?) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if let colonRange = trimmed.range(of: ": ") {
            let actor = String(trimmed[..<colonRange.lowerBound])
            let status = String(trimmed[colonRange.upperBound...])
            let suffix = (status.hasSuffix("...") || status.hasSuffix("…")) ? "" : "…"
            return "\(actor) is \(status)\(suffix)"
        }
        if trimmed.hasSuffix("...") || trimmed.hasSuffix("…") || trimmed.contains(" is ") {
            return trimmed
        }
        if let actor = defaultActor {
            return "\(actor) is \(trimmed)…"
        }
        return "Agent is \(trimmed)…"
    }

    private func confirmDeleteChannelMessage(_ message: FfiMessage) {
        let list = workspace.messages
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
}

struct MessageRowView: View {
    let message: FfiMessage
    let currentPrincipalId: String
    let isPinned: Bool
    let showThreadPill: Bool
    var isGrouped: Bool = false
    var isCompact: Bool = false
    var isForceHovered: Bool = false
    var isSelected: Bool = false
    var isEditing: Bool = false
    var isPendingDelete: Bool = false
    var workspace: WorkspaceStore? = nil
    var handleLookup: ((String) -> String?)? = nil
    var onInspectBot: ((FfiAgentConfig) -> Void)? = nil
    let onOpenThread: (() -> Void)?
    let onTogglePin: (() -> Void)?
    let onToggleReaction: (String) -> Void
    let onResolvePrompt: (String, [String], String?) async -> Void
    var onStartEdit: (() -> Void)? = nil
    var onSaveEdit: ((String) async throws -> Void)? = nil
    var onCancelEdit: (() -> Void)? = nil
    var onRequestDelete: (() -> Void)? = nil
    var onConfirmDelete: (() -> Void)? = nil
    var onCancelDelete: (() -> Void)? = nil

    @State private var isHovering = false
    @State private var isHoveringAuthor = false
    @State private var showAuthorProfile = false

    private static let quickEmojis = ["👀", "✅", "👍", "🚀"]

    private var effectiveHover: Bool { isHovering || isForceHovered }
    private var avatarSize: CGFloat { isCompact ? 24 : 28 }
    private var gutterSpacing: CGFloat { isCompact ? 9 : 12 }

    var body: some View {
        HStack(alignment: .top, spacing: gutterSpacing) {
            if isGrouped {
                Text(AltingFormatters.shortTimeOnly(message.createdAt))
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
                    .frame(width: avatarSize, alignment: .trailing)
                    .padding(.top, 2)
                    .opacity(effectiveHover ? 1 : 0)
            } else {
                Button {
                    if workspace != nil {
                        showAuthorProfile = true
                    }
                } label: {
                    PrincipalAvatarView(principal: message.author, size: avatarSize, workspace: workspace)
                        .padding(.top, 1)
                }
                .buttonStyle(.plain)
                .help("View @\(message.author.handle)")
            }

            VStack(alignment: .leading, spacing: 4) {
                if !isGrouped {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        let displayName = message.author.displayName.isEmpty
                            ? message.author.handle
                            : message.author.displayName

                        Button {
                            if workspace != nil {
                                showAuthorProfile = true
                            }
                        } label: {
                            Text(displayName)
                                .font(.system(size: 13, weight: .semibold))
                                .underline(isHoveringAuthor && workspace != nil, color: .secondary)
                        }
                        .buttonStyle(.plain)
                        .onHover { isHoveringAuthor = $0 }
                        .help("View @\(message.author.handle)")
                        .popover(isPresented: $showAuthorProfile, arrowEdge: .bottom) {
                            if let workspace {
                                PrincipalProfilePopover(
                                    principal: message.author,
                                    workspace: workspace,
                                    onInspectBot: onInspectBot,
                                    onDismiss: { showAuthorProfile = false }
                                )
                            }
                        }

                        PrincipalKindBadge(kind: message.author.kind)

                        Text(AltingFormatters.timestamp(message.createdAt))
                            .font(.system(size: 11).monospacedDigit())
                            .foregroundStyle(.tertiary)

                        if message.editedAt != nil {
                            Text("edited")
                                .font(.system(size: 11))
                                .foregroundStyle(.tertiary)
                        }

                        Spacer(minLength: 0)
                    }
                }

                if isEditing, let onSaveEdit, let onCancelEdit {
                    InlineMessageEditorView(
                        initialBody: message.body,
                        allowsEmptyBody: !message.blocks.isEmpty,
                        onSave: onSaveEdit,
                        onCancel: onCancelEdit
                    )
                } else if !message.body.isEmpty {
                    RichMessageBodyView(message: message)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }

                if !message.blocks.isEmpty {
                    MessageBlocksListView(
                        blocks: message.blocks,
                        currentPrincipalId: currentPrincipalId,
                        handleLookup: { handleLookup?($0) },
                        onResolvePrompt: onResolvePrompt,
                        cachedAttachmentImage: { attachmentId in
                            workspace?.attachmentCache.cachedImage(for: attachmentId)
                        },
                        loadAttachmentData: workspace.map { store in
                            { attachmentId in
                                try await store.downloadAttachmentData(attachmentId: attachmentId)
                            }
                        }
                    )
                    .padding(.top, 2)
                }

                if !message.reactions.isEmpty {
                    ReactionFlowLayout(spacing: 6) {
                        ForEach(message.reactions, id: \.emoji) { group in
                            let reactedByMe = group.principalIds.contains(currentPrincipalId)
                            Button {
                                onToggleReaction(group.emoji)
                            } label: {
                                HStack(spacing: 4) {
                                    Text(group.emoji)
                                        .font(.caption)
                                    Text("\(group.count)")
                                        .font(.caption2.weight(.semibold))
                                        .monospacedDigit()
                                }
                                .padding(.horizontal, 7)
                                .padding(.vertical, 2.5)
                                .background(
                                    reactedByMe ? AltingTheme.accent.opacity(0.12) : AltingTheme.subtlePillBackground,
                                    in: Capsule()
                                )
                                .foregroundStyle(reactedByMe ? AltingTheme.accent : Color.secondary)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.top, 2)
                }

                if showThreadPill && message.replyCount > 0, let onOpenThread {
                    Button(action: onOpenThread) {
                        HStack(spacing: 5) {
                            Text("\(message.replyCount) \(message.replyCount == 1 ? "reply" : "replies")")
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(AltingTheme.accent)
                            if let lastReplyAt = message.lastReplyAt {
                                Text(AltingFormatters.timestamp(lastReplyAt))
                                    .font(.system(size: 11))
                                    .foregroundStyle(.tertiary)
                            }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .padding(.top, 2)
                }
                if isPendingDelete {
                    HStack(spacing: 8) {
                        Image(systemName: "trash")
                            .font(.caption)
                            .foregroundStyle(.red)
                        Text("Delete this message?")
                            .font(.caption.weight(.medium))
                            .foregroundStyle(.primary)
                        Spacer(minLength: 8)
                        Button("Cancel (Esc)") {
                            onCancelDelete?()
                        }
                        .buttonStyle(AltingSecondaryButtonStyle(compact: true))
                        Button("Delete (↵)", role: .destructive) {
                            onConfirmDelete?()
                        }
                        .buttonStyle(AltingDestructiveButtonStyle(compact: true))
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .background(Color.red.opacity(0.08), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .stroke(Color.red.opacity(0.28), lineWidth: 1)
                    )
                    .padding(.top, 2)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, isCompact ? 14 : 20)
        .padding(.top, isGrouped ? 2 : (isCompact ? 7 : 10))
        .padding(.bottom, isGrouped ? 2 : (isCompact ? 5 : 6))
        .background(
            isSelected
                ? AltingTheme.accent.opacity(0.06)
                : (effectiveHover ? Color.primary.opacity(0.022) : Color.clear)
        )
        // A clear background is not hit-testable, so without this the row's
        // .onHover only fires over the avatar/name/text, not the empty space.
        .contentShape(Rectangle())
        .overlay(alignment: .leading) {
            if isSelected {
                Rectangle()
                    .fill(AltingTheme.accent)
                    .frame(width: 2)
            }
        }
        .overlay(alignment: .topTrailing) {
            if (effectiveHover || isSelected) && !isEditing {
                actionToolbar
                    .padding(.trailing, 14)
                    .padding(.top, 4)
            }
        }
        .zIndex((effectiveHover || isSelected) ? 10 : 0)
        .onHover { hovering in
            isHovering = hovering
        }
    }

    private var actionToolbar: some View {
        HStack(spacing: 2) {
            ForEach(Array(Self.quickEmojis.enumerated()), id: \.element) { index, emoji in
                HoverToolbarIconButton(
                    helpText: "React with \(emoji) (\(index + 1))"
                ) {
                    onToggleReaction(emoji)
                } label: {
                    Text(emoji)
                        .font(.caption)
                }
            }

            HoverToolbarIconButton(helpText: "Copy Message (C)") {
                AltingFormatters.copyToClipboard(message.body)
            } label: {
                Image(systemName: "doc.on.doc")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            if let onOpenThread {
                HoverToolbarIconButton(helpText: "Reply in Thread (R)", action: onOpenThread) {
                    Image(systemName: "arrowshape.turn.up.left")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }

            if let onTogglePin {
                HoverToolbarIconButton(
                    helpText: isPinned ? "Unpin Message (P)" : "Pin Runbook / Message (P)",
                    action: onTogglePin
                ) {
                    Image(systemName: isPinned ? "pin.fill" : "pin")
                        .font(.caption)
                        .foregroundStyle(isPinned ? Color.primary : Color.secondary)
                }
            }

            if message.author.id == currentPrincipalId {
                if let onStartEdit {
                    HoverToolbarIconButton(helpText: "Edit Message (E)", action: onStartEdit) {
                        Image(systemName: "pencil")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }

                if let onRequestDelete {
                    HoverToolbarIconButton(helpText: "Delete Message (⌫)", action: onRequestDelete) {
                        Image(systemName: "trash")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
        .padding(.horizontal, 3)
        .padding(.vertical, 2)
        .background(AltingTheme.elevatedCardBackground, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .stroke(AltingTheme.composerBorder, lineWidth: 1)
        )
        .shadow(color: Color.black.opacity(0.04), radius: 3, y: 1)
    }
}

private struct HoverToolbarIconButton<Label: View>: View {
    let helpText: String
    let action: () -> Void
    @ViewBuilder let label: () -> Label

    @State private var isHovering = false

    var body: some View {
        Button(action: action) {
            label()
                .frame(width: 24, height: 24)
                .background(
                    isHovering ? AltingTheme.subtlePillHover : Color.clear,
                    in: RoundedRectangle(cornerRadius: 5, style: .continuous)
                )
                .contentShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
        }
        .buttonStyle(.plain)
        .onHover { hovering in
            isHovering = hovering
        }
        .help(helpText)
    }
}
