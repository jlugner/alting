import AltingKit
import SwiftUI

/// Jump to any channel, or full-text search messages (two characters or more).
struct QuickSwitcherSheet: View {
    @Bindable var appModel: AppModel
    let uiState: IOSUiState

    @Environment(\.dismiss) private var dismiss
    @State private var searchHits: [FfiSearchHit] = []
    @State private var isSearching = false
    @State private var searchError: String?
    @FocusState private var isQueryFocused: Bool

    private var trimmedQuery: String {
        appModel.quickSwitcherQuery.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var filteredChannels: [FfiChannel] {
        guard let workspace = appModel.activeWorkspace else { return [] }
        let ordered = AltingFormatters.orderedActiveChannels(from: workspace.channels)
        guard !trimmedQuery.isEmpty else { return ordered }
        return ordered.filter {
            AltingFormatters.channelDisplayName($0).localizedCaseInsensitiveContains(trimmedQuery)
                || $0.topic.localizedCaseInsensitiveContains(trimmedQuery)
        }
    }

    var body: some View {
        NavigationStack {
            List {
                if let workspace = appModel.activeWorkspace {
                    if !filteredChannels.isEmpty {
                        Section("Channels") {
                            ForEach(filteredChannels, id: \.id) { channel in
                                Button {
                                    open(channel: channel, in: workspace)
                                } label: {
                                    channelLabel(channel, workspace: workspace)
                                }
                            }
                        }
                    }

                    if let searchError {
                        Section("Messages") {
                            Label(searchError, systemImage: "exclamationmark.triangle")
                                .foregroundStyle(.red)
                                .font(.footnote)
                        }
                    } else if !searchHits.isEmpty {
                        Section("Messages") {
                            ForEach(searchHits, id: \.message.id) { hit in
                                Button {
                                    open(hit: hit, in: workspace)
                                } label: {
                                    hitLabel(hit, workspace: workspace)
                                }
                            }
                        }
                    } else if trimmedQuery.count >= 2 && !isSearching && filteredChannels.isEmpty {
                        ContentUnavailableView.search(text: trimmedQuery)
                            .listRowBackground(Color.clear)
                    }
                }
            }
            .listStyle(.insetGrouped)
            .scrollDismissesKeyboard(.immediately)
            .safeAreaInset(edge: .top, spacing: 0) {
                searchField
            }
            .navigationTitle("Jump To")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { dismiss() }
                }
            }
            .task(id: trimmedQuery) {
                await performDebouncedSearch()
            }
            .onAppear {
                isQueryFocused = true
            }
        }
    }

    private var searchField: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(Color.secondary)
            TextField("Channels or messages", text: $appModel.quickSwitcherQuery)
                .focused($isQueryFocused)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.go)
                .onSubmit(openFirstResult)
            if isSearching {
                ProgressView()
            } else if !appModel.quickSwitcherQuery.isEmpty {
                Button {
                    appModel.quickSwitcherQuery = ""
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(.tertiary)
                }
                .accessibilityLabel("Clear Search")
            }
        }
        .padding(.horizontal, 12)
        .frame(height: 42)
        .background(Color(uiColor: .tertiarySystemFill), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(.bar)
    }

    private func channelLabel(_ channel: FfiChannel, workspace: WorkspaceStore) -> some View {
        HStack(spacing: 12) {
            Group {
                if let peer = workspace.dmPeer(for: channel) {
                    PrincipalAvatarView(principal: peer, size: 26, workspace: workspace)
                } else {
                    Image(systemName: AltingFormatters.channelSymbol(channel.kind))
                        .foregroundStyle(Color.secondary)
                }
            }
            .frame(width: 28)
            VStack(alignment: .leading, spacing: 1) {
                Text(AltingFormatters.channelDisplayName(channel))
                    .foregroundStyle(Color.primary)
                if !channel.topic.isEmpty {
                    Text(channel.topic)
                        .font(.caption)
                        .foregroundStyle(Color.secondary)
                        .lineLimit(1)
                }
            }
            Spacer()
            if let unread = workspace.unreadCounts[channel.id], unread > 0 {
                UnreadBadge(count: unread)
            }
        }
    }

    private func hitLabel(_ hit: FfiSearchHit, workspace: WorkspaceStore) -> some View {
        HStack(alignment: .top, spacing: 10) {
            PrincipalAvatarView(principal: hit.message.author, size: 28, workspace: workspace)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(AltingFormatters.principalLabel(hit.message.author))
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(Color.primary)
                    if let channel = workspace.channels.first(where: { $0.id == hit.message.channelId }) {
                        Text(AltingFormatters.channelPrefixedName(channel))
                            .font(.caption)
                            .foregroundStyle(Color.secondary)
                    }
                    Spacer()
                    Text(AltingFormatters.timestamp(hit.message.createdAt))
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
                Text(hit.message.body)
                    .font(.subheadline)
                    .foregroundStyle(Color.secondary)
                    .lineLimit(3)
            }
        }
        .padding(.vertical, 2)
    }

    private func openFirstResult() {
        guard let workspace = appModel.activeWorkspace else { return }
        if let channel = filteredChannels.first {
            open(channel: channel, in: workspace)
        } else if let hit = searchHits.first {
            open(hit: hit, in: workspace)
        }
    }

    private func open(channel: FfiChannel, in workspace: WorkspaceStore) {
        dismiss()
        uiState.showChannelDetail()
        Task { await workspace.selectChannel(channel.id) }
    }

    private func open(hit: FfiSearchHit, in workspace: WorkspaceStore) {
        dismiss()
        uiState.showChannelDetail()
        Task {
            await workspace.selectChannel(hit.message.channelId)
            if let rootId = hit.message.threadRootId,
               let rootMessage = workspace.messages.first(where: { $0.id == rootId }) {
                uiState.openThread(rootMessage, in: workspace)
            } else if hit.message.replyCount > 0 {
                uiState.openThread(hit.message, in: workspace)
            } else {
                uiState.highlightedMessageId = hit.message.id
                uiState.scrollToMessageRequest = hit.message.id
            }
        }
    }

    private func performDebouncedSearch() async {
        searchError = nil
        guard trimmedQuery.count >= 2, let workspace = appModel.activeWorkspace else {
            searchHits = []
            isSearching = false
            return
        }
        isSearching = true
        do {
            try await Task.sleep(for: .milliseconds(180))
            let hits = try await workspace.searchMessages(query: trimmedQuery)
            guard !Task.isCancelled else { return }
            searchHits = hits
        } catch is CancellationError {
            return
        } catch {
            searchError = AltingFormatters.errorMessage(error)
        }
        isSearching = false
    }
}
