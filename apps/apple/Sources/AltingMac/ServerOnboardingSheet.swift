import AltingKit
import SwiftUI

struct ServerOnboardingSheet: View {
    enum Mode: String, CaseIterable, Identifiable {
        case signIn = "Sign In"
        case bootstrap = "Bootstrap New Server"
        case joinInvite = "Join with Invite"

        var id: String { rawValue }
    }

    @Bindable var appModel: AppModel
    @Environment(\.dismiss) private var dismiss

    @State private var mode: Mode = .signIn
    @State private var serverUrl = "http://127.0.0.1:8080"
    @State private var inviteCode = ""
    @State private var username = ""
    @State private var displayName = ""
    @State private var password = ""
    @State private var isSubmitting = false
    @State private var errorMessage: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            AltingSheetHeader(
                title: "Connect to Server",
                subtitle: "Sign in to an existing workspace, bootstrap a new server, or join with an invite."
            ) {
                dismiss()
            }

            AltingSegmentedTabs(
                options: [
                    (.signIn, "Sign In"),
                    (.bootstrap, "Bootstrap"),
                    (.joinInvite, "Invite Code"),
                ],
                selection: $mode
            )

            VStack(alignment: .leading, spacing: 12) {
                AltingField("Server URL") {
                    AltingTextInput(prompt: "https://... or paste invite link", text: $serverUrl)
                        .onChange(of: serverUrl) { _, newValue in
                            applyInviteLinkIfPresent(newValue)
                        }
                }

                if mode == .joinInvite {
                    AltingField("Invite Code") {
                        AltingTextInput(prompt: "alt_inv_... or paste invite link", text: $inviteCode)
                            .onChange(of: inviteCode) { _, newValue in
                                applyInviteLinkIfPresent(newValue)
                            }
                    }
                }

                AltingField("Username") {
                    AltingTextInput(prompt: "e.g. alice", text: $username)
                }

                if mode != .signIn {
                    AltingField("Display Name") {
                        AltingTextInput(prompt: "Optional", text: $displayName)
                    }
                }

                AltingField("Password") {
                    AltingSecureInput(prompt: "Password", text: $password)
                }
            }

            if let errorMessage {
                Text(errorMessage)
                    .font(.system(size: 12.5))
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
            }

            HStack(spacing: 8) {
                Spacer()

                Button("Cancel") {
                    dismiss()
                }
                .buttonStyle(AltingSecondaryButtonStyle())
                .keyboardShortcut(.cancelAction)

                Button {
                    submit()
                } label: {
                    if isSubmitting {
                        ProgressView()
                            .controlSize(.small)
                            .frame(minWidth: 72)
                    } else {
                        Text(submitLabel)
                    }
                }
                .buttonStyle(AltingPrimaryButtonStyle())
                .keyboardShortcut(.defaultAction)
                .disabled(!canSubmit || isSubmitting)
            }
        }
        .padding(20)
        .frame(width: 420)
        .background(AltingTheme.sheetBackground)
    }

    private var submitLabel: String {
        switch mode {
        case .signIn:
            return "Sign In"
        case .bootstrap:
            return "Bootstrap & Sign In"
        case .joinInvite:
            return "Join Server"
        }
    }

    private var canSubmit: Bool {
        let hasUrl = !serverUrl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let hasUser = !username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let hasPass = !password.isEmpty
        let hasInvite = mode != .joinInvite || !inviteCode.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return hasUrl && hasUser && hasPass && hasInvite
    }

    private func applyInviteLinkIfPresent(_ raw: String) {
        guard let parsed = AltingFormatters.parseInviteLink(raw) else { return }
        if serverUrl != parsed.serverUrl {
            serverUrl = parsed.serverUrl
        }
        if inviteCode != parsed.inviteCode {
            inviteCode = parsed.inviteCode
        }
        if mode != .joinInvite {
            mode = .joinInvite
        }
        errorMessage = nil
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
                    try await appModel.loginToServer(
                        url: cleanUrl,
                        username: cleanUsername,
                        password: password
                    )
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
                dismiss()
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
