import AltingKit
import AppKit
import Observation
import SwiftUI

enum KeyboardNavigationPane: Equatable {
    case channel
    case thread
}

struct InspectedBotSelection: Identifiable {
    let agent: FfiAgentConfig
    var id: String { agent.principal.id }
}

@MainActor
@Observable
final class MacUiState {
    static let compactCollapseWidth: CGFloat = 720
    static let compactExpandWidth: CGFloat = 744

    var showSidebar = true
    var userPrefersSidebarVisible = true
    var isCompactWindow = false
    var sidebarOverlayOpen = false
    var windowWidth: CGFloat = 1240
    var sidebarWidth: CGFloat = 232
    var inspectorMode: InspectorMode = .hidden
    var inspectedBot: InspectedBotSelection?
    var hoveredMessageId: String?
    var selectedMessageId: String?
    var activePane: KeyboardNavigationPane = .channel
    var editingMessageId: String?
    var pendingDeleteMessageId: String?
    var showShortcutsSheet = false
    var showUpdaterSheet = false
    let appUpdater = AppUpdater()
    var channelComposerFocusTick: UInt64 = 0
    var threadComposerFocusTick: UInt64 = 0

    var isInlineSidebarVisible: Bool {
        showSidebar && !isCompactWindow
    }

    func toggleSidebar() {
        withAnimation(AltingMotion.panel) {
            if isCompactWindow {
                sidebarOverlayOpen.toggle()
            } else {
                let next = !showSidebar
                showSidebar = next
                userPrefersSidebarVisible = next
            }
        }
    }

    func setSidebarVisible(_ visible: Bool) {
        withAnimation(AltingMotion.panel) {
            if isCompactWindow {
                sidebarOverlayOpen = visible
            } else {
                showSidebar = visible
                userPrefersSidebarVisible = visible
            }
        }
    }

    func dismissSidebarOverlayIfNeeded() {
        guard sidebarOverlayOpen else { return }
        withAnimation(AltingMotion.panel) {
            sidebarOverlayOpen = false
        }
    }

    func updateWindowWidth(_ width: CGFloat) {
        guard width > 0 else { return }
        if abs(windowWidth - width) >= 1 {
            windowWidth = width
        }
        if !isCompactWindow && width < Self.compactCollapseWidth {
            withAnimation(AltingMotion.panel) {
                isCompactWindow = true
                showSidebar = false
                sidebarOverlayOpen = false
            }
        } else if isCompactWindow && width >= Self.compactExpandWidth {
            withAnimation(AltingMotion.panel) {
                isCompactWindow = false
                sidebarOverlayOpen = false
                showSidebar = userPrefersSidebarVisible
            }
        }
    }
}

struct MainSplitView: View {
    @Bindable var appModel: AppModel
    @Bindable var uiState: MacUiState

    var body: some View {
        Group {
            if let workspace = appModel.activeWorkspace {
                WorkspaceContentView(
                    appModel: appModel,
                    workspace: workspace,
                    uiState: uiState
                )
            } else {
                emptyStateView
            }
        }
        .background(AltingTheme.timelineBackground)
        .background(WindowChromeConfigurator())
        .ignoresSafeArea(.container, edges: .top)
        .sheet(item: $uiState.inspectedBot) { selection in
            if let workspace = appModel.activeWorkspace {
                ConnectBotSheet(workspace: workspace, existingAgent: selection.agent)
            }
        }
    }

    private var emptyStateView: some View {
        VStack(spacing: 0) {
            WindowDragRegion()
                .frame(height: 52)
            ContentUnavailableView {
                Label("Welcome to Alting", systemImage: "bubble.left.and.text.bubble.right.fill")
            } description: {
                Text("Connect to an Alting server to collaborate with teammates and AI agents in channels, threads, and structured blocks.")
            } actions: {
                Button("Add or Join Server…") {
                    appModel.showOnboardingSheet = true
                }
                .buttonStyle(AltingPrimaryButtonStyle())
                .keyboardShortcut(.defaultAction)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(AltingTheme.timelineBackground)
    }
}

private struct WorkspaceContentView: View {
    @Bindable var appModel: AppModel
    @Bindable var workspace: WorkspaceStore
    @Bindable var uiState: MacUiState

    @State private var keyMonitor: Any?
    @State private var dragStartSidebarWidth: CGFloat?

    private var inlineSidebarVisible: Bool {
        uiState.isInlineSidebarVisible
    }

    private var inspectorOverlayMode: Bool {
        uiState.windowWidth < 780
    }

    private var inspectorVisible: Bool {
        uiState.inspectorMode != .hidden
    }

    private var inlineInspectorVisible: Bool {
        inspectorVisible && !inspectorOverlayMode
    }

    private var inlineInspectorWidth: CGFloat {
        min(365, max(300, uiState.windowWidth * 0.34))
    }

    var body: some View {
        ZStack(alignment: .leading) {
            HStack(spacing: 0) {
                SidebarView(
                    appModel: appModel,
                    workspace: workspace,
                    inspectedBot: $uiState.inspectedBot,
                    appUpdater: uiState.appUpdater,
                    onOpenUpdater: {
                        uiState.showUpdaterSheet = true
                    },
                    onShowShortcuts: {
                        uiState.showShortcutsSheet = true
                    },
                    onToggleSidebar: {
                        uiState.toggleSidebar()
                    }
                )
                .frame(width: uiState.sidebarWidth)
                .offset(x: inlineSidebarVisible ? 0 : -18)
                .opacity(inlineSidebarVisible ? 1 : 0)
                .frame(width: inlineSidebarVisible ? uiState.sidebarWidth : 0, alignment: .trailing)
                .clipped()
                .allowsHitTesting(inlineSidebarVisible)

                AltingHairline(axis: .vertical)
                    .opacity(inlineSidebarVisible ? 1 : 0)
                    .frame(width: inlineSidebarVisible ? 1 : 0)
                    .overlay {
                        if inlineSidebarVisible {
                            Color.clear
                                .frame(width: 6)
                                .contentShape(Rectangle())
                                .onHover { hovering in
                                    if hovering {
                                        NSCursor.resizeLeftRight.push()
                                    } else {
                                        NSCursor.pop()
                                    }
                                }
                                .gesture(
                                    DragGesture(minimumDistance: 1, coordinateSpace: .global)
                                        .onChanged { value in
                                            let base = dragStartSidebarWidth ?? uiState.sidebarWidth
                                            if dragStartSidebarWidth == nil {
                                                dragStartSidebarWidth = base
                                            }
                                            let proposed = base + value.translation.width
                                            if proposed < 150 {
                                                dragStartSidebarWidth = nil
                                                uiState.setSidebarVisible(false)
                                                return
                                            }
                                            uiState.sidebarWidth = min(300, max(200, proposed))
                                        }
                                        .onEnded { _ in
                                            dragStartSidebarWidth = nil
                                        }
                                )
                        }
                    }

                ChannelTimelineView(
                    appModel: appModel,
                    workspace: workspace,
                    uiState: uiState
                )
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .overlay(alignment: .top) {
                    if let errorBanner = workspace.errorBanner, !errorBanner.isEmpty {
                        errorToast(errorBanner)
                            .padding(.top, 60)
                            .padding(.horizontal, 24)
                    }
                }

                AltingHairline(axis: .vertical)
                    .opacity(inlineInspectorVisible ? 1 : 0)
                    .frame(width: inlineInspectorVisible ? 1 : 0)

                InspectorDrawerView(
                    workspace: workspace,
                    uiState: uiState
                )
                .frame(width: inlineInspectorWidth)
                .offset(x: inlineInspectorVisible ? 0 : 18)
                .opacity(inlineInspectorVisible ? 1 : 0)
                .frame(width: inlineInspectorVisible ? inlineInspectorWidth : 0, alignment: .leading)
                .clipped()
                .allowsHitTesting(inlineInspectorVisible)
            }
            .animation(AltingMotion.panel, value: inlineSidebarVisible)
            .animation(AltingMotion.panel, value: inlineInspectorVisible)

            if inspectorOverlayMode && inspectorVisible {
                ZStack(alignment: .trailing) {
                    Color.black.opacity(0.18)
                        .ignoresSafeArea()
                        .onTapGesture {
                            withAnimation(AltingMotion.panel) {
                                if uiState.inspectorMode == .thread {
                                    workspace.closeThread()
                                }
                                uiState.inspectorMode = .hidden
                            }
                        }

                    HStack(spacing: 0) {
                        AltingHairline(axis: .vertical)
                        InspectorDrawerView(
                            workspace: workspace,
                            uiState: uiState
                        )
                    }
                    .frame(width: min(360, max(280, uiState.windowWidth - 36)))
                    .shadow(color: Color.black.opacity(0.16), radius: 18, x: -4, y: 0)
                    .transition(.move(edge: .trailing))
                }
                .zIndex(25)
            }

            if uiState.isCompactWindow && uiState.sidebarOverlayOpen {
                ZStack(alignment: .leading) {
                    Color.black.opacity(0.18)
                        .ignoresSafeArea()
                        .onTapGesture {
                            uiState.setSidebarVisible(false)
                        }

                    HStack(spacing: 0) {
                        SidebarView(
                            appModel: appModel,
                            workspace: workspace,
                            inspectedBot: $uiState.inspectedBot,
                            appUpdater: uiState.appUpdater,
                            onOpenUpdater: {
                                uiState.dismissSidebarOverlayIfNeeded()
                                uiState.showUpdaterSheet = true
                            },
                            onShowShortcuts: {
                                uiState.dismissSidebarOverlayIfNeeded()
                                uiState.showShortcutsSheet = true
                            },
                            onToggleSidebar: {
                                uiState.setSidebarVisible(false)
                            },
                            onDestinationSelected: {
                                uiState.dismissSidebarOverlayIfNeeded()
                            }
                        )
                        AltingHairline(axis: .vertical)
                    }
                    .frame(width: min(uiState.sidebarWidth, max(210, uiState.windowWidth - 64)))
                    .shadow(color: Color.black.opacity(0.18), radius: 20, x: 4, y: 0)
                    .transition(.move(edge: .leading))
                }
                .zIndex(30)
            }
        }
        .background {
            GeometryReader { proxy in
                Color.clear
                    .onAppear {
                        uiState.updateWindowWidth(proxy.size.width)
                    }
                    .onChange(of: proxy.size.width) { _, newWidth in
                        uiState.updateWindowWidth(newWidth)
                    }
            }
        }
        .onChange(of: workspace.activeThreadRoot?.id) { _, newValue in
            withAnimation(AltingMotion.panel) {
                if newValue != nil {
                    uiState.inspectorMode = .thread
                } else if uiState.inspectorMode == .thread {
                    uiState.inspectorMode = .hidden
                }
            }
        }
        .onChange(of: uiState.inspectorMode) { _, newMode in
            if newMode != .thread && uiState.activePane == .thread {
                uiState.activePane = .channel
                uiState.selectedMessageId = nil
                uiState.pendingDeleteMessageId = nil
            }
        }
        .onChange(of: workspace.selectedChannelId) { _, _ in
            uiState.selectedMessageId = nil
            uiState.editingMessageId = nil
            uiState.pendingDeleteMessageId = nil
            uiState.activePane = .channel
        }
        .onChange(of: workspace.id) { _, _ in
            uiState.selectedMessageId = nil
            uiState.editingMessageId = nil
            uiState.pendingDeleteMessageId = nil
            uiState.activePane = .channel
            if workspace.activeThreadRoot != nil {
                uiState.inspectorMode = .thread
            } else if uiState.inspectorMode == .thread {
                uiState.inspectorMode = .hidden
            }
        }
        .onAppear {
            guard keyMonitor == nil else { return }
            keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
                handleKeyEvent(event)
            }
        }
        .task(id: "\(workspace.id):\(workspace.connectionStatus == .connected)") {
            guard workspace.connectionStatus == .connected,
                  !AltingMacApp.isBackgroundLaunch else {
                return
            }
            await uiState.appUpdater.checkForUpdates(
                serverUrl: workspace.server.url,
                userInitiated: false
            )
        }
        .onDisappear {
            if let monitor = keyMonitor {
                NSEvent.removeMonitor(monitor)
                keyMonitor = nil
            }
        }
    }

    private func errorToast(_ message: String) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.triangle")
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(.orange)
            Text(message)
                .font(.system(size: 12.5))
                .lineLimit(2)
            Spacer(minLength: 8)
            Button("Retry") {
                Task { await workspace.refreshAll() }
            }
            .buttonStyle(.plain)
            .font(.system(size: 12.5, weight: .medium))
            .foregroundStyle(AltingTheme.accent)
            GhostIconButton(systemImage: "xmark", helpText: "Dismiss") {
                workspace.errorBanner = nil
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, 4)
        .padding(.vertical, 4)
        .frame(maxWidth: 560)
        .background(AltingTheme.elevatedCardBackground, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .stroke(AltingTheme.composerBorder, lineWidth: 1)
        )
        .shadow(color: Color.black.opacity(0.06), radius: 8, y: 2)
    }

    private func handleKeyEvent(_ event: NSEvent) -> NSEvent? {
        if appModel.showOnboardingSheet
            || appModel.showConnectBotSheet
            || appModel.showQuickSwitcher
            || uiState.showShortcutsSheet
            || uiState.showUpdaterSheet
            || uiState.inspectedBot != nil
            || NSApp.keyWindow?.attachedSheet != nil {
            return event
        }

        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let hasCmdOrCtrl = flags.contains(.command) || flags.contains(.control)

        if !hasCmdOrCtrl && flags.contains(.option) && (event.keyCode == 126 || event.keyCode == 125) {
            let ordered = AltingFormatters.orderedActiveChannels(from: workspace.channels)
            guard !ordered.isEmpty else { return nil }
            let currentIndex = ordered.firstIndex(where: { $0.id == workspace.selectedChannelId })
            let targetIndex: Int
            if event.keyCode == 126 {
                targetIndex = currentIndex.map { ($0 - 1 + ordered.count) % ordered.count } ?? 0
            } else {
                targetIndex = currentIndex.map { ($0 + 1) % ordered.count } ?? 0
            }
            let targetChannel = ordered[targetIndex]
            Task {
                await workspace.selectChannel(targetChannel.id)
            }
            return nil
        }

        if NSApp.keyWindow?.firstResponder is NSTextView {
            return event
        }

        if hasCmdOrCtrl || flags.contains(.option) {
            return event
        }

        if uiState.editingMessageId != nil {
            if event.keyCode == 53 {
                uiState.editingMessageId = nil
                return nil
            }
            return event
        }

        let activeList: [FfiMessage]
        if uiState.inspectorMode == .thread && uiState.activePane == .thread,
           let root = workspace.activeThreadRoot {
            activeList = [root] + workspace.threadReplies
        } else {
            activeList = workspace.messages
        }

        let chars = (event.charactersIgnoringModifiers ?? "").lowercased()
        let rawChars = event.characters ?? ""

        if event.keyCode == 126 || chars == "k" {
            uiState.pendingDeleteMessageId = nil
            if let id = uiState.selectedMessageId,
               let idx = activeList.firstIndex(where: { $0.id == id }) {
                if idx > 0 {
                    uiState.selectedMessageId = activeList[idx - 1].id
                }
            } else {
                uiState.selectedMessageId = activeList.last?.id
            }
            return nil
        }

        if event.keyCode == 125 || chars == "j" {
            uiState.pendingDeleteMessageId = nil
            if let id = uiState.selectedMessageId,
               let idx = activeList.firstIndex(where: { $0.id == id }) {
                if idx + 1 < activeList.count {
                    uiState.selectedMessageId = activeList[idx + 1].id
                } else {
                    uiState.selectedMessageId = nil
                    focusActiveComposer()
                }
            } else {
                focusActiveComposer()
            }
            return nil
        }

        if event.keyCode == 124,
           uiState.inspectorMode == .thread && uiState.activePane == .channel {
            uiState.pendingDeleteMessageId = nil
            uiState.activePane = .thread
            uiState.selectedMessageId = (workspace.threadReplies.last ?? workspace.activeThreadRoot)?.id
            return nil
        }

        if event.keyCode == 123,
           uiState.inspectorMode == .thread && uiState.activePane == .thread {
            uiState.pendingDeleteMessageId = nil
            uiState.activePane = .channel
            uiState.selectedMessageId = (workspace.activeThreadRoot ?? workspace.messages.last)?.id
            return nil
        }

        if event.keyCode == 53 {
            if uiState.sidebarOverlayOpen {
                uiState.dismissSidebarOverlayIfNeeded()
            } else if uiState.pendingDeleteMessageId != nil {
                uiState.pendingDeleteMessageId = nil
            } else if uiState.editingMessageId != nil {
                uiState.editingMessageId = nil
            } else if uiState.selectedMessageId != nil {
                uiState.selectedMessageId = nil
                focusActiveComposer()
            } else if uiState.inspectorMode != .hidden {
                withAnimation(AltingMotion.panel) {
                    if uiState.inspectorMode == .thread {
                        workspace.closeThread()
                    }
                    uiState.inspectorMode = .hidden
                }
            }
            return nil
        }

        if rawChars == "?" || event.charactersIgnoringModifiers == "?" {
            uiState.showShortcutsSheet = true
            return nil
        }

        if chars == "i" || chars == "/" {
            uiState.selectedMessageId = nil
            uiState.pendingDeleteMessageId = nil
            focusActiveComposer()
            return nil
        }

        if let id = uiState.selectedMessageId,
           let idx = activeList.firstIndex(where: { $0.id == id }) {
            let selected = activeList[idx]

            if chars == "r" || chars == "t" {
                openOrFocusThread(for: selected)
                return nil
            }

            if chars == "e", selected.author.id == workspace.server.principalId {
                uiState.pendingDeleteMessageId = nil
                uiState.editingMessageId = selected.id
                return nil
            }

            if chars == "p" {
                Task { await workspace.togglePin(selected) }
                return nil
            }

            if chars == "c" {
                AltingFormatters.copyToClipboard(selected.body)
                return nil
            }

            if let digit = Int(chars), digit >= 1, digit <= 4 {
                let emojis = ["👀", "✅", "👍", "🚀"]
                let emoji = emojis[digit - 1]
                Task { await workspace.toggleReaction(message: selected, emoji: emoji) }
                return nil
            }

            if (event.keyCode == 51 || event.keyCode == 117),
               selected.author.id == workspace.server.principalId {
                if uiState.pendingDeleteMessageId == selected.id {
                    confirmDelete(selected: selected, at: idx, in: activeList)
                } else {
                    uiState.pendingDeleteMessageId = selected.id
                }
                return nil
            }

            if event.keyCode == 36 || event.keyCode == 76 {
                if uiState.pendingDeleteMessageId == selected.id,
                   selected.author.id == workspace.server.principalId {
                    confirmDelete(selected: selected, at: idx, in: activeList)
                } else {
                    openOrFocusThread(for: selected)
                }
                return nil
            }
        }

        return event
    }

    private func focusActiveComposer() {
        if uiState.inspectorMode == .thread && uiState.activePane == .thread {
            uiState.threadComposerFocusTick &+= 1
        } else {
            uiState.channelComposerFocusTick &+= 1
        }
    }

    private func openOrFocusThread(for selected: FfiMessage) {
        let shouldOpenThread = (uiState.activePane == .channel && selected.id != workspace.activeThreadRoot?.id)
            || workspace.activeThreadRoot == nil
        uiState.pendingDeleteMessageId = nil
        uiState.selectedMessageId = nil
        uiState.activePane = .thread
        uiState.inspectorMode = .thread
        if shouldOpenThread {
            Task {
                await workspace.openThread(selected)
                uiState.inspectorMode = .thread
                uiState.threadComposerFocusTick &+= 1
            }
        } else {
            uiState.threadComposerFocusTick &+= 1
        }
    }

    private func confirmDelete(selected: FfiMessage, at idx: Int, in list: [FfiMessage]) {
        let neighbor: String?
        if idx + 1 < list.count {
            neighbor = list[idx + 1].id
        } else if idx > 0 {
            neighbor = list[idx - 1].id
        } else {
            neighbor = nil
        }
        uiState.pendingDeleteMessageId = nil
        uiState.selectedMessageId = neighbor
        Task {
            try? await workspace.deleteMessage(message: selected)
        }
    }
}
