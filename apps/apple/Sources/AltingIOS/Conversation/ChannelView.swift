import AltingKit
import SwiftUI

struct ChannelView: View {
    @Bindable var appModel: AppModel
    @Bindable var workspace: WorkspaceStore
    @Bindable var uiState: IOSUiState

    @Environment(\.horizontalSizeClass) private var sizeClass

    private var inspectorShown: Binding<Bool> {
        Binding(
            get: { uiState.inspectorMode != .hidden },
            set: { shown in
                if !shown {
                    uiState.closeInspector(in: workspace)
                }
            }
        )
    }

    var body: some View {
        Group {
            if let channel = workspace.selectedChannel {
                timeline(channel)
                    .safeAreaInset(edge: .bottom, spacing: 0) {
                        composerBar(channel)
                    }
                    .toolbar { toolbar(channel) }
                    .navigationTitle(AltingFormatters.channelDisplayName(channel))
                    .navigationBarTitleDisplayMode(.inline)
            } else {
                ContentUnavailableView {
                    Label("No Channel Selected", systemImage: "bubble.left.and.text.bubble.right")
                } description: {
                    Text("Pick a channel or direct message from the sidebar.")
                } actions: {
                    Button("Search Channels") { uiState.present(.quickSwitcher) }
                        .buttonStyle(.borderedProminent)
                        .buttonBorderShape(.capsule)
                }
            }
        }
        .modifier(InspectorPresentation(
            isCompact: sizeClass == .compact,
            isPresented: inspectorShown,
            workspace: workspace,
            uiState: uiState
        ))
        .confirmationDialog(
            "Delete this message?",
            isPresented: Binding(
                get: { uiState.pendingDeleteMessageId != nil },
                set: { if !$0 { uiState.pendingDeleteMessageId = nil } }
            ),
            titleVisibility: .visible
        ) {
            Button("Delete Message", role: .destructive) {
                confirmDelete()
            }
        } message: {
            Text("This can't be undone.")
        }
    }

    // MARK: - Timeline

    private func timeline(_ channel: FfiChannel) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                if workspace.timelineRows.isEmpty {
                    emptyChannelHeader(channel)
                } else {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(workspace.timelineRows) { row in
                            switch row {
                            case let .dateSeparator(_, label):
                                DateSeparator(label: label)
                            case let .message(message, isGrouped):
                                MessageRow(
                                    message: message,
                                    workspace: workspace,
                                    uiState: uiState,
                                    isGrouped: isGrouped
                                )
                                .id(message.id)
                            }
                        }
                    }
                    .padding(.vertical, 8)
                }
            }
            .defaultScrollAnchor(.bottom)
            .scrollDismissesKeyboard(.interactively)
            .refreshable {
                await workspace.refreshAll()
            }
            .onChange(of: workspace.messages.last?.id) { _, lastId in
                guard let lastId else { return }
                withAnimation(.easeOut(duration: 0.2)) {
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
                withAnimation(.easeOut(duration: 0.15)) {
                    proxy.scrollTo(newId, anchor: .center)
                }
            }
            .onChange(of: uiState.scrollToMessageRequest) { _, target in
                guard let target else { return }
                withAnimation(.easeOut(duration: 0.2)) {
                    proxy.scrollTo(target, anchor: .center)
                }
                uiState.scrollToMessageRequest = nil
            }
        }
    }

    private func emptyChannelHeader(_ channel: FfiChannel) -> some View {
        VStack(spacing: 12) {
            Image(systemName: AltingFormatters.channelSymbol(channel.kind))
                .font(.system(size: 34, weight: .semibold))
                .foregroundStyle(Color.accentColor)
                .frame(width: 72, height: 72)
                .background(Color.accentColor.opacity(0.12), in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            Text("This is the start of \(AltingFormatters.channelPrefixedName(channel))")
                .font(.title3.weight(.semibold))
                .multilineTextAlignment(.center)
            if !channel.description.isEmpty {
                Text(channel.description)
                    .font(.callout)
                    .foregroundStyle(Color.secondary)
                    .multilineTextAlignment(.center)
            }
        }
        .frame(maxWidth: 420)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 24)
        .padding(.vertical, 60)
    }

    // MARK: - Composer

    private func composerBar(_ channel: FfiChannel) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if let activity = workspace.activitySummary {
                ActivityPill(text: activity)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
            if channel.isArchived {
                Label("This channel is archived.", systemImage: "archivebox")
                    .font(.footnote)
                    .foregroundStyle(Color.secondary)
                    .frame(maxWidth: .infinity)
            }
            ConversationComposer(
                workspace: workspace,
                uiState: uiState,
                threadRootId: nil,
                placeholder: "Message \(AltingFormatters.channelPrefixedName(channel))",
                isDisabled: channel.isArchived,
                draft: $workspace.activeComposerDraft,
                focusTick: uiState.channelComposerFocusTick
            )
        }
        .padding(.horizontal, 12)
        .padding(.top, 8)
        .padding(.bottom, 8)
        .background(.bar)
        .animation(.spring(duration: 0.3), value: workspace.activitySummary)
    }

    // MARK: - Toolbar

    @ToolbarContentBuilder
    private func toolbar(_ channel: FfiChannel) -> some ToolbarContent {
        ToolbarItem(placement: .principal) {
            Button {
                if channel.kind == .private || (channel.kind == .public && !workspace.agents.isEmpty) {
                    uiState.present(.channelInvite)
                }
            } label: {
                VStack(spacing: 1) {
                    HStack(spacing: 4) {
                        if let peer = workspace.dmPeer(for: channel) {
                            PrincipalAvatarView(principal: peer, size: 18, workspace: workspace)
                        } else {
                            Image(systemName: AltingFormatters.channelSymbol(channel.kind))
                                .font(.caption.weight(.bold))
                                .foregroundStyle(Color.secondary)
                        }
                        Text(AltingFormatters.channelDisplayName(channel))
                            .font(.headline)
                            .lineLimit(1)
                    }
                    if !channel.topic.isEmpty {
                        Text(channel.topic)
                            .font(.caption2)
                            .foregroundStyle(Color.secondary)
                            .lineLimit(1)
                    } else if workspace.connectionStatus != .connected {
                        Text(AltingFormatters.connectionLabel(workspace.connectionStatus))
                            .font(.caption2)
                            .foregroundStyle(AltingFormatters.connectionColor(workspace.connectionStatus))
                    }
                }
                .frame(maxWidth: 240)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(AltingFormatters.channelPrefixedName(channel))
        }

        ToolbarItemGroup(placement: .topBarTrailing) {
            Button {
                togglePins()
            } label: {
                Label("Pinned", systemImage: uiState.inspectorMode == .pins ? "pin.fill" : "pin")
            }

            Menu {
                if channel.kind == .private || (channel.kind == .public && !workspace.agents.isEmpty) {
                    Button {
                        uiState.present(.channelInvite)
                    } label: {
                        Label(channel.kind == .private ? "Invite to Channel" : "Add Bot to Channel", systemImage: "person.badge.plus")
                    }
                }
                Button {
                    uiState.present(.quickSwitcher)
                } label: {
                    Label("Search", systemImage: "magnifyingglass")
                }
                Button {
                    AltingFormatters.copyToClipboard(channel.id)
                    uiState.showToast("Channel ID copied")
                } label: {
                    Label("Copy Channel ID", systemImage: "number")
                }
                Button {
                    Task { await workspace.refreshAll() }
                } label: {
                    Label("Refresh", systemImage: "arrow.clockwise")
                }
            } label: {
                Label("More", systemImage: "ellipsis.circle")
            }
        }
    }

    private func togglePins() {
        if uiState.inspectorMode == .pins {
            uiState.inspectorMode = workspace.activeThreadRoot != nil ? .thread : .hidden
        } else {
            uiState.inspectorMode = .pins
            Task { await workspace.loadPins() }
        }
    }

    private func confirmDelete() {
        guard let id = uiState.pendingDeleteMessageId, let message = workspace.findMessage(id: id) else {
            uiState.pendingDeleteMessageId = nil
            return
        }
        uiState.pendingDeleteMessageId = nil
        if uiState.selectedMessageId == id {
            uiState.selectedMessageId = nil
        }
        Task {
            do {
                try await workspace.deleteMessage(message: message)
            } catch {
                workspace.errorBanner = AltingFormatters.errorMessage(error)
            }
        }
    }
}

/// Trailing inspector column on iPad. On iPhone the thread/pins page is a route in the root stack.
private struct InspectorPresentation: ViewModifier {
    let isCompact: Bool
    let isPresented: Binding<Bool>
    let workspace: WorkspaceStore
    let uiState: IOSUiState

    func body(content: Content) -> some View {
        if isCompact {
            content
        } else {
            content.inspector(isPresented: isPresented) {
                InspectorContent(workspace: workspace, uiState: uiState, isColumn: true)
                    .inspectorColumnWidth(min: 320, ideal: 380, max: 460)
            }
        }
    }
}
