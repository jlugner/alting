import AltingKit
import SwiftUI

struct QuickSwitcherSheet: View {
    private enum QuickResult: Identifiable {
        case channel(FfiChannel)
        case hit(FfiSearchHit)

        var id: String {
            switch self {
            case .channel(let channel):
                return "ch-\(channel.id)"
            case .hit(let hit):
                return "hit-\(hit.message.id)"
            }
        }
    }

    @Bindable var appModel: AppModel
    @Environment(\.dismiss) private var dismiss

    @State private var searchHits: [FfiSearchHit] = []
    @State private var isSearching = false
    @State private var searchError: String?
    @State private var selectedIndex = 0
    @FocusState private var isQueryFocused: Bool

    private var filteredChannels: [FfiChannel] {
        guard let workspace = appModel.activeWorkspace else { return [] }
        let trimmed = appModel.quickSwitcherQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        let active = workspace.channels.filter { !$0.isArchived }
        if trimmed.isEmpty {
            return active
        }
        return active.filter { channel in
            let name = AltingFormatters.channelDisplayName(channel)
            return name.localizedCaseInsensitiveContains(trimmed)
                || channel.topic.localizedCaseInsensitiveContains(trimmed)
        }
    }

    private var allResults: [QuickResult] {
        filteredChannels.map { .channel($0) } + searchHits.map { .hit($0) }
    }

    private var clampedSelectedIndex: Int {
        guard !allResults.isEmpty else { return 0 }
        return min(max(0, selectedIndex), allResults.count - 1)
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass")
                    .foregroundStyle(.secondary)

                TextField("Jump to channel or search messages…", text: $appModel.quickSwitcherQuery)
                    .textFieldStyle(.plain)
                    .font(.title3)
                    .focused($isQueryFocused)
                    .onSubmit {
                        activateSelection()
                    }

                if isSearching {
                    ProgressView()
                        .controlSize(.small)
                }

                Button {
                    dismiss()
                } label: {
                    Text("esc")
                        .font(.system(size: 11, weight: .medium, design: .monospaced))
                        .foregroundStyle(.tertiary)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(
                            AltingTheme.subtlePillBackground,
                            in: RoundedRectangle(cornerRadius: 5, style: .continuous)
                        )
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.cancelAction)
            }
            .padding(14)

            AltingHairline()

            if appModel.activeWorkspace == nil {
                ContentUnavailableView(
                    "No Active Workspace",
                    systemImage: "server.rack",
                    description: Text("Connect to a server first.")
                )
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 4) {
                            if !filteredChannels.isEmpty {
                                sectionHeader("Channels")
                                ForEach(Array(filteredChannels.enumerated()), id: \.element.id) { idx, channel in
                                    let rowSelected = idx == clampedSelectedIndex
                                    Button {
                                        selectChannel(channel)
                                    } label: {
                                        HStack(spacing: 8) {
                                            Image(systemName: AltingFormatters.channelSymbol(channel.kind))
                                                .foregroundStyle(rowSelected ? Color.accentColor : .secondary)
                                                .frame(width: 16)
                                            Text(AltingFormatters.channelDisplayName(channel))
                                                .font(.callout.weight(.medium))
                                            if !channel.topic.isEmpty {
                                                Text(channel.topic)
                                                    .font(.caption)
                                                    .foregroundStyle(.secondary)
                                                    .lineLimit(1)
                                            }
                                            Spacer()
                                            if rowSelected {
                                                Text("⏎")
                                                    .font(.caption2.monospaced())
                                                    .foregroundStyle(.secondary)
                                            }
                                        }
                                        .padding(.horizontal, 10)
                                        .padding(.vertical, 7)
                                        .background(
                                            rowSelected ? AltingTheme.sidebarSelectionFill : Color.clear,
                                            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                                        )
                                        .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                    .id("ch-\(channel.id)")
                                }
                            }

                            if let searchError {
                                sectionHeader("Messages")
                                Text(searchError)
                                    .font(.caption)
                                    .foregroundStyle(.red)
                                    .padding(.horizontal, 10)
                            } else if !searchHits.isEmpty {
                                sectionHeader("Messages")
                                    .padding(.top, filteredChannels.isEmpty ? 0 : 6)
                                ForEach(Array(searchHits.enumerated()), id: \.element.message.id) { idx, hit in
                                    let globalIdx = filteredChannels.count + idx
                                    let rowSelected = globalIdx == clampedSelectedIndex
                                    Button {
                                        selectSearchHit(hit)
                                    } label: {
                                        VStack(alignment: .leading, spacing: 4) {
                                            HStack(spacing: 6) {
                                                if let channelName = hit.channelName {
                                                    Text("#\(channelName)")
                                                        .font(.caption.weight(.semibold))
                                                        .foregroundStyle(Color.accentColor)
                                                }
                                                Text("@\(hit.message.author.handle)")
                                                    .font(.caption.weight(.medium))
                                                PrincipalKindBadge(kind: hit.message.author.kind)
                                                Spacer()
                                                Text(AltingFormatters.timestamp(hit.message.createdAt))
                                                    .font(.caption2)
                                                    .foregroundStyle(.tertiary)
                                            }
                                            Text(hit.message.body)
                                                .font(.callout)
                                                .lineLimit(2)
                                                .foregroundStyle(.primary)
                                        }
                                        .padding(.horizontal, 10)
                                        .padding(.vertical, 7)
                                        .background(
                                            rowSelected ? AltingTheme.sidebarSelectionFill : Color.clear,
                                            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                                        )
                                        .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                    .id("hit-\(hit.message.id)")
                                }
                            } else if appModel.quickSwitcherQuery.trimmingCharacters(in: .whitespacesAndNewlines).count >= 2 && !isSearching && filteredChannels.isEmpty {
                                ContentUnavailableView(
                                    "No Matches",
                                    systemImage: "magnifyingglass",
                                    description: Text("No channels or messages matched \"\(appModel.quickSwitcherQuery)\".")
                                )
                                .padding(.vertical, 32)
                            }
                        }
                        .padding(10)
                    }
                    .onChange(of: selectedIndex) { _, _ in
                        guard !allResults.isEmpty else { return }
                        let targetId = allResults[clampedSelectedIndex].id
                        withAnimation(.easeOut(duration: 0.1)) {
                            proxy.scrollTo(targetId, anchor: .center)
                        }
                    }
                }
            }
        }
        .frame(width: 560, height: 420)
        .background(AltingTheme.sheetBackground)
        .onKeyPress(.upArrow) {
            moveSelection(delta: -1)
            return .handled
        }
        .onKeyPress(.downArrow) {
            moveSelection(delta: 1)
            return .handled
        }
        .onKeyPress(.return) {
            activateSelection()
            return .handled
        }
        .onKeyPress(.escape) {
            dismiss()
            return .handled
        }
        .onAppear {
            selectedIndex = 0
            isQueryFocused = true
        }
        .onChange(of: appModel.quickSwitcherQuery) { _, _ in
            selectedIndex = 0
        }
        .task(id: appModel.quickSwitcherQuery) {
            await performDebouncedSearch()
        }
    }

    private func sectionHeader(_ title: String) -> some View {
        Text(title)
            .font(.caption.weight(.semibold))
            .foregroundStyle(.secondary)
            .padding(.horizontal, 10)
            .padding(.top, 4)
            .padding(.bottom, 2)
    }

    private func moveSelection(delta: Int) {
        let count = allResults.count
        guard count > 0 else {
            selectedIndex = 0
            return
        }
        let current = clampedSelectedIndex
        selectedIndex = (current + delta + count) % count
    }

    private func activateSelection() {
        guard !allResults.isEmpty else { return }
        switch allResults[clampedSelectedIndex] {
        case .channel(let channel):
            selectChannel(channel)
        case .hit(let hit):
            selectSearchHit(hit)
        }
    }

    private func performDebouncedSearch() async {
        let trimmed = appModel.quickSwitcherQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        searchError = nil
        guard trimmed.count >= 2, let workspace = appModel.activeWorkspace else {
            searchHits = []
            isSearching = false
            return
        }

        isSearching = true
        do {
            try await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            let hits = try await workspace.searchMessages(query: trimmed)
            guard !Task.isCancelled else { return }
            searchHits = hits
        } catch is CancellationError {
            return
        } catch {
            searchError = AltingFormatters.errorMessage(error)
        }
        isSearching = false
    }

    private func selectChannel(_ channel: FfiChannel) {
        guard let workspace = appModel.activeWorkspace else { return }
        dismiss()
        Task {
            await workspace.selectChannel(channel.id)
        }
    }

    private func selectSearchHit(_ hit: FfiSearchHit) {
        guard let workspace = appModel.activeWorkspace else { return }
        dismiss()
        Task {
            await workspace.selectChannel(hit.message.channelId)
            if let rootId = hit.message.threadRootId,
               let rootMessage = workspace.messages.first(where: { $0.id == rootId }) {
                await workspace.openThread(rootMessage)
            } else if hit.message.replyCount > 0 {
                await workspace.openThread(hit.message)
            }
        }
    }
}
