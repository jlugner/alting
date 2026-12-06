import AltingKit
import SwiftUI

/// Thread or pinned-messages panel: a trailing inspector column on iPad (`isColumn`),
/// a pushed page on iPhone so swipe-back works and root sheets stay presentable.
struct InspectorContent: View {
    @Bindable var workspace: WorkspaceStore
    @Bindable var uiState: IOSUiState
    let isColumn: Bool

    var body: some View {
        if isColumn {
            NavigationStack {
                panel
                    .toolbar {
                        // iPadOS merges inspector toolbar items into the main bar even while the
                        // inspector is closed, so only offer Close while it is open.
                        if uiState.inspectorMode != .hidden {
                        ToolbarItem(placement: .topBarTrailing) {
                            Button {
                                uiState.closeInspector(in: workspace)
                            } label: {
                                Image(systemName: "xmark")
                                    .font(.footnote.weight(.bold))
                                    .foregroundStyle(Color.secondary)
                                    .frame(width: 30, height: 30)
                                    .background(Color(uiColor: .tertiarySystemFill), in: Circle())
                            }
                            .accessibilityLabel("Close")
                        }
                        }
                    }
            }
        } else {
            panel
        }
    }

    private var panel: some View {
        Group {
            switch uiState.inspectorMode {
            case .thread:
                ThreadPanel(workspace: workspace, uiState: uiState)
            case .pins:
                PinsPanel(workspace: workspace, uiState: uiState)
            case .hidden:
                EmptyView()
            }
        }
        .navigationBarTitleDisplayMode(.inline)
    }
}

private struct ThreadPanel: View {
    @Bindable var workspace: WorkspaceStore
    @Bindable var uiState: IOSUiState

    var body: some View {
        Group {
            if let root = workspace.activeThreadRoot {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            MessageRow(
                                message: root,
                                workspace: workspace,
                                uiState: uiState,
                                isCompact: true,
                                showThreadPill: false,
                                isThreadRoot: true
                            )
                            .padding(.bottom, 6)

                            HStack(spacing: 10) {
                                Text(replyCountLabel)
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(Color.secondary)
                                Rectangle().fill(Color.primary.opacity(0.08)).frame(height: 0.5)
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 8)

                            ForEach(Array(workspace.threadReplies.enumerated()), id: \.element.id) { index, reply in
                                MessageRow(
                                    message: reply,
                                    workspace: workspace,
                                    uiState: uiState,
                                    isGrouped: isGrouped(index),
                                    isCompact: true,
                                    showThreadPill: false
                                )
                                .id(reply.id)
                            }
                        }
                        .padding(.bottom, 8)
                    }
                    .defaultScrollAnchor(.bottom)
                    .scrollDismissesKeyboard(.interactively)
                    .onChange(of: workspace.threadReplies.last?.id) { _, lastId in
                        guard let lastId else { return }
                        withAnimation(.easeOut(duration: 0.2)) {
                            proxy.scrollTo(lastId, anchor: .bottom)
                        }
                    }
                }
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    ConversationComposer(
                        workspace: workspace,
                        uiState: uiState,
                        threadRootId: root.id,
                        placeholder: "Reply in thread",
                        isDisabled: workspace.selectedChannel?.isArchived ?? false,
                        draft: $workspace.activeThreadReplyDraft,
                        focusTick: uiState.threadComposerFocusTick
                    )
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .background(.bar)
                }
            } else {
                ProgressView()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .navigationTitle("Thread")
    }

    private var replyCountLabel: String {
        let count = workspace.threadReplies.count
        return count == 0 ? "No replies yet" : "\(count) \(count == 1 ? "reply" : "replies")"
    }

    private func isGrouped(_ index: Int) -> Bool {
        guard index > 0 else { return false }
        let previous = workspace.threadReplies[index - 1]
        let current = workspace.threadReplies[index]
        return previous.author.id == current.author.id && current.createdAt - previous.createdAt < 5 * 60 * 1000
    }
}

private struct PinsPanel: View {
    @Bindable var workspace: WorkspaceStore
    @Bindable var uiState: IOSUiState

    @Environment(\.horizontalSizeClass) private var sizeClass

    var body: some View {
        Group {
            if workspace.pinnedMessages.isEmpty {
                ContentUnavailableView(
                    "No Pinned Messages",
                    systemImage: "pin",
                    description: Text("Long-press a message and choose Pin to keep runbooks, checklists, and decisions here.")
                )
            } else {
                ScrollView {
                    LazyVStack(spacing: 10) {
                        ForEach(workspace.pinnedMessages, id: \.id) { message in
                            MessageRow(
                                message: message,
                                workspace: workspace,
                                uiState: uiState,
                                isCompact: true
                            )
                            .padding(.bottom, 6)
                            .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                            .onTapGesture {
                                jump(to: message)
                            }
                            .accessibilityAction(named: "Jump to Message") {
                                jump(to: message)
                            }
                        }
                    }
                    .padding(12)
                }
                .background(Color(uiColor: .systemGroupedBackground))
            }
        }
        .navigationTitle("Pinned")
        .refreshable {
            await workspace.loadPins()
        }
    }

    private func jump(to message: FfiMessage) {
        guard workspace.messages.contains(where: { $0.id == message.id }) else { return }
        uiState.highlightedMessageId = message.id
        uiState.scrollToMessageRequest = message.id
        if sizeClass == .compact {
            // On iPhone the timeline is the previous page: go back so the jump is visible.
            uiState.closeInspector(in: workspace)
        }
    }
}
