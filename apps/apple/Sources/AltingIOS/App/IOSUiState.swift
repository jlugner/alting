import AltingKit
import Observation
import SwiftUI
import UIKit

enum InspectorMode: String, Equatable {
    case hidden
    case thread
    case pins
}

/// iPhone navigation: sidebar is the root, then a channel, then its thread or pins.
enum CompactRoute: Hashable {
    case channel
    case inspector
}

enum MessagePane: String, Equatable {
    case channel
    case thread
}

/// Every modal sheet the iOS app can present. Only one sheet is visible at a time on iOS.
enum IOSSheet: Identifiable, Equatable {
    case onboarding
    case connectBot
    case quickSwitcher
    case profile
    case createChannel
    case newDm
    case channelInvite
    case workspaces
    case inspectBot(String)
    case reactionPicker(String)

    var id: String { automationName }

    /// Stable names used by the automation API (`open_sheet` / `state.presented_sheet`).
    var automationName: String {
        switch self {
        case .onboarding: return "onboarding"
        case .connectBot: return "connect_bot"
        case .quickSwitcher: return "quick_switcher"
        case .profile: return "profile"
        case .createChannel: return "create_channel"
        case .newDm: return "new_dm"
        case .channelInvite: return "channel_invite"
        case .workspaces: return "workspaces"
        case .inspectBot(let handle): return "inspect_bot:\(handle)"
        case .reactionPicker(let messageId): return "reaction_picker:\(messageId)"
        }
    }

    static func fromAutomationName(_ name: String) -> IOSSheet? {
        switch name {
        case "onboarding": return .onboarding
        case "connect_bot": return .connectBot
        case "quick_switcher": return .quickSwitcher
        case "profile": return .profile
        case "create_channel": return .createChannel
        case "new_dm": return .newDm
        case "channel_invite": return .channelInvite
        case "workspaces", "settings": return .workspaces
        default: return nil
        }
    }
}

@MainActor
@Observable
final class IOSUiState {
    let appModel: AppModel

    var inspectorMode: InspectorMode = .hidden {
        didSet { syncCompactPathWithInspector() }
    }
    var compactPath: [CompactRoute] = []
    /// iPad split-view columns; `.detailOnly` collapses the sidebar (⇧⌘S, like the Mac app).
    var splitColumnVisibility: NavigationSplitViewVisibility = .all
    /// Set by the workspace shell from the horizontal size class.
    var isCompactLayout = true
    var activePane: MessagePane = .channel
    var selectedMessageId: String?
    var highlightedMessageId: String?
    var editingMessageId: String?
    var pendingDeleteMessageId: String?
    var channelComposerFocusTick: UInt64 = 0
    var threadComposerFocusTick: UInt64 = 0
    var scrollToMessageRequest: String?
    var toast: String?

    var appearance: UIUserInterfaceStyle = .unspecified {
        didSet { applyAppearanceToWindows() }
    }
    var dynamicTypeOverride: DynamicTypeSize?

    /// Sheets that AppModel does not own (AppModel keeps onboarding, connect-bot and quick-switcher flags).
    private var localSheet: IOSSheet?
    private var toastTask: Task<Void, Never>?

    init(appModel: AppModel) {
        self.appModel = appModel
    }

    var presentedSheet: IOSSheet? {
        get {
            if appModel.showOnboardingSheet && !appModel.workspaces.isEmpty { return .onboarding }
            if appModel.showConnectBotSheet { return .connectBot }
            if appModel.showQuickSwitcher { return .quickSwitcher }
            return localSheet
        }
        set {
            appModel.showOnboardingSheet = newValue == .onboarding
            appModel.showConnectBotSheet = newValue == .connectBot
            appModel.showQuickSwitcher = newValue == .quickSwitcher
            switch newValue {
            case .onboarding, .connectBot, .quickSwitcher, nil:
                localSheet = nil
            default:
                localSheet = newValue
            }
        }
    }

    func present(_ sheet: IOSSheet) {
        presentedSheet = sheet
    }

    func showChannelDetail() {
        if desiredCompactPath.isEmpty {
            requestCompactPath([.channel])
        }
    }

    func showSidebar() {
        requestCompactPath([])
    }

    /// Whether the channel list is on screen: iPhone root page, or the iPad sidebar column.
    var isSidebarVisible: Bool {
        isCompactLayout ? desiredCompactPath.isEmpty : splitColumnVisibility != .detailOnly
    }

    func toggleSidebar() {
        setSidebarVisible(!isSidebarVisible)
    }

    func setSidebarVisible(_ visible: Bool) {
        if isCompactLayout {
            if visible {
                showSidebar()
            } else if appModel.activeWorkspace?.selectedChannelId != nil {
                showChannelDetail()
            }
        } else {
            withAnimation(.spring(duration: 0.35)) {
                splitColumnVisibility = visible ? .all : .detailOnly
            }
        }
    }

    /// Waits (up to 3s) until no iPhone push/pop is animating or queued. Used by automation so
    /// each action reports the state the user would actually see.
    func waitForNavigationToSettle() async {
        for _ in 0..<60 where pendingCompactPath != nil || isNavigationBusy {
            try? await Task.sleep(for: .milliseconds(50))
        }
    }

    // MARK: - iPhone navigation path

    /// UINavigationController drops a push that starts while another transition is animating,
    /// and SwiftUI then rewrites the path to match. Path changes are therefore serialized:
    /// one requested mid-transition is applied once UIKit reports the transition finished.
    private var lastPathApply = Date.distantPast
    private var pendingCompactPath: [CompactRoute]?
    private var pendingPathTask: Task<Void, Never>?

    private var desiredCompactPath: [CompactRoute] {
        pendingCompactPath ?? compactPath
    }

    /// True right after a path change (before SwiftUI starts the transition) and while it animates.
    private var isNavigationBusy: Bool {
        Date().timeIntervalSince(lastPathApply) < 0.2 || Self.isAnyNavigationTransitionActive()
    }

    private func requestCompactPath(_ path: [CompactRoute]) {
        pendingPathTask?.cancel()
        guard isNavigationBusy else {
            applyCompactPath(path)
            return
        }
        pendingCompactPath = path
        pendingPathTask = Task { [weak self] in
            while self?.isNavigationBusy == true {
                try? await Task.sleep(for: .milliseconds(50))
                if Task.isCancelled { return }
            }
            self?.applyCompactPath(path)
        }
    }

    private func applyCompactPath(_ path: [CompactRoute]) {
        pendingCompactPath = nil
        guard path != compactPath else { return }
        compactPath = path
        lastPathApply = Date()
    }

    private static func isAnyNavigationTransitionActive() -> Bool {
        func visit(_ controller: UIViewController?) -> Bool {
            guard let controller else { return false }
            if let navigation = controller as? UINavigationController, navigation.transitionCoordinator != nil {
                return true
            }
            return controller.children.contains(where: visit) || visit(controller.presentedViewController)
        }
        return UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows)
            .contains { visit($0.rootViewController) }
    }

    /// Keeps the iPhone stack in step with `inspectorMode`, whoever changed it (UI, menu, automation).
    private func syncCompactPathWithInspector() {
        let hasInspector = desiredCompactPath.last == .inspector
        if inspectorMode != .hidden && !hasInspector {
            requestCompactPath([.channel, .inspector])
        } else if inspectorMode == .hidden && hasInspector {
            requestCompactPath(Array(desiredCompactPath.dropLast()))
        }
    }

    func openThread(_ message: FfiMessage, in workspace: WorkspaceStore) {
        selectedMessageId = nil
        pendingDeleteMessageId = nil
        activePane = .thread
        inspectorMode = .thread
        Task {
            await workspace.openThread(message)
            inspectorMode = .thread
            threadComposerFocusTick &+= 1
        }
    }

    func closeInspector(in workspace: WorkspaceStore?) {
        if inspectorMode == .thread {
            workspace?.closeThread()
        }
        inspectorMode = .hidden
        activePane = .channel
    }

    func resetMessageSelection() {
        selectedMessageId = nil
        editingMessageId = nil
        pendingDeleteMessageId = nil
        highlightedMessageId = nil
        activePane = .channel
    }

    func showToast(_ message: String) {
        toastTask?.cancel()
        withAnimation(.spring(duration: 0.35)) { toast = message }
        toastTask = Task {
            try? await Task.sleep(for: .seconds(2.2))
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.25)) { toast = nil }
        }
    }

    func applyAppearanceToWindows() {
        for scene in UIApplication.shared.connectedScenes {
            guard let windowScene = scene as? UIWindowScene else { continue }
            for window in windowScene.windows {
                window.overrideUserInterfaceStyle = appearance
            }
        }
    }
}
