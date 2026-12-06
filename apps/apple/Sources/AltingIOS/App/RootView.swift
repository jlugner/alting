import AltingKit
import SwiftUI

struct RootView: View {
    @Bindable var appModel: AppModel
    @Bindable var uiState: IOSUiState

    var body: some View {
        Group {
            if let workspace = appModel.activeWorkspace {
                WorkspaceShell(appModel: appModel, workspace: workspace, uiState: uiState)
            } else {
                WelcomeView(appModel: appModel)
                    .transition(.opacity)
            }
        }
        .animation(.easeInOut(duration: 0.3), value: appModel.workspaces.isEmpty)
        .sheet(item: $uiState.presentedSheet) { sheet in
            SheetRouter(sheet: sheet, appModel: appModel, uiState: uiState)
        }
        .overlay(alignment: .top) {
            if let toast = uiState.toast {
                ToastView(text: toast)
                    .padding(.top, 8)
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .modifier(DynamicTypeOverride(size: uiState.dynamicTypeOverride))
        .onAppear {
            uiState.applyAppearanceToWindows()
        }
    }
}

private struct DynamicTypeOverride: ViewModifier {
    let size: DynamicTypeSize?

    func body(content: Content) -> some View {
        if let size {
            content.dynamicTypeSize(size)
        } else {
            content
        }
    }
}

/// iPhone: one stack (sidebar → channel → thread/pins). iPad: split view with an inspector column.
private struct WorkspaceShell: View {
    @Bindable var appModel: AppModel
    @Bindable var workspace: WorkspaceStore
    @Bindable var uiState: IOSUiState

    @Environment(\.horizontalSizeClass) private var sizeClass

    var body: some View {
        Group {
            if sizeClass == .compact {
                NavigationStack(path: $uiState.compactPath) {
                    SidebarView(appModel: appModel, workspace: workspace, uiState: uiState)
                        .navigationDestination(for: CompactRoute.self) { route in
                            switch route {
                            case .channel:
                                ChannelView(appModel: appModel, workspace: workspace, uiState: uiState)
                            case .inspector:
                                InspectorContent(workspace: workspace, uiState: uiState, isColumn: false)
                            }
                        }
                }
                .onChange(of: uiState.compactPath) { old, new in
                    // Swipe-back off the thread/pins page closes it, like the iPad close button.
                    if old.contains(.inspector) && !new.contains(.inspector) && uiState.inspectorMode != .hidden {
                        uiState.closeInspector(in: workspace)
                    }
                }
            } else {
                NavigationSplitView(columnVisibility: $uiState.splitColumnVisibility) {
                    SidebarView(appModel: appModel, workspace: workspace, uiState: uiState)
                        .navigationSplitViewColumnWidth(min: 280, ideal: 320, max: 380)
                } detail: {
                    NavigationStack {
                        ChannelView(appModel: appModel, workspace: workspace, uiState: uiState)
                    }
                }
            }
        }
        .onAppear {
            uiState.isCompactLayout = sizeClass == .compact
        }
        .onChange(of: sizeClass) { _, newValue in
            uiState.isCompactLayout = newValue == .compact
        }
        .onChange(of: workspace.activeThreadRoot?.id) { _, newValue in
            if newValue != nil {
                uiState.inspectorMode = .thread
            } else if uiState.inspectorMode == .thread {
                uiState.inspectorMode = .hidden
            }
        }
        .onChange(of: workspace.selectedChannelId) { _, _ in
            uiState.resetMessageSelection()
        }
        .onChange(of: workspace.id) { _, _ in
            uiState.resetMessageSelection()
            uiState.inspectorMode = workspace.activeThreadRoot != nil ? .thread : .hidden
        }
    }
}

private struct SheetRouter: View {
    let sheet: IOSSheet
    @Bindable var appModel: AppModel
    @Bindable var uiState: IOSUiState

    var body: some View {
        Group {
            switch sheet {
            case .onboarding:
                OnboardingSheet(appModel: appModel)
            case .quickSwitcher:
                QuickSwitcherSheet(appModel: appModel, uiState: uiState)
            case .workspaces:
                WorkspacesSheet(appModel: appModel, uiState: uiState)
            default:
                if let workspace = appModel.activeWorkspace {
                    workspaceSheet(workspace)
                } else {
                    ContentUnavailableView(
                        "No Workspace Selected",
                        systemImage: "server.rack",
                        description: Text("Connect to an Alting server first.")
                    )
                }
            }
        }
        .tint(Color.accentColor)
    }

    @ViewBuilder
    private func workspaceSheet(_ workspace: WorkspaceStore) -> some View {
        switch sheet {
        case .connectBot:
            ConnectBotSheet(workspace: workspace, uiState: uiState, existingAgent: nil)
        case .inspectBot(let handle):
            if let agent = workspace.agents.first(where: { $0.principal.handle == handle }) {
                ConnectBotSheet(workspace: workspace, uiState: uiState, existingAgent: agent)
            } else {
                ContentUnavailableView("Bot Not Found", systemImage: "cpu", description: Text("@\(handle) is no longer in this workspace."))
            }
        case .profile:
            ProfileSheet(workspace: workspace, uiState: uiState)
        case .createChannel:
            CreateChannelSheet(workspace: workspace, uiState: uiState)
        case .newDm:
            NewDirectMessageSheet(workspace: workspace, uiState: uiState)
        case .channelInvite:
            if let channel = workspace.selectedChannel {
                ChannelInviteSheet(workspace: workspace, channel: channel)
            }
        case .reactionPicker(let messageId):
            ReactionPickerSheet(workspace: workspace, messageId: messageId)
        case .onboarding, .quickSwitcher, .workspaces:
            EmptyView()
        }
    }
}

private struct ToastView: View {
    let text: String

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "checkmark.circle.fill")
                .foregroundStyle(.green)
            Text(text)
                .font(.subheadline.weight(.medium))
                .lineLimit(2)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(.regularMaterial, in: Capsule())
        .overlay(Capsule().stroke(Color.primary.opacity(0.08), lineWidth: 0.5))
        .shadow(color: .black.opacity(0.12), radius: 12, y: 4)
        .accessibilityAddTraits(.updatesFrequently)
    }
}
