import AltingKit
import SwiftUI
import UIKit

/// First-run screen shown when no server is saved yet.
struct WelcomeView: View {
    @Bindable var appModel: AppModel

    var body: some View {
        ScrollView {
            VStack(spacing: 28) {
                hero
                features
                VStack(alignment: .leading, spacing: 12) {
                    Text("Connect a Server")
                        .font(.headline)
                        .padding(.horizontal, 4)
                    ServerConnectForm(appModel: appModel, onConnected: {})
                        .padding(18)
                        .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 22, style: .continuous))
                }
            }
            .frame(maxWidth: 520)
            .padding(.horizontal, 20)
            .padding(.vertical, 32)
            .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .background {
            ZStack {
                Color(uiColor: .systemGroupedBackground)
                LinearGradient(
                    colors: [Color.accentColor.opacity(0.22), Color.purple.opacity(0.10), .clear],
                    startPoint: .top,
                    endPoint: .center
                )
            }
            .ignoresSafeArea()
        }
    }

    private var hero: some View {
        VStack(spacing: 14) {
            Group {
                if let icon = UIImage(named: "AppIcon60x60") {
                    Image(uiImage: icon)
                        .resizable()
                } else {
                    Image(systemName: "bubble.left.and.text.bubble.right.fill")
                        .resizable()
                        .scaledToFit()
                        .padding(18)
                        .foregroundStyle(.white)
                        .background(Color.accentColor)
                }
            }
            .frame(width: 88, height: 88)
            .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
            .shadow(color: Color.accentColor.opacity(0.35), radius: 18, y: 8)

            Text("Welcome to Alting")
                .font(.largeTitle.weight(.bold))
                .multilineTextAlignment(.center)

            Text("Team chat where people and AI agents work side by side in channels, threads, and structured blocks.")
                .font(.body)
                .foregroundStyle(Color.secondary)
                .multilineTextAlignment(.center)
        }
        .padding(.top, 12)
    }

    private var features: some View {
        VStack(alignment: .leading, spacing: 16) {
            featureRow("cpu", tint: .purple, title: "Agents as teammates", detail: "Connect bots over MCP and watch them work in real time.")
            featureRow("checklist", tint: .green, title: "Structured blocks", detail: "Checklists, tool traces, code artifacts, and approval prompts.")
            featureRow("bubble.left.and.bubble.right.fill", tint: .blue, title: "Threads, pins & DMs", detail: "Everything you have on the desktop, in your pocket.")
        }
        .padding(.horizontal, 6)
    }

    private func featureRow(_ symbol: String, tint: Color, title: String, detail: String) -> some View {
        HStack(alignment: .top, spacing: 14) {
            Image(systemName: symbol)
                .font(.title3.weight(.semibold))
                .foregroundStyle(tint)
                .frame(width: 32)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.subheadline.weight(.semibold))
                Text(detail).font(.subheadline).foregroundStyle(Color.secondary)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// "Add or Join Server" sheet once at least one server exists.
struct OnboardingSheet: View {
    @Bindable var appModel: AppModel
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    Text("Sign in to an existing workspace, bootstrap a brand-new server, or join with an invite code.")
                        .font(.subheadline)
                        .foregroundStyle(Color.secondary)
                    ServerConnectForm(appModel: appModel) {
                        dismiss()
                    }
                }
                .padding(20)
            }
            .background(Color(uiColor: .systemGroupedBackground))
            .navigationTitle("Add Server")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
        }
    }
}

struct ServerConnectForm: View {
    enum Mode: String, CaseIterable, Identifiable {
        case signIn = "Sign In"
        case bootstrap = "New Server"
        case joinInvite = "Invite"

        var id: String { rawValue }
    }

    private enum Field: Hashable {
        case url, invite, username, displayName, password
    }

    @Bindable var appModel: AppModel
    let onConnected: () -> Void

    @State private var mode: Mode = .signIn
    @State private var serverUrl = "http://127.0.0.1:8080"
    @State private var inviteCode = ""
    @State private var username = ""
    @State private var displayName = ""
    @State private var password = ""
    @State private var isSubmitting = false
    @State private var errorMessage: String?
    @FocusState private var focusedField: Field?

    private var canSubmit: Bool {
        !serverUrl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !password.isEmpty
            && (mode != .joinInvite || !inviteCode.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
    }

    private var submitLabel: String {
        switch mode {
        case .signIn: return "Sign In"
        case .bootstrap: return "Create Server & Sign In"
        case .joinInvite: return "Join Server"
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Picker("Mode", selection: $mode) {
                ForEach(Mode.allCases) { item in
                    Text(item.rawValue).tag(item)
                }
            }
            .pickerStyle(.segmented)

            VStack(spacing: 0) {
                field("Server URL", systemImage: "server.rack") {
                    TextField("http://127.0.0.1:8080", text: $serverUrl)
                        .keyboardType(.URL)
                        .textContentType(.URL)
                        .focused($focusedField, equals: .url)
                        .submitLabel(.next)
                }
                if mode == .joinInvite {
                    Divider().padding(.leading, 44)
                    field("Invite Code", systemImage: "ticket") {
                        TextField("inv_…", text: $inviteCode)
                            .focused($focusedField, equals: .invite)
                            .submitLabel(.next)
                    }
                }
                Divider().padding(.leading, 44)
                field("Username", systemImage: "at") {
                    TextField("e.g. alice", text: $username)
                        .textContentType(.username)
                        .focused($focusedField, equals: .username)
                        .submitLabel(.next)
                }
                if mode != .signIn {
                    Divider().padding(.leading, 44)
                    field("Display Name", systemImage: "person") {
                        TextField("Optional", text: $displayName)
                            .textContentType(.name)
                            .autocorrectionDisabled(false)
                            .textInputAutocapitalization(.words)
                            .focused($focusedField, equals: .displayName)
                            .submitLabel(.next)
                    }
                }
                Divider().padding(.leading, 44)
                field("Password", systemImage: "lock") {
                    SecureField("Password", text: $password)
                        .textContentType(mode == .signIn ? .password : .newPassword)
                        .focused($focusedField, equals: .password)
                        .submitLabel(.go)
                }
            }
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .background(Color(uiColor: .tertiarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .onSubmit(advanceFocus)

            if let errorMessage {
                Label(errorMessage, systemImage: "exclamationmark.triangle.fill")
                    .font(.footnote)
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
            }

            Button(action: submit) {
                HStack {
                    if isSubmitting {
                        ProgressView().tint(.white)
                    }
                    Text(submitLabel)
                        .font(.headline)
                }
                .frame(maxWidth: .infinity)
                .frame(height: 30)
            }
            .buttonStyle(.borderedProminent)
            .buttonBorderShape(.roundedRectangle(radius: 14))
            .controlSize(.large)
            .disabled(!canSubmit || isSubmitting)
            .sensoryFeedback(.error, trigger: errorMessage) { _, new in new != nil }
        }
        .animation(.snappy, value: mode)
    }

    private func field<Content: View>(_ label: String, systemImage: String, @ViewBuilder content: () -> Content) -> some View {
        HStack(spacing: 12) {
            Image(systemName: systemImage)
                .foregroundStyle(Color.secondary)
                .frame(width: 20)
            content()
                .accessibilityLabel(label)
        }
        .padding(.horizontal, 12)
        .frame(minHeight: 48)
    }

    private func advanceFocus() {
        switch focusedField {
        case .url: focusedField = mode == .joinInvite ? .invite : .username
        case .invite: focusedField = .username
        case .username: focusedField = mode == .signIn ? .password : .displayName
        case .displayName: focusedField = .password
        case .password, nil:
            focusedField = nil
            if canSubmit { submit() }
        }
    }

    private func submit() {
        let cleanUrl = serverUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanUsername = username.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanDisplay = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanInvite = inviteCode.trimmingCharacters(in: .whitespacesAndNewlines)
        let submittedMode = mode
        isSubmitting = true
        errorMessage = nil
        Task {
            do {
                switch submittedMode {
                case .signIn:
                    try await appModel.loginToServer(url: cleanUrl, username: cleanUsername, password: password)
                case .bootstrap:
                    try await appModel.bootstrapServer(
                        url: cleanUrl,
                        username: cleanUsername,
                        password: password,
                        displayName: cleanDisplay.isEmpty ? nil : cleanDisplay
                    )
                case .joinInvite:
                    try await appModel.registerOnServer(
                        url: cleanUrl,
                        inviteCode: cleanInvite,
                        username: cleanUsername,
                        password: password,
                        displayName: cleanDisplay.isEmpty ? nil : cleanDisplay
                    )
                }
                onConnected()
            } catch {
                if submittedMode == .signIn, await serverHasNoOwner(cleanUrl) {
                    errorMessage = "This server has no owner yet. Create one."
                    mode = .bootstrap
                } else {
                    errorMessage = AltingFormatters.errorMessage(error)
                }
            }
            isSubmitting = false
        }
    }

    private func serverHasNoOwner(_ serverUrl: String) async -> Bool {
        guard let base = URL(string: serverUrl) else { return false }
        let request = URLRequest(url: base.appendingPathComponent("health"), timeoutInterval: 5)
        guard let response = try? await URLSession.shared.data(for: request),
              let body = try? JSONSerialization.jsonObject(with: response.0) as? [String: Any],
              let bootstrapped = body["bootstrapped"] as? Bool
        else { return false }
        return !bootstrapped
    }
}
