import AltingKit
import PhotosUI
import SwiftUI

struct ProfileSheet: View {
    @Bindable var workspace: WorkspaceStore
    let uiState: IOSUiState
    @Environment(\.dismiss) private var dismiss

    @State private var displayName: String
    @State private var bio: String
    @State private var pendingAvatar: PendingAttachment?
    @State private var pendingClearAvatar = false
    @State private var avatarSelection: PhotosPickerItem?
    @State private var isSaving = false
    @State private var errorMessage: String?

    init(workspace: WorkspaceStore, uiState: IOSUiState) {
        self.workspace = workspace
        self.uiState = uiState
        _displayName = State(initialValue: workspace.currentPrincipal?.displayName ?? workspace.server.displayName)
        _bio = State(initialValue: workspace.currentPrincipal?.bio ?? "")
    }

    private var previewPrincipal: FfiPrincipal {
        let me = workspace.me
        return FfiPrincipal(
            id: me.id,
            kind: me.kind,
            handle: me.handle,
            displayName: displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? me.handle : displayName,
            avatarUrl: pendingClearAvatar ? nil : me.avatarUrl,
            bio: bio,
            ownerHumanId: me.ownerHumanId,
            createdAt: me.createdAt
        )
    }

    private var hasAvatar: Bool {
        pendingAvatar != nil || (!pendingClearAvatar && workspace.me.avatarUrl?.isEmpty == false)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    VStack(spacing: 12) {
                        PrincipalAvatarView(
                            principal: previewPrincipal,
                            size: 96,
                            workspace: pendingClearAvatar ? nil : workspace,
                            overrideImage: pendingAvatar?.thumbnail
                        )
                        .shadow(color: .black.opacity(0.12), radius: 10, y: 4)
                        Text("@\(previewPrincipal.handle)")
                            .font(.headline)
                        HStack(spacing: 18) {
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
                        .font(.subheadline.weight(.medium))
                        .buttonStyle(.borderless)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 6)
                }
                .listRowBackground(Color.clear)

                Section("Profile") {
                    TextField("Display Name", text: $displayName)
                        .textContentType(.name)
                    TextField("Role, timezone, or what you're working on", text: $bio, axis: .vertical)
                        .lineLimit(2...5)
                }

                Section("Workspace") {
                    LabeledContent("Server", value: AltingFormatters.serverLabel(for: workspace.server))
                    LabeledContent("Status") {
                        HStack(spacing: 6) {
                            Circle()
                                .fill(AltingFormatters.connectionColor(workspace.connectionStatus))
                                .frame(width: 8, height: 8)
                            Text(AltingFormatters.connectionLabel(workspace.connectionStatus))
                        }
                    }
                }

                if let errorMessage {
                    Section {
                        Label(errorMessage, systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(.red)
                            .font(.footnote)
                    }
                }
            }
            .navigationTitle("Profile")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                        .disabled(isSaving)
                }
                ToolbarItem(placement: .confirmationAction) {
                    if isSaving {
                        ProgressView()
                    } else {
                        Button("Save", action: save)
                    }
                }
            }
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

    private func save() {
        isSaving = true
        errorMessage = nil
        let trimmedName = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedBio = bio.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            do {
                var avatarUrl: String?
                if let pendingAvatar {
                    avatarUrl = try await workspace.uploadAttachment(
                        filename: pendingAvatar.filename,
                        mimeType: pendingAvatar.mimeType,
                        data: pendingAvatar.data,
                        channelId: nil,
                        purpose: "avatar"
                    ).url
                }
                _ = try await workspace.updateMyProfile(
                    displayName: trimmedName.isEmpty ? nil : trimmedName,
                    bio: trimmedBio,
                    avatarUrl: avatarUrl,
                    clearAvatar: pendingClearAvatar && avatarUrl == nil
                )
                uiState.showToast("Profile updated")
                dismiss()
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isSaving = false
        }
    }
}

struct CreateChannelSheet: View {
    @Bindable var workspace: WorkspaceStore
    let uiState: IOSUiState
    @Environment(\.dismiss) private var dismiss

    @State private var name = ""
    @State private var isPrivate = false
    @State private var topic = ""
    @State private var description = ""
    @State private var isSubmitting = false
    @State private var errorMessage: String?
    @FocusState private var nameFocused: Bool

    private var cleanName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "#", with: "")
            .lowercased()
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    HStack(spacing: 6) {
                        Image(systemName: isPrivate ? "lock.fill" : "number")
                            .foregroundStyle(Color.secondary)
                            .contentTransition(.symbolEffect(.replace))
                        TextField("e.g. dev-ops", text: $name)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .focused($nameFocused)
                    }
                } header: {
                    Text("Name")
                }

                Section {
                    Toggle("Private Channel", isOn: $isPrivate.animation())
                } footer: {
                    Text(isPrivate
                        ? "Only people and bots you invite can see this channel."
                        : "Everyone in the workspace can find and join this channel.")
                }

                Section("Details") {
                    TextField("Topic (optional)", text: $topic)
                    TextField("Purpose (optional)", text: $description, axis: .vertical)
                        .lineLimit(2...4)
                }

                if let errorMessage {
                    Section {
                        Label(errorMessage, systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(.red)
                            .font(.footnote)
                    }
                }
            }
            .navigationTitle("New Channel")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create", action: submit)
                        .disabled(cleanName.isEmpty || isSubmitting)
                }
            }
            .onAppear { nameFocused = true }
        }
        .presentationDetents([.medium, .large])
    }

    private func submit() {
        guard !cleanName.isEmpty else { return }
        isSubmitting = true
        errorMessage = nil
        Task {
            do {
                let channel = try await workspace.createChannel(
                    name: cleanName,
                    isPrivate: isPrivate,
                    topic: topic.trimmingCharacters(in: .whitespacesAndNewlines),
                    description: description.trimmingCharacters(in: .whitespacesAndNewlines)
                )
                await workspace.selectChannel(channel.id)
                uiState.showChannelDetail()
                dismiss()
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            isSubmitting = false
        }
    }
}

struct NewDirectMessageSheet: View {
    @Bindable var workspace: WorkspaceStore
    let uiState: IOSUiState
    @Environment(\.dismiss) private var dismiss

    @State private var query = ""
    @State private var openingId: String?
    @State private var errorMessage: String?

    private var candidates: [FfiPrincipal] {
        let all = workspace.directMessageCandidates
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return all }
        return all.filter {
            $0.handle.localizedCaseInsensitiveContains(trimmed) || $0.displayName.localizedCaseInsensitiveContains(trimmed)
        }
    }

    var body: some View {
        NavigationStack {
            List {
                if let errorMessage {
                    Label(errorMessage, systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.red)
                        .font(.footnote)
                }
                ForEach(candidates, id: \.id) { principal in
                    Button {
                        open(principal)
                    } label: {
                        HStack(spacing: 12) {
                            PrincipalAvatarView(principal: principal, size: 36, workspace: workspace)
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    Text(AltingFormatters.principalLabel(principal))
                                        .font(.body.weight(.medium))
                                        .foregroundStyle(Color.primary)
                                    PrincipalKindBadge(kind: principal.kind)
                                }
                                Text("@\(principal.handle)")
                                    .font(.caption)
                                    .foregroundStyle(Color.secondary)
                            }
                            Spacer()
                            if openingId == principal.id {
                                ProgressView()
                            }
                        }
                    }
                    .disabled(openingId != nil)
                }
            }
            .overlay {
                if candidates.isEmpty {
                    if query.isEmpty {
                        ContentUnavailableView(
                            "No Teammates Yet",
                            systemImage: "person.2",
                            description: Text("Invite a teammate or connect a bot to start a conversation.")
                        )
                    } else {
                        ContentUnavailableView.search(text: query)
                    }
                }
            }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search people and bots")
            .navigationTitle("New Message")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
        }
    }

    private func open(_ principal: FfiPrincipal) {
        openingId = principal.id
        errorMessage = nil
        Task {
            do {
                let channel = try await workspace.openDm(targetPrincipal: principal.id)
                await workspace.selectChannel(channel.id)
                uiState.showChannelDetail()
                dismiss()
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            openingId = nil
        }
    }
}

struct ChannelInviteSheet: View {
    @Bindable var workspace: WorkspaceStore
    let channel: FfiChannel
    @Environment(\.dismiss) private var dismiss

    @State private var principalId = ""
    @State private var invited: Set<String> = []
    @State private var pending: String?
    @State private var errorMessage: String?

    var body: some View {
        NavigationStack {
            Form {
                if !workspace.agents.isEmpty {
                    Section("Bots & Agents") {
                        ForEach(workspace.agents, id: \.principal.id) { agent in
                            HStack(spacing: 12) {
                                PrincipalAvatarView(principal: agent.principal, size: 30, workspace: workspace)
                                VStack(alignment: .leading, spacing: 1) {
                                    Text("@\(agent.principal.handle)")
                                    if !agent.description.isEmpty {
                                        Text(agent.description)
                                            .font(.caption)
                                            .foregroundStyle(Color.secondary)
                                            .lineLimit(1)
                                    }
                                }
                                Spacer()
                                inviteButton(for: agent.principal.id)
                            }
                        }
                    }
                }

                Section {
                    HStack {
                        TextField("usr_… or agt_…", text: $principalId)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .font(.callout.monospaced())
                        let trimmed = principalId.trimmingCharacters(in: .whitespacesAndNewlines)
                        Button("Add") {
                            invite(trimmed)
                            principalId = ""
                        }
                        .disabled(trimmed.isEmpty || pending != nil)
                    }
                } header: {
                    Text("Invite by Principal ID")
                }

                if let errorMessage {
                    Section {
                        Label(errorMessage, systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(.red)
                            .font(.footnote)
                    }
                }
            }
            .navigationTitle("Invite to \(AltingFormatters.channelPrefixedName(channel))")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
        .presentationDetents([.medium, .large])
    }

    @ViewBuilder
    private func inviteButton(for id: String) -> some View {
        if invited.contains(id) {
            Label("Invited", systemImage: "checkmark.circle.fill")
                .labelStyle(.iconOnly)
                .foregroundStyle(.green)
                .font(.title3)
                .transition(.scale.combined(with: .opacity))
        } else if pending == id {
            ProgressView()
        } else {
            Button("Invite") { invite(id) }
                .buttonStyle(.bordered)
                .buttonBorderShape(.capsule)
                .controlSize(.small)
                .disabled(pending != nil)
        }
    }

    private func invite(_ id: String) {
        guard !id.isEmpty else { return }
        pending = id
        errorMessage = nil
        Task {
            do {
                try await workspace.inviteMemberToChannel(channelId: channel.id, principalId: id)
                _ = withAnimation(.spring) { invited.insert(id) }
            } catch {
                errorMessage = AltingFormatters.errorMessage(error)
            }
            pending = nil
        }
    }
}

/// Servers list: switch, refresh, copy URL, remove, or add another.
struct WorkspacesSheet: View {
    @Bindable var appModel: AppModel
    let uiState: IOSUiState
    @Environment(\.dismiss) private var dismiss
    @State private var pendingRemoval: WorkspaceStore?

    private var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "dev"
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    ForEach(appModel.workspaces) { workspace in
                        Button {
                            appModel.selectWorkspace(workspace.id)
                            dismiss()
                        } label: {
                            HStack(spacing: 12) {
                                WorkspaceTile(server: workspace.server, size: 40, status: workspace.connectionStatus)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(workspace.server.displayName.isEmpty ? workspace.server.username : workspace.server.displayName)
                                        .font(.body.weight(.medium))
                                        .foregroundStyle(Color.primary)
                                    Text("@\(workspace.server.username) · \(AltingFormatters.serverLabel(for: workspace.server))")
                                        .font(.caption)
                                        .foregroundStyle(Color.secondary)
                                        .lineLimit(1)
                                    Text(AltingFormatters.connectionLabel(workspace.connectionStatus))
                                        .font(.caption2.weight(.medium))
                                        .foregroundStyle(AltingFormatters.connectionColor(workspace.connectionStatus))
                                }
                                Spacer()
                                if workspace.id == appModel.activeWorkspace?.id {
                                    Image(systemName: "checkmark")
                                        .font(.body.weight(.semibold))
                                        .foregroundStyle(Color.accentColor)
                                }
                            }
                            .padding(.vertical, 2)
                        }
                        .swipeActions {
                            Button("Remove", role: .destructive) {
                                pendingRemoval = workspace
                            }
                        }
                        .contextMenu {
                            Button {
                                Task { await workspace.refreshAll() }
                            } label: {
                                Label("Refresh", systemImage: "arrow.clockwise")
                            }
                            Button {
                                AltingFormatters.copyToClipboard(workspace.server.url)
                                uiState.showToast("Server URL copied")
                            } label: {
                                Label("Copy Server URL", systemImage: "link")
                            }
                            Button(role: .destructive) {
                                pendingRemoval = workspace
                            } label: {
                                Label("Disconnect & Remove", systemImage: "trash")
                            }
                        }
                    }

                    Button {
                        uiState.present(.onboarding)
                    } label: {
                        Label("Add or Join Server", systemImage: "plus.circle.fill")
                    }
                } header: {
                    Text("Servers")
                } footer: {
                    Text("Swipe left to disconnect from a server. Your messages stay on the server.")
                }

                Section("About") {
                    LabeledContent("Version", value: version)
                    LabeledContent("Platform", value: "iOS \(UIDevice.current.systemVersion)")
                }
            }
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .confirmationDialog(
                "Disconnect from this server?",
                isPresented: Binding(get: { pendingRemoval != nil }, set: { if !$0 { pendingRemoval = nil } }),
                titleVisibility: .visible,
                presenting: pendingRemoval
            ) { workspace in
                Button("Disconnect & Remove", role: .destructive) {
                    appModel.removeWorkspace(workspace.id)
                    if appModel.workspaces.isEmpty {
                        dismiss()
                    }
                }
            } message: { workspace in
                Text("You'll need to sign in again to reconnect to \(AltingFormatters.serverLabel(for: workspace.server)).")
            }
        }
    }
}

struct ReactionPickerSheet: View {
    let workspace: WorkspaceStore
    let messageId: String
    @Environment(\.dismiss) private var dismiss

    private static let emojis = [
        "👍", "👎", "❤️", "😂", "🎉", "🚀", "👀", "✅",
        "🙏", "🔥", "💯", "🤔", "😮", "😢", "👏", "🙌",
        "⚡️", "🐛", "🛠️", "📌", "⏳", "❌", "⚠️", "🤖",
    ]

    var body: some View {
        NavigationStack {
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 6), spacing: 6) {
                    ForEach(Self.emojis, id: \.self) { emoji in
                        Button {
                            react(emoji)
                        } label: {
                            Text(emoji)
                                .font(.system(size: 30))
                                .frame(maxWidth: .infinity, minHeight: 52)
                                .background(Color(uiColor: .tertiarySystemFill), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("React with \(emoji)")
                    }
                }
                .padding(16)
            }
            .navigationTitle("Add Reaction")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
        }
        .presentationDetents([.height(340), .medium])
    }

    private func react(_ emoji: String) {
        guard let message = workspace.findMessage(id: messageId) else {
            dismiss()
            return
        }
        Task { await workspace.toggleReaction(message: message, emoji: emoji) }
        dismiss()
    }
}
