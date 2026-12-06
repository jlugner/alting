import AltingKit
import PhotosUI
import SwiftUI

/// Create a bot (and reveal its token + connection snippets) or inspect/edit an existing one.
struct ConnectBotSheet: View {
    enum SnippetTab: String, CaseIterable, Identifiable {
        case claudeCode = "Claude Code"
        case remoteMcp = "Remote MCP"
        case bridge = "Bridge"

        var id: String { rawValue }
    }

    @Bindable var workspace: WorkspaceStore
    let uiState: IOSUiState
    let existingAgent: FfiAgentConfig?

    @Environment(\.dismiss) private var dismiss

    @State private var handle: String
    @State private var displayName: String
    @State private var description: String
    @State private var readScope: FfiAgentReadScope
    @State private var invokePolicy: FfiAgentInvokePolicy
    @State private var isActive: Bool
    @State private var pendingAvatar: PendingAttachment?
    @State private var pendingClearAvatar = false
    @State private var avatarSelection: PhotosPickerItem?
    @State private var createdAgent: FfiCreatedAgent?
    @State private var snippetTab: SnippetTab = .claudeCode
    @State private var isSubmitting = false
    @State private var errorMessage: String?

    init(workspace: WorkspaceStore, uiState: IOSUiState, existingAgent: FfiAgentConfig?) {
        self.workspace = workspace
        self.uiState = uiState
        self.existingAgent = existingAgent
        _handle = State(initialValue: existingAgent?.principal.handle ?? "")
        _displayName = State(initialValue: existingAgent?.principal.displayName ?? "")
        _description = State(initialValue: existingAgent?.description ?? "")
        _readScope = State(initialValue: existingAgent?.readScope ?? .allPublic)
        _invokePolicy = State(initialValue: existingAgent?.invokePolicy ?? .ownerOnly)
        _isActive = State(initialValue: existingAgent?.isActive ?? true)
    }

    private var cleanHandle: String {
        handle.trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: "@", with: "")
    }

    private var activeHandle: String {
        createdAgent?.agent.principal.handle ?? existingAgent?.principal.handle ?? (cleanHandle.isEmpty ? "my-bot" : cleanHandle)
    }

    private var activeToken: String {
        createdAgent?.token ?? "alt_tok_YOUR_BOT_TOKEN"
    }

    private var baseServerUrl: String {
        workspace.server.url.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
    }

    private var previewPrincipal: FfiPrincipal {
        if let created = createdAgent {
            return created.agent.principal
        }
        let base = existingAgent?.principal
        return FfiPrincipal(
            id: base?.id ?? "preview-\(activeHandle)",
            kind: .agent,
            handle: activeHandle,
            displayName: displayName.isEmpty ? activeHandle : displayName,
            avatarUrl: pendingClearAvatar ? nil : base?.avatarUrl,
            bio: base?.bio ?? "",
            ownerHumanId: base?.ownerHumanId ?? workspace.server.principalId,
            createdAt: base?.createdAt ?? 0
        )
    }

    private var canEditExisting: Bool {
        guard let existing = existingAgent else { return true }
        return existing.ownerHumanId == workspace.server.principalId
    }

    private func ownerDisplayLabel(for ownerHumanId: String) -> String {
        let handle = workspace.handleForPrincipal(ownerHumanId).map { "@\($0)" } ?? ownerHumanId
        return ownerHumanId == workspace.server.principalId ? "\(handle) (You)" : handle
    }

    private var hasAvatar: Bool {
        pendingAvatar != nil || (!pendingClearAvatar && existingAgent?.principal.avatarUrl?.isEmpty == false)
    }

    var body: some View {
        NavigationStack {
            Form {
                avatarSection

                if let created = createdAgent {
                    tokenSection(created)
                    snippetSection
                } else if let existing = existingAgent {
                    editSections(existing)
                    if canEditExisting {
                        snippetSection
                    }
                } else {
                    createSections
                }

                if let errorMessage {
                    Section {
                        Label(errorMessage, systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(.red)
                            .font(.footnote)
                    }
                }
            }
            .navigationTitle(createdAgent != nil ? "Bot Created" : existingAgent.map { "@\($0.principal.handle)" } ?? "Connect Bot")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { toolbar }
            .interactiveDismissDisabled(isSubmitting)
            .onChange(of: avatarSelection) { _, item in
                guard let item else { return }
                Task {
                    if let loaded = await AttachmentIntake.fromPhotoItem(item) {
                        pendingAvatar = loaded
                        pendingClearAvatar = false
                    }
                    avatarSelection = nil
                }
            }
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        if createdAgent != nil {
            ToolbarItem(placement: .confirmationAction) {
                Button("Done") { dismiss() }
            }
        } else if let existing = existingAgent {
            ToolbarItem(placement: .cancellationAction) {
                Button("Close") { dismiss() }
            }
            if canEditExisting {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { save(existing) }
                        .disabled(isSubmitting)
                }
            }
        } else {
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { dismiss() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("Create") { create() }
                    .disabled(cleanHandle.isEmpty || isSubmitting)
            }
        }
    }

    private var avatarSection: some View {
        Section {
            HStack(spacing: 16) {
                PrincipalAvatarView(
                    principal: previewPrincipal,
                    size: 64,
                    workspace: pendingClearAvatar ? nil : workspace,
                    overrideImage: pendingAvatar?.thumbnail
                )
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        Text("@\(activeHandle)")
                            .font(.headline)
                        PrincipalKindBadge(kind: .agent)
                    }
                    if let existing = existingAgent {
                        Text("Owned by \(ownerDisplayLabel(for: existing.ownerHumanId))")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    if createdAgent == nil && canEditExisting {
                        HStack(spacing: 14) {
                            PhotosPicker(selection: $avatarSelection, matching: .images) {
                                Text(hasAvatar ? "Change Photo" : "Add Photo")
                            }
                            if hasAvatar {
                                Button("Remove", role: .destructive) {
                                    pendingAvatar = nil
                                    pendingClearAvatar = true
                                }
                            }
                        }
                        .font(.subheadline)
                        .buttonStyle(.borderless)
                    }
                }
                Spacer()
                if isSubmitting {
                    ProgressView()
                }
            }
            .padding(.vertical, 4)
        }
    }

    @ViewBuilder
    private var createSections: some View {
        Section {
            TextField("Handle (e.g. grok-reviewer)", text: $handle)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            TextField("Display Name (optional)", text: $displayName)
            TextField("What this bot helps with", text: $description, axis: .vertical)
                .lineLimit(2...4)
        } header: {
            Text("Identity")
        }

        permissionsSection

        Section {
            Button(action: create) {
                Label("Create Bot & Generate Token", systemImage: "key.fill")
                    .frame(maxWidth: .infinity)
                    .font(.headline)
            }
            .disabled(cleanHandle.isEmpty || isSubmitting)
        } footer: {
            Text("The token is shown only once.")
        }
    }

    @ViewBuilder
    private func editSections(_ existing: FfiAgentConfig) -> some View {
        let isOwner = canEditExisting
        Section {
            Button {
                openDm(existing)
            } label: {
                Label("Message @\(existing.principal.handle)", systemImage: "bubble.left.and.bubble.right.fill")
            }
        }

        Section("About") {
            LabeledContent("Owner", value: ownerDisplayLabel(for: existing.ownerHumanId))
            if isOwner {
                TextField("Description", text: $description, axis: .vertical)
                    .lineLimit(2...4)
                Toggle("Active", isOn: $isActive)
            } else {
                if !existing.description.isEmpty {
                    LabeledContent("Description", value: existing.description)
                }
                LabeledContent("Status", value: existing.isActive ? "Active" : "Paused")
            }
            LabeledContent("Principal ID") {
                Text(existing.principal.id)
                    .font(.caption.monospaced())
                    .textSelection(.enabled)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            .contextMenu {
                Button("Copy") { AltingFormatters.copyToClipboard(existing.principal.id) }
            }
        }

        if isOwner {
            permissionsSection
        } else {
            Section {
                LabeledContent("Reads", value: AltingFormatters.readScopeLabel(existing.readScope))
                LabeledContent("Who Can Invoke", value: AltingFormatters.policyLabel(existing.invokePolicy))
            } header: {
                Text("Permissions")
            } footer: {
                Text("Only \(ownerDisplayLabel(for: existing.ownerHumanId)) can change settings for this bot.")
            }
        }
    }

    private var permissionsSection: some View {
        Section {
            Picker("Reads", selection: $readScope) {
                Text(AltingFormatters.readScopeLabel(.allPublic)).tag(FfiAgentReadScope.allPublic)
                Text(AltingFormatters.readScopeLabel(.invitedOnly)).tag(FfiAgentReadScope.invitedOnly)
            }
            Picker("Who Can Invoke", selection: $invokePolicy) {
                Text(AltingFormatters.policyLabel(.ownerOnly)).tag(FfiAgentInvokePolicy.ownerOnly)
                Text(AltingFormatters.policyLabel(.trusted)).tag(FfiAgentInvokePolicy.trusted)
                Text(AltingFormatters.policyLabel(.everyone)).tag(FfiAgentInvokePolicy.everyone)
            }
        } header: {
            Text("Permissions")
        }
    }

    private func tokenSection(_ created: FfiCreatedAgent) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 10) {
                Text(created.token)
                    .font(.system(.callout, design: .monospaced))
                    .textSelection(.enabled)
                    .padding(12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.purple.opacity(0.08), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                HStack {
                    Button {
                        AltingFormatters.copyToClipboard(created.token)
                        uiState.showToast("Bot token copied")
                    } label: {
                        Label("Copy Token", systemImage: "doc.on.doc")
                    }
                    .buttonStyle(.borderedProminent)
                    .buttonBorderShape(.capsule)
                    .tint(.purple)
                    Spacer()
                    ShareLink(item: created.token) {
                        Label("Share", systemImage: "square.and.arrow.up")
                    }
                    .buttonStyle(.bordered)
                    .buttonBorderShape(.capsule)
                }
            }
            .padding(.vertical, 4)
        } header: {
            Label("Bot Token", systemImage: "key.fill")
        } footer: {
            Text("Scopes: \(created.scopes.joined(separator: ", "))")
        }
    }

    private var snippetSection: some View {
        Section {
            Picker("Integration", selection: $snippetTab) {
                ForEach(SnippetTab.allCases) { tab in
                    Text(tab.rawValue).tag(tab)
                }
            }
            .pickerStyle(.segmented)
            .listRowSeparator(.hidden)

            switch snippetTab {
            case .claudeCode:
                SnippetCard(
                    title: "Claude Code CLI",
                    subtitle: "Registers this workspace as a remote MCP server.",
                    code: """
                    claude mcp add --transport http alting-\(activeHandle) "\(baseServerUrl)/mcp" \\
                      --header "Authorization: Bearer \(activeToken)"
                    """
                )
            case .remoteMcp:
                SnippetCard(
                    title: "Streamable HTTP MCP",
                    subtitle: "Any MCP client with HTTP + Bearer auth.",
                    code: """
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
                )
            case .bridge:
                SnippetCard(
                    title: "bridge.toml — Grok / xAI",
                    subtitle: "XAI_API_KEY=… alting bridge --config-file bridge.toml",
                    code: """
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
                )
                SnippetCard(
                    title: "bridge.toml — OpenClaw / Webhook",
                    subtitle: "Forwards @\(activeHandle) wake triggers to your local webhook.",
                    code: """
                    [workspace]
                    url = "\(baseServerUrl)"
                    token = "\(activeToken)"

                    [runner]
                    mode = "webhook"
                    url = "http://127.0.0.1:18789/hooks/agent"
                    auth_header = "Bearer YOUR_OPENCLAW_HOOK_TOKEN"
                    """
                )
            }
        } header: {
            Text("Connection Snippets")
        }
    }

    private func uploadPendingAvatar() async throws -> String? {
        guard let pendingAvatar else { return nil }
        let uploaded = try await workspace.uploadAttachment(
            filename: pendingAvatar.filename,
            mimeType: pendingAvatar.mimeType,
            data: pendingAvatar.data,
            channelId: nil,
            purpose: "avatar"
        )
        return uploaded.url
    }

    private func create() {
        guard !cleanHandle.isEmpty else { return }
        let cleanDisplay = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanDesc = description.trimmingCharacters(in: .whitespacesAndNewlines)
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
                if let avatarUrl = try await uploadPendingAvatar() {
                    _ = try await workspace.updateAgent(
                        handle: created.agent.principal.handle,
                        description: nil,
                        readScope: nil,
                        invokePolicy: nil,
                        isActive: nil,
                        avatarUrl: avatarUrl,
                        clearAvatar: false
                    )
                    pendingAvatar = nil
                }
                withAnimation { createdAgent = created }
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isSubmitting = false
        }
    }

    private func save(_ existing: FfiAgentConfig) {
        isSubmitting = true
        errorMessage = nil
        Task {
            do {
                let avatarUrl = try await uploadPendingAvatar()
                _ = try await workspace.updateAgent(
                    handle: existing.principal.handle,
                    description: description.trimmingCharacters(in: .whitespacesAndNewlines),
                    readScope: readScope,
                    invokePolicy: invokePolicy,
                    isActive: isActive,
                    avatarUrl: avatarUrl,
                    clearAvatar: pendingClearAvatar && avatarUrl == nil
                )
                pendingAvatar = nil
                pendingClearAvatar = false
                uiState.showToast("Updated @\(existing.principal.handle)")
                dismiss()
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isSubmitting = false
        }
    }

    private func openDm(_ agent: FfiAgentConfig) {
        Task {
            do {
                let channel = try await workspace.openDm(targetPrincipal: agent.principal.id)
                await workspace.selectChannel(channel.id)
                uiState.showChannelDetail()
                dismiss()
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
        }
    }
}
