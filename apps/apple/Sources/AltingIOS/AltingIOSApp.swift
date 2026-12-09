import AltingKit
import SwiftUI

@main
struct AltingIOSApp: App {
    @State private var appModel: AppModel
    @State private var uiState: IOSUiState
    @State private var automationServer: AutomationServer?
    @Environment(\.scenePhase) private var scenePhase

    /// `--automation-port <n>` (or `ALTING_AUTOMATION_PORT`, set via `SIMCTL_CHILD_` in the Simulator).
    static func resolveAutomationPort() -> UInt16? {
        let args = CommandLine.arguments
        var raw: String?
        if let index = args.firstIndex(of: "--automation-port"), index + 1 < args.count {
            raw = args[index + 1]
        } else if let prefixed = args.first(where: { $0.hasPrefix("--automation-port=") }) {
            raw = String(prefixed.dropFirst("--automation-port=".count))
        } else {
            raw = ProcessInfo.processInfo.environment["ALTING_AUTOMATION_PORT"]
        }
        guard let raw, let port = UInt16(raw.trimmingCharacters(in: .whitespacesAndNewlines)), port > 0 else {
            return nil
        }
        return port
    }

    /// `--log-file <path>`: append stdout/stderr there (the Simulator has no attached terminal).
    static func redirectOutputIfRequested() {
        let args = CommandLine.arguments
        guard let index = args.firstIndex(of: "--log-file"), index + 1 < args.count else { return }
        let path = args[index + 1]
        if freopen(path, "a", stderr) != nil {
            setvbuf(stderr, nil, _IOLBF, 0)
        }
        if freopen(path, "a", stdout) != nil {
            setvbuf(stdout, nil, _IOLBF, 0)
        }
    }

    init() {
        Self.redirectOutputIfRequested()
        let model = MainActor.assumeIsolated { AppModel() }
        let state = MainActor.assumeIsolated { IOSUiState(appModel: model) }
        _appModel = State(initialValue: model)
        _uiState = State(initialValue: state)

        if let port = Self.resolveAutomationPort() {
            let server = MainActor.assumeIsolated {
                let instance = AutomationServer(port: port, appModel: model, uiState: state)
                instance.start()
                return instance
            }
            _automationServer = State(initialValue: server)
        }
    }

    var body: some Scene {
        WindowGroup {
            RootView(appModel: appModel, uiState: uiState)
        }
        .onChange(of: scenePhase) { previous, phase in
            if previous == .background, phase != .background {
                appModel.reconnectAll()
            }
        }
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("Add or Join Server…") {
                    uiState.present(.onboarding)
                }
                .keyboardShortcut("n", modifiers: .command)
            }

            CommandMenu("Workspace") {
                Button("Quick Switcher…") {
                    uiState.present(.quickSwitcher)
                }
                .keyboardShortcut("k", modifiers: .command)
                .disabled(appModel.activeWorkspace == nil)

                Button("Connect Bot…") {
                    uiState.present(.connectBot)
                }
                .keyboardShortcut("b", modifiers: [.command, .shift])
                .disabled(appModel.activeWorkspace == nil)

                Button("Pinned Messages") {
                    guard let workspace = appModel.activeWorkspace else { return }
                    uiState.inspectorMode = uiState.inspectorMode == .pins ? .hidden : .pins
                    Task { await workspace.loadPins() }
                }
                .keyboardShortcut("p", modifiers: [.command, .shift])
                .disabled(appModel.activeWorkspace?.selectedChannel == nil)

                Divider()

                Button("Previous Channel") {
                    cycleChannel(by: -1)
                }
                .keyboardShortcut(.upArrow, modifiers: .option)

                Button("Next Channel") {
                    cycleChannel(by: 1)
                }
                .keyboardShortcut(.downArrow, modifiers: .option)

                Divider()

                Button("Toggle Sidebar") {
                    uiState.toggleSidebar()
                }
                .keyboardShortcut("s", modifiers: [.command, .shift])
                .disabled(appModel.activeWorkspace == nil)

                Divider()

                Button("Refresh Workspace") {
                    guard let workspace = appModel.activeWorkspace else { return }
                    Task { await workspace.refreshAll() }
                }
                .keyboardShortcut("r", modifiers: .command)
                .disabled(appModel.activeWorkspace == nil)
            }
        }
    }

    private func cycleChannel(by delta: Int) {
        guard let workspace = appModel.activeWorkspace else { return }
        let ordered = AltingFormatters.orderedActiveChannels(from: workspace.channels)
        guard !ordered.isEmpty else { return }
        let current = ordered.firstIndex(where: { $0.id == workspace.selectedChannelId })
        let target = current.map { ($0 + delta + ordered.count) % ordered.count } ?? 0
        Task { await workspace.selectChannel(ordered[target].id) }
        uiState.showChannelDetail()
    }
}
