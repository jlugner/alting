import AltingKit
import SwiftUI
import UniformTypeIdentifiers

struct ConnectBotSheet: View {
    enum SnippetTab: String, CaseIterable, Identifiable {
        case remoteMcp = "Remote MCP (/mcp)"
        case claudeCode = "Claude Code"
        case bridgeToml = "alting bridge"

        var id: String { rawValue }
    }

    @Bindable var workspace: WorkspaceStore
    let existingAgent: FfiAgentConfig?

    @Environment(\.dismiss) private var dismiss

    @State private var handle = ""
    @State private var displayName = ""
    @State private var description = ""
    @State private var readScope: FfiAgentReadScope = .allPublic
    @State private var invokePolicy: FfiAgentInvokePolicy = .ownerOnly
    @State private var isActive = true
    @State private var pendingAvatar: PendingAttachment?
    @State private var pendingClearAvatar = false

    @State private var createdAgent: FfiCreatedAgent?
    @State private var snippetTab: SnippetTab = .claudeCode
    @State private var isSubmitting = false
    @State private var errorMessage: String?
    @State private var statusMessage: String?
    @State private var copiedKey: String?

    init(workspace: WorkspaceStore, existingAgent: FfiAgentConfig?) {
        self.workspace = workspace
        self.existingAgent = existingAgent
        _handle = State(initialValue: existingAgent?.principal.handle ?? "")
        _displayName = State(initialValue: existingAgent?.principal.displayName ?? "")
        _description = State(initialValue: existingAgent?.description ?? "")
        _readScope = State(initialValue: existingAgent?.readScope ?? .allPublic)
        _invokePolicy = State(initialValue: existingAgent?.invokePolicy ?? .ownerOnly)
        _isActive = State(initialValue: existingAgent?.isActive ?? true)
    }

    private var activeHandle: String {
        if let created = createdAgent {
            return created.agent.principal.handle
        }
        if let existing = existingAgent {
            return existing.principal.handle
        }
        let cleaned = handle.trimmingCharacters(in: .whitespacesAndNewlines)
        return cleaned.isEmpty ? "my-bot" : cleaned
    }

    private var activeToken: String {
        createdAgent?.token ?? "alt_tok_YOUR_BOT_TOKEN"
    }

    private var baseServerUrl: String {
        workspace.server.url.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
    }

    private var canEditExisting: Bool {
        guard let existing = existingAgent else { return true }
        return existing.ownerHumanId == workspace.server.principalId
    }

    private func ownerDisplayLabel(for ownerHumanId: String) -> String {
        let handle = workspace.handleForPrincipal(ownerHumanId).map { "@\($0)" } ?? ownerHumanId
        return ownerHumanId == workspace.server.principalId ? "\(handle) (You)" : handle
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            headerView

            ScrollView(.vertical, showsIndicators: false) {
                VStack(alignment: .leading, spacing: 14) {
                    if let created = createdAgent {
                        createdTokenBanner(created)
                        snippetsSection
                    } else if let existing = existingAgent {
                        editAgentForm(existing)
                        if canEditExisting {
                            snippetsSection
                        }
                    } else {
                        createAgentForm
                    }
                }
            }

            if let errorMessage {
                Text(errorMessage)
                    .font(.system(size: 12.5))
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
            }

            if let statusMessage {
                Text(statusMessage)
                    .font(.system(size: 12.5))
                    .foregroundStyle(.green)
            }

            footerButtons
        }
        .padding(20)
        .frame(width: 540, height: existingAgent != nil || createdAgent != nil ? 610 : 545)
        .background(AltingTheme.sheetBackground)
    }

    private var previewPrincipal: FfiPrincipal {
        if let created = createdAgent {
            return created.agent.principal
        }
        if let existing = existingAgent {
            return FfiPrincipal(
                id: existing.principal.id,
                kind: existing.principal.kind,
                handle: existing.principal.handle,
                displayName: existing.principal.displayName,
                avatarUrl: pendingClearAvatar ? nil : existing.principal.avatarUrl,
                bio: existing.principal.bio,
                ownerHumanId: existing.principal.ownerHumanId,
                createdAt: existing.principal.createdAt
            )
        }
        return FfiPrincipal(
            id: "preview-\(activeHandle)",
            kind: .agent,
            handle: activeHandle,
            displayName: displayName,
            avatarUrl: nil,
            bio: description,
            ownerHumanId: nil,
            createdAt: 0
        )
    }

    private var hasAvatar: Bool {
        if pendingAvatar != nil {
            return true
        }
        if pendingClearAvatar {
            return false
        }
        return (createdAgent?.agent.principal.avatarUrl ?? existingAgent?.principal.avatarUrl)?.isEmpty == false
    }

    private var headerView: some View {
        HStack(alignment: .top, spacing: 10) {
            if existingAgent != nil || createdAgent != nil {
                PrincipalAvatarView(
                    principal: previewPrincipal,
                    size: 30,
                    workspace: pendingClearAvatar ? nil : workspace,
                    overrideImage: pendingClearAvatar ? nil : pendingAvatar?.thumbnail
                )
            }
            AltingSheetHeader(
                title: headerTitle,
                subtitle: headerSubtitle
            ) {
                dismiss()
            }
        }
    }

    private var headerTitle: String {
        if let created = createdAgent {
            return "Bot @\(created.agent.principal.handle) Connected"
        }
        if let existing = existingAgent {
            return "@\(existing.principal.handle)"
        }
        return "Connect Bot"
    }

    private var headerSubtitle: String {
        if createdAgent != nil {
            return "Save this bot token now — it is only displayed once."
        }
        if let existing = existingAgent {
            let owner = ownerDisplayLabel(for: existing.ownerHumanId)
            return canEditExisting
                ? "Owned by \(owner) · Manage permissions and integration snippets."
                : "Owned by \(owner) · Read-only."
        }
        return "Create a bot principal with a scoped token for MCP or alting bridge."
    }

    private var botAvatarPickerRow: some View {
        HStack(spacing: 12) {
            PrincipalAvatarView(
                principal: previewPrincipal,
                size: 36,
                workspace: pendingClearAvatar ? nil : workspace,
                overrideImage: pendingClearAvatar ? nil : pendingAvatar?.thumbnail
            )

            VStack(alignment: .leading, spacing: 2) {
                Text("Avatar")
                    .font(.system(size: 12.5, weight: .medium))
                Text(pendingAvatar?.filename ?? "PNG, JPEG, GIF, or WebP")
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }

            Spacer()

            Button("Choose…") {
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
            .disabled(isSubmitting)

            if hasAvatar {
                Button("Remove") {
                    pendingAvatar = nil
                    pendingClearAvatar = true
                }
                .buttonStyle(AltingSecondaryButtonStyle(compact: true))
                .disabled(isSubmitting)
            }
        }
        .padding(10)
        .background(
            AltingTheme.elevatedCardBackground,
            in: RoundedRectangle(cornerRadius: 9, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 9, style: .continuous)
                .stroke(AltingTheme.hairline, lineWidth: 1)
        )
    }

    private var createAgentForm: some View {
        VStack(alignment: .leading, spacing: 12) {
            botAvatarPickerRow

            AltingField("Bot Handle") {
                AltingTextInput(prompt: "e.g. grok-reviewer", text: $handle)
            }

            AltingField("Display Name") {
                AltingTextInput(prompt: "Optional (defaults to handle)", text: $displayName)
            }

            AltingField("Description") {
                AltingTextInput(prompt: "What this bot helps with", text: $description)
            }

            AltingField("Read Scope") {
                AltingSegmentedTabs(
                    options: [
                        (FfiAgentReadScope.allPublic, "All Public"),
                        (FfiAgentReadScope.invitedOnly, "Invited Only"),
                    ],
                    selection: $readScope
                )
            }

            AltingField("Who Can Invoke (@mention)") {
                AltingSegmentedTabs(
                    options: [
                        (FfiAgentInvokePolicy.ownerOnly, "Owner Only"),
                        (FfiAgentInvokePolicy.trusted, "Trusted"),
                        (FfiAgentInvokePolicy.everyone, "Everyone"),
                    ],
                    selection: $invokePolicy
                )
            }
        }
    }

    private func editAgentForm(_ agent: FfiAgentConfig) -> some View {
        let isOwner = canEditExisting
        return VStack(alignment: .leading, spacing: 12) {
            if isOwner {
                botAvatarPickerRow

                HStack {
                    Text("Bot Active")
                        .font(.system(size: 13))
                    Spacer()
                    Toggle("", isOn: $isActive)
                        .labelsHidden()
                        .toggleStyle(.switch)
                        .controlSize(.small)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(
                    AltingTheme.elevatedCardBackground,
                    in: RoundedRectangle(cornerRadius: 9, style: .continuous)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .stroke(AltingTheme.hairline, lineWidth: 1)
                )

                AltingField("Description") {
                    AltingTextInput(prompt: "Bot purpose", text: $description)
                }

                AltingField("Read Scope") {
                    AltingSegmentedTabs(
                        options: [
                            (FfiAgentReadScope.allPublic, "All Public"),
                            (FfiAgentReadScope.invitedOnly, "Invited Only"),
                        ],
                        selection: $readScope
                    )
                }

                AltingField("Who Can Invoke (@mention)") {
                    AltingSegmentedTabs(
                        options: [
                            (FfiAgentInvokePolicy.ownerOnly, "Owner Only"),
                            (FfiAgentInvokePolicy.trusted, "Trusted"),
                            (FfiAgentInvokePolicy.everyone, "Everyone"),
                        ],
                        selection: $invokePolicy
                    )
                }
            } else {
                VStack(alignment: .leading, spacing: 8) {
                    readOnlyInfoRow("Owner", value: ownerDisplayLabel(for: agent.ownerHumanId))
                    readOnlyInfoRow("Status", value: agent.isActive ? "Active" : "Paused")
                    readOnlyInfoRow("Read Scope", value: AltingFormatters.readScopeLabel(agent.readScope))
                    readOnlyInfoRow("Who Can Invoke", value: AltingFormatters.policyShortLabel(agent.invokePolicy))
                    if !agent.description.isEmpty {
                        readOnlyInfoRow("Description", value: agent.description)
                    }
                }
                .padding(12)
                .background(
                    AltingTheme.elevatedCardBackground,
                    in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .stroke(AltingTheme.hairline, lineWidth: 1)
                )

                Text("Only \(ownerDisplayLabel(for: agent.ownerHumanId)) can change this bot's settings.")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 4)
            }

            HStack {
                Text("Owner")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                Spacer()
                Text(ownerDisplayLabel(for: agent.ownerHumanId))
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 4)

            HStack {
                Text("Principal ID")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                Spacer()
                Text(agent.principal.id)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
            }
            .padding(.horizontal, 4)
        }
    }

    private func readOnlyInfoRow(_ label: String, value: String) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(label)
                .font(.system(size: 12.5))
                .foregroundStyle(.secondary)
            Spacer(minLength: 12)
            Text(value)
                .font(.system(size: 12.5, weight: .medium))
                .multilineTextAlignment(.trailing)
        }
    }

    private func createdTokenBanner(_ created: FfiCreatedAgent) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Bot Token")
                    .font(.system(size: 13, weight: .semibold))
                Spacer()
                Button {
                    copyWithFeedback(created.token, key: "token")
                } label: {
                    Label(copiedKey == "token" ? "Copied" : "Copy Token", systemImage: copiedKey == "token" ? "checkmark" : "doc.on.doc")
                }
                .buttonStyle(AltingPrimaryButtonStyle(compact: true))
            }

            Text(created.token)
                .font(.system(.callout, design: .monospaced))
                .textSelection(.enabled)
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    AltingTheme.subtlePillBackground,
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )

            Text("Scopes: \(created.scopes.joined(separator: ", "))")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .padding(12)
        .background(
            AltingTheme.elevatedCardBackground,
            in: RoundedRectangle(cornerRadius: 10, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .stroke(AltingTheme.hairline, lineWidth: 1)
        )
    }

    private var snippetsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Connection Snippets")
                .font(.system(size: 13, weight: .semibold))

            AltingSegmentedTabs(
                options: SnippetTab.allCases.map { ($0, $0.rawValue) },
                selection: $snippetTab
            )

            switch snippetTab {
            case .remoteMcp:
                snippetCard(
                    title: "Streamable HTTP MCP Config",
                    subtitle: "Use with any MCP-compatible client supporting HTTP + Bearer auth.",
                    code: remoteMcpSnippet,
                    copyKey: "mcp"
                )
            case .claudeCode:
                snippetCard(
                    title: "Claude Code CLI",
                    subtitle: "Registers this Alting workspace directly as a remote MCP server in Claude Code.",
                    code: claudeCodeSnippet,
                    copyKey: "claude"
                )
            case .bridgeToml:
                VStack(alignment: .leading, spacing: 10) {
                    snippetCard(
                        title: "bridge.toml — Grok / xAI (openai_compat)",
                        subtitle: "Run with: XAI_API_KEY=... alting bridge --config-file bridge.toml",
                        code: grokBridgeSnippet,
                        copyKey: "grok"
                    )
                    snippetCard(
                        title: "bridge.toml — OpenClaw / Custom Webhook",
                        subtitle: "Forwards @\(activeHandle) wake triggers over outbound WebSocket to your local webhook.",
                        code: openClawBridgeSnippet,
                        copyKey: "openclaw"
                    )
                }
            }
        }
    }

    private func snippetCard(title: String, subtitle: String, code: String, copyKey: String) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.system(size: 12.5, weight: .semibold))
                    Text(subtitle)
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button {
                    copyWithFeedback(code, key: copyKey)
                } label: {
                    Label(copiedKey == copyKey ? "Copied" : "Copy", systemImage: copiedKey == copyKey ? "checkmark" : "doc.on.doc")
                }
                .buttonStyle(AltingSecondaryButtonStyle(compact: true))
            }

            ScrollView(.horizontal, showsIndicators: true) {
                Text(code)
                    .font(.system(.caption, design: .monospaced))
                    .textSelection(.enabled)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .background(
                AltingTheme.subtlePillBackground,
                in: RoundedRectangle(cornerRadius: 8, style: .continuous)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .stroke(AltingTheme.hairline, lineWidth: 1)
            )
        }
        .padding(12)
        .background(
            AltingTheme.elevatedCardBackground,
            in: RoundedRectangle(cornerRadius: 10, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .stroke(AltingTheme.hairline, lineWidth: 1)
        )
    }

    private var remoteMcpSnippet: String {
        """
        {
          "mcpServers": {
            "alting-\(activeHandle)": {
              "url": "\(baseServerUrl)/mcp",
              "headers": {
                "Authorization": "Bearer \(activeToken)"
              }
            }
          }
        }
        """
    }

    private var claudeCodeSnippet: String {
        """
        claude mcp add --transport http alting-\(activeHandle) "\(baseServerUrl)/mcp" \\
          --header "Authorization: Bearer \(activeToken)"
        """
    }

    private var grokBridgeSnippet: String {
        """
        [workspace]
        url = "\(baseServerUrl)"
        token = "\(activeToken)"

        [runner]
        mode = "openai_compat"
        api_base = "https://api.x.ai/v1"
        api_key_env = "XAI_API_KEY"
        model = "grok-4"
        system_prompt = "You are @\(activeHandle), a helpful teammate in Alting."
        """
    }

    private var openClawBridgeSnippet: String {
        """
        [workspace]
        url = "\(baseServerUrl)"
        token = "\(activeToken)"

        [runner]
        mode = "webhook"
        url = "http://127.0.0.1:18789/hooks/agent"
        auth_header = "Bearer YOUR_OPENCLAW_HOOK_TOKEN"
        """
    }

    private var footerButtons: some View {
        HStack(spacing: 8) {
            Spacer()

            if createdAgent != nil {
                Button("Done") {
                    dismiss()
                }
                .buttonStyle(AltingPrimaryButtonStyle())
                .keyboardShortcut(.defaultAction)
            } else if let existing = existingAgent {
                Button("Close") {
                    dismiss()
                }
                .buttonStyle(AltingSecondaryButtonStyle())
                .keyboardShortcut(.cancelAction)

                if canEditExisting {
                    Button("Save Changes") {
                        saveExistingAgent(existing)
                    }
                    .buttonStyle(AltingPrimaryButtonStyle())
                    .keyboardShortcut(.defaultAction)
                    .disabled(isSubmitting)
                }
            } else {
                Button("Cancel") {
                    dismiss()
                }
                .buttonStyle(AltingSecondaryButtonStyle())
                .keyboardShortcut(.cancelAction)

                Button("Create Bot") {
                    createNewAgent()
                }
                .buttonStyle(AltingPrimaryButtonStyle())
                .keyboardShortcut(.defaultAction)
                .disabled(handle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isSubmitting)
            }
        }
    }

    private func createNewAgent() {
        let cleanHandle = handle
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "@", with: "")
        let cleanDisplay = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanDesc = description.trimmingCharacters(in: .whitespacesAndNewlines)

        guard !cleanHandle.isEmpty else { return }
        isSubmitting = true
        errorMessage = nil

        Task {
            do {
                let created = try await workspace.createAgent(
                    handle: cleanHandle,
                    displayName: cleanDisplay.isEmpty ? nil : cleanDisplay,
                    description: cleanDesc.isEmpty ? nil : cleanDesc,
                    readScope: readScope,
                    invokePolicy: invokePolicy
                )
                if let pendingAvatar {
                    let uploaded = try await workspace.uploadAttachment(
                        filename: pendingAvatar.filename,
                        mimeType: pendingAvatar.mimeType,
                        data: pendingAvatar.data,
                        channelId: nil,
                        purpose: "avatar"
                    )
                    _ = try await workspace.updateAgent(
                        handle: created.agent.principal.handle,
                        description: nil,
                        readScope: nil,
                        invokePolicy: nil,
                        isActive: nil,
                        avatarUrl: uploaded.url,
                        clearAvatar: false
                    )
                    self.pendingAvatar = nil
                }
                createdAgent = created
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isSubmitting = false
        }
    }

    private func saveExistingAgent(_ existing: FfiAgentConfig) {
        isSubmitting = true
        errorMessage = nil
        statusMessage = nil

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
                _ = try await workspace.updateAgent(
                    handle: existing.principal.handle,
                    description: description.trimmingCharacters(in: .whitespacesAndNewlines),
                    readScope: readScope,
                    invokePolicy: invokePolicy,
                    isActive: isActive,
                    avatarUrl: uploadedAvatarUrl,
                    clearAvatar: pendingClearAvatar && uploadedAvatarUrl == nil
                )
                pendingAvatar = nil
                pendingClearAvatar = false
                statusMessage = "Updated @\(existing.principal.handle)"
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isSubmitting = false
        }
    }

    private func copyWithFeedback(_ text: String, key: String) {
        AltingFormatters.copyToClipboard(text)
        copiedKey = key
        Task {
            try? await Task.sleep(for: .seconds(2))
            if copiedKey == key {
                copiedKey = nil
            }
        }
    }
}
