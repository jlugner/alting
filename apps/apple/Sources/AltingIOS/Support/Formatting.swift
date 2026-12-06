import AltingKit
import SwiftUI
import UIKit

enum AltingFormatters {
    private static let timeOnlyFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateStyle = .none
        formatter.timeStyle = .short
        return formatter
    }()

    private static let dateTimeFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateStyle = .short
        formatter.timeStyle = .short
        return formatter
    }()

    static func timestamp(_ millis: Int64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(millis) / 1000.0)
        if Calendar.current.isDateInToday(date) {
            return timeOnlyFormatter.string(from: date)
        }
        return dateTimeFormatter.string(from: date)
    }

    static func shortTimeOnly(_ millis: Int64) -> String {
        timeOnlyFormatter.string(from: Date(timeIntervalSince1970: TimeInterval(millis) / 1000.0))
    }

    static func initials(for name: String) -> String {
        let parts = name
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .split(whereSeparator: { $0.isWhitespace || $0 == "-" || $0 == "_" })
        guard let first = parts.first else { return "A" }
        if parts.count == 1 {
            return String(first.prefix(2)).uppercased()
        }
        return "\(first.prefix(1))\(parts[1].prefix(1))".uppercased()
    }

    static func serverLabel(for server: SavedServer) -> String {
        if let url = URL(string: server.url), let host = url.host, !host.isEmpty {
            if let port = url.port {
                return "\(host):\(port)"
            }
            return host
        }
        return server.url
    }

    static func workspaceInitials(for server: SavedServer) -> String {
        if !server.displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return initials(for: server.displayName)
        }
        if !server.username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return initials(for: server.username)
        }
        return initials(for: serverLabel(for: server))
    }

    static func channelDisplayName(_ channel: FfiChannel) -> String {
        if let name = channel.name, !name.isEmpty {
            return name
        }
        return "channel-\(channel.id.prefix(6))"
    }

    static func channelPrefixedName(_ channel: FfiChannel) -> String {
        let name = channelDisplayName(channel)
        switch channel.kind {
        case .public, .private:
            return "#\(name)"
        case .dm, .groupDm:
            return name
        }
    }

    static func channelSymbol(_ kind: FfiChannelKind) -> String {
        switch kind {
        case .public:
            return "number"
        case .private:
            return "lock.fill"
        case .dm, .groupDm:
            return "bubble.left.and.bubble.right"
        }
    }

    static func channelSortRank(_ kind: FfiChannelKind) -> Int {
        switch kind {
        case .public: return 0
        case .private: return 1
        case .dm: return 2
        case .groupDm: return 3
        }
    }

    static func orderedActiveChannels(from channels: [FfiChannel]) -> [FfiChannel] {
        let standard = channels
            .filter { !$0.isArchived && ($0.kind == .public || $0.kind == .private) }
            .sorted { lhs, rhs in
                let lhsName = channelDisplayName(lhs)
                let rhsName = channelDisplayName(rhs)
                if lhsName == "general" && rhsName != "general" { return true }
                if rhsName == "general" && lhsName != "general" { return false }
                if lhs.kind != rhs.kind {
                    return channelSortRank(lhs.kind) < channelSortRank(rhs.kind)
                }
                return lhsName.localizedCaseInsensitiveCompare(rhsName) == .orderedAscending
            }
        let dms = channels
            .filter { !$0.isArchived && ($0.kind == .dm || $0.kind == .groupDm) }
            .sorted { lhs, rhs in
                channelDisplayName(lhs)
                    .localizedCaseInsensitiveCompare(channelDisplayName(rhs)) == .orderedAscending
            }
        return standard + dms
    }

    static func principalLabel(_ principal: FfiPrincipal) -> String {
        principal.displayName.isEmpty ? principal.handle : principal.displayName
    }

    static func errorMessage(_ error: Error) -> String {
        if let ffiError = error as? FfiError {
            switch ffiError {
            case .Network(let message):
                return "Network error: \(message)"
            case .Api(let status, let code, let message):
                return "\(message) (\(code), HTTP \(status))"
            case .InvalidInput(let message):
                return message
            case .Storage(let message):
                return "Local storage error: \(message)"
            }
        }
        return error.localizedDescription
    }

    static func copyToClipboard(_ text: String) {
        UIPasteboard.general.string = text
    }

    static func policyShortLabel(_ policy: FfiAgentInvokePolicy) -> String {
        switch policy {
        case .ownerOnly: return "Owner"
        case .trusted: return "Trusted"
        case .everyone: return "Everyone"
        }
    }

    static func policyLabel(_ policy: FfiAgentInvokePolicy) -> String {
        switch policy {
        case .ownerOnly: return "Owner Only"
        case .trusted: return "Trusted Members"
        case .everyone: return "Everyone"
        }
    }

    static func readScopeLabel(_ scope: FfiAgentReadScope) -> String {
        switch scope {
        case .allPublic: return "Public Channels"
        case .invitedOnly: return "Invited Only"
        }
    }

    static func connectionLabel(_ status: FfiConnectionStatus) -> String {
        switch status {
        case .connecting: return "Connecting…"
        case .connected: return "Connected"
        case .reconnecting: return "Reconnecting…"
        case .disconnected: return "Disconnected"
        }
    }

    static func connectionColor(_ status: FfiConnectionStatus) -> Color {
        switch status {
        case .connected: return .green
        case .connecting, .reconnecting: return .orange
        case .disconnected: return .red
        }
    }

    static func connectionStatusKey(_ status: FfiConnectionStatus) -> String {
        switch status {
        case .connecting: return "connecting"
        case .connected: return "connected"
        case .reconnecting: return "reconnecting"
        case .disconnected: return "disconnected"
        }
    }

    /// Renders the agent activity feed ("@bot: thinking") as a sentence.
    static func activitySentence(_ raw: String, defaultActor: String?) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if let colonRange = trimmed.range(of: ": ") {
            let actor = String(trimmed[..<colonRange.lowerBound])
            let status = String(trimmed[colonRange.upperBound...])
            let suffix = (status.hasSuffix("...") || status.hasSuffix("…")) ? "" : "…"
            return "\(actor) is \(status)\(suffix)"
        }
        if trimmed.hasSuffix("...") || trimmed.hasSuffix("…") || trimmed.contains(" is ") {
            return trimmed
        }
        return "\(defaultActor ?? "Agent") is \(trimmed)…"
    }
}

extension WorkspaceStore {
    /// The signed-in principal, synthesised from the saved server before the directory loads.
    var me: FfiPrincipal {
        currentPrincipal ?? FfiPrincipal(
            id: server.principalId,
            kind: .human,
            handle: server.username,
            displayName: server.displayName,
            avatarUrl: nil,
            bio: "",
            ownerHumanId: nil,
            createdAt: 0
        )
    }

    /// Everyone you can DM: humans and bots except yourself and system principals.
    var directMessageCandidates: [FfiPrincipal] {
        var seen = Set<String>()
        var combined: [FfiPrincipal] = []
        for principal in principals where seen.insert(principal.id).inserted {
            combined.append(principal)
        }
        for agent in agents where seen.insert(agent.principal.id).inserted {
            combined.append(agent.principal)
        }
        return combined
            .filter { $0.id != server.principalId && $0.kind != .system }
            .sorted {
                AltingFormatters.principalLabel($0)
                    .localizedCaseInsensitiveCompare(AltingFormatters.principalLabel($1)) == .orderedAscending
            }
    }

    func dmPeer(for channel: FfiChannel) -> FfiPrincipal? {
        guard channel.kind == .dm, let rawName = channel.name else { return nil }
        let handle = rawName.hasPrefix("@") ? String(rawName.dropFirst()) : rawName
        return principals.first { $0.handle.caseInsensitiveCompare(handle) == .orderedSame }
            ?? agents.first { $0.principal.handle.caseInsensitiveCompare(handle) == .orderedSame }?.principal
    }

    func findMessage(id: String) -> FfiMessage? {
        messages.first(where: { $0.id == id })
            ?? pinnedMessages.first(where: { $0.id == id })
            ?? threadReplies.first(where: { $0.id == id })
            ?? (activeThreadRoot?.id == id ? activeThreadRoot : nil)
    }

    /// Activity line for the selected channel, or for agents working outside any channel.
    var activitySummary: String? {
        guard let selectedId = selectedChannelId else { return nil }
        if let status = channelActivities[selectedId], !status.isEmpty {
            return AltingFormatters.activitySentence(status, defaultActor: nil)
        }
        let channelIds = Set(channels.map(\.id))
        let elsewhere = channelActivities
            .filter { !channelIds.contains($0.key) && !$0.value.isEmpty }
            .sorted(by: { $0.key < $1.key })
        guard !elsewhere.isEmpty else { return nil }
        return elsewhere
            .map { AltingFormatters.activitySentence($0.value, defaultActor: actorHandle(for: $0.key)) }
            .joined(separator: " · ")
    }

    private func actorHandle(for key: String) -> String {
        if let agent = agents.first(where: { $0.principal.id == key }) {
            return "@\(agent.principal.handle)"
        }
        if let message = messages.last(where: { $0.author.id == key }) {
            return "@\(message.author.handle)"
        }
        return key.hasPrefix("@") ? key : "@\(key)"
    }
}
