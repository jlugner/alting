import AltingKit
import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct SidebarView: View {
    @Bindable var appModel: AppModel
    @Bindable var workspace: WorkspaceStore
    @Binding var inspectedBot: InspectedBotSelection?
    @Bindable var appUpdater: AppUpdater
    let onOpenUpdater: () -> Void
    let onShowShortcuts: () -> Void
    var onToggleSidebar: (() -> Void)? = nil
    var onDestinationSelected: (() -> Void)? = nil

    @State private var showCreateChannelSheet = false
    @State private var showProfileSettingsSheet = false
    @State private var showWorkspacePopover = false
    @State private var showNewDirectPopover = false
    @State private var isOpeningDm = false
    @State private var isCreatingInvite = false
    @State private var lastInviteCode: String?
    @State private var inviteError: String?

    private var standardChannels: [FfiChannel] {
        workspace.channels
            .filter { !$0.isArchived && ($0.kind == .public || $0.kind == .private) }
            .sorted { lhs, rhs in
                let lhsName = AltingFormatters.channelDisplayName(lhs)
                let rhsName = AltingFormatters.channelDisplayName(rhs)
                if lhsName == "general" && rhsName != "general" { return true }
                if rhsName == "general" && lhsName != "general" { return false }
                if lhs.kind != rhs.kind {
                    return AltingFormatters.channelSortRank(lhs.kind) < AltingFormatters.channelSortRank(rhs.kind)
                }
                return lhsName.localizedCaseInsensitiveCompare(rhsName) == .orderedAscending
            }
    }

    private var dmChannels: [FfiChannel] {
        workspace.channels.filter { !$0.isArchived && ($0.kind == .dm || $0.kind == .groupDm) }
    }

    /// DMs and bots merged into one flat list. A bot that already has a DM shows once (as that DM).
    private var directEntries: [SidebarDirectEntry] {
        var entries: [SidebarDirectEntry] = []
        var coveredAgentIds = Set<String>()
        for channel in dmChannels {
            let peer = resolveDmPeer(for: channel)
            let agent = peer.flatMap { peer in workspace.agents.first { $0.principal.id == peer.id } }
            if let agent {
                coveredAgentIds.insert(agent.principal.id)
            }
            entries.append(
                SidebarDirectEntry(
                    id: channel.id,
                    channel: channel,
                    principal: peer,
                    agent: agent,
                    label: peer.map { "@\($0.handle)" } ?? AltingFormatters.channelDisplayName(channel)
                )
            )
        }
        for agent in workspace.agents where !coveredAgentIds.contains(agent.principal.id) {
            entries.append(
                SidebarDirectEntry(
                    id: "agent:\(agent.principal.id)",
                    channel: nil,
                    principal: agent.principal,
                    agent: agent,
                    label: "@\(agent.principal.handle)"
                )
            )
        }
        return entries.sorted { $0.label.localizedCaseInsensitiveCompare($1.label) == .orderedAscending }
    }

    private var dmCandidates: [FfiPrincipal] {
        var seen = Set<String>()
        var combined: [FfiPrincipal] = []
        for principal in workspace.principals where seen.insert(principal.id).inserted {
            combined.append(principal)
        }
        for agent in workspace.agents where seen.insert(agent.principal.id).inserted {
            combined.append(agent.principal)
        }
        return combined
            .filter { $0.id != workspace.server.principalId && $0.kind != .system }
            .sorted { lhs, rhs in
                let lhsLabel = lhs.displayName.isEmpty ? lhs.handle : lhs.displayName
                let rhsLabel = rhs.displayName.isEmpty ? rhs.handle : rhs.displayName
                return lhsLabel.localizedCaseInsensitiveCompare(rhsLabel) == .orderedAscending
            }
    }

    private var workspaceTitle: String {
        workspace.server.displayName.isEmpty
            ? AltingFormatters.serverLabel(for: workspace.server)
            : workspace.server.displayName
    }

    var body: some View {
        VStack(spacing: 0) {
            // Clear strip for the traffic lights (x ≈ 14…66) + sidebar minimize toggle.
            ZStack(alignment: .trailing) {
                WindowDragRegion()

                if let onToggleSidebar {
                    GhostIconButton(
                        systemImage: "sidebar.left",
                        helpText: "Hide Sidebar (⌘⇧S)",
                        action: onToggleSidebar
                    )
                    .padding(.trailing, 10)
                }
            }
            .frame(height: 38)

            workspaceHeader
                .padding(.horizontal, 10)
                .padding(.bottom, 10)

            ScrollView(.vertical, showsIndicators: false) {
                VStack(alignment: .leading, spacing: 1) {
                    SidebarGroupLabel(title: "Channels", addHelpText: "Create Channel") {
                        showCreateChannelSheet = true
                    }

                    ForEach(standardChannels, id: \.id) { channel in
                        SidebarChannelRow(
                            channel: channel,
                            unreadCount: workspace.unreadCounts[channel.id] ?? 0,
                            isSelected: workspace.selectedChannelId == channel.id
                        ) {
                            onDestinationSelected?()
                            Task { await workspace.selectChannel(channel.id) }
                        }
                    }

                    SidebarGroupLabel(title: "Direct", addHelpText: "New Message or Bot") {
                        showNewDirectPopover = true
                    }
                    .padding(.top, 14)
                    .popover(isPresented: $showNewDirectPopover, arrowEdge: .trailing) {
                        newDirectPopoverContent
                    }

                    ForEach(directEntries) { entry in
                        SidebarDirectRow(
                            entry: entry,
                            workspace: workspace,
                            unreadCount: entry.channel.map { workspace.unreadCounts[$0.id] ?? 0 } ?? 0,
                            isSelected: entry.channel.map { workspace.selectedChannelId == $0.id } ?? false,
                            onSelect: { openDirectEntry(entry) },
                            onConfigure: configureAction(for: entry)
                        )
                    }
                }
                .padding(.horizontal, 8)
                .padding(.bottom, 12)
            }

            if let release = appUpdater.availableRelease {
                SidebarUpdateChip(version: release.version, action: onOpenUpdater)
                    .padding(.horizontal, 8)
                    .padding(.bottom, 2)
            }

            SidebarProfilePill(
                principal: currentUserPrincipal,
                workspace: workspace
            ) {
                showProfileSettingsSheet = true
            }
            .padding(.horizontal, 8)
            .padding(.bottom, 8)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(AltingTheme.sidebarBackground)
        .sheet(isPresented: $showCreateChannelSheet) {
            CreateChannelSheet(workspace: workspace)
        }
        .sheet(isPresented: $showProfileSettingsSheet) {
            ProfileSettingsSheet(appModel: appModel, workspace: workspace)
        }
    }

    // MARK: Workspace header

    private var workspaceHeader: some View {
        HStack(spacing: 4) {
            WorkspaceSwitcherButton(
                title: workspaceTitle,
                statusColor: AltingFormatters.connectionColor(workspace.connectionStatus),
                isOpen: showWorkspacePopover
            ) {
                showWorkspacePopover = true
            }
            .popover(isPresented: $showWorkspacePopover, arrowEdge: .bottom) {
                workspacePopoverContent
            }

            Spacer(minLength: 4)

            GhostIconButton(systemImage: "magnifyingglass", helpText: "Jump or Search (⌘K)") {
                appModel.showQuickSwitcher = true
            }
        }
        .frame(height: 30)
    }

    private var workspacePopoverContent: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(appModel.workspaces) { item in
                PopoverRow(
                    isSelected: item.id == appModel.selectedWorkspaceId,
                    action: {
                        showWorkspacePopover = false
                        appModel.selectWorkspace(item.id)
                    }
                ) {
                    HStack(spacing: 8) {
                        Circle()
                            .fill(AltingFormatters.connectionColor(item.connectionStatus))
                            .frame(width: 6, height: 6)
                        VStack(alignment: .leading, spacing: 0) {
                            Text(item.server.displayName.isEmpty ? AltingFormatters.serverLabel(for: item.server) : item.server.displayName)
                                .font(.system(size: 13, weight: .medium))
                                .lineLimit(1)
                            Text("@\(item.server.username) · \(AltingFormatters.serverLabel(for: item.server))")
                                .font(.system(size: 11))
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                        Spacer(minLength: 6)
                        if item.id == appModel.selectedWorkspaceId {
                            Image(systemName: "checkmark")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(.secondary)
                        }
                    }
                }
                .contextMenu {
                    Button("Refresh Workspace") {
                        Task { await item.refreshAll() }
                    }
                    Button("Copy Server URL") {
                        AltingFormatters.copyToClipboard(item.server.url)
                    }
                    Divider()
                    Button("Disconnect & Remove", role: .destructive) {
                        showWorkspacePopover = false
                        appModel.removeWorkspace(item.id)
                    }
                }
            }

            AltingHairline()
                .padding(.vertical, 5)
                .padding(.horizontal, 6)

            PopoverActionRow(
                systemImage: isCreatingInvite ? "hourglass" : (lastInviteCode == nil ? "link.badge.plus" : "checkmark"),
                title: lastInviteCode == nil ? "Copy Invite Link" : "Copied Invite Link",
                isDisabled: isCreatingInvite,
                action: generateInviteCode
            )
            if let inviteError {
                Text(inviteError)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .lineLimit(2)
                    .padding(.horizontal, 8)
            }
            PopoverActionRow(systemImage: "cpu", title: "Connect a Bot…", shortcut: "⇧⌘B") {
                presentFromWorkspacePopover { appModel.showConnectBotSheet = true }
            }
            PopoverActionRow(systemImage: "arrow.clockwise", title: "Refresh", shortcut: "⌘R") {
                showWorkspacePopover = false
                Task { await workspace.refreshAll() }
            }
            PopoverActionRow(systemImage: "keyboard", title: "Keyboard Shortcuts", shortcut: "⌘/") {
                presentFromWorkspacePopover(onShowShortcuts)
            }
            PopoverActionRow(systemImage: "plus", title: "Add or Join Server…", shortcut: "⌘N") {
                presentFromWorkspacePopover { appModel.showOnboardingSheet = true }
            }
        }
        .padding(6)
        .frame(width: 272)
    }

    private var newDirectPopoverContent: some View {
        VStack(alignment: .leading, spacing: 2) {
            if dmCandidates.isEmpty {
                Text("No teammates or bots yet.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .padding(8)
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(dmCandidates, id: \.id) { principal in
                            PopoverRow(isSelected: false, action: {
                                showNewDirectPopover = false
                                startDm(with: principal.id)
                            }) {
                                HStack(spacing: 8) {
                                    PrincipalAvatarView(principal: principal, size: 20, workspace: workspace)
                                    Text("@\(principal.handle)")
                                        .font(.system(size: 13))
                                        .lineLimit(1)
                                    PrincipalKindBadge(kind: principal.kind)
                                    Spacer(minLength: 4)
                                }
                            }
                            .disabled(isOpeningDm)
                        }
                    }
                }
                .frame(maxHeight: 260)
            }

            AltingHairline()
                .padding(.vertical, 5)
                .padding(.horizontal, 6)

            PopoverActionRow(systemImage: "cpu", title: "Connect a Bot…", shortcut: "⇧⌘B") {
                showNewDirectPopover = false
                DispatchQueue.main.async { appModel.showConnectBotSheet = true }
            }
        }
        .padding(6)
        .frame(width: 248)
    }

    // MARK: Helpers

    private var currentUserPrincipal: FfiPrincipal {
        workspace.currentPrincipal ?? FfiPrincipal(
            id: workspace.server.principalId,
            kind: .human,
            handle: workspace.server.username,
            displayName: workspace.server.displayName,
            avatarUrl: nil,
            bio: "",
            ownerHumanId: nil,
            createdAt: 0
        )
    }

    private func presentFromWorkspacePopover(_ present: @escaping () -> Void) {
        showWorkspacePopover = false
        DispatchQueue.main.async(execute: present)
    }

    private func configureAction(for entry: SidebarDirectEntry) -> (() -> Void)? {
        guard let agent = entry.agent else { return nil }
        return { inspectedBot = InspectedBotSelection(agent: agent) }
    }

    private func openDirectEntry(_ entry: SidebarDirectEntry) {
        onDestinationSelected?()
        if let channel = entry.channel {
            Task { await workspace.selectChannel(channel.id) }
        } else if let agent = entry.agent {
            startDm(with: agent.principal.id)
        }
    }

    private func resolveDmPeer(for channel: FfiChannel) -> FfiPrincipal? {
        guard channel.kind == .dm, let rawName = channel.name else { return nil }
        let cleanHandle = rawName.hasPrefix("@") ? String(rawName.dropFirst()) : rawName
        return workspace.principals.first { $0.handle.caseInsensitiveCompare(cleanHandle) == .orderedSame }
            ?? workspace.agents.first { $0.principal.handle.caseInsensitiveCompare(cleanHandle) == .orderedSame }?.principal
    }

    private func startDm(with targetPrincipalId: String) {
        isOpeningDm = true
        Task {
            do {
                let channel = try await workspace.openDm(targetPrincipal: targetPrincipalId)
                if workspace.selectedChannelId != channel.id {
                    await workspace.selectChannel(channel.id)
                }
            } catch {
                workspace.errorBanner = AltingFormatters.errorMessage(error)
            }
            isOpeningDm = false
        }
    }

    private func generateInviteCode() {
        isCreatingInvite = true
        inviteError = nil
        Task {
            do {
                let code = try await workspace.createInvite(maxUses: nil, expiresInHours: 72)
                let link = AltingFormatters.inviteLink(serverUrl: workspace.server.url, code: code)
                AltingFormatters.copyToClipboard(link)
                lastInviteCode = link
            } catch {
                inviteError = AltingFormatters.errorMessage(error)
            }
            isCreatingInvite = false
        }
    }
}

// MARK: - Sidebar building blocks

private struct SidebarDirectEntry: Identifiable {
    let id: String
    let channel: FfiChannel?
    let principal: FfiPrincipal?
    let agent: FfiAgentConfig?
    let label: String
}

private struct WorkspaceSwitcherButton: View {
    let title: String
    let statusColor: Color
    let isOpen: Bool
    let action: () -> Void

    @State private var isHovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Circle()
                    .fill(statusColor)
                    .frame(width: 6, height: 6)
                Text(title)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Image(systemName: "chevron.down")
                    .font(.system(size: 8.5, weight: .semibold))
                    .foregroundStyle(.tertiary)
            }
            .padding(.horizontal, 7)
            .frame(height: 26)
            .background(
                (isHovering || isOpen) ? AltingTheme.sidebarHoverFill : Color.clear,
                in: RoundedRectangle(cornerRadius: 6, style: .continuous)
            )
            .contentShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
        }
        .buttonStyle(.plain)
        .onHover { isHovering = $0 }
        .help("Switch workspace, invite, connect bots")
    }
}

private struct SidebarGroupLabel: View {
    let title: String
    let addHelpText: String
    let onAdd: () -> Void

    @State private var isHovering = false

    var body: some View {
        HStack(spacing: 4) {
            Text(title)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(.tertiary)
            Spacer(minLength: 4)
            Button(action: onAdd) {
                Image(systemName: "plus")
                    .font(.system(size: 10.5, weight: .medium))
                    .foregroundStyle(.secondary)
                    .frame(width: 20, height: 20)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .opacity(isHovering ? 1 : 0)
            .help(addHelpText)
        }
        .padding(.leading, 8)
        .padding(.trailing, 2)
        .frame(height: 24)
        .contentShape(Rectangle())
        .onHover { isHovering = $0 }
    }
}

private struct SidebarRowBackground: ViewModifier {
    let isSelected: Bool
    let isHovering: Bool

    func body(content: Content) -> some View {
        content
            .padding(.horizontal, 8)
            .frame(height: 28)
            .background(
                isSelected ? AltingTheme.sidebarSelectionFill : (isHovering ? AltingTheme.sidebarHoverFill : Color.clear),
                in: RoundedRectangle(cornerRadius: 6, style: .continuous)
            )
            .contentShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
    }
}

private struct SidebarUnreadBadge: View {
    let count: Int

    var body: some View {
        Text(count > 99 ? "99+" : "\(count)")
            .font(.system(size: 10, weight: .semibold).monospacedDigit())
            .foregroundStyle(.white)
            .padding(.horizontal, 5)
            .frame(minWidth: 16, minHeight: 16)
            .background(AltingTheme.accent, in: Capsule())
    }
}

private struct SidebarChannelRow: View {
    let channel: FfiChannel
    let unreadCount: Int
    let isSelected: Bool
    let onSelect: () -> Void

    @State private var isHovering = false

    var body: some View {
        Button(action: onSelect) {
            HStack(spacing: 7) {
                Image(systemName: channel.kind == .private ? "lock" : "number")
                    .font(.system(size: 11.5, weight: .regular))
                    .foregroundStyle(isSelected ? Color.secondary : Color(nsColor: .tertiaryLabelColor))
                    .frame(width: 16, alignment: .center)

                Text(AltingFormatters.channelDisplayName(channel))
                    .font(.system(size: 13, weight: (isSelected || unreadCount > 0) ? .medium : .regular))
                    .foregroundStyle((isSelected || unreadCount > 0) ? Color.primary : Color.primary.opacity(0.78))
                    .lineLimit(1)

                Spacer(minLength: 4)

                if unreadCount > 0 {
                    SidebarUnreadBadge(count: unreadCount)
                }
            }
            .modifier(SidebarRowBackground(isSelected: isSelected, isHovering: isHovering))
        }
        .buttonStyle(.plain)
        .onHover { isHovering = $0 }
    }
}

private struct SidebarDirectRow: View {
    let entry: SidebarDirectEntry
    let workspace: WorkspaceStore
    let unreadCount: Int
    let isSelected: Bool
    let onSelect: () -> Void
    let onConfigure: (() -> Void)?

    @State private var isHovering = false

    var body: some View {
        HStack(spacing: 0) {
            Button(action: onSelect) {
                HStack(spacing: 7) {
                    avatar
                        .frame(width: 16, height: 16)

                    Text(entry.label)
                        .font(.system(size: 13, weight: (isSelected || unreadCount > 0) ? .medium : .regular))
                        .foregroundStyle((isSelected || unreadCount > 0) ? Color.primary : Color.primary.opacity(0.78))
                        .lineLimit(1)

                    Spacer(minLength: 4)

                    if unreadCount > 0 {
                        SidebarUnreadBadge(count: unreadCount)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if let onConfigure {
                Button(action: onConfigure) {
                    Image(systemName: "slider.horizontal.3")
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundStyle(.secondary)
                        .frame(width: 20, height: 20)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .opacity(isHovering ? 1 : 0)
                .allowsHitTesting(isHovering)
                .help("Configure \(entry.label)")
            }
        }
        .modifier(SidebarRowBackground(isSelected: isSelected, isHovering: isHovering))
        .onHover { isHovering = $0 }
        .contextMenu {
            Button("Message \(entry.label)", action: onSelect)
            if let onConfigure {
                Button("Configure Bot…", action: onConfigure)
            }
        }
        .help(entry.agent.map { $0.description.isEmpty ? entry.label : $0.description } ?? entry.label)
    }

    @ViewBuilder
    private var avatar: some View {
        if let principal = entry.principal {
            ZStack(alignment: .bottomTrailing) {
                PrincipalAvatarView(principal: principal, size: 16, workspace: workspace)
                if let agent = entry.agent {
                    Circle()
                        .fill(agent.isActive ? Color.green : Color.secondary.opacity(0.5))
                        .frame(width: 6, height: 6)
                        .overlay(Circle().stroke(AltingTheme.sidebarBackground, lineWidth: 1.25))
                        .offset(x: 2, y: 2)
                }
            }
        } else {
            Image(systemName: "person.2")
                .font(.system(size: 10.5))
                .foregroundStyle(.tertiary)
        }
    }
}

private struct SidebarUpdateChip: View {
    let version: String
    let action: () -> Void

    @State private var isHovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                Image(systemName: "arrow.down.circle")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(AltingTheme.accent)
                    .frame(width: 16)
                Text("Update to v\(version)")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 4)
            }
            .modifier(SidebarRowBackground(isSelected: false, isHovering: isHovering))
        }
        .buttonStyle(.plain)
        .onHover { isHovering = $0 }
        .help("Open Software Update (⌘U)")
    }
}

private struct SidebarProfilePill: View {
    let principal: FfiPrincipal
    let workspace: WorkspaceStore
    let action: () -> Void

    @State private var isHovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                ZStack(alignment: .bottomTrailing) {
                    PrincipalAvatarView(principal: principal, size: 20, workspace: workspace)
                    Circle()
                        .fill(AltingFormatters.connectionColor(workspace.connectionStatus))
                        .frame(width: 6.5, height: 6.5)
                        .overlay(Circle().stroke(AltingTheme.sidebarBackground, lineWidth: 1.25))
                        .offset(x: 1.5, y: 1.5)
                }
                Text("@\(principal.handle)")
                    .font(.system(size: 13))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                Spacer(minLength: 4)
            }
            .padding(.horizontal, 6)
            .frame(height: 32)
            .background(
                isHovering ? AltingTheme.sidebarHoverFill : Color.clear,
                in: RoundedRectangle(cornerRadius: 7, style: .continuous)
            )
            .contentShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
        }
        .buttonStyle(.plain)
        .onHover { isHovering = $0 }
        .help("\(AltingFormatters.connectionLabel(workspace.connectionStatus)) — Edit Profile & Photo")
    }
}

private struct PopoverRow<Content: View>: View {
    let isSelected: Bool
    let action: () -> Void
    @ViewBuilder let content: () -> Content

    @State private var isHovering = false

    var body: some View {
        Button(action: action) {
            content()
                .padding(.horizontal, 8)
                .padding(.vertical, 5)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    isHovering ? AltingTheme.sidebarHoverFill : (isSelected ? AltingTheme.subtlePillBackground : Color.clear),
                    in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                )
                .contentShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
        }
        .buttonStyle(.plain)
        .onHover { isHovering = $0 }
    }
}

private struct PopoverActionRow: View {
    let systemImage: String
    let title: String
    var shortcut: String? = nil
    var isDisabled: Bool = false
    let action: () -> Void

    var body: some View {
        PopoverRow(isSelected: false, action: action) {
            HStack(spacing: 8) {
                Image(systemName: systemImage)
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                    .frame(width: 16)
                Text(title)
                    .font(.system(size: 13))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 6)
                if let shortcut {
                    Text(shortcut)
                        .font(.system(size: 11))
                        .foregroundStyle(.tertiary)
                }
            }
        }
        .disabled(isDisabled)
    }
}

private struct CreateChannelSheet: View {
    @Bindable var workspace: WorkspaceStore
    @Environment(\.dismiss) private var dismiss

    @State private var name = ""
    @State private var isPrivate = false
    @State private var topic = ""
    @State private var description = ""
    @State private var isSubmitting = false
    @State private var errorMessage: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            AltingSheetHeader(title: "Create Channel") {
                dismiss()
            }

            VStack(alignment: .leading, spacing: 12) {
                AltingField("Channel Name") {
                    AltingTextInput(prompt: "e.g. dev-ops", text: $name)
                }

                HStack {
                    Text("Private Channel")
                        .font(.system(size: 13))
                    Spacer()
                    Toggle("", isOn: $isPrivate)
                        .labelsHidden()
                        .toggleStyle(.switch)
                        .controlSize(.small)
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 7)
                .background(
                    AltingTheme.elevatedCardBackground,
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .stroke(AltingTheme.hairline, lineWidth: 1)
                )

                AltingField("Topic") {
                    AltingTextInput(prompt: "Optional short topic", text: $topic)
                }

                AltingField("Description") {
                    AltingTextInput(prompt: "Optional channel purpose", text: $description)
                }
            }

            if let errorMessage {
                Text(errorMessage)
                    .font(.system(size: 12.5))
                    .foregroundStyle(.red)
            }

            HStack(spacing: 8) {
                Spacer()
                Button("Cancel") {
                    dismiss()
                }
                .buttonStyle(AltingSecondaryButtonStyle())
                .keyboardShortcut(.cancelAction)

                Button("Create") {
                    submit()
                }
                .buttonStyle(AltingPrimaryButtonStyle())
                .keyboardShortcut(.defaultAction)
                .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isSubmitting)
            }
        }
        .padding(20)
        .frame(width: 390)
        .background(AltingTheme.sheetBackground)
    }

    private func submit() {
        let trimmed = name
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "#", with: "")
            .lowercased()
        guard !trimmed.isEmpty else { return }

        isSubmitting = true
        errorMessage = nil
        Task {
            do {
                let channel = try await workspace.createChannel(
                    name: trimmed,
                    isPrivate: isPrivate,
                    topic: topic.trimmingCharacters(in: .whitespacesAndNewlines),
                    description: description.trimmingCharacters(in: .whitespacesAndNewlines)
                )
                await workspace.selectChannel(channel.id)
                dismiss()
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isSubmitting = false
        }
    }
}

private struct ProfileSettingsSheet: View {
    @Bindable var appModel: AppModel
    @Bindable var workspace: WorkspaceStore
    @Environment(\.dismiss) private var dismiss

    @State private var displayName: String
    @State private var bio: String
    @State private var pendingAvatar: PendingAttachment?
    @State private var pendingClearAvatar = false
    @State private var isSaving = false
    @State private var errorMessage: String?

    init(appModel: AppModel, workspace: WorkspaceStore) {
        self.appModel = appModel
        self.workspace = workspace
        let current = workspace.currentPrincipal
        _displayName = State(initialValue: current?.displayName ?? workspace.server.displayName)
        _bio = State(initialValue: current?.bio ?? "")
    }

    private var previewPrincipal: FfiPrincipal {
        let current = workspace.currentPrincipal ?? FfiPrincipal(
            id: workspace.server.principalId,
            kind: .human,
            handle: workspace.server.username,
            displayName: displayName,
            avatarUrl: nil,
            bio: bio,
            ownerHumanId: nil,
            createdAt: 0
        )
        return FfiPrincipal(
            id: current.id,
            kind: current.kind,
            handle: current.handle,
            displayName: displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? current.handle : displayName,
            avatarUrl: pendingClearAvatar ? nil : current.avatarUrl,
            bio: bio,
            ownerHumanId: current.ownerHumanId,
            createdAt: current.createdAt
        )
    }

    private var hasAvatar: Bool {
        if pendingAvatar != nil {
            return true
        }
        if pendingClearAvatar {
            return false
        }
        return workspace.currentPrincipal?.avatarUrl?.isEmpty == false
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            AltingSheetHeader(title: "Profile") {
                dismiss()
            }

            HStack(spacing: 14) {
                PrincipalAvatarView(
                    principal: previewPrincipal,
                    size: 56,
                    workspace: pendingClearAvatar ? nil : workspace,
                    overrideImage: pendingClearAvatar ? nil : pendingAvatar?.thumbnail
                )

                VStack(alignment: .leading, spacing: 6) {
                    Text("@\(previewPrincipal.handle)")
                        .font(.system(size: 14, weight: .semibold))

                    HStack(spacing: 8) {
                        Button("Upload Photo…") {
                            let picked = AttachmentPicker.pickFiles(
                                allowMultiple: false,
                                allowedContentTypes: [.png, .jpeg, .gif, .webP]
                            )
                            if let first = picked.first {
                                pendingAvatar = first
                                pendingClearAvatar = false
                            }
                        }
                        .buttonStyle(AltingSecondaryButtonStyle(compact: true))
                        .disabled(isSaving)

                        if hasAvatar {
                            Button("Remove") {
                                pendingAvatar = nil
                                pendingClearAvatar = true
                            }
                            .buttonStyle(AltingSecondaryButtonStyle(compact: true))
                            .disabled(isSaving)
                        }
                    }
                }
            }

            VStack(alignment: .leading, spacing: 12) {
                AltingField("Display Name") {
                    AltingTextInput(prompt: "Your display name", text: $displayName)
                }

                AltingField("Bio") {
                    AltingTextInput(
                        prompt: "Role, timezone, or what you're working on",
                        text: $bio,
                        axis: .vertical,
                        lineLimit: 2...4
                    )
                }
            }

            if let errorMessage {
                Text(errorMessage)
                    .font(.system(size: 12.5))
                    .foregroundStyle(.red)
            }

            HStack(spacing: 8) {
                Spacer()
                Button("Cancel") {
                    dismiss()
                }
                .buttonStyle(AltingSecondaryButtonStyle())
                .keyboardShortcut(.cancelAction)
                .disabled(isSaving)

                Button("Save") {
                    saveProfile()
                }
                .buttonStyle(AltingPrimaryButtonStyle())
                .keyboardShortcut(.defaultAction)
                .disabled(isSaving)
            }
        }
        .padding(20)
        .frame(width: 400)
        .background(AltingTheme.sheetBackground)
    }

    private func saveProfile() {
        isSaving = true
        errorMessage = nil

        let trimmedDisplayName = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedBio = bio.trimmingCharacters(in: .whitespacesAndNewlines)

        Task {
            do {
                var uploadedAvatarUrl: String? = nil
                if let pendingAvatar {
                    let uploaded = try await workspace.uploadAttachment(
                        filename: pendingAvatar.filename,
                        mimeType: pendingAvatar.mimeType,
                        data: pendingAvatar.data,
                        channelId: nil,
                        purpose: "avatar"
                    )
                    uploadedAvatarUrl = uploaded.url
                }

                _ = try await workspace.updateMyProfile(
                    displayName: trimmedDisplayName.isEmpty ? nil : trimmedDisplayName,
                    bio: trimmedBio,
                    avatarUrl: uploadedAvatarUrl,
                    clearAvatar: pendingClearAvatar && uploadedAvatarUrl == nil
                )
                dismiss()
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isSaving = false
        }
    }
}
