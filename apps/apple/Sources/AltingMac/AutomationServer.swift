import AltingKit
import AppKit
import Darwin
import Foundation
import Network
import SwiftUI

@MainActor
final class AutomationServer {
    private let port: UInt16
    private let appModel: AppModel
    private let uiState: MacUiState
    private var listener: NWListener?
    private let networkQueue = DispatchQueue(label: "com.alting.mac.automation", qos: .userInitiated)

    init(port: UInt16, appModel: AppModel, uiState: MacUiState) {
        self.port = port
        self.appModel = appModel
        self.uiState = uiState
    }

    func start() {
        guard listener == nil else { return }
        guard let nwPort = NWEndpoint.Port(rawValue: port) else {
            fputs("AutomationServer: invalid port \(port)\n", stderr)
            return
        }

        let params = NWParameters.tcp
        params.allowLocalEndpointReuse = true
        params.requiredLocalEndpoint = NWEndpoint.hostPort(
            host: NWEndpoint.Host("127.0.0.1"),
            port: nwPort
        )

        do {
            let newListener = try NWListener(using: params)
            newListener.newConnectionHandler = { [weak self] connection in
                self?.handleNewConnection(connection)
            }
            newListener.stateUpdateHandler = { state in
                if case .failed(let error) = state {
                    fputs("AutomationServer listener failed: \(error)\n", stderr)
                }
            }
            newListener.start(queue: networkQueue)
            self.listener = newListener
        } catch {
            fputs("AutomationServer failed to bind 127.0.0.1:\(port): \(error)\n", stderr)
        }
    }

    func stop() {
        listener?.cancel()
        listener = nil
    }

    // MARK: - Connection & HTTP/1.1 Parsing

    private nonisolated func handleNewConnection(_ connection: NWConnection) {
        connection.start(queue: networkQueue)
        readNextChunk(connection: connection, buffer: Data())
    }

    private nonisolated func readNextChunk(connection: NWConnection, buffer: Data) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [weak self] content, _, isComplete, error in
            guard let self else {
                connection.cancel()
                return
            }
            if error != nil {
                connection.cancel()
                return
            }

            var accumulated = buffer
            if let content {
                accumulated.append(content)
            }

            switch Self.tryParseHttpRequest(from: accumulated) {
            case .needMoreData:
                if isComplete {
                    let response = Self.buildHttpResponse(
                        statusCode: 400,
                        statusText: "Bad Request",
                        contentType: "application/json",
                        body: Self.jsonErrorData("Incomplete HTTP request")
                    )
                    Self.sendAndClose(connection: connection, data: response)
                } else {
                    self.readNextChunk(connection: connection, buffer: accumulated)
                }

            case .invalid(let reason):
                let response = Self.buildHttpResponse(
                    statusCode: 400,
                    statusText: "Bad Request",
                    contentType: "application/json",
                    body: Self.jsonErrorData(reason)
                )
                Self.sendAndClose(connection: connection, data: response)

            case .parsed(let request):
                Task { @MainActor [weak self] in
                    guard let self else {
                        connection.cancel()
                        return
                    }
                    let response = await self.dispatch(request)
                    Self.sendAndClose(connection: connection, data: response)
                }
            }
        }
    }

    private struct HttpRequest: Sendable {
        let method: String
        let path: String
        let queryItems: [URLQueryItem]
        let body: Data

        func queryValue(_ name: String) -> String? {
            queryItems.first(where: { $0.name == name })?.value
        }
    }

    private enum ParseResult {
        case needMoreData
        case invalid(String)
        case parsed(HttpRequest)
    }

    private nonisolated static func tryParseHttpRequest(from buffer: Data) -> ParseResult {
        let separator = Data([0x0D, 0x0A, 0x0D, 0x0A])
        let altSeparator = Data([0x0A, 0x0A])

        let headerRange: Range<Data.Index>
        if let range = buffer.range(of: separator) {
            headerRange = range
        } else if let range = buffer.range(of: altSeparator) {
            headerRange = range
        } else {
            return .needMoreData
        }

        let headerData = buffer[..<headerRange.lowerBound]
        guard let headerString = String(data: headerData, encoding: .utf8) else {
            return .invalid("Invalid UTF-8 in HTTP headers")
        }

        let lines = headerString
            .replacingOccurrences(of: "\r\n", with: "\n")
            .split(separator: "\n", omittingEmptySubsequences: false)
        guard let requestLine = lines.first, !requestLine.isEmpty else {
            return .invalid("Missing request line")
        }

        let requestParts = requestLine.split(separator: " ", omittingEmptySubsequences: true)
        guard requestParts.count >= 2 else {
            return .invalid("Malformed request line")
        }

        let method = String(requestParts[0]).uppercased()
        let rawTarget = String(requestParts[1])

        var contentLength = 0
        for line in lines.dropFirst() {
            guard let colonIndex = line.firstIndex(of: ":") else { continue }
            let key = line[..<colonIndex].trimmingCharacters(in: .whitespaces).lowercased()
            let value = line[line.index(after: colonIndex)...].trimmingCharacters(in: .whitespaces)
            if key == "content-length", let parsedLength = Int(value), parsedLength >= 0 {
                contentLength = parsedLength
            }
        }

        let bodyStart = headerRange.upperBound
        guard buffer.count >= bodyStart + contentLength else {
            return .needMoreData
        }

        let bodyEnd = bodyStart + contentLength
        let body = Data(buffer[bodyStart..<bodyEnd])

        let components = URLComponents(string: "http://127.0.0.1" + rawTarget)
        let path = components?.path ?? rawTarget
        let queryItems = components?.queryItems ?? []

        return .parsed(HttpRequest(method: method, path: path, queryItems: queryItems, body: body))
    }

    private nonisolated static func sendAndClose(connection: NWConnection, data: Data) {
        connection.send(content: data, completion: .contentProcessed { _ in
            connection.cancel()
        })
    }

    private nonisolated static func buildHttpResponse(
        statusCode: Int,
        statusText: String,
        contentType: String,
        body: Data
    ) -> Data {
        var header = "HTTP/1.1 \(statusCode) \(statusText)\r\n"
        header += "Content-Type: \(contentType)\r\n"
        header += "Content-Length: \(body.count)\r\n"
        header += "Connection: close\r\n"
        header += "\r\n"
        var response = Data(header.utf8)
        response.append(body)
        return response
    }

    private nonisolated static func jsonErrorData(_ message: String) -> Data {
        let payload: [String: Any] = ["ok": false, "error": message]
        return (try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]))
            ?? Data("{\"ok\":false,\"error\":\"Internal error\"}".utf8)
    }

    // MARK: - Routing

    private func dispatch(_ request: HttpRequest) async -> Data {
        switch (request.method, request.path) {
        case ("GET", "/ui/health"):
            return handleHealth()
        case ("GET", "/ui/state"):
            return handleState()
        case ("GET", "/ui/screenshot"):
            return await handleScreenshot(request)
        case ("POST", "/ui/action"), ("POST", "/ui/act"):
            return await handleAction(request)
        case ("POST", "/ui/perf"):
            return await handlePerf()
        default:
            return Self.buildHttpResponse(
                statusCode: 404,
                statusText: "Not Found",
                contentType: "application/json",
                body: Self.jsonErrorData("Unknown endpoint \(request.method) \(request.path)")
            )
        }
    }

    // MARK: - Endpoints

    private func handleHealth() -> Data {
        let workspace = appModel.activeWorkspace
        let payload: [String: Any] = [
            "ok": true,
            "pid": Int(ProcessInfo.processInfo.processIdentifier),
            "active_workspace_id": jsonNullable(workspace?.id),
            "selected_channel_id": jsonNullable(workspace?.selectedChannelId),
            "connection_status": connectionStatusString(workspace?.connectionStatus ?? .disconnected),
        ]
        return jsonResponse(statusCode: 200, statusText: "OK", object: payload)
    }

    private func handleState() -> Data {
        let window = findMainWindow()
        let frame = window?.frame ?? .zero
        let workspace = appModel.activeWorkspace

        var layoutWarnings: [String] = []
        if let contentView = window?.contentView {
            collectLayoutWarnings(in: contentView, rootView: contentView, label: "window", into: &layoutWarnings)
        }
        if let sheetContent = window?.attachedSheet?.contentView {
            collectLayoutWarnings(in: sheetContent, rootView: sheetContent, label: "sheet", into: &layoutWarnings)
        }

        let recentMessageIds = Array((workspace?.messages ?? []).suffix(20).map(\.id))
        let composerText = workspace?.activeComposerDraft ?? ""
        let mentionSuggestions: [String]
        if let workspace,
           let activeMention = MentionAutocomplete.detectActiveMention(in: composerText) {
            mentionSuggestions = workspace.mentionCandidates(matching: activeMention.query).map(\.handle)
        } else {
            mentionSuggestions = []
        }

        let payload: [String: Any] = [
            "window_frame": [
                "x": Double(frame.origin.x),
                "y": Double(frame.origin.y),
                "width": Double(frame.size.width),
                "height": Double(frame.size.height),
            ],
            "appearance": appearanceString(for: window),
            "show_sidebar": uiState.showSidebar,
            "is_inline_sidebar_visible": uiState.isInlineSidebarVisible,
            "is_compact_window": uiState.isCompactWindow,
            "sidebar_overlay_open": uiState.sidebarOverlayOpen,
            "inspector_mode": inspectorModeString(uiState.inspectorMode),
            "open_sheets": [
                "onboarding": appModel.showOnboardingSheet,
                "connect_bot": appModel.showConnectBotSheet,
                "quick_switcher": appModel.showQuickSwitcher,
                "shortcuts": uiState.showShortcutsSheet,
                "updater": uiState.showUpdaterSheet,
                "inspected_bot": jsonNullable(uiState.inspectedBot?.agent.principal.handle),
                "attached_sheet": window?.attachedSheet != nil,
            ],
            "active_workspace_id": jsonNullable(workspace?.id),
            "my_avatar_url": jsonNullable(workspace?.currentPrincipal?.avatarUrl),
            "selected_channel_id": jsonNullable(workspace?.selectedChannelId),
            "selected_channel_name": jsonNullable(workspace?.selectedChannel.map { AltingFormatters.channelDisplayName($0) }),
            "connection_status": connectionStatusString(workspace?.connectionStatus ?? .disconnected),
            "channels_count": workspace?.channels.count ?? 0,
            "agents_count": workspace?.agents.count ?? 0,
            "messages_count": workspace?.messages.count ?? 0,
            "recent_message_ids": recentMessageIds,
            "active_thread_root_id": jsonNullable(workspace?.activeThreadRoot?.id),
            "thread_replies_count": workspace?.threadReplies.count ?? 0,
            "pinned_count": workspace?.pinnedMessages.count ?? 0,
            "error_banner": jsonNullable(workspace?.errorBanner),
            "channel_activities": workspace?.channelActivities ?? [:],
            "composer_text": composerText,
            "mention_suggestions": mentionSuggestions,
            "hovered_message_id": jsonNullable(uiState.hoveredMessageId),
            "selected_message_id": jsonNullable(uiState.selectedMessageId),
            "editing_message_id": jsonNullable(uiState.editingMessageId),
            "layout_warnings": layoutWarnings,
        ]
        return jsonResponse(statusCode: 200, statusText: "OK", object: payload)
    }

    private func handleScreenshot(_ request: HttpRequest) async -> Data {
        guard let path = request.queryValue("path")?.trimmingCharacters(in: .whitespacesAndNewlines),
              !path.isEmpty else {
            return jsonError(statusCode: 400, statusText: "Bad Request", message: "Missing 'path' query parameter")
        }

        guard let window = findMainWindow() else {
            return jsonError(statusCode: 500, statusText: "Internal Server Error", message: "Main window unavailable")
        }

        if let appearanceParam = request.queryValue("appearance")?.trimmingCharacters(in: .whitespacesAndNewlines),
           !appearanceParam.isEmpty {
            do {
                try applyAppearance(appearanceParam, to: window)
            } catch {
                return jsonError(statusCode: 400, statusText: "Bad Request", message: error.localizedDescription)
            }
        }

        let widthParam = request.queryValue("width").flatMap(Double.init)
        let heightParam = request.queryValue("height").flatMap(Double.init)
        if widthParam != nil || heightParam != nil {
            let currentSize = window.contentView?.bounds.size ?? window.frame.size
            let targetSize = NSSize(
                width: max(320, widthParam ?? currentSize.width),
                height: max(240, heightParam ?? currentSize.height)
            )
            window.setContentSize(targetSize)
        }

        if AltingMacApp.isBackgroundLaunch && window.sheetParent == nil {
            window.order(.below, relativeTo: 0)
        }

        window.layoutIfNeeded()
        window.displayIfNeeded()
        window.attachedSheet?.layoutIfNeeded()
        window.attachedSheet?.displayIfNeeded()

        try? await Task.sleep(for: .milliseconds(120))

        window.layoutIfNeeded()
        window.displayIfNeeded()
        window.attachedSheet?.layoutIfNeeded()
        window.attachedSheet?.displayIfNeeded()

        guard let contentView = window.contentView else {
            return jsonError(statusCode: 500, statusText: "Internal Server Error", message: "Window contentView unavailable")
        }

        let bounds = contentView.bounds
        guard let baseRep = captureView(contentView, backgroundColor: .windowBackgroundColor) else {
            return jsonError(statusCode: 500, statusText: "Internal Server Error", message: "Failed to allocate display bitmap")
        }

        var finalRep = baseRep
        var hasSheet = false

        if let sheet = window.attachedSheet,
           let sheetContent = sheet.contentView,
           let sheetRep = captureView(sheetContent, backgroundColor: .windowBackgroundColor) {
            if let composited = compositeSheet(sheetRep: sheetRep, sheetSize: sheetContent.bounds.size, onto: baseRep, canvasSize: bounds.size) {
                finalRep = composited
                hasSheet = true
            }
        }

        guard let pngData = finalRep.representation(using: .png, properties: [:]) else {
            return jsonError(statusCode: 500, statusText: "Internal Server Error", message: "Failed to encode PNG")
        }

        let outputURL = URL(fileURLWithPath: path)
        do {
            try FileManager.default.createDirectory(at: outputURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            try pngData.write(to: outputURL, options: [.atomic])
        } catch {
            return jsonError(statusCode: 500, statusText: "Internal Server Error", message: "Failed to write screenshot: \(error.localizedDescription)")
        }

        let payload: [String: Any] = [
            "ok": true,
            "path": outputURL.path,
            "pixel_width": finalRep.pixelsWide,
            "pixel_height": finalRep.pixelsHigh,
            "appearance": appearanceString(for: window),
            "has_sheet": hasSheet,
        ]
        return jsonResponse(statusCode: 200, statusText: "OK", object: payload)
    }

    private func handleAction(_ request: HttpRequest) async -> Data {
        let jsonObject: [String: Any]
        do {
            guard let parsed = try JSONSerialization.jsonObject(with: request.body) as? [String: Any] else {
                return jsonError(statusCode: 400, statusText: "Bad Request", message: "Expected JSON object body")
            }
            jsonObject = parsed
        } catch {
            return jsonError(statusCode: 400, statusText: "Bad Request", message: "Invalid JSON: \(error.localizedDescription)")
        }

        guard let action = jsonObject["action"] as? String else {
            return jsonError(statusCode: 400, statusText: "Bad Request", message: "Missing 'action' field")
        }

        do {
            switch action {
            case "bootstrap":
                let url = try requireString(jsonObject, key: "url")
                let username = try requireString(jsonObject, key: "username")
                let password = try requireString(jsonObject, key: "password")
                let displayName = jsonObject["display_name"] as? String
                try await appModel.bootstrapServer(url: url, username: username, password: password, displayName: displayName)
                return actionOk()

            case "login":
                let url = try requireString(jsonObject, key: "url")
                let username = try requireString(jsonObject, key: "username")
                let password = try requireString(jsonObject, key: "password")
                try await appModel.loginToServer(url: url, username: username, password: password)
                return actionOk()

            case "select_workspace":
                let id = try requireString(jsonObject, key: "id")
                guard appModel.workspaces.contains(where: { $0.id == id }) else {
                    throw AutomationError.notFound("Workspace '\(id)' not found")
                }
                appModel.selectWorkspace(id)
                return actionOk()

            case "select_channel":
                let workspace = try requireWorkspace()
                let channelQuery = try requireString(jsonObject, key: "channel")
                let normalized = channelQuery.hasPrefix("#") ? String(channelQuery.dropFirst()) : channelQuery
                guard let channel = workspace.channels.first(where: { $0.id == channelQuery })
                    ?? workspace.channels.first(where: { $0.name == normalized })
                    ?? workspace.channels.first(where: { AltingFormatters.channelDisplayName($0).caseInsensitiveCompare(normalized) == .orderedSame }) else {
                    throw AutomationError.notFound("Channel '\(channelQuery)' not found")
                }
                await workspace.selectChannel(channel.id)
                return actionOk()

            case "open_dm":
                let workspace = try requireWorkspace()
                let target = try requireString(jsonObject, key: "target_principal")
                let channel = try await workspace.openDm(targetPrincipal: target)
                if workspace.selectedChannelId != channel.id {
                    await workspace.selectChannel(channel.id)
                }
                return actionOk()

            case "open_thread":
                let workspace = try requireWorkspace()
                let messageId = try requireString(jsonObject, key: "message_id")
                guard let message = findMessage(id: messageId, in: workspace) else {
                    throw AutomationError.notFound("Message '\(messageId)' not found")
                }
                await workspace.openThread(message)
                uiState.inspectorMode = .thread
                return actionOk()

            case "open_pins":
                let workspace = try requireWorkspace()
                uiState.inspectorMode = .pins
                await workspace.loadPins()
                return actionOk()

            case "close_inspector":
                withAnimation(AltingMotion.panel) {
                    if uiState.inspectorMode == .thread {
                        appModel.activeWorkspace?.closeThread()
                    }
                    uiState.inspectorMode = .hidden
                }
                return actionOk()

            case "toggle_sidebar":
                uiState.toggleSidebar()
                return actionOk()

            case "set_sidebar":
                guard let visible = jsonObject["visible"] as? Bool else {
                    throw AutomationError.invalidInput("Missing boolean 'visible'")
                }
                uiState.setSidebarVisible(visible)
                return actionOk()

            case "open_sheet":
                let sheet = try requireString(jsonObject, key: "sheet")
                appModel.showOnboardingSheet = false
                appModel.showConnectBotSheet = false
                appModel.showQuickSwitcher = false
                uiState.showShortcutsSheet = false
                uiState.showUpdaterSheet = false
                uiState.inspectedBot = nil

                switch sheet {
                case "onboarding":
                    appModel.showOnboardingSheet = true
                case "connect_bot":
                    appModel.showConnectBotSheet = true
                case "quick_switcher":
                    appModel.showQuickSwitcher = true
                case "shortcuts":
                    uiState.showShortcutsSheet = true
                case "updater":
                    uiState.showUpdaterSheet = true
                case "none":
                    break
                default:
                    throw AutomationError.invalidInput("Unknown sheet '\(sheet)'")
                }
                try? await Task.sleep(for: .milliseconds(60))
                return actionOk()

            case "check_updates":
                let serverUrl = (jsonObject["server_url"] as? String) ?? appModel.activeWorkspace?.server.url
                let userInitiated = (jsonObject["user_initiated"] as? Bool) ?? true
                let openSheet = (jsonObject["open_sheet"] as? Bool) ?? false
                await uiState.appUpdater.checkForUpdates(serverUrl: serverUrl, userInitiated: userInitiated)
                if openSheet {
                    appModel.showOnboardingSheet = false
                    appModel.showConnectBotSheet = false
                    appModel.showQuickSwitcher = false
                    uiState.showShortcutsSheet = false
                    uiState.inspectedBot = nil
                    uiState.showUpdaterSheet = true
                    try? await Task.sleep(for: .milliseconds(60))
                }
                let workspace = appModel.activeWorkspace
                return jsonResponse(
                    statusCode: 200,
                    statusText: "OK",
                    object: [
                        "ok": true,
                        "current_version": uiState.appUpdater.currentVersion,
                        "available_version": jsonNullable(uiState.appUpdater.availableRelease?.version),
                        "status_message": jsonNullable(uiState.appUpdater.statusMessage),
                        "error_message": jsonNullable(uiState.appUpdater.errorMessage),
                        "active_workspace_id": jsonNullable(workspace?.id),
                        "selected_channel_id": jsonNullable(workspace?.selectedChannelId),
                        "inspector_mode": inspectorModeString(uiState.inspectorMode),
                    ]
                )

            case "install_update":
                Task { @MainActor [weak self] in
                    await self?.uiState.appUpdater.installAndRelaunch()
                }
                return actionOk()

            case "set_quick_switcher_query", "quick_search":
                let query = try requireString(jsonObject, key: "query")
                appModel.showOnboardingSheet = false
                appModel.showConnectBotSheet = false
                appModel.showQuickSwitcher = true
                appModel.quickSwitcherQuery = query
                try? await Task.sleep(for: .milliseconds(120))
                return actionOk()

            case "send_message", "send":
                let workspace = try requireWorkspace()
                let body = try requireString(jsonObject, key: "body")
                let threadRootId = jsonObject["thread_root_id"] as? String
                try await workspace.sendMessage(body: body, threadRootId: threadRootId)
                return actionOk()

            case "upload_avatar":
                let workspace = try requireWorkspace()
                let path = try requireString(jsonObject, key: "path")
                let fileURL = URL(fileURLWithPath: path)
                let data = try Data(contentsOf: fileURL)
                let filename = fileURL.lastPathComponent.isEmpty ? "avatar.png" : fileURL.lastPathComponent
                let mimeType = AttachmentCache.inferMimeType(forFilename: filename, data: data)
                let uploaded = try await workspace.uploadAttachment(
                    filename: filename,
                    mimeType: mimeType,
                    data: data,
                    channelId: nil,
                    purpose: "avatar"
                )
                if let agentRef = jsonObject["agent_ref"] as? String, !agentRef.isEmpty {
                    _ = try await workspace.updateAgent(
                        handle: agentRef,
                        description: nil,
                        readScope: nil,
                        invokePolicy: nil,
                        isActive: nil,
                        avatarUrl: uploaded.url,
                        clearAvatar: false
                    )
                } else {
                    _ = try await workspace.updateMyProfile(
                        displayName: nil,
                        bio: nil,
                        avatarUrl: uploaded.url,
                        clearAvatar: false
                    )
                }
                return actionOk()

            case "send_attachment":
                let workspace = try requireWorkspace()
                guard let channelId = workspace.selectedChannelId else {
                    throw AutomationError.invalidInput("No channel selected")
                }
                let path = try requireString(jsonObject, key: "path")
                let body = (jsonObject["body"] as? String) ?? ""
                let threadRootId = jsonObject["thread_root_id"] as? String
                let fileURL = URL(fileURLWithPath: path)
                let data = try Data(contentsOf: fileURL)
                let filename = fileURL.lastPathComponent.isEmpty ? "attachment" : fileURL.lastPathComponent
                let mimeType = AttachmentCache.inferMimeType(forFilename: filename, data: data)
                let uploaded = try await workspace.uploadAttachment(
                    filename: filename,
                    mimeType: mimeType,
                    data: data,
                    channelId: channelId,
                    purpose: "channel"
                )
                let block = FfiMessageBlock.attachmentRef(
                    attachmentId: uploaded.id,
                    filename: uploaded.filename,
                    mimeType: uploaded.mimeType,
                    sizeBytes: uploaded.sizeBytes
                )
                try await workspace.sendMessage(
                    body: body,
                    threadRootId: threadRootId,
                    blocks: [block]
                )
                return actionOk()

            case "set_composer":
                let workspace = try requireWorkspace()
                let text = jsonObject["text"] as? String ?? ""
                let target = jsonObject["target"] as? String
                if target == "thread" {
                    workspace.activeThreadReplyDraft = text
                } else {
                    workspace.activeComposerDraft = text
                }
                return actionOk()

            case "accept_mention":
                let workspace = try requireWorkspace()
                let index = jsonObject["index"] as? Int ?? 0
                let target = jsonObject["target"] as? String
                let draft = (target == "thread") ? workspace.activeThreadReplyDraft : workspace.activeComposerDraft
                guard let mention = MentionAutocomplete.detectActiveMention(in: draft) else {
                    throw AutomationError.invalidInput("No active @mention in composer")
                }
                let candidates = workspace.mentionCandidates(matching: mention.query)
                guard index >= 0 && index < candidates.count else {
                    throw AutomationError.invalidInput("Mention index \(index) out of range (0..<\(candidates.count))")
                }
                let updated = MentionAutocomplete.applyMention(
                    handle: candidates[index].handle,
                    to: draft,
                    mention: mention
                )
                if target == "thread" {
                    workspace.activeThreadReplyDraft = updated
                } else {
                    workspace.activeComposerDraft = updated
                }
                return actionOk()

            case "hover_message":
                uiState.hoveredMessageId = jsonObject["message_id"] as? String
                return actionOk()

            case "navigate_messages":
                let workspace = try requireWorkspace()
                let direction = try requireString(jsonObject, key: "direction").lowercased()
                let paneRaw = (jsonObject["pane"] as? String)?.lowercased()
                let useThread: Bool
                if let paneRaw {
                    switch paneRaw {
                    case "thread":
                        useThread = true
                    case "channel":
                        useThread = false
                    default:
                        throw AutomationError.invalidInput("Invalid pane '\(paneRaw)' (expected channel or thread)")
                    }
                } else {
                    useThread = uiState.inspectorMode == .thread && uiState.activePane == .thread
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
                switch direction {
                case "up":
                    if let id = uiState.selectedMessageId,
                       let idx = list.firstIndex(where: { $0.id == id }) {
                        if idx > 0 {
                            uiState.selectedMessageId = list[idx - 1].id
                        }
                    } else {
                        uiState.selectedMessageId = list.last?.id
                    }
                case "down":
                    if let id = uiState.selectedMessageId,
                       let idx = list.firstIndex(where: { $0.id == id }) {
                        if idx + 1 < list.count {
                            uiState.selectedMessageId = list[idx + 1].id
                        } else {
                            uiState.selectedMessageId = nil
                            if uiState.activePane == .thread {
                                uiState.threadComposerFocusTick &+= 1
                            } else {
                                uiState.channelComposerFocusTick &+= 1
                            }
                        }
                    } else {
                        if uiState.activePane == .thread {
                            uiState.threadComposerFocusTick &+= 1
                        } else {
                            uiState.channelComposerFocusTick &+= 1
                        }
                    }
                default:
                    throw AutomationError.invalidInput("Invalid direction '\(direction)' (expected up or down)")
                }
                return actionOk()

            case "select_message":
                _ = try requireWorkspace()
                uiState.pendingDeleteMessageId = nil
                uiState.selectedMessageId = jsonObject["message_id"] as? String
                return actionOk()

            case "edit_message":
                let workspace = try requireWorkspace()
                let messageId = try requireString(jsonObject, key: "message_id")
                let body = try requireString(jsonObject, key: "body")
                try await workspace.editMessage(messageId: messageId, body: body)
                return actionOk()

            case "delete_message":
                let workspace = try requireWorkspace()
                let messageId = try requireString(jsonObject, key: "message_id")
                guard let message = findMessage(id: messageId, in: workspace) else {
                    throw AutomationError.notFound("Message '\(messageId)' not found")
                }
                try await workspace.deleteMessage(message: message)
                return actionOk()

            case "toggle_reaction", "react":
                let workspace = try requireWorkspace()
                let messageId = try requireString(jsonObject, key: "message_id")
                let emoji = try requireString(jsonObject, key: "emoji")
                guard let message = findMessage(id: messageId, in: workspace) else {
                    throw AutomationError.notFound("Message '\(messageId)' not found")
                }
                await workspace.toggleReaction(message: message, emoji: emoji)
                return actionOk()

            case "toggle_pin", "pin":
                let workspace = try requireWorkspace()
                let messageId = try requireString(jsonObject, key: "message_id")
                guard let message = findMessage(id: messageId, in: workspace) else {
                    throw AutomationError.notFound("Message '\(messageId)' not found")
                }
                await workspace.togglePin(message)
                return actionOk()

            case "resolve_prompt":
                let workspace = try requireWorkspace()
                let promptId = try requireString(jsonObject, key: "prompt_id")
                guard let selectedOptions = (jsonObject["selected_options"] as? [String]) ?? (jsonObject["options"] as? [String]) else {
                    throw AutomationError.invalidInput("Missing 'selected_options' or 'options' array")
                }
                let comment = jsonObject["comment"] as? String
                try await workspace.resolvePrompt(promptId: promptId, selectedOptions: selectedOptions, comment: comment)
                return actionOk()

            case "set_appearance", "appearance":
                let appearance = try requireString(jsonObject, key: "appearance")
                guard let window = findMainWindow() else {
                    throw AutomationError.internalError("Main window unavailable")
                }
                try applyAppearance(appearance, to: window)
                window.displayIfNeeded()
                window.attachedSheet?.displayIfNeeded()
                return actionOk()

            case "resize_window", "resize":
                guard let width = numberValue(jsonObject["width"]),
                      let height = numberValue(jsonObject["height"]) else {
                    throw AutomationError.invalidInput("Missing numeric 'width' and 'height'")
                }
                guard let window = findMainWindow() else {
                    throw AutomationError.internalError("Main window unavailable")
                }
                window.setContentSize(NSSize(width: max(320, width), height: max(240, height)))
                window.layoutIfNeeded()
                window.displayIfNeeded()
                return actionOk()

            case "quit":
                Task { @MainActor [weak self] in
                    try? await Task.sleep(for: .milliseconds(100))
                    guard let self else {
                        exit(0)
                    }
                    self.stop()
                    self.appModel.showOnboardingSheet = false
                    self.appModel.showConnectBotSheet = false
                    self.appModel.showQuickSwitcher = false
                    self.uiState.showShortcutsSheet = false
                    self.uiState.showUpdaterSheet = false
                    self.uiState.inspectedBot = nil
                    for window in NSApplication.shared.windows {
                        if let sheet = window.attachedSheet {
                            window.endSheet(sheet)
                        }
                    }
                    for workspace in self.appModel.workspaces {
                        workspace.disconnect()
                    }
                    NSApp.terminate(nil)
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) {
                        exit(0)
                    }
                }
                return jsonResponse(statusCode: 200, statusText: "OK", object: ["ok": true])

            default:
                throw AutomationError.invalidInput("Unknown action '\(action)'")
            }
        } catch let error as AutomationError {
            return jsonError(statusCode: error.statusCode, statusText: error.statusText, message: error.localizedDescription)
        } catch {
            return jsonError(statusCode: 500, statusText: "Internal Server Error", message: formatAltingErrorMessage(error))
        }
    }

    private func handlePerf() async -> Data {
        let rssMb = currentRssMb()

        var switchSamplesMs: [Double] = []
        if let workspace = appModel.activeWorkspace {
            let originalChannelId = workspace.selectedChannelId
            let activeChannels = workspace.channels.filter { !$0.isArchived }
            if activeChannels.count >= 2 {
                let window = findMainWindow()
                let iterations = min(8, activeChannels.count * 4)
                var currentId = originalChannelId
                var index = 0
                for _ in 0..<iterations {
                    var candidate = activeChannels[index % activeChannels.count]
                    if candidate.id == currentId {
                        index += 1
                        candidate = activeChannels[index % activeChannels.count]
                    }
                    index += 1
                    let start = CFAbsoluteTimeGetCurrent()
                    await workspace.selectChannel(candidate.id)
                    window?.layoutIfNeeded()
                    window?.displayIfNeeded()
                    let elapsedMs = (CFAbsoluteTimeGetCurrent() - start) * 1000.0
                    switchSamplesMs.append(elapsedMs)
                    currentId = candidate.id
                }
                if let originalChannelId, workspace.selectedChannelId != originalChannelId {
                    await workspace.selectChannel(originalChannelId)
                }
            }
        }

        let sortedSwitch = switchSamplesMs.sorted()
        let channelSwitchMetrics: [String: Any] = [
            "samples": switchSamplesMs.count,
            "p50_ms": percentile(sortedSwitch, 0.50),
            "p95_ms": percentile(sortedSwitch, 0.95),
            "max_ms": sortedSwitch.last ?? 0.0,
        ]

        var frameDurationsMs: [Double] = []
        if let window = findMainWindow(),
           let contentView = window.contentView,
           let scrollView = findLargestScrollView(in: contentView) {
            let clipView = scrollView.contentView
            let originalOrigin = clipView.bounds.origin
            let docBounds = scrollView.documentView?.bounds ?? .zero
            let minY = docBounds.minY
            let maxY = max(minY, docBounds.maxY - clipView.bounds.height)
            let steps = 50

            for step in 0..<steps {
                let fraction = Double(step) / Double(steps - 1)
                let targetY = minY + (maxY - minY) * fraction

                let start = CFAbsoluteTimeGetCurrent()
                clipView.scroll(to: NSPoint(x: docBounds.minX, y: targetY))
                scrollView.reflectScrolledClipView(clipView)
                window.layoutIfNeeded()
                window.displayIfNeeded()
                pumpMainRunLoopOnce()
                await Task.yield()
                let elapsedMs = (CFAbsoluteTimeGetCurrent() - start) * 1000.0
                frameDurationsMs.append(elapsedMs)
            }

            clipView.scroll(to: originalOrigin)
            scrollView.reflectScrolledClipView(clipView)
            window.layoutIfNeeded()
            window.displayIfNeeded()
        }

        let sortedFrames = frameDurationsMs.sorted()
        let scrollSweepMetrics: [String: Any] = [
            "steps": frameDurationsMs.count,
            "p50_frame_ms": percentile(sortedFrames, 0.50),
            "p95_frame_ms": percentile(sortedFrames, 0.95),
            "p99_frame_ms": percentile(sortedFrames, 0.99),
            "frames_over_8_3ms": frameDurationsMs.filter { $0 > 8.3 }.count,
            "frames_over_16_7ms": frameDurationsMs.filter { $0 > 16.7 }.count,
        ]

        let payload: [String: Any] = [
            "ok": true,
            "rss_mb": rssMb,
            "channel_switch": channelSwitchMetrics,
            "scroll_sweep": scrollSweepMetrics,
        ]
        return jsonResponse(statusCode: 200, statusText: "OK", object: payload)
    }

    // MARK: - Helpers

    private enum AutomationError: LocalizedError {
        case invalidInput(String)
        case notFound(String)
        case internalError(String)

        var statusCode: Int {
            switch self {
            case .invalidInput:
                return 400
            case .notFound:
                return 404
            case .internalError:
                return 500
            }
        }

        var statusText: String {
            switch self {
            case .invalidInput:
                return "Bad Request"
            case .notFound:
                return "Not Found"
            case .internalError:
                return "Internal Server Error"
            }
        }

        var errorDescription: String? {
            switch self {
            case .invalidInput(let msg), .notFound(let msg), .internalError(let msg):
                return msg
            }
        }
    }

    private func actionOk() -> Data {
        let workspace = appModel.activeWorkspace
        return jsonResponse(
            statusCode: 200,
            statusText: "OK",
            object: [
                "ok": true,
                "active_workspace_id": jsonNullable(workspace?.id),
                "selected_channel_id": jsonNullable(workspace?.selectedChannelId),
                "inspector_mode": inspectorModeString(uiState.inspectorMode),
            ]
        )
    }

    private func jsonNullable(_ value: String?) -> Any {
        if let value {
            return value
        }
        return NSNull()
    }

    private func pumpMainRunLoopOnce() {
        _ = RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.001))
    }

    private func jsonResponse(statusCode: Int, statusText: String, object: [String: Any]) -> Data {
        let body = (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]))
            ?? Self.jsonErrorData("Failed to serialize JSON response")
        return Self.buildHttpResponse(
            statusCode: statusCode,
            statusText: statusText,
            contentType: "application/json",
            body: body
        )
    }

    private func jsonError(statusCode: Int, statusText: String, message: String) -> Data {
        Self.buildHttpResponse(
            statusCode: statusCode,
            statusText: statusText,
            contentType: "application/json",
            body: Self.jsonErrorData(message)
        )
    }

    private func findMainWindow() -> NSWindow? {
        let candidates = NSApplication.shared.windows.filter { window in
            window.sheetParent == nil && !(window is NSPanel)
        }
        return candidates.first(where: { $0.title == "Alting" })
            ?? candidates.first(where: { $0.contentView != nil })
            ?? NSApplication.shared.mainWindow
            ?? NSApplication.shared.windows.first
    }

    private func requireWorkspace() throws -> WorkspaceStore {
        guard let workspace = appModel.activeWorkspace else {
            throw AutomationError.invalidInput("No active workspace")
        }
        return workspace
    }

    private func requireString(_ dict: [String: Any], key: String) throws -> String {
        guard let value = dict[key] as? String else {
            throw AutomationError.invalidInput("Missing string field '\(key)'")
        }
        return value
    }

    private func numberValue(_ value: Any?) -> Double? {
        if let d = value as? Double { return d }
        if let i = value as? Int { return Double(i) }
        if let n = value as? NSNumber { return n.doubleValue }
        return nil
    }

    private func findMessage(id: String, in workspace: WorkspaceStore) -> FfiMessage? {
        if let msg = workspace.messages.first(where: { $0.id == id }) {
            return msg
        }
        if let msg = workspace.pinnedMessages.first(where: { $0.id == id }) {
            return msg
        }
        if let msg = workspace.threadReplies.first(where: { $0.id == id }) {
            return msg
        }
        if let root = workspace.activeThreadRoot, root.id == id {
            return root
        }
        return nil
    }

    private func connectionStatusString(_ status: FfiConnectionStatus) -> String {
        switch status {
        case .connecting:
            return "connecting"
        case .connected:
            return "connected"
        case .reconnecting:
            return "reconnecting"
        case .disconnected:
            return "disconnected"
        }
    }

    private func inspectorModeString(_ mode: InspectorMode) -> String {
        switch mode {
        case .hidden:
            return "hidden"
        case .thread:
            return "thread"
        case .pins:
            return "pins"
        }
    }

    private func appearanceString(for window: NSWindow?) -> String {
        guard let appearance = window?.appearance ?? NSApp.appearance else {
            return "system"
        }
        if appearance.name == .darkAqua || appearance.name == .vibrantDark {
            return "dark"
        }
        if appearance.name == .aqua || appearance.name == .vibrantLight {
            return "light"
        }
        let match = appearance.bestMatch(from: [.darkAqua, .aqua])
        return match == .darkAqua ? "dark" : "light"
    }

    private func applyAppearance(_ raw: String, to window: NSWindow) throws {
        let target: NSAppearance?
        switch raw.lowercased() {
        case "dark":
            target = NSAppearance(named: .darkAqua)
        case "light":
            target = NSAppearance(named: .aqua)
        case "system":
            target = nil
        default:
            throw AutomationError.invalidInput("Invalid appearance '\(raw)' (expected dark, light, or system)")
        }
        NSApp.appearance = target
        window.appearance = target
        window.attachedSheet?.appearance = target
    }

    private func captureView(_ view: NSView, backgroundColor: NSColor) -> NSBitmapImageRep? {
        let bounds = view.bounds
        guard bounds.width > 0, bounds.height > 0,
              let rawRep = view.bitmapImageRepForCachingDisplay(in: bounds) else {
            return nil
        }
        view.cacheDisplay(in: bounds, to: rawRep)

        let scale = max(1.0, view.window?.backingScaleFactor ?? 1.0)
        let pixelWidth = max(rawRep.pixelsWide, Int((bounds.width * scale).rounded()))
        let pixelHeight = max(rawRep.pixelsHigh, Int((bounds.height * scale).rounded()))
        guard pixelWidth > 0, pixelHeight > 0,
              let opaqueRep = NSBitmapImageRep(
                  bitmapDataPlanes: nil,
                  pixelsWide: pixelWidth,
                  pixelsHigh: pixelHeight,
                  bitsPerSample: 8,
                  samplesPerPixel: 4,
                  hasAlpha: true,
                  isPlanar: false,
                  colorSpaceName: .deviceRGB,
                  bytesPerRow: 0,
                  bitsPerPixel: 0
              ) else {
            return rawRep
        }
        opaqueRep.size = bounds.size

        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }

        guard let context = NSGraphicsContext(bitmapImageRep: opaqueRep) else {
            return rawRep
        }
        NSGraphicsContext.current = context

        let appearance = view.window?.effectiveAppearance ?? view.effectiveAppearance
        appearance.performAsCurrentDrawingAppearance {
            backgroundColor.withAlphaComponent(1.0).setFill()
            NSRect(origin: .zero, size: bounds.size).fill()
        }

        rawRep.draw(
            in: NSRect(origin: .zero, size: bounds.size),
            from: .zero,
            operation: .sourceOver,
            fraction: 1.0,
            respectFlipped: true,
            hints: nil
        )

        return opaqueRep
    }

    private func compositeSheet(
        sheetRep: NSBitmapImageRep,
        sheetSize: NSSize,
        onto baseRep: NSBitmapImageRep,
        canvasSize: NSSize
    ) -> NSBitmapImageRep? {
        let pixelWidth = baseRep.pixelsWide
        let pixelHeight = baseRep.pixelsHigh
        guard pixelWidth > 0, pixelHeight > 0 else { return nil }

        guard let composite = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: pixelWidth,
            pixelsHigh: pixelHeight,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else {
            return nil
        }
        composite.size = canvasSize

        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }

        guard let context = NSGraphicsContext(bitmapImageRep: composite) else {
            return nil
        }
        NSGraphicsContext.current = context

        let canvasRect = NSRect(origin: .zero, size: canvasSize)
        baseRep.draw(in: canvasRect)

        NSColor.black.withAlphaComponent(0.28).setFill()
        canvasRect.fill()

        let sheetOrigin = NSPoint(
            x: (canvasSize.width - sheetSize.width) / 2.0,
            y: (canvasSize.height - sheetSize.height) / 2.0
        )
        let sheetRect = NSRect(origin: sheetOrigin, size: sheetSize)

        context.saveGraphicsState()
        let shadow = NSShadow()
        shadow.shadowColor = NSColor.black.withAlphaComponent(0.35)
        shadow.shadowOffset = NSSize(width: 0, height: -8)
        shadow.shadowBlurRadius = 20
        shadow.set()
        sheetRep.draw(in: sheetRect)
        context.restoreGraphicsState()

        return composite
    }

    private func collectLayoutWarnings(
        in view: NSView,
        rootView: NSView,
        label: String,
        insideScrollClip: Bool = false,
        into warnings: inout [String]
    ) {
        if view.isHidden || view.alphaValue <= 0.001 {
            return
        }

        let isControl = (view is NSControl || view is NSButton || view is NSTextField) && !(view is NSScroller)
        if isControl {
            let rectInRoot = view.convert(view.bounds, to: rootView)
            let rootBounds = rootView.bounds
            if view.bounds.width <= 0 || view.bounds.height <= 0 {
                warnings.append("[\(label)] Zero-sized \(type(of: view)) frame=\(NSStringFromRect(rectInRoot))")
            } else if !insideScrollClip {
                let overflowLeft = rectInRoot.minX < rootBounds.minX - 2.0
                let overflowRight = rectInRoot.maxX > rootBounds.maxX + 2.0
                let overflowBottom = rectInRoot.minY < rootBounds.minY - 2.0
                let overflowTop = rectInRoot.maxY > rootBounds.maxY + 2.0
                if overflowLeft || overflowRight || overflowBottom || overflowTop {
                    warnings.append(
                        "[\(label)] Out-of-bounds \(type(of: view)) frame=\(NSStringFromRect(rectInRoot)) bounds=\(NSStringFromRect(rootBounds))"
                    )
                }
            }
        }

        let nextInsideScrollClip = insideScrollClip || (view is NSClipView && view.superview is NSScrollView)
        for subview in view.subviews {
            collectLayoutWarnings(
                in: subview,
                rootView: rootView,
                label: label,
                insideScrollClip: nextInsideScrollClip,
                into: &warnings
            )
        }
    }

    private func findLargestScrollView(in view: NSView) -> NSScrollView? {
        var best: NSScrollView?
        var bestArea: CGFloat = 0

        func walk(_ current: NSView) {
            if current.isHidden || current.alphaValue <= 0.001 {
                return
            }
            if let scrollView = current as? NSScrollView {
                let area = scrollView.bounds.width * scrollView.bounds.height
                if area > bestArea {
                    bestArea = area
                    best = scrollView
                }
            }
            for child in current.subviews {
                walk(child)
            }
        }

        walk(view)
        return best
    }

    private func currentRssMb() -> Double {
        var info = mach_task_basic_info()
        var count = mach_msg_type_number_t(MemoryLayout<mach_task_basic_info>.size / MemoryLayout<integer_t>.size)
        let result: kern_return_t = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &count)
            }
        }
        guard result == KERN_SUCCESS else { return 0.0 }
        return Double(info.resident_size) / (1024.0 * 1024.0)
    }

    private func percentile(_ sorted: [Double], _ p: Double) -> Double {
        guard !sorted.isEmpty else { return 0.0 }
        if sorted.count == 1 { return sorted[0] }
        let idx = Int(ceil(p * Double(sorted.count))) - 1
        let clamped = max(0, min(sorted.count - 1, idx))
        return sorted[clamped]
    }

    private func formatAltingErrorMessage(_ error: Error) -> String {
        if let ffiError = error as? FfiError {
            switch ffiError {
            case .Network(let message):
                return message
            case .Api(let status, let code, let message):
                return message.isEmpty ? "\(code) (HTTP \(status))" : message
            case .InvalidInput(let message):
                return message
            case .Storage(let message):
                return message
            }
        }
        return error.localizedDescription
    }
}
