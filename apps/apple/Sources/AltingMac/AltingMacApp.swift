import AltingKit
import AppKit
import SwiftUI

final class AltingAppDelegate: NSObject, NSApplicationDelegate {
    private var windowObservers: [NSObjectProtocol] = []

    func applicationDidFinishLaunching(_ notification: Notification) {
        if AltingMacApp.isBackgroundLaunch {
            NSApplication.shared.setActivationPolicy(.accessory)
            installBackgroundWindowObservers()
            DispatchQueue.main.async { [weak self] in
                MainActor.assumeIsolated {
                    self?.orderAllWindowsBehind()
                }
            }
        } else {
            NSApplication.shared.setActivationPolicy(.regular)
            if let iconPath = Bundle.main.path(forResource: "AppIcon", ofType: "icns"),
               let icon = NSImage(contentsOfFile: iconPath) {
                NSApplication.shared.applicationIconImage = icon
            }
            NSApplication.shared.activate(ignoringOtherApps: true)
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    private func installBackgroundWindowObservers() {
        let center = NotificationCenter.default
        let names: [Notification.Name] = [
            NSWindow.didBecomeKeyNotification,
            NSWindow.didBecomeMainNotification,
            NSWindow.didExposeNotification,
        ]
        for name in names {
            let observer = center.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
                guard let window = note.object as? NSWindow else { return }
                MainActor.assumeIsolated {
                    self?.orderWindowBehindIfNeeded(window)
                }
            }
            windowObservers.append(observer)
        }
    }

    @MainActor
    func orderAllWindowsBehind() {
        for window in NSApplication.shared.windows {
            orderWindowBehindIfNeeded(window)
        }
    }

    @MainActor
    private func orderWindowBehindIfNeeded(_ window: NSWindow) {
        guard AltingMacApp.isBackgroundLaunch, window.sheetParent == nil else { return }
        window.order(.below, relativeTo: 0)
    }
}

@main
struct AltingMacApp: App {
    @NSApplicationDelegateAdaptor(AltingAppDelegate.self) private var appDelegate
    @State private var appModel: AppModel
    @State private var uiState: MacUiState
    @State private var automationServer: AutomationServer?

    static var isBackgroundLaunch: Bool {
        if CommandLine.arguments.contains("--background") {
            return true
        }
        if let raw = ProcessInfo.processInfo.environment["ALTING_BACKGROUND"]?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased() {
            return raw == "1" || raw == "true" || raw == "yes"
        }
        return false
    }

    static func resolveAutomationPort() -> UInt16? {
        let args = CommandLine.arguments
        if let index = args.firstIndex(of: "--automation-port"), index + 1 < args.count {
            let raw = args[index + 1].trimmingCharacters(in: .whitespacesAndNewlines)
            if let port = UInt16(raw), port > 0 {
                return port
            }
        }
        if let prefixed = args.first(where: { $0.hasPrefix("--automation-port=") }) {
            let raw = String(prefixed.dropFirst("--automation-port=".count))
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if let port = UInt16(raw), port > 0 {
                return port
            }
        }
        if let raw = ProcessInfo.processInfo.environment["ALTING_AUTOMATION_PORT"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
           let port = UInt16(raw), port > 0 {
            return port
        }
        return nil
    }

    init() {
        let model = MainActor.assumeIsolated { AppModel() }
        let state = MainActor.assumeIsolated { MacUiState() }
        MainActor.assumeIsolated {
            state.appUpdater.onPrepareForRelaunch = { [weak model, weak state] in
                model?.showOnboardingSheet = false
                model?.showConnectBotSheet = false
                model?.showQuickSwitcher = false
                state?.showShortcutsSheet = false
                state?.showUpdaterSheet = false
                state?.inspectedBot = nil
                if let workspaces = model?.workspaces {
                    for workspace in workspaces {
                        workspace.disconnect()
                    }
                }
            }
        }
        _appModel = State(initialValue: model)
        _uiState = State(initialValue: state)

        if let port = Self.resolveAutomationPort() {
            let server = MainActor.assumeIsolated {
                let instance = AutomationServer(port: port, appModel: model, uiState: state)
                instance.start()
                return instance
            }
            _automationServer = State(initialValue: server)
        } else {
            _automationServer = State(initialValue: nil)
        }
    }

    var body: some Scene {
        WindowGroup("Alting") {
            MainSplitView(appModel: appModel, uiState: uiState)
                .frame(minWidth: 420, minHeight: 480)
                .sheet(isPresented: $appModel.showOnboardingSheet) {
                    ServerOnboardingSheet(appModel: appModel)
                }
                .sheet(isPresented: $appModel.showConnectBotSheet) {
                    if let workspace = appModel.activeWorkspace {
                        ConnectBotSheet(workspace: workspace, existingAgent: nil)
                    } else {
                        ContentUnavailableView(
                            "No Workspace Selected",
                            systemImage: "server.rack",
                            description: Text("Connect to an Alting server before adding a bot.")
                        )
                        .frame(width: 460, height: 260)
                    }
                }
                .sheet(isPresented: $appModel.showQuickSwitcher) {
                    QuickSwitcherSheet(appModel: appModel)
                }
                .sheet(isPresented: $uiState.showShortcutsSheet) {
                    KeyboardShortcutsSheet()
                }
                .sheet(isPresented: $uiState.showUpdaterSheet) {
                    AppUpdaterSheet(
                        updater: uiState.appUpdater,
                        serverUrl: appModel.activeWorkspace?.server.url
                    )
                }
                .onAppear {
                    if appModel.workspaces.isEmpty {
                        appModel.showOnboardingSheet = true
                    }
                    if Self.isBackgroundLaunch {
                        appDelegate.orderAllWindowsBehind()
                    }
                }
                .onReceive(NSWorkspace.shared.notificationCenter.publisher(for: NSWorkspace.didWakeNotification)) { _ in
                    appModel.reconnectAll()
                }
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1240, height: 800)
        .commands {
            CommandGroup(after: .appInfo) {
                Button("Check for Updates…") {
                    Task {
                        await uiState.appUpdater.checkForUpdates(
                            serverUrl: appModel.activeWorkspace?.server.url,
                            userInitiated: true
                        )
                    }
                    uiState.showUpdaterSheet = true
                }
                .keyboardShortcut("u", modifiers: .command)
            }

            CommandGroup(replacing: .newItem) {
                Button("Add or Join Server…") {
                    appModel.showOnboardingSheet = true
                }
                .keyboardShortcut("n", modifiers: .command)
            }

            CommandMenu("Workspace") {
                Button("Quick Switcher…") {
                    appModel.showQuickSwitcher = true
                }
                .keyboardShortcut("k", modifiers: .command)
                .disabled(appModel.activeWorkspace == nil)

                Button("Connect Bot…") {
                    appModel.showConnectBotSheet = true
                }
                .keyboardShortcut("b", modifiers: [.command, .shift])
                .disabled(appModel.activeWorkspace == nil)

                Divider()

                Button("Refresh Workspace") {
                    guard let workspace = appModel.activeWorkspace else { return }
                    Task {
                        await workspace.refreshAll()
                    }
                }
                .keyboardShortcut("r", modifiers: .command)
                .disabled(appModel.activeWorkspace == nil)

                Divider()

                Button("Toggle Sidebar") {
                    uiState.toggleSidebar()
                }
                .keyboardShortcut("s", modifiers: [.command, .shift])

                Divider()

                Button("Keyboard Shortcuts…") {
                    uiState.showShortcutsSheet = true
                }
                .keyboardShortcut("/", modifiers: .command)
            }
        }
    }
}
