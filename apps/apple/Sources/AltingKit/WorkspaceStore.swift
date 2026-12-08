import Foundation
import Observation

public enum TimelineRow: Identifiable {
    case dateSeparator(id: String, label: String)
    case message(message: FfiMessage, isGrouped: Bool)

    public var id: String {
        switch self {
        case let .dateSeparator(id, _):
            return id
        case let .message(message, _):
            return message.id
        }
    }
}

public enum WorkspaceError: LocalizedError, Sendable {
    case engineUnavailable
    case notConnected
    case noChannelSelected

    public var errorDescription: String? {
        switch self {
        case .engineUnavailable:
            return "Unable to initialize local client engine."
        case .notConnected:
            return "Not connected to workspace."
        case .noChannelSelected:
            return "No channel selected."
        }
    }
}

@MainActor
@Observable
public final class WorkspaceStore: Identifiable {
    private static let groupingIntervalMs: Int64 = 240_000
    private static let dayIdFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.calendar = Calendar.current
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd"
        return formatter
    }()
    private static let monthDayFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateFormat = "MMM d"
        return formatter
    }()

    public let id: String
    public let server: SavedServer
    public let attachmentCache: AttachmentCache

    public var connectionStatus: FfiConnectionStatus = .disconnected
    public var channels: [FfiChannel] = []
    public var agents: [FfiAgentConfig] = []
    public var principals: [FfiPrincipal] = []
    public var principalsById: [String: FfiPrincipal] = [:]
    public var currentPrincipal: FfiPrincipal? {
        principalsById[server.principalId]
    }
    public var selectedChannelId: String?
    public var selectedChannel: FfiChannel? {
        guard let selectedChannelId else { return nil }
        return channels.first { $0.id == selectedChannelId }
    }
    public var messages: [FfiMessage] = []
    public var timelineRows: [TimelineRow] = []
    public var activeThreadRoot: FfiMessage?
    public var threadReplies: [FfiMessage] = []
    public var pinnedMessages: [FfiMessage] = []
    public var pinnedMessageIds: Set<String> = []
    public var unreadCounts: [String: Int] = [:]
    public var channelActivities: [String: String] = [:]
    public var composerDrafts: [String: String] = [:]
    public var threadReplyDrafts: [String: String] = [:]
    public var errorBanner: String?

    public var activeComposerDraft: String {
        get { composerDrafts[selectedChannelId ?? "_default"] ?? "" }
        set {
            let key = selectedChannelId ?? "_default"
            if newValue.isEmpty {
                composerDrafts.removeValue(forKey: key)
            } else {
                composerDrafts[key] = newValue
            }
        }
    }

    public var activeThreadReplyDraft: String {
        get { threadReplyDrafts[activeThreadRoot?.id ?? "_default"] ?? "" }
        set {
            let key = activeThreadRoot?.id ?? "_default"
            if newValue.isEmpty {
                threadReplyDrafts.removeValue(forKey: key)
            } else {
                threadReplyDrafts[key] = newValue
            }
        }
    }

    private let engine: FfiClientEngine
    private var session: FfiWorkspaceSession?
    private var listener: ListenerAdapter?
    private var connectTask: Task<Void, Never>?
    private var knownHandles: [String: String] = [:]
    @ObservationIgnored
    private var seenMessageIds: Set<String> = []
    @ObservationIgnored
    private var seenReplyIds: Set<String> = []
    @ObservationIgnored
    private var requestedAvatarIds: Set<String> = []

    public init(
        server: SavedServer,
        engine: FfiClientEngine,
        attachmentCacheDirectory: URL? = nil
    ) {
        self.id = server.id
        self.server = server
        self.engine = engine
        self.attachmentCache = AttachmentCache(diskCacheDirectory: attachmentCacheDirectory)
        self.knownHandles[server.principalId] = server.username
    }

    public func connect() async {
        if session != nil {
            return
        }

        let adapter = ListenerAdapter(store: self)
        self.listener = adapter
        self.connectionStatus = .connecting
        self.errorBanner = nil

        do {
            let newSession = try await engine.connectSession(
                serverUrl: server.url,
                token: server.token,
                listener: adapter
            )
            self.session = newSession
            self.connectionStatus = .connected
            await refreshAll()
        } catch is CancellationError {
            self.connectionStatus = .disconnected
        } catch {
            self.connectionStatus = .disconnected
            self.errorBanner = formatAltingError(error)
        }
    }

    public func startConnectInBackground() {
        connectTask?.cancel()
        connectTask = Task { [weak self] in
            await self?.connect()
        }
    }

    public func refreshAll() async {
        if session == nil {
            await connect()
            return
        }
        guard let session else { return }

        do {
            async let channelsTask = session.listChannels()
            async let agentsTask = session.listAgents()
            async let principalsTask = session.listPrincipals()
            let (fetchedChannels, fetchedAgents, fetchedPrincipals) = try await (
                channelsTask,
                agentsTask,
                principalsTask
            )

            self.channels = fetchedChannels
            self.agents = fetchedAgents
            self.principals = fetchedPrincipals
            self.principalsById = Dictionary(uniqueKeysWithValues: fetchedPrincipals.map { ($0.id, $0) })
            installUnreadSnapshot(from: fetchedChannels)
            for principal in fetchedPrincipals {
                knownHandles[principal.id] = principal.handle
                prefetchAvatarIfNeeded(urlOrId: principal.avatarUrl)
            }
            for agent in fetchedAgents {
                knownHandles[agent.principal.id] = agent.principal.handle
                prefetchAvatarIfNeeded(urlOrId: agent.principal.avatarUrl)
            }

            if selectedChannelId == nil || !fetchedChannels.contains(where: { $0.id == selectedChannelId }) {
                if let general = fetchedChannels.first(where: { $0.name == "general" }) {
                    selectedChannelId = general.id
                } else {
                    selectedChannelId = fetchedChannels.first?.id
                }
            }

            if let channelId = selectedChannelId {
                unreadCounts[channelId] = nil
                await markChannelRead(channelId)
                await loadChannelContent(channelId)
            } else {
                messages = []
                rebuildTimelineRows()
                pinnedMessages = []
                pinnedMessageIds = []
            }

            if let root = activeThreadRoot {
                await openThread(root)
            }
            errorBanner = nil
        } catch {
            errorBanner = formatAltingError(error)
        }
    }

    public func selectChannel(_ channelId: String) async {
        selectedChannelId = channelId
        unreadCounts[channelId] = nil
        channelActivities.removeAll()
        if activeThreadRoot?.channelId != channelId {
            closeThread()
        }
        await markChannelRead(channelId)
        await loadChannelContent(channelId)
    }

    public func openThread(_ rootMessage: FfiMessage) async {
        activeThreadRoot = rootMessage
        threadReplies = []
        guard let session else { return }

        do {
            let view = try await session.getThread(rootId: rootMessage.id, limit: 200)
            guard activeThreadRoot?.id == rootMessage.id else { return }

            MarkdownBlockParser.shared.prewarm([view.rootMessage] + view.replies)
            activeThreadRoot = view.rootMessage
            threadReplies = view.replies
            recordAuthor(view.rootMessage.author)
            for reply in view.replies {
                recordAuthor(reply.author)
                seenReplyIds.insert(reply.id)
            }
            upsertMessage(view.rootMessage, into: &messages)
            rebuildTimelineRows()
        } catch {
            errorBanner = formatAltingError(error)
        }
    }

    public func closeThread() {
        activeThreadRoot = nil
        threadReplies = []
    }

    public func loadPins() async {
        guard let session, let channelId = selectedChannelId else {
            pinnedMessages = []
            pinnedMessageIds = []
            return
        }
        do {
            let pins = try await session.listPins(channelRef: channelId)
            guard selectedChannelId == channelId else { return }
            for msg in pins {
                recordAuthor(msg.author)
            }
            pinnedMessages = pins
            pinnedMessageIds = Set(pins.map(\.id))
        } catch {
            errorBanner = formatAltingError(error)
        }
    }

    public func sendMessage(
        body: String,
        threadRootId: String? = nil,
        blocks: [FfiMessageBlock] = []
    ) async throws {
        let session = try requireSession()
        guard let channelId = selectedChannelId else {
            throw WorkspaceError.noChannelSelected
        }

        let trimmed = body.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty || !blocks.isEmpty else {
            return
        }

        let clientNonce = UUID().uuidString
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        let optimisticId = "optimistic-\(clientNonce)"
        let currentAuthor = principalsById[server.principalId] ?? FfiPrincipal(
            id: server.principalId,
            kind: .human,
            handle: server.username,
            displayName: server.displayName,
            avatarUrl: nil,
            bio: "",
            ownerHumanId: nil,
            createdAt: nowMs
        )
        let optimisticMessage = FfiMessage(
            id: optimisticId,
            channelId: channelId,
            threadRootId: threadRootId,
            author: currentAuthor,
            clientNonce: clientNonce,
            body: trimmed,
            blocks: blocks,
            reactions: [],
            replyCount: 0,
            lastReplyAt: nil,
            editedAt: nil,
            createdAt: nowMs
        )

        MarkdownBlockParser.shared.prewarm([optimisticMessage])
        if let threadRootId {
            if activeThreadRoot?.id == threadRootId {
                upsertMessage(optimisticMessage, into: &threadReplies)
            }
        } else {
            upsertMessage(optimisticMessage, into: &messages)
            rebuildTimelineRows()
        }

        do {
            let sent = try await session.sendMessageWithBlocks(
                channelRef: channelId,
                body: trimmed,
                threadRootId: threadRootId,
                blocks: blocks,
                clientNonce: clientNonce
            )
            handleMessageUpserted(sent)
        } catch {
            if let threadRootId {
                if activeThreadRoot?.id == threadRootId {
                    threadReplies.removeAll { $0.id == optimisticId || $0.clientNonce == clientNonce }
                }
            } else {
                messages.removeAll { $0.id == optimisticId || $0.clientNonce == clientNonce }
                rebuildTimelineRows()
            }
            throw error
        }
    }

    public func editMessage(messageId: String, body: String) async throws {
        let session = try requireSession()
        let trimmed = body.trimmingCharacters(in: .whitespacesAndNewlines)
        let existing = messages.first(where: { $0.id == messageId })
            ?? threadReplies.first(where: { $0.id == messageId })
            ?? pinnedMessages.first(where: { $0.id == messageId })
            ?? (activeThreadRoot?.id == messageId ? activeThreadRoot : nil)
        let hasBlocks = existing.map { !$0.blocks.isEmpty } ?? false
        if trimmed.isEmpty && !hasBlocks {
            throw FfiError.InvalidInput(message: "Message body cannot be empty.")
        }
        let updated = try await session.updateMessage(messageId: messageId, body: trimmed, blocks: nil)
        handleMessageUpserted(updated)
    }

    public func deleteMessage(message: FfiMessage) async throws {
        let session = try requireSession()
        try await session.deleteMessage(messageId: message.id)
        handleMessageDeleted(channelId: message.channelId, messageId: message.id)
    }

    public func uploadAttachment(
        filename: String,
        mimeType: String,
        data: Data,
        channelId: String?,
        purpose: String = "channel"
    ) async throws -> FfiAttachment {
        let session = try requireSession()
        let attachment = try await session.uploadAttachment(
            filename: filename,
            mimeType: mimeType,
            data: data,
            channelId: channelId,
            purpose: purpose
        )
        attachmentCache.store(data: data, for: attachment.id)
        return attachment
    }

    public func downloadAttachmentData(attachmentId: String) async throws -> Data {
        let session = try requireSession()
        return try await attachmentCache.loadData(attachmentId: attachmentId) {
            try await session.downloadAttachment(attachmentId: attachmentId)
        }
    }

    public func avatarImage(for principal: FfiPrincipal) -> AltingPlatformImage? {
        let resolvedUrl = principal.avatarUrl ?? principalsById[principal.id]?.avatarUrl
        guard let resolvedUrl,
              let attachmentId = AttachmentCache.attachmentId(from: resolvedUrl) else {
            return nil
        }
        if let cached = attachmentCache.cachedImage(for: attachmentId) {
            return cached
        }
        prefetchAvatarIfNeeded(urlOrId: resolvedUrl)
        return nil
    }

    public func prefetchAvatarIfNeeded(urlOrId: String?) {
        guard let urlOrId,
              let attachmentId = AttachmentCache.attachmentId(from: urlOrId),
              attachmentCache.cachedImage(for: attachmentId) == nil,
              !attachmentCache.isLoading(attachmentId),
              !requestedAvatarIds.contains(attachmentId),
              session != nil else {
            return
        }
        requestedAvatarIds.insert(attachmentId)
        Task { [weak self] in
            guard let self else { return }
            do {
                _ = try await self.downloadAttachmentData(attachmentId: attachmentId)
            } catch {
                self.requestedAvatarIds.remove(attachmentId)
            }
        }
    }

    public func updateMyProfile(
        displayName: String?,
        bio: String?,
        avatarUrl: String?,
        clearAvatar: Bool = false
    ) async throws -> FfiPrincipal {
        let session = try requireSession()
        let updated = try await session.updateMyProfile(
            displayName: displayName,
            bio: bio,
            avatarUrl: avatarUrl,
            clearAvatar: clearAvatar
        )
        propagatePrincipalUpdate(updated)
        prefetchAvatarIfNeeded(urlOrId: updated.avatarUrl)
        return updated
    }

    public func togglePin(_ message: FfiMessage) async {
        guard let session else {
            errorBanner = WorkspaceError.notConnected.localizedDescription
            return
        }
        let isPinned = pinnedMessageIds.contains(message.id) || pinnedMessages.contains { $0.id == message.id }
        do {
            if isPinned {
                try await session.unpinMessage(messageId: message.id)
                pinnedMessageIds.remove(message.id)
                pinnedMessages.removeAll { $0.id == message.id }
            } else {
                try await session.pinMessage(messageId: message.id)
                pinnedMessageIds.insert(message.id)
                if !pinnedMessages.contains(where: { $0.id == message.id }) {
                    pinnedMessages.append(message)
                }
            }
            await loadPins()
        } catch {
            errorBanner = formatAltingError(error)
        }
    }

    public func addReaction(messageId: String, emoji: String) async {
        guard let session else {
            errorBanner = WorkspaceError.notConnected.localizedDescription
            return
        }
        do {
            try await session.addReaction(messageId: messageId, emoji: emoji)
        } catch {
            errorBanner = formatAltingError(error)
        }
    }

    public func toggleReaction(message: FfiMessage, emoji: String) async {
        guard let session else {
            errorBanner = WorkspaceError.notConnected.localizedDescription
            return
        }
        let hasReacted = message.reactions
            .first(where: { $0.emoji == emoji })?
            .principalIds
            .contains(server.principalId) == true

        applyOptimisticReaction(messageId: message.id, emoji: emoji, add: !hasReacted)

        do {
            if hasReacted {
                try await session.removeReaction(messageId: message.id, emoji: emoji)
            } else {
                try await session.addReaction(messageId: message.id, emoji: emoji)
            }
        } catch {
            applyOptimisticReaction(messageId: message.id, emoji: emoji, add: hasReacted)
            errorBanner = formatAltingError(error)
        }
    }

    public func openDm(targetPrincipal: String) async throws -> FfiChannel {
        let session = try requireSession()
        let channel = try await session.openDm(targetPrincipal: targetPrincipal)
        upsertChannel(channel)
        await selectChannel(channel.id)
        return channel
    }

    public func handleForPrincipal(_ id: String) -> String? {
        principalsById[id]?.handle ?? knownHandles[id]
    }

    public func mentionCandidates(matching query: String, limit: Int = 8) -> [FfiPrincipal] {
        guard limit > 0 else { return [] }

        var seenIds: Set<String> = []
        var unique: [FfiPrincipal] = []
        for principal in principals + agents.map(\.principal) + Array(principalsById.values) where principal.kind != .system {
            if seenIds.insert(principal.id).inserted {
                unique.append(principal)
            }
        }

        let normalized = query.lowercased()
        if normalized.isEmpty {
            let sorted = unique.sorted { lhs, rhs in
                let cmp = lhs.handle.localizedCaseInsensitiveCompare(rhs.handle)
                if cmp != .orderedSame {
                    return cmp == .orderedAscending
                }
                return lhs.id < rhs.id
            }
            return Array(sorted.prefix(limit))
        }

        let ranked: [(principal: FfiPrincipal, rank: Int)] = unique.compactMap { principal in
            let handleLower = principal.handle.lowercased()
            let nameLower = principal.displayName.lowercased()
            if handleLower.hasPrefix(normalized) {
                return (principal, 0)
            } else if nameLower.hasPrefix(normalized) {
                return (principal, 1)
            } else if handleLower.contains(normalized) || nameLower.contains(normalized) {
                return (principal, 2)
            } else {
                return nil
            }
        }

        let sorted = ranked.sorted { lhs, rhs in
            if lhs.rank != rhs.rank {
                return lhs.rank < rhs.rank
            }
            let cmp = lhs.principal.handle.localizedCaseInsensitiveCompare(rhs.principal.handle)
            if cmp != .orderedSame {
                return cmp == .orderedAscending
            }
            return lhs.principal.id < rhs.principal.id
        }

        return Array(sorted.prefix(limit).map(\.principal))
    }

    public func resolvePrompt(promptId: String, selectedOptions: [String], comment: String?) async throws {
        let session = try requireSession()
        let normalizedComment = comment?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolution = try await session.resolvePrompt(
            promptId: promptId,
            selectedOptions: selectedOptions,
            comment: (normalizedComment?.isEmpty == false) ? normalizedComment : nil
        )
        applyPromptResolution(promptId: promptId, resolution: resolution)
    }

    public func createChannel(
        name: String,
        isPrivate: Bool,
        topic: String,
        description: String
    ) async throws -> FfiChannel {
        let session = try requireSession()
        let trimmedTopic = topic.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedDescription = description.trimmingCharacters(in: .whitespacesAndNewlines)
        let created = try await session.createChannel(
            name: name.trimmingCharacters(in: .whitespacesAndNewlines),
            kind: isPrivate ? .private : .public,
            topic: trimmedTopic.isEmpty ? nil : trimmedTopic,
            description: trimmedDescription.isEmpty ? nil : trimmedDescription
        )
        upsertChannel(created)
        await selectChannel(created.id)
        return created
    }

    public func createInvite(maxUses: Int64?, expiresInHours: Int64?) async throws -> String {
        let session = try requireSession()
        return try await session.createInvite(maxUses: maxUses, expiresInHours: expiresInHours)
    }

    public func inviteMemberToChannel(channelId: String, principalId: String) async throws {
        let session = try requireSession()
        try await session.inviteMember(channelRef: channelId, principalId: principalId)
    }

    public func createAgent(
        handle: String,
        displayName: String?,
        description: String?,
        readScope: FfiAgentReadScope,
        invokePolicy: FfiAgentInvokePolicy
    ) async throws -> FfiCreatedAgent {
        let session = try requireSession()
        let created = try await session.createAgent(
            handle: handle,
            displayName: displayName,
            description: description,
            readScope: readScope,
            invokePolicy: invokePolicy,
            trustedCallers: nil,
            scopes: nil
        )
        upsertAgent(created.agent)
        return created
    }

    public func updateAgent(
        handle: String,
        description: String?,
        readScope: FfiAgentReadScope?,
        invokePolicy: FfiAgentInvokePolicy?,
        isActive: Bool?,
        avatarUrl: String? = nil,
        clearAvatar: Bool = false
    ) async throws -> FfiAgentConfig {
        let session = try requireSession()
        let req = FfiUpdateAgentRequest(
            description: description,
            readScope: readScope,
            invokePolicy: invokePolicy,
            trustedCallers: nil,
            maxAutoTurns: nil,
            isActive: isActive,
            avatarUrl: avatarUrl,
            clearAvatar: clearAvatar
        )
        let updated = try await session.updateAgentConfig(agentRef: handle, req: req)
        upsertAgent(updated)
        propagatePrincipalUpdate(updated.principal)
        prefetchAvatarIfNeeded(urlOrId: updated.principal.avatarUrl)
        return updated
    }

    public func searchMessages(query: String) async throws -> [FfiSearchHit] {
        let session = try requireSession()
        return try await session.searchMessages(query: query, channelId: nil, limit: 50)
    }

    public func disconnect() {
        connectTask?.cancel()
        connectTask = nil
        session?.disconnect()
        session = nil
        connectionStatus = .disconnected
    }

    private func requireSession() throws -> FfiWorkspaceSession {
        guard let session else {
            throw WorkspaceError.notConnected
        }
        return session
    }

    private func loadChannelContent(_ channelId: String) async {
        guard let session else { return }
        do {
            async let messagesTask = session.listMessages(
                channelRef: channelId,
                limit: 100,
                before: nil,
                threadRootId: nil
            )
            async let pinsTask = try? session.listPins(channelRef: channelId)
            let fetchedMessages = try await messagesTask
            let fetchedPins = await pinsTask
            guard selectedChannelId == channelId else { return }

            for msg in fetchedMessages {
                recordAuthor(msg.author)
                seenMessageIds.insert(msg.id)
            }
            MarkdownBlockParser.shared.prewarm(fetchedMessages)
            messages = fetchedMessages
            rebuildTimelineRows()

            if let fetchedPins {
                for msg in fetchedPins {
                    recordAuthor(msg.author)
                }
                pinnedMessages = fetchedPins
                pinnedMessageIds = Set(fetchedPins.map(\.id))
            }
        } catch {
            errorBanner = formatAltingError(error)
        }
    }

    private func rebuildTimelineRows() {
        let calendar = Calendar.current
        var rows: [TimelineRow] = []
        rows.reserveCapacity(messages.count + 4)

        var lastDayStart: Date?
        var previousMessage: FfiMessage?

        for message in messages {
            let date = Date(timeIntervalSince1970: Double(message.createdAt) / 1000.0)
            let dayStart = calendar.startOfDay(for: date)

            if lastDayStart != dayStart {
                let label: String
                if calendar.isDateInToday(date) {
                    label = "Today"
                } else if calendar.isDateInYesterday(date) {
                    label = "Yesterday"
                } else {
                    label = Self.monthDayFormatter.string(from: date)
                }
                let dayKey = Self.dayIdFormatter.string(from: dayStart)
                rows.append(.dateSeparator(id: "date-\(dayKey)", label: label))
                lastDayStart = dayStart
                previousMessage = nil
            }

            let isGrouped: Bool
            if let prev = previousMessage,
               prev.author.id == message.author.id,
               message.createdAt >= prev.createdAt,
               (message.createdAt - prev.createdAt) <= Self.groupingIntervalMs,
               prev.blocks.isEmpty && prev.reactions.isEmpty {
                isGrouped = true
            } else {
                isGrouped = false
            }

            rows.append(.message(message: message, isGrouped: isGrouped))
            previousMessage = message
        }

        timelineRows = rows
    }

    private func recordAuthor(_ principal: FfiPrincipal) {
        knownHandles[principal.id] = principal.handle
        principalsById[principal.id] = principal
        prefetchAvatarIfNeeded(urlOrId: principal.avatarUrl)
    }

    private func propagatePrincipalUpdate(_ principal: FfiPrincipal) {
        knownHandles[principal.id] = principal.handle
        principalsById[principal.id] = principal
        if let index = principals.firstIndex(where: { $0.id == principal.id }) {
            principals[index] = principal
        } else {
            principals.append(principal)
        }

        var messagesChanged = false
        for index in messages.indices where messages[index].author.id == principal.id {
            messages[index].author = principal
            messagesChanged = true
        }
        for index in threadReplies.indices where threadReplies[index].author.id == principal.id {
            threadReplies[index].author = principal
        }
        for index in pinnedMessages.indices where pinnedMessages[index].author.id == principal.id {
            pinnedMessages[index].author = principal
        }
        if var root = activeThreadRoot, root.author.id == principal.id {
            root.author = principal
            activeThreadRoot = root
        }
        if messagesChanged {
            rebuildTimelineRows()
        }
    }

    private func resolvedHandle(for principalId: String) -> String {
        if let agent = agents.first(where: { $0.principal.id == principalId }) {
            return "@\(agent.principal.handle)"
        }
        if let handle = handleForPrincipal(principalId) {
            return "@\(handle)"
        }
        if principalId == server.principalId {
            return "@\(server.username)"
        }
        return principalId
    }

    private func upsertChannel(_ channel: FfiChannel) {
        if let index = channels.firstIndex(where: { $0.id == channel.id }) {
            channels[index] = channel
        } else {
            channels.append(channel)
        }
        if channel.id != selectedChannelId {
            if channel.unreadCount > 0 {
                unreadCounts[channel.id] = Int(channel.unreadCount)
            } else {
                unreadCounts[channel.id] = nil
            }
        }
    }

    private func installUnreadSnapshot(from channels: [FfiChannel]) {
        unreadCounts = [:]
        for channel in channels where channel.unreadCount > 0 {
            unreadCounts[channel.id] = Int(channel.unreadCount)
        }
    }

    private func markChannelRead(_ channelId: String) async {
        guard let session else { return }
        do {
            _ = try await session.markChannelRead(channelRef: channelId)
        } catch {
            errorBanner = formatAltingError(error)
        }
    }

    private func upsertAgent(_ agent: FfiAgentConfig) {
        knownHandles[agent.principal.id] = agent.principal.handle
        principalsById[agent.principal.id] = agent.principal
        prefetchAvatarIfNeeded(urlOrId: agent.principal.avatarUrl)
        if let index = agents.firstIndex(where: { $0.principal.id == agent.principal.id }) {
            agents[index] = agent
        } else {
            agents.append(agent)
        }
    }

    private func upsertMessage(_ message: FfiMessage, into list: inout [FfiMessage]) {
        if let index = list.firstIndex(where: { existing in
            existing.id == message.id ||
            (message.clientNonce != nil && existing.clientNonce == message.clientNonce)
        }) {
            list[index] = message
        } else {
            list.append(message)
        }
        list.sort { lhs, rhs in
            if lhs.createdAt != rhs.createdAt {
                return lhs.createdAt < rhs.createdAt
            }
            return lhs.id < rhs.id
        }
    }

    private func applyOptimisticReaction(messageId: String, emoji: String, add: Bool) {
        let principalId = server.principalId
        var messagesChanged = false

        if let index = messages.firstIndex(where: { $0.id == messageId }) {
            messages[index].reactions = Self.updatingReactions(
                in: messages[index].reactions,
                emoji: emoji,
                principalId: principalId,
                add: add
            )
            messagesChanged = true
        }
        if let index = threadReplies.firstIndex(where: { $0.id == messageId }) {
            threadReplies[index].reactions = Self.updatingReactions(
                in: threadReplies[index].reactions,
                emoji: emoji,
                principalId: principalId,
                add: add
            )
        }
        if let index = pinnedMessages.firstIndex(where: { $0.id == messageId }) {
            pinnedMessages[index].reactions = Self.updatingReactions(
                in: pinnedMessages[index].reactions,
                emoji: emoji,
                principalId: principalId,
                add: add
            )
        }
        if var root = activeThreadRoot, root.id == messageId {
            root.reactions = Self.updatingReactions(
                in: root.reactions,
                emoji: emoji,
                principalId: principalId,
                add: add
            )
            activeThreadRoot = root
        }
        if messagesChanged {
            rebuildTimelineRows()
        }
    }

    private static func updatingReactions(
        in reactions: [FfiReactionGroup],
        emoji: String,
        principalId: String,
        add: Bool
    ) -> [FfiReactionGroup] {
        var updated = reactions
        if add {
            if let index = updated.firstIndex(where: { $0.emoji == emoji }) {
                if !updated[index].principalIds.contains(principalId) {
                    updated[index].principalIds.append(principalId)
                    updated[index].count = UInt32(updated[index].principalIds.count)
                }
            } else {
                updated.append(FfiReactionGroup(emoji: emoji, count: 1, principalIds: [principalId]))
            }
        } else if let index = updated.firstIndex(where: { $0.emoji == emoji }) {
            updated[index].principalIds.removeAll { $0 == principalId }
            if updated[index].principalIds.isEmpty {
                updated.remove(at: index)
            } else {
                updated[index].count = UInt32(updated[index].principalIds.count)
            }
        }
        return updated
    }

    private func applyPromptResolution(promptId: String, resolution: FfiPromptResolution) {
        let messagesUpdated = Self.updatePromptResolution(in: &messages, promptId: promptId, resolution: resolution)
        Self.updatePromptResolution(in: &threadReplies, promptId: promptId, resolution: resolution)
        Self.updatePromptResolution(in: &pinnedMessages, promptId: promptId, resolution: resolution)
        if var root = activeThreadRoot {
            var updated = false
            root.blocks = Self.replacingPromptResolution(
                in: root.blocks,
                promptId: promptId,
                resolution: resolution,
                didUpdate: &updated
            )
            if updated {
                activeThreadRoot = root
            }
        }
        if messagesUpdated {
            rebuildTimelineRows()
        }
    }

    @discardableResult
    private static func updatePromptResolution(
        in list: inout [FfiMessage],
        promptId: String,
        resolution: FfiPromptResolution
    ) -> Bool {
        var anyUpdated = false
        for index in list.indices {
            var updated = false
            let newBlocks = replacingPromptResolution(
                in: list[index].blocks,
                promptId: promptId,
                resolution: resolution,
                didUpdate: &updated
            )
            if updated {
                list[index].blocks = newBlocks
                anyUpdated = true
            }
        }
        return anyUpdated
    }

    private static func replacingPromptResolution(
        in blocks: [FfiMessageBlock],
        promptId: String,
        resolution: FfiPromptResolution,
        didUpdate: inout Bool
    ) -> [FfiMessageBlock] {
        blocks.map { block in
            guard case let .interactivePrompt(
                id,
                question,
                style,
                options,
                allowComment,
                targetPrincipalId,
                _
            ) = block, id == promptId else {
                return block
            }
            didUpdate = true
            return .interactivePrompt(
                promptId: id,
                question: question,
                style: style,
                options: options,
                allowComment: allowComment,
                targetPrincipalId: targetPrincipalId,
                resolution: resolution
            )
        }
    }

    fileprivate func handleConnectionStatus(_ status: FfiConnectionStatus) {
        connectionStatus = status
        if status == .connected {
            errorBanner = nil
        }
    }

    fileprivate func handleMessageUpserted(_ message: FfiMessage) {
        recordAuthor(message.author)
        MarkdownBlockParser.shared.prewarm([message])

        if let rootId = message.threadRootId {
            let isNewReply = seenReplyIds.insert(message.id).inserted
            if isNewReply {
                if let parentIndex = messages.firstIndex(where: { $0.id == rootId }) {
                    messages[parentIndex].replyCount += 1
                    messages[parentIndex].lastReplyAt = max(
                        messages[parentIndex].lastReplyAt ?? 0,
                        message.createdAt
                    )
                    rebuildTimelineRows()
                }
                if var activeRoot = activeThreadRoot, activeRoot.id == rootId {
                    activeRoot.replyCount += 1
                    activeRoot.lastReplyAt = max(activeRoot.lastReplyAt ?? 0, message.createdAt)
                    activeThreadRoot = activeRoot
                }
            }
            if activeThreadRoot?.id == rootId {
                upsertMessage(message, into: &threadReplies)
            }
            return
        }

        let isNewMessage = seenMessageIds.insert(message.id).inserted
        if isNewMessage && message.channelId != selectedChannelId && message.author.id != server.principalId {
            unreadCounts[message.channelId, default: 0] += 1
        }

        if message.channelId == selectedChannelId {
            upsertMessage(message, into: &messages)
            rebuildTimelineRows()
        }
        if activeThreadRoot?.id == message.id {
            activeThreadRoot = message
        }
        if let pinIndex = pinnedMessages.firstIndex(where: { $0.id == message.id }) {
            pinnedMessages[pinIndex] = message
        }
    }

    fileprivate func handleMessageDeleted(channelId: String, messageId: String) {
        seenMessageIds.remove(messageId)
        seenReplyIds.remove(messageId)
        if channelId == selectedChannelId {
            messages.removeAll { $0.id == messageId }
            rebuildTimelineRows()
        }
        threadReplies.removeAll { $0.id == messageId }
        pinnedMessages.removeAll { $0.id == messageId }
        pinnedMessageIds.remove(messageId)
        if activeThreadRoot?.id == messageId {
            closeThread()
        }
    }

    fileprivate func handleChannelCreatedOrUpdated(_ channel: FfiChannel) {
        var channel = channel
        if channel.kind == .dm, channel.createdBy != server.principalId {
            let peer = principalsById[channel.createdBy]
                ?? agents.first(where: { $0.principal.id == channel.createdBy })?.principal
            if let peer {
                channel.name = "@\(peer.handle)"
            }
        }
        upsertChannel(channel)
        if selectedChannelId == nil {
            selectedChannelId = channel.id
        }
    }

    fileprivate func handleActivity(
        principalId: String,
        channelId: String,
        threadRootId: String?,
        status: String?
    ) {
        guard channelId == selectedChannelId else { return }
        let trimmed = status?.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let activeStatus = trimmed, !activeStatus.isEmpty else {
            channelActivities.removeValue(forKey: principalId)
            return
        }

        let actor = resolvedHandle(for: principalId)
        if threadRootId != nil {
            channelActivities[principalId] = "\(actor) (in thread): \(activeStatus)"
        } else {
            channelActivities[principalId] = "\(actor): \(activeStatus)"
        }
    }

    fileprivate func handlePromptResolved(
        promptId: String,
        channelId: String,
        messageId: String,
        resolution: FfiPromptResolution
    ) {
        applyPromptResolution(promptId: promptId, resolution: resolution)
    }

    private final class ListenerAdapter: FfiSessionListener {
        private weak var store: WorkspaceStore?

        init(store: WorkspaceStore) {
            self.store = store
        }

        func onConnectionStatus(status: FfiConnectionStatus) {
            Task { @MainActor [weak store] in
                store?.handleConnectionStatus(status)
            }
        }

        func onResyncDirectory() {
            Task { @MainActor [weak store] in
                await store?.refreshAll()
            }
        }

        func onMessageUpserted(message: FfiMessage) {
            Task { @MainActor [weak store] in
                store?.handleMessageUpserted(message)
            }
        }

        func onMessageDeleted(channelId: String, messageId: String) {
            Task { @MainActor [weak store] in
                store?.handleMessageDeleted(channelId: channelId, messageId: messageId)
            }
        }

        func onChannelCreatedOrUpdated(channel: FfiChannel) {
            Task { @MainActor [weak store] in
                store?.handleChannelCreatedOrUpdated(channel)
            }
        }

        func onActivity(principalId: String, channelId: String, threadRootId: String?, status: String?) {
            Task { @MainActor [weak store] in
                store?.handleActivity(
                    principalId: principalId,
                    channelId: channelId,
                    threadRootId: threadRootId,
                    status: status
                )
            }
        }

        func onPromptResolved(
            promptId: String,
            channelId: String,
            messageId: String,
            resolution: FfiPromptResolution
        ) {
            Task { @MainActor [weak store] in
                store?.handlePromptResolved(
                    promptId: promptId,
                    channelId: channelId,
                    messageId: messageId,
                    resolution: resolution
                )
            }
        }
    }
}
