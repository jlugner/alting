import AltingKit
import Darwin
import Foundation
import Network
import SwiftUI
import UIKit

/// Loopback automation API for agents (`alting ui --port <n> …`). Same endpoints and action
/// schema as AltingMac, plus iOS-only diagnostics (`GET /ui/elements`, `tap`, `dynamic_type`, `back`).
/// The Simulator shares the host's loopback interface, so the CLI reaches it at 127.0.0.1.
@MainActor
final class AutomationServer {
    private let port: UInt16
    private let appModel: AppModel
    private let uiState: IOSUiState
    private var listener: NWListener?
    private let networkQueue = DispatchQueue(label: "com.alting.ios.automation", qos: .userInitiated)

    init(port: UInt16, appModel: AppModel, uiState: IOSUiState) {
        self.port = port
        self.appModel = appModel
        self.uiState = uiState
    }

    func start() {
        guard listener == nil, let nwPort = NWEndpoint.Port(rawValue: port) else { return }
        Self.enableAutomationAccessibility()
        let params = NWParameters.tcp
        params.allowLocalEndpointReuse = true
        params.requiredLocalEndpoint = NWEndpoint.hostPort(host: NWEndpoint.Host("127.0.0.1"), port: nwPort)
        do {
            let newListener = try NWListener(using: params)
            newListener.newConnectionHandler = { [weak self] connection in
                self?.accept(connection)
            }
            newListener.stateUpdateHandler = { state in
                if case .failed(let error) = state {
                    fputs("AutomationServer listener failed: \(error)\n", stderr)
                }
            }
            newListener.start(queue: networkQueue)
            listener = newListener
        } catch {
            fputs("AutomationServer failed to bind 127.0.0.1:\(port): \(error)\n", stderr)
        }
    }

    func stop() {
        listener?.cancel()
        listener = nil
    }

    /// SwiftUI only vends its accessibility tree to an active assistive client. This flips the same
    /// in-process switch XCUITest uses so `/ui/elements` and `tap` can see SwiftUI controls.
    /// Debug/Simulator only, and only when automation was requested at launch.
    private static func enableAutomationAccessibility() {
        #if DEBUG || targetEnvironment(simulator)
        guard let handle = dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW),
              let symbol = dlsym(handle, "_AXSSetAutomationEnabled") else {
            fputs("AutomationServer: accessibility automation unavailable; /ui/elements will be sparse\n", stderr)
            return
        }
        typealias SetEnabled = @convention(c) (Int32) -> Void
        unsafeBitCast(symbol, to: SetEnabled.self)(1)
        #endif
    }

    // MARK: - Connections

    private nonisolated func accept(_ connection: NWConnection) {
        connection.start(queue: networkQueue)
        read(connection, buffer: Data())
    }

    private nonisolated func read(_ connection: NWConnection, buffer: Data) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [weak self] content, _, isComplete, error in
            guard let self, error == nil else {
                connection.cancel()
                return
            }
            var accumulated = buffer
            if let content {
                accumulated.append(content)
            }
            switch AutomationHTTP.parse(accumulated) {
            case .needMoreData:
                if isComplete {
                    AutomationHTTP.sendAndClose(connection, AutomationHTTP.error(status: 400, "Incomplete HTTP request"))
                } else {
                    self.read(connection, buffer: accumulated)
                }
            case .invalid(let reason):
                AutomationHTTP.sendAndClose(connection, AutomationHTTP.error(status: 400, reason))
            case .parsed(let request):
                Task { @MainActor [weak self] in
                    guard let self else {
                        connection.cancel()
                        return
                    }
                    AutomationHTTP.sendAndClose(connection, await self.dispatch(request))
                }
            }
        }
    }

    private func dispatch(_ request: AutomationHTTP.Request) async -> Data {
        switch (request.method, request.path) {
        case ("GET", "/ui/health"):
            return handleHealth()
        case ("GET", "/ui/state"):
            return handleState()
        case ("GET", "/ui/elements"):
            return handleElements(request)
        case ("GET", "/ui/screenshot"):
            return await handleScreenshot(request)
        case ("POST", "/ui/action"), ("POST", "/ui/act"):
            return await handleAction(request)
        case ("POST", "/ui/perf"):
            return await handlePerf()
        default:
            return AutomationHTTP.error(status: 404, "Unknown endpoint \(request.method) \(request.path)")
        }
    }

    // MARK: - Read endpoints

    private func handleHealth() -> Data {
        let workspace = appModel.activeWorkspace
        return AutomationHTTP.json([
            "ok": true,
            "platform": "ios",
            "pid": Int(ProcessInfo.processInfo.processIdentifier),
            "active_workspace_id": nullable(workspace?.id),
            "selected_channel_id": nullable(workspace?.selectedChannelId),
            "connection_status": AltingFormatters.connectionStatusKey(workspace?.connectionStatus ?? .disconnected),
        ])
    }

    private func handleState() -> Data {
        let window = keyWindow
        let bounds = window?.bounds ?? .zero
        let insets = window?.safeAreaInsets ?? .zero
        let workspace = appModel.activeWorkspace
        let composerText = workspace?.activeComposerDraft ?? ""
        let threadComposerText = workspace?.activeThreadReplyDraft ?? ""
        func suggestions(for draft: String) -> [String] {
            guard let workspace, let mention = MentionAutocomplete.detectActiveMention(in: draft) else { return [] }
            return workspace.mentionCandidates(matching: mention.query).map(\.handle)
        }
        let presented = uiState.presentedSheet

        let payload: [String: Any] = [
            "platform": "ios",
            "device": [
                "model": UIDevice.current.model,
                "name": ProcessInfo.processInfo.environment["SIMULATOR_DEVICE_NAME"] ?? UIDevice.current.name,
                "system_version": UIDevice.current.systemVersion,
                "idiom": UIDevice.current.userInterfaceIdiom == .pad ? "pad" : "phone",
                "scale": Double(window?.screen.scale ?? 0),
            ],
            "window_frame": ["x": 0.0, "y": 0.0, "width": Double(bounds.width), "height": Double(bounds.height)],
            "safe_area_insets": [
                "top": Double(insets.top), "left": Double(insets.left),
                "bottom": Double(insets.bottom), "right": Double(insets.right),
            ],
            "horizontal_size_class": window?.traitCollection.horizontalSizeClass == .regular ? "regular" : "compact",
            "compact_path": uiState.compactPath.map { $0 == .channel ? "channel" : "inspector" },
            "show_sidebar": uiState.isSidebarVisible,
            "appearance": appearanceString(window),
            "dynamic_type": uiState.dynamicTypeOverride.map { String(describing: $0) } ?? "system",
            "keyboard_visible": isKeyboardVisible,
            "inspector_mode": uiState.inspectorMode.rawValue,
            "presented_sheet": nullable(presented?.automationName),
            "open_sheets": [
                "onboarding": presented == .onboarding,
                "connect_bot": presented == .connectBot,
                "quick_switcher": presented == .quickSwitcher,
                "shortcuts": false,
                "updater": false,
                "inspected_bot": nullable({ if case .inspectBot(let handle) = presented { return handle } else { return nil } }()),
                "attached_sheet": presented != nil,
            ],
            "welcome_screen": appModel.workspaces.isEmpty,
            "workspaces_count": appModel.workspaces.count,
            "active_workspace_id": nullable(workspace?.id),
            "my_avatar_url": nullable(workspace?.currentPrincipal?.avatarUrl),
            "selected_channel_id": nullable(workspace?.selectedChannelId),
            "selected_channel_name": nullable(workspace?.selectedChannel.map { AltingFormatters.channelDisplayName($0) }),
            "connection_status": AltingFormatters.connectionStatusKey(workspace?.connectionStatus ?? .disconnected),
            "channels_count": workspace?.channels.count ?? 0,
            "agents_count": workspace?.agents.count ?? 0,
            "messages_count": workspace?.messages.count ?? 0,
            "recent_message_ids": Array((workspace?.messages ?? []).suffix(20).map(\.id)),
            "active_thread_root_id": nullable(workspace?.activeThreadRoot?.id),
            "thread_replies_count": workspace?.threadReplies.count ?? 0,
            "pinned_count": workspace?.pinnedMessages.count ?? 0,
            "error_banner": nullable(workspace?.errorBanner),
            "channel_activities": workspace?.channelActivities ?? [:],
            "composer_text": composerText,
            "thread_composer_text": threadComposerText,
            "mention_suggestions": suggestions(for: composerText),
            "thread_mention_suggestions": suggestions(for: threadComposerText),
            "hovered_message_id": nullable(uiState.highlightedMessageId),
            "selected_message_id": nullable(uiState.selectedMessageId),
            "editing_message_id": nullable(uiState.editingMessageId),
            "pending_delete_message_id": nullable(uiState.pendingDeleteMessageId),
            "toast": nullable(uiState.toast),
            "layout_warnings": collectLayoutWarnings(),
        ]
        return AutomationHTTP.json(payload)
    }

    /// Dumps the on-screen accessibility tree: what a user (or VoiceOver) can see and activate.
    private func handleElements(_ request: AutomationHTTP.Request) -> Data {
        let interactiveOnly = request.queryValue("interactive") == "1" || request.queryValue("interactive") == "true"
        let elements = AccessibilityWalker.collect(in: allWindows)
            .filter { !interactiveOnly || $0.isInteractive }
        return AutomationHTTP.json([
            "ok": true,
            "count": elements.count,
            "elements": elements.map(\.json),
        ])
    }

    private func handleScreenshot(_ request: AutomationHTTP.Request) async -> Data {
        guard let path = request.queryValue("path")?.trimmingCharacters(in: .whitespacesAndNewlines), !path.isEmpty else {
            return AutomationHTTP.error(status: 400, "Missing 'path' query parameter")
        }
        if let raw = request.queryValue("appearance"), !raw.isEmpty {
            do {
                try applyAppearance(raw)
            } catch {
                return AutomationHTTP.error(status: 400, error.localizedDescription)
            }
        }
        guard let window = keyWindow, let scene = window.windowScene else {
            return AutomationHTTP.error(status: 500, "Key window unavailable")
        }

        // Let SwiftUI settle (sheet presentation, appearance changes) before capturing.
        try? await Task.sleep(for: .milliseconds(180))
        window.layoutIfNeeded()

        let bounds = window.bounds
        let format = UIGraphicsImageRendererFormat()
        format.scale = window.screen.scale
        format.opaque = true
        // The keyboard renders out of process; its host windows draw as opaque black, so skip them
        // (state.keyboard_visible reports it; `xcrun simctl io booted screenshot` includes it).
        let windows = scene.windows
            .filter { !$0.isHidden && $0.bounds.width > 0 && !Self.isKeyboardHostWindow($0) }
            .sorted { $0.windowLevel < $1.windowLevel }
        let image = UIGraphicsImageRenderer(bounds: bounds, format: format).image { context in
            UIColor.systemBackground.resolvedColor(with: window.traitCollection).setFill()
            context.fill(bounds)
            for candidate in windows {
                candidate.drawHierarchy(in: candidate.frame, afterScreenUpdates: true)
            }
        }
        guard let png = image.pngData() else {
            return AutomationHTTP.error(status: 500, "Failed to encode PNG")
        }

        let url = URL(fileURLWithPath: path)
        do {
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try png.write(to: url, options: [.atomic])
        } catch {
            return AutomationHTTP.error(status: 500, "Failed to write screenshot: \(error.localizedDescription)")
        }

        // width/height are ignored: the device screen fixes the size (pick another simulator instead).
        return AutomationHTTP.json([
            "ok": true,
            "path": url.path,
            "pixel_width": Int(bounds.width * format.scale),
            "pixel_height": Int(bounds.height * format.scale),
            "appearance": appearanceString(window),
            "has_sheet": uiState.presentedSheet != nil || uiState.inspectorMode != .hidden,
        ])
    }

    // MARK: - Actions

    private func handleAction(_ request: AutomationHTTP.Request) async -> Data {
        let body: [String: Any]
        do {
            guard let parsed = try JSONSerialization.jsonObject(with: request.body) as? [String: Any] else {
                return AutomationHTTP.error(status: 400, "Expected JSON object body")
            }
            body = parsed
        } catch {
            return AutomationHTTP.error(status: 400, "Invalid JSON: \(error.localizedDescription)")
        }
        guard let action = body["action"] as? String else {
            return AutomationHTTP.error(status: 400, "Missing 'action' field")
        }

        do {
            if let response = try await perform(action, body) {
                return response
            }
            // Report state after any push/pop the action started has finished animating.
            await uiState.waitForNavigationToSettle()
            return actionOk()
        } catch let error as AutomationError {
            return AutomationHTTP.error(status: error.status, error.message)
        } catch {
            return AutomationHTTP.error(status: 500, AltingFormatters.errorMessage(error))
        }
    }

    /// Runs one action. Returns a custom response, or nil for the standard `actionOk` payload.
    private func perform(_ action: String, _ body: [String: Any]) async throws -> Data? {
        switch action {
        case "bootstrap":
            try await appModel.bootstrapServer(
                url: try string(body, "url"),
                username: try string(body, "username"),
                password: try string(body, "password"),
                displayName: body["display_name"] as? String
            )

        case "login":
            try await appModel.loginToServer(
                url: try string(body, "url"),
                username: try string(body, "username"),
                password: try string(body, "password")
            )

        case "select_workspace":
            let id = try string(body, "id")
            guard appModel.workspaces.contains(where: { $0.id == id }) else {
                throw AutomationError.notFound("Workspace '\(id)' not found")
            }
            appModel.selectWorkspace(id)

        case "select_channel":
            let workspace = try requireWorkspace()
            let query = try string(body, "channel")
            let normalized = query.hasPrefix("#") ? String(query.dropFirst()) : query
            // Right after launch the workspace may still be connecting; give the channel list a moment.
            for _ in 0..<50 where workspace.channels.isEmpty {
                try? await Task.sleep(for: .milliseconds(100))
            }
            guard let channel = workspace.channels.first(where: { $0.id == query })
                ?? workspace.channels.first(where: { $0.name == normalized })
                ?? workspace.channels.first(where: {
                    AltingFormatters.channelDisplayName($0).caseInsensitiveCompare(normalized) == .orderedSame
                }) else {
                throw AutomationError.notFound("Channel '\(query)' not found")
            }
            await workspace.selectChannel(channel.id)
            uiState.showChannelDetail()

        case "back", "show_sidebar":
            if uiState.presentedSheet != nil {
                uiState.presentedSheet = nil
            } else if uiState.pendingDeleteMessageId != nil {
                uiState.pendingDeleteMessageId = nil
            } else if uiState.editingMessageId != nil {
                uiState.editingMessageId = nil
            } else if uiState.inspectorMode != .hidden {
                uiState.closeInspector(in: appModel.activeWorkspace)
            } else {
                uiState.showSidebar()
            }
            try? await Task.sleep(for: .milliseconds(350))

        case "toggle_sidebar":
            uiState.toggleSidebar()

        case "set_sidebar":
            guard let visible = body["visible"] as? Bool else {
                throw AutomationError.invalidInput("Missing boolean 'visible'")
            }
            uiState.setSidebarVisible(visible)

        case "open_dm":
            let workspace = try requireWorkspace()
            let channel = try await workspace.openDm(targetPrincipal: try string(body, "target_principal"))
            if workspace.selectedChannelId != channel.id {
                await workspace.selectChannel(channel.id)
            }
            uiState.showChannelDetail()

        case "open_thread":
            let workspace = try requireWorkspace()
            let message = try requireMessage(body, in: workspace)
            uiState.inspectorMode = .thread
            await workspace.openThread(message)
            uiState.inspectorMode = .thread
            uiState.activePane = .thread

        case "open_pins":
            let workspace = try requireWorkspace()
            uiState.inspectorMode = .pins
            await workspace.loadPins()

        case "close_inspector":
            uiState.closeInspector(in: appModel.activeWorkspace)

        case "open_sheet":
            let name = try string(body, "sheet")
            switch name {
            case "none":
                uiState.presentedSheet = nil
            case "shortcuts", "updater":
                throw AutomationError.unsupported("Sheet '\(name)' exists only on macOS")
            case "inspect_bot":
                let workspace = try requireWorkspace()
                let handle = try string(body, "handle").replacingOccurrences(of: "@", with: "")
                guard workspace.agents.contains(where: { $0.principal.handle == handle }) else {
                    throw AutomationError.notFound("Bot '@\(handle)' not found")
                }
                uiState.present(.inspectBot(handle))
            case "reaction_picker":
                let workspace = try requireWorkspace()
                uiState.present(.reactionPicker(try requireMessage(body, in: workspace).id))
            default:
                guard let sheet = IOSSheet.fromAutomationName(name) else {
                    throw AutomationError.invalidInput("Unknown sheet '\(name)'")
                }
                if sheet == .channelInvite, appModel.activeWorkspace?.selectedChannel == nil {
                    throw AutomationError.invalidInput("Select a channel before opening channel_invite")
                }
                uiState.present(sheet)
            }
            try? await Task.sleep(for: .milliseconds(450))

        case "check_updates":
            throw AutomationError.unsupported("In-app updates exist only on macOS; iOS builds update through the App Store or TestFlight")

        case "set_quick_switcher_query", "quick_search":
            appModel.quickSwitcherQuery = try string(body, "query")
            uiState.present(.quickSwitcher)
            try? await Task.sleep(for: .milliseconds(450))

        case "send_message", "send":
            let workspace = try requireWorkspace()
            try await workspace.sendMessage(body: try string(body, "body"), threadRootId: body["thread_root_id"] as? String)

        case "upload_avatar":
            let workspace = try requireWorkspace()
            let attachment = try loadFile(try string(body, "path"), fallbackName: "avatar.png")
            let uploaded = try await workspace.uploadAttachment(
                filename: attachment.filename,
                mimeType: attachment.mimeType,
                data: attachment.data,
                channelId: nil,
                purpose: "avatar"
            )
            if let agentRef = body["agent_ref"] as? String, !agentRef.isEmpty {
                _ = try await workspace.updateAgent(
                    handle: agentRef, description: nil, readScope: nil, invokePolicy: nil,
                    isActive: nil, avatarUrl: uploaded.url, clearAvatar: false
                )
            } else {
                _ = try await workspace.updateMyProfile(displayName: nil, bio: nil, avatarUrl: uploaded.url, clearAvatar: false)
            }

        case "send_attachment":
            let workspace = try requireWorkspace()
            guard let channelId = workspace.selectedChannelId else {
                throw AutomationError.invalidInput("No channel selected")
            }
            let attachment = try loadFile(try string(body, "path"), fallbackName: "attachment")
            let blocks = try await AttachmentIntake.upload([attachment], workspace: workspace, channelId: channelId)
            try await workspace.sendMessage(
                body: (body["body"] as? String) ?? "",
                threadRootId: body["thread_root_id"] as? String,
                blocks: blocks
            )

        case "set_composer":
            let workspace = try requireWorkspace()
            let text = body["text"] as? String ?? ""
            if body["target"] as? String == "thread" {
                workspace.activeThreadReplyDraft = text
            } else {
                workspace.activeComposerDraft = text
            }

        case "focus_composer":
            if body["target"] as? String == "thread" {
                uiState.threadComposerFocusTick &+= 1
            } else {
                uiState.channelComposerFocusTick &+= 1
            }
            try? await Task.sleep(for: .milliseconds(400))

        case "dismiss_keyboard":
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            try? await Task.sleep(for: .milliseconds(350))

        case "accept_mention":
            let workspace = try requireWorkspace()
            let index = body["index"] as? Int ?? 0
            let isThread = body["target"] as? String == "thread"
            let draft = isThread ? workspace.activeThreadReplyDraft : workspace.activeComposerDraft
            guard let mention = MentionAutocomplete.detectActiveMention(in: draft) else {
                throw AutomationError.invalidInput("No active @mention in composer")
            }
            let candidates = workspace.mentionCandidates(matching: mention.query)
            guard candidates.indices.contains(index) else {
                throw AutomationError.invalidInput("Mention index \(index) out of range (0..<\(candidates.count))")
            }
            let updated = MentionAutocomplete.applyMention(handle: candidates[index].handle, to: draft, mention: mention)
            if isThread {
                workspace.activeThreadReplyDraft = updated
            } else {
                workspace.activeComposerDraft = updated
            }

        case "hover_message", "highlight_message":
            uiState.highlightedMessageId = body["message_id"] as? String
            if let id = uiState.highlightedMessageId {
                uiState.scrollToMessageRequest = id
            }

        case "scroll_to_message":
            let workspace = try requireWorkspace()
            uiState.scrollToMessageRequest = try requireMessage(body, in: workspace).id
            try? await Task.sleep(for: .milliseconds(300))

        case "navigate_messages":
            try navigateMessages(body)

        case "select_message":
            _ = try requireWorkspace()
            uiState.pendingDeleteMessageId = nil
            uiState.selectedMessageId = body["message_id"] as? String

        case "start_edit":
            let workspace = try requireWorkspace()
            let message = try requireMessage(body, in: workspace)
            guard message.author.id == workspace.server.principalId else {
                throw AutomationError.invalidInput("Only your own messages can be edited")
            }
            uiState.editingMessageId = message.id

        case "cancel_edit":
            uiState.editingMessageId = nil

        case "edit_message":
            let workspace = try requireWorkspace()
            try await workspace.editMessage(messageId: try string(body, "message_id"), body: try string(body, "body"))
            uiState.editingMessageId = nil

        case "request_delete":
            let workspace = try requireWorkspace()
            uiState.pendingDeleteMessageId = try requireMessage(body, in: workspace).id
            try? await Task.sleep(for: .milliseconds(400))

        case "delete_message":
            let workspace = try requireWorkspace()
            let message = try requireMessage(body, in: workspace)
            uiState.pendingDeleteMessageId = nil
            try await workspace.deleteMessage(message: message)

        case "toggle_reaction", "react":
            let workspace = try requireWorkspace()
            let message = try requireMessage(body, in: workspace)
            await workspace.toggleReaction(message: message, emoji: try string(body, "emoji"))

        case "toggle_pin", "pin":
            let workspace = try requireWorkspace()
            await workspace.togglePin(try requireMessage(body, in: workspace))

        case "resolve_prompt":
            let workspace = try requireWorkspace()
            guard let options = (body["selected_options"] as? [String]) ?? (body["options"] as? [String]) else {
                throw AutomationError.invalidInput("Missing 'selected_options' or 'options' array")
            }
            try await workspace.resolvePrompt(
                promptId: try string(body, "prompt_id"),
                selectedOptions: options,
                comment: body["comment"] as? String
            )

        case "set_appearance", "appearance":
            try applyAppearance(try string(body, "appearance"))
            try? await Task.sleep(for: .milliseconds(120))

        case "set_dynamic_type", "dynamic_type":
            let raw = try string(body, "size")
            if raw == "system" {
                uiState.dynamicTypeOverride = nil
            } else {
                guard let size = Self.dynamicTypeSizes[raw] else {
                    throw AutomationError.invalidInput("Unknown size '\(raw)' (expected system, \(Self.dynamicTypeSizes.keys.sorted().joined(separator: ", ")))")
                }
                uiState.dynamicTypeOverride = size
            }
            try? await Task.sleep(for: .milliseconds(200))

        case "tap":
            return try await tap(body)

        case "resize_window", "resize":
            throw AutomationError.unsupported("iOS windows can't be resized; launch a different simulator (e.g. iPad) to change the size")

        case "quit":
            Task { @MainActor [weak self] in
                try? await Task.sleep(for: .milliseconds(100))
                self?.stop()
                for workspace in self?.appModel.workspaces ?? [] {
                    workspace.disconnect()
                }
                exit(0)
            }
            return AutomationHTTP.json(["ok": true])

        default:
            throw AutomationError.invalidInput("Unknown action '\(action)'")
        }
        return nil
    }

    private func navigateMessages(_ body: [String: Any]) throws {
        let workspace = try requireWorkspace()
        let direction = try string(body, "direction").lowercased()
        let useThread: Bool
        switch (body["pane"] as? String)?.lowercased() {
        case "thread": useThread = true
        case "channel": useThread = false
        case nil: useThread = uiState.inspectorMode == .thread && uiState.activePane == .thread
        case let other?: throw AutomationError.invalidInput("Invalid pane '\(other)' (expected channel or thread)")
        }

        let list: [FfiMessage]
        if useThread, let root = workspace.activeThreadRoot {
            uiState.activePane = .thread
            list = [root] + workspace.threadReplies
        } else {
            uiState.activePane = .channel
            list = workspace.messages
        }
        uiState.pendingDeleteMessageId = nil
        let index = uiState.selectedMessageId.flatMap { id in list.firstIndex(where: { $0.id == id }) }

        switch direction {
        case "up":
            if let index {
                if index > 0 { uiState.selectedMessageId = list[index - 1].id }
            } else {
                uiState.selectedMessageId = list.last?.id
            }
        case "down":
            if let index, index + 1 < list.count {
                uiState.selectedMessageId = list[index + 1].id
            } else {
                uiState.selectedMessageId = nil
                if uiState.activePane == .thread {
                    uiState.threadComposerFocusTick &+= 1
                } else {
                    uiState.channelComposerFocusTick &+= 1
                }
            }
        default:
            throw AutomationError.invalidInput("Invalid direction '\(direction)' (expected up or down)")
        }
    }

    /// Activates the first accessibility element matching `label` (exact, then substring) or `identifier`.
    private func tap(_ body: [String: Any]) async throws -> Data {
        let label = (body["label"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let identifier = body["identifier"] as? String
        guard label?.isEmpty == false || identifier != nil else {
            throw AutomationError.invalidInput("Missing 'label' or 'identifier'")
        }
        let index = body["index"] as? Int ?? 0
        let elements = AccessibilityWalker.collect(in: allWindows)
        let matches: [AccessibilityWalker.Element]
        if let identifier {
            matches = elements.filter { $0.identifier == identifier }
        } else if let label {
            let exact = elements.filter { $0.label.caseInsensitiveCompare(label) == .orderedSame }
            matches = exact.isEmpty ? elements.filter { $0.label.localizedCaseInsensitiveContains(label) } : exact
        } else {
            matches = []
        }
        guard matches.indices.contains(index) else {
            let available = elements.filter(\.isInteractive).prefix(40).map(\.label).filter { !$0.isEmpty }
            throw AutomationError.notFound("No element matching \(label.map { "'\($0)'" } ?? identifier ?? "") (match \(index) of \(matches.count)). Interactive labels: \(available.joined(separator: " | "))")
        }
        let target = matches[index]
        let activated = target.object.accessibilityActivate()
        try? await Task.sleep(for: .milliseconds(450))
        return AutomationHTTP.json([
            "ok": true,
            "activated": activated,
            "element": target.json,
            "presented_sheet": nullable(uiState.presentedSheet?.automationName),
            "inspector_mode": uiState.inspectorMode.rawValue,
            "selected_channel_id": nullable(appModel.activeWorkspace?.selectedChannelId),
        ])
    }

    // MARK: - Perf

    private func handlePerf() async -> Data {
        // The scroll sweep measures the channel timeline, which on iPhone is a pushed page.
        if appModel.activeWorkspace?.selectedChannelId != nil {
            uiState.showChannelDetail()
            await uiState.waitForNavigationToSettle()
        }
        let window = keyWindow
        var switchSamples: [Double] = []
        if let workspace = appModel.activeWorkspace {
            let original = workspace.selectedChannelId
            let channels = workspace.channels.filter { !$0.isArchived }
            if channels.count >= 2 {
                var current = original
                var index = 0
                for _ in 0..<min(8, channels.count * 4) {
                    var candidate = channels[index % channels.count]
                    if candidate.id == current {
                        index += 1
                        candidate = channels[index % channels.count]
                    }
                    index += 1
                    let start = CFAbsoluteTimeGetCurrent()
                    await workspace.selectChannel(candidate.id)
                    window?.layoutIfNeeded()
                    CATransaction.flush()
                    switchSamples.append((CFAbsoluteTimeGetCurrent() - start) * 1000)
                    current = candidate.id
                }
                if let original, workspace.selectedChannelId != original {
                    await workspace.selectChannel(original)
                }
            }
        }

        var frameSamples: [Double] = []
        if let window, let scrollView = largestScrollView(in: window) {
            let originalOffset = scrollView.contentOffset
            let minY = -scrollView.adjustedContentInset.top
            let maxY = max(minY, scrollView.contentSize.height - scrollView.bounds.height + scrollView.adjustedContentInset.bottom)
            let steps = 50
            for step in 0..<steps {
                let targetY = minY + (maxY - minY) * Double(step) / Double(steps - 1)
                let start = CFAbsoluteTimeGetCurrent()
                scrollView.setContentOffset(CGPoint(x: scrollView.contentOffset.x, y: targetY), animated: false)
                window.layoutIfNeeded()
                CATransaction.flush()
                pumpMainRunLoopOnce()
                await Task.yield()
                frameSamples.append((CFAbsoluteTimeGetCurrent() - start) * 1000)
            }
            scrollView.setContentOffset(originalOffset, animated: false)
        }

        let sortedSwitch = switchSamples.sorted()
        let sortedFrames = frameSamples.sorted()
        let memory = Self.memoryUsage()
        return AutomationHTTP.json([
            "ok": true,
            "platform": "ios",
            "rss_mb": memory.residentMb,
            "footprint_mb": memory.footprintMb,
            "channel_switch": [
                "samples": switchSamples.count,
                "p50_ms": percentile(sortedSwitch, 0.50),
                "p95_ms": percentile(sortedSwitch, 0.95),
                "max_ms": sortedSwitch.last ?? 0,
            ],
            "scroll_sweep": [
                "steps": frameSamples.count,
                "p50_frame_ms": percentile(sortedFrames, 0.50),
                "p95_frame_ms": percentile(sortedFrames, 0.95),
                "p99_frame_ms": percentile(sortedFrames, 0.99),
                "frames_over_8_3ms": frameSamples.filter { $0 > 8.3 }.count,
                "frames_over_16_7ms": frameSamples.filter { $0 > 16.7 }.count,
            ],
        ])
    }

    // MARK: - Helpers

    private struct AutomationError: Error {
        let status: Int
        let message: String

        static func invalidInput(_ message: String) -> AutomationError { .init(status: 400, message: message) }
        static func notFound(_ message: String) -> AutomationError { .init(status: 404, message: message) }
        static func unsupported(_ message: String) -> AutomationError { .init(status: 501, message: message) }
    }

    private static let dynamicTypeSizes: [String: DynamicTypeSize] = [
        "xSmall": .xSmall, "small": .small, "medium": .medium, "large": .large,
        "xLarge": .xLarge, "xxLarge": .xxLarge, "xxxLarge": .xxxLarge,
        "accessibility1": .accessibility1, "accessibility2": .accessibility2,
        "accessibility3": .accessibility3, "accessibility4": .accessibility4,
        "accessibility5": .accessibility5,
    ]

    private func actionOk() -> Data {
        let workspace = appModel.activeWorkspace
        return AutomationHTTP.json([
            "ok": true,
            "active_workspace_id": nullable(workspace?.id),
            "selected_channel_id": nullable(workspace?.selectedChannelId),
            "inspector_mode": uiState.inspectorMode.rawValue,
            "presented_sheet": nullable(uiState.presentedSheet?.automationName),
        ])
    }

    private func nullable(_ value: String?) -> Any {
        value ?? NSNull()
    }

    private var allWindows: [UIWindow] {
        UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows)
            .filter { !$0.isHidden }
    }

    private var keyWindow: UIWindow? {
        allWindows.first(where: \.isKeyWindow) ?? allWindows.first
    }

    private var isKeyboardVisible: Bool {
        keyWindow?.findFirstResponder() != nil
    }

    private static func isKeyboardHostWindow(_ window: UIWindow) -> Bool {
        let name = String(describing: type(of: window))
        return name.contains("Keyboard") || name.contains("TextEffects")
    }

    private func requireWorkspace() throws -> WorkspaceStore {
        guard let workspace = appModel.activeWorkspace else {
            throw AutomationError.invalidInput("No active workspace")
        }
        return workspace
    }

    private func requireMessage(_ body: [String: Any], in workspace: WorkspaceStore) throws -> FfiMessage {
        let id = try string(body, "message_id")
        guard let message = workspace.findMessage(id: id) else {
            throw AutomationError.notFound("Message '\(id)' not found")
        }
        return message
    }

    private func string(_ body: [String: Any], _ key: String) throws -> String {
        guard let value = body[key] as? String else {
            throw AutomationError.invalidInput("Missing string field '\(key)'")
        }
        return value
    }

    private func loadFile(_ path: String, fallbackName: String) throws -> PendingAttachment {
        let url = URL(fileURLWithPath: path)
        let data = try Data(contentsOf: url)
        return PendingAttachment(filename: url.lastPathComponent.isEmpty ? fallbackName : url.lastPathComponent, data: data)
    }

    private func applyAppearance(_ raw: String) throws {
        switch raw.lowercased() {
        case "dark": uiState.appearance = .dark
        case "light": uiState.appearance = .light
        case "system": uiState.appearance = .unspecified
        default:
            throw AutomationError.invalidInput("Invalid appearance '\(raw)' (expected dark, light, or system)")
        }
    }

    private func appearanceString(_ window: UIWindow?) -> String {
        window?.traitCollection.userInterfaceStyle == .dark ? "dark" : "light"
    }

    /// Flags controls with empty or off-screen frames and touch targets too small to hit reliably.
    private func collectLayoutWarnings() -> [String] {
        guard let window = keyWindow else { return [] }
        var warnings: [String] = []

        func walk(_ view: UIView, insideScroll: Bool) {
            if view.isHidden || view.alpha <= 0.01 { return }
            if view is UIControl || view is UITextView {
                let frame = view.convert(view.bounds, to: window)
                if view.bounds.width <= 0 || view.bounds.height <= 0 {
                    warnings.append("Zero-sized \(type(of: view)) frame=\(NSCoder.string(for: frame))")
                } else if !insideScroll && !window.bounds.insetBy(dx: -2, dy: -2).contains(frame) {
                    warnings.append("Out-of-bounds \(type(of: view)) frame=\(NSCoder.string(for: frame))")
                }
            }
            let nextInsideScroll = insideScroll || view is UIScrollView
            for subview in view.subviews {
                walk(subview, insideScroll: nextInsideScroll)
            }
        }
        walk(window, insideScroll: false)

        // Text inputs report their line height; their tap area is the surrounding field chrome.
        for element in AccessibilityWalker.collect(in: [window])
            where element.isInteractive && !element.isTextInput {
            let frame = element.frame
            if frame.width <= 0 || frame.height <= 0 {
                warnings.append("Zero-sized accessible '\(element.label)'")
            } else if (frame.width < 24 || frame.height < 24) && window.bounds.intersects(frame) {
                warnings.append("Small touch target '\(element.label)' \(Int(frame.width))x\(Int(frame.height))pt (minimum 44x44 recommended)")
            }
        }
        return warnings
    }

    private func largestScrollView(in root: UIView) -> UIScrollView? {
        var best: UIScrollView?
        var bestArea: CGFloat = 0
        func walk(_ view: UIView) {
            if view.isHidden || view.alpha <= 0.01 { return }
            if let scrollView = view as? UIScrollView, !(view is UITextView) {
                let area = scrollView.bounds.width * scrollView.bounds.height
                if area > bestArea, scrollView.contentSize.height > scrollView.bounds.height {
                    bestArea = area
                    best = scrollView
                }
            }
            view.subviews.forEach(walk)
        }
        walk(root)
        return best
    }

    private static func memoryUsage() -> (residentMb: Double, footprintMb: Double) {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
        let result = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        guard result == KERN_SUCCESS else { return (0, 0) }
        let mb = 1024.0 * 1024.0
        return (Double(info.resident_size) / mb, Double(info.phys_footprint) / mb)
    }

    private func pumpMainRunLoopOnce() {
        _ = RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.001))
    }

    private func percentile(_ sorted: [Double], _ p: Double) -> Double {
        guard !sorted.isEmpty else { return 0 }
        let index = Int(ceil(p * Double(sorted.count))) - 1
        return sorted[max(0, min(sorted.count - 1, index))]
    }
}

private extension UIView {
    func findFirstResponder() -> UIView? {
        if isFirstResponder { return self }
        for subview in subviews {
            if let responder = subview.findFirstResponder() {
                return responder
            }
        }
        return nil
    }
}
