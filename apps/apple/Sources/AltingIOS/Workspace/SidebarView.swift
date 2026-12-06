import AltingKit
import SwiftUI

struct SidebarView: View {
    @Bindable var appModel: AppModel
    @Bindable var workspace: WorkspaceStore
    @Bindable var uiState: IOSUiState

    @Environment(\.horizontalSizeClass) private var sizeClass
    @State private var isCreatingInvite = false
    @State private var lastInviteCode: String?

    private var standardChannels: [FfiChannel] {
        AltingFormatters.orderedActiveChannels(from: workspace.channels)
            .filter { $0.kind == .public || $0.kind == .private }
    }

    private var dmChannels: [FfiChannel] {
        AltingFormatters.orderedActiveChannels(from: workspace.channels)
            .filter { $0.kind == .dm || $0.kind == .groupDm }
    }

    var body: some View {
        List {
            if let errorBanner = workspace.errorBanner, !errorBanner.isEmpty {
                ErrorBannerRow(message: errorBanner) {
                    Task { await workspace.refreshAll() }
                } onDismiss: {
                    workspace.errorBanner = nil
                }
            }

            Section {
                ForEach(standardChannels, id: \.id) { channel in
                    channelRow(channel)
                }
            } header: {
                sectionHeader("Channels", actionLabel: "Create Channel") {
                    uiState.present(.createChannel)
                }
            }

            Section {
                if dmChannels.isEmpty {
                    emptyRow("Start a direct message", systemImage: "bubble.left.and.bubble.right") {
                        uiState.present(.newDm)
                    }
                } else {
                    ForEach(dmChannels, id: \.id) { channel in
                        channelRow(channel)
                    }
                }
            } header: {
                sectionHeader("Direct Messages", actionLabel: "New Direct Message") {
                    uiState.present(.newDm)
                }
            }

            Section {
                if workspace.agents.isEmpty {
                    emptyRow("Connect your first bot", systemImage: "cpu") {
                        uiState.present(.connectBot)
                    }
                } else {
                    ForEach(workspace.agents, id: \.principal.id) { agent in
                        BotRow(agent: agent, workspace: workspace, uiState: uiState)
                    }
                }
            } header: {
                sectionHeader("Bots & Agents", actionLabel: "Connect Bot") {
                    uiState.present(.connectBot)
                }
            }

            Section {
                Button(action: generateInviteCode) {
                    HStack(spacing: 12) {
                        Image(systemName: "person.badge.plus")
                            .font(.body.weight(.semibold))
                            .foregroundStyle(Color.accentColor)
                            .frame(width: 28)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Invite a Teammate")
                                .foregroundStyle(Color.primary)
                            Text(lastInviteCode.map { "Copied \($0)" } ?? "Creates a 72-hour invite code")
                                .font(.caption)
                                .foregroundStyle(Color.secondary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }
                        Spacer()
                        if isCreatingInvite {
                            ProgressView()
                        }
                    }
                }
                .disabled(isCreatingInvite)
            } header: {
                Text("Team")
            }
        }
        .modifier(AdaptiveListStyle(isCompact: sizeClass == .compact))
        .navigationTitle(AltingFormatters.serverLabel(for: workspace.server))
        .navigationBarTitleDisplayMode(.large)
        .refreshable {
            await workspace.refreshAll()
        }
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                WorkspaceSwitcherMenu(appModel: appModel, uiState: uiState)
            }
            ToolbarItemGroup(placement: .topBarTrailing) {
                Button {
                    uiState.present(.quickSwitcher)
                } label: {
                    Label("Search", systemImage: "magnifyingglass")
                }
                Menu {
                    Button { uiState.present(.newDm) } label: {
                        Label("New Message", systemImage: "bubble.left.and.bubble.right")
                    }
                    Button { uiState.present(.createChannel) } label: {
                        Label("Create Channel", systemImage: "number")
                    }
                    Button { uiState.present(.connectBot) } label: {
                        Label("Connect Bot", systemImage: "cpu")
                    }
                } label: {
                    Label("New", systemImage: "square.and.pencil")
                }
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            ProfileFooter(workspace: workspace, uiState: uiState)
        }
    }

    private func channelRow(_ channel: FfiChannel) -> some View {
        let isSelected = sizeClass != .compact && workspace.selectedChannelId == channel.id
        return Button {
            Task { await workspace.selectChannel(channel.id) }
            uiState.showChannelDetail()
        } label: {
            ChannelRowLabel(
                channel: channel,
                peer: workspace.dmPeer(for: channel),
                workspace: workspace,
                unreadCount: workspace.unreadCounts[channel.id] ?? 0,
                isSelected: isSelected
            )
        }
        .listRowBackground(isSelected ? Color.accentColor.opacity(0.14) : nil)
        .contextMenu {
            Button {
                AltingFormatters.copyToClipboard(AltingFormatters.channelPrefixedName(channel))
            } label: {
                Label("Copy Name", systemImage: "doc.on.doc")
            }
            if !channel.topic.isEmpty {
                Text(channel.topic)
            }
        }
    }

    private func sectionHeader(_ title: String, actionLabel: String, action: @escaping () -> Void) -> some View {
        HStack {
            Text(title)
            Spacer()
            Button(action: action) {
                Image(systemName: "plus")
                    .font(.footnote.weight(.bold))
                    .frame(width: 28, height: 28)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel(actionLabel)
        }
    }

    private func emptyRow(_ title: String, systemImage: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label {
                Text(title).foregroundStyle(Color.secondary)
            } icon: {
                Image(systemName: systemImage).foregroundStyle(Color.secondary)
            }
        }
    }

    private func generateInviteCode() {
        isCreatingInvite = true
        Task {
            do {
                let code = try await workspace.createInvite(maxUses: nil, expiresInHours: 72)
                AltingFormatters.copyToClipboard(code)
                lastInviteCode = code
                uiState.showToast("Invite code copied")
            } catch {
                workspace.errorBanner = AltingFormatters.errorMessage(error)
            }
            isCreatingInvite = false
        }
    }
}

private struct ChannelRowLabel: View {
    let channel: FfiChannel
    let peer: FfiPrincipal?
    let workspace: WorkspaceStore
    let unreadCount: Int
    let isSelected: Bool

    var body: some View {
        HStack(spacing: 12) {
            Group {
                if let peer {
                    PrincipalAvatarView(principal: peer, size: 26, workspace: workspace)
                } else {
                    Image(systemName: AltingFormatters.channelSymbol(channel.kind))
                        .font(.body.weight(.semibold))
                        .foregroundStyle(isSelected ? Color.accentColor : Color.secondary)
                }
            }
            .frame(width: 28)

            Text(AltingFormatters.channelDisplayName(channel))
                .font(.body.weight(unreadCount > 0 ? .semibold : .regular))
                .foregroundStyle(Color.primary)
                .lineLimit(1)

            Spacer(minLength: 4)

            if unreadCount > 0 {
                UnreadBadge(count: unreadCount)
            }
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityLabel(AltingFormatters.channelPrefixedName(channel))
        .accessibilityValue(unreadCount > 0 ? "\(unreadCount) unread" : "")
    }
}

private struct BotRow: View {
    let agent: FfiAgentConfig
    let workspace: WorkspaceStore
    let uiState: IOSUiState

    var body: some View {
        Button {
            uiState.present(.inspectBot(agent.principal.handle))
        } label: {
            HStack(spacing: 12) {
                StatusAvatarView(
                    principal: agent.principal,
                    size: 28,
                    workspace: workspace,
                    statusColor: agent.isActive ? .green : Color.secondary.opacity(0.5)
                )
                .frame(width: 28)

                VStack(alignment: .leading, spacing: 1) {
                    Text("@\(agent.principal.handle)")
                        .foregroundStyle(Color.primary)
                        .lineLimit(1)
                    if let owner = workspace.handleForPrincipal(agent.ownerHumanId), !owner.isEmpty {
                        Text("by @\(owner)")
                            .font(.caption)
                            .foregroundStyle(Color.secondary)
                            .lineLimit(1)
                    }
                }

                Spacer(minLength: 4)

                Text(AltingFormatters.policyShortLabel(agent.invokePolicy))
                    .font(.caption2.weight(.semibold))
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(Color.purple.opacity(0.12), in: Capsule())
                    .foregroundStyle(.purple)
            }
            .contentShape(Rectangle())
        }
        .accessibilityLabel("Bot @\(agent.principal.handle)")
        .swipeActions(edge: .trailing) {
            Button {
                openDm()
            } label: {
                Label("Message", systemImage: "bubble.left.fill")
            }
            .tint(.accentColor)
        }
        .contextMenu {
            Button(action: openDm) {
                Label("Message @\(agent.principal.handle)", systemImage: "bubble.left.and.bubble.right")
            }
            Button {
                uiState.present(.inspectBot(agent.principal.handle))
            } label: {
                Label("Bot Settings", systemImage: "slider.horizontal.3")
            }
        }
    }

    private func openDm() {
        Task {
            do {
                let channel = try await workspace.openDm(targetPrincipal: agent.principal.id)
                await workspace.selectChannel(channel.id)
                uiState.showChannelDetail()
            } catch {
                workspace.errorBanner = AltingFormatters.errorMessage(error)
            }
        }
    }
}

private struct ErrorBannerRow: View {
    let message: String
    let onRetry: () -> Void
    let onDismiss: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
            Text(message)
                .font(.footnote)
                .lineLimit(3)
            Spacer(minLength: 4)
            Button("Retry", action: onRetry)
                .font(.footnote.weight(.semibold))
                .buttonStyle(.borderless)
        }
        .listRowBackground(Color.orange.opacity(0.12))
        .swipeActions {
            Button("Dismiss", action: onDismiss)
        }
    }
}

private struct WorkspaceSwitcherMenu: View {
    @Bindable var appModel: AppModel
    let uiState: IOSUiState

    var body: some View {
        Menu {
            Section("Servers") {
                ForEach(appModel.workspaces) { workspace in
                    Button {
                        appModel.selectWorkspace(workspace.id)
                    } label: {
                        if workspace.id == appModel.activeWorkspace?.id {
                            Label(menuTitle(workspace), systemImage: "checkmark")
                        } else {
                            Text(menuTitle(workspace))
                        }
                    }
                }
            }
            Button {
                uiState.present(.onboarding)
            } label: {
                Label("Add or Join Server…", systemImage: "plus")
            }
            Button {
                uiState.present(.workspaces)
            } label: {
                Label("Manage Servers", systemImage: "server.rack")
            }
        } label: {
            if let active = appModel.activeWorkspace {
                WorkspaceTile(server: active.server, size: 30, status: active.connectionStatus)
            }
        }
        .accessibilityLabel("Switch Server")
    }

    private func menuTitle(_ workspace: WorkspaceStore) -> String {
        let name = workspace.server.displayName.isEmpty ? workspace.server.username : workspace.server.displayName
        return "\(name) — \(AltingFormatters.serverLabel(for: workspace.server))"
    }
}

private struct ProfileFooter: View {
    @Bindable var workspace: WorkspaceStore
    let uiState: IOSUiState

    var body: some View {
        HStack(spacing: 12) {
            Button {
                uiState.present(.profile)
            } label: {
                HStack(spacing: 10) {
                    StatusAvatarView(
                        principal: workspace.me,
                        size: 34,
                        workspace: workspace,
                        statusColor: AltingFormatters.connectionColor(workspace.connectionStatus)
                    )
                    VStack(alignment: .leading, spacing: 1) {
                        Text(AltingFormatters.principalLabel(workspace.me))
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(Color.primary)
                            .lineLimit(1)
                        Text("@\(workspace.me.handle) · \(AltingFormatters.connectionLabel(workspace.connectionStatus))")
                            .font(.caption)
                            .foregroundStyle(Color.secondary)
                            .lineLimit(1)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Profile, \(AltingFormatters.connectionLabel(workspace.connectionStatus))")

            Spacer()

            Button {
                uiState.present(.workspaces)
            } label: {
                Image(systemName: "gearshape")
                    .font(.body.weight(.medium))
                    .frame(width: 36, height: 36)
                    .background(Color(uiColor: .tertiarySystemFill), in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Settings")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(.bar)
        .overlay(alignment: .top) {
            Divider()
        }
    }
}

/// Inset-grouped cards on iPhone, a translucent source list on iPad.
private struct AdaptiveListStyle: ViewModifier {
    let isCompact: Bool

    func body(content: Content) -> some View {
        if isCompact {
            content.listStyle(.insetGrouped)
        } else {
            content.listStyle(.sidebar)
        }
    }
}
