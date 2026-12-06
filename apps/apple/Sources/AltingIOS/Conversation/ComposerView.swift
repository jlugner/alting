import AltingKit
import PhotosUI
import SwiftUI

/// Message composer shared by channels and threads: @mentions, attachments, and sending.
struct ConversationComposer: View {
    let workspace: WorkspaceStore
    let uiState: IOSUiState
    let threadRootId: String?
    let placeholder: String
    let isDisabled: Bool
    @Binding var draft: String
    let focusTick: UInt64

    @State private var attachments: [PendingAttachment] = []
    @State private var isSending = false
    @State private var sendError: String?
    @State private var dismissedMentionToken: String?
    @State private var showPhotoPicker = false
    @State private var showFileImporter = false
    @State private var photoSelection: [PhotosPickerItem] = []
    @State private var sendCount = 0
    @FocusState private var isFocused: Bool

    private var activeMention: ActiveMentionQuery? {
        MentionAutocomplete.detectActiveMention(in: draft)
    }

    private var mentionSuggestions: [FfiPrincipal] {
        guard let activeMention, dismissedMentionToken != activeMention.tokenText else { return [] }
        return workspace.mentionCandidates(matching: activeMention.query)
    }

    private var canSend: Bool {
        !isDisabled && !isSending
            && (!draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachments.isEmpty)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !mentionSuggestions.isEmpty {
                MentionSuggestionList(suggestions: mentionSuggestions, workspace: workspace) { principal in
                    accept(principal)
                } onDismiss: {
                    dismissedMentionToken = activeMention?.tokenText
                }
                .transition(.move(edge: .bottom).combined(with: .opacity))
            }

            if let sendError {
                Label(sendError, systemImage: "exclamationmark.circle.fill")
                    .font(.caption)
                    .foregroundStyle(.red)
                    .padding(.horizontal, 6)
            }

            VStack(alignment: .leading, spacing: 0) {
                if !attachments.isEmpty {
                    attachmentStrip
                }

                HStack(alignment: .bottom, spacing: 8) {
                    attachMenu

                    TextField(placeholder, text: $draft, axis: .vertical)
                        .lineLimit(1...6)
                        .focused($isFocused)
                        .disabled(isDisabled)
                        .padding(.vertical, 9)
                        .submitLabel(.return)
                        .accessibilityIdentifier(threadRootId == nil ? "composer.channel" : "composer.thread")

                    Button(action: send) {
                        Group {
                            if isSending {
                                ProgressView()
                                    .tint(.white)
                            } else {
                                Image(systemName: "arrow.up")
                                    .font(.system(size: 15, weight: .bold))
                            }
                        }
                        .foregroundStyle(.white)
                        .frame(width: 32, height: 32)
                        .background(canSend ? Color.accentColor : Color.secondary.opacity(0.35), in: Circle())
                    }
                    .disabled(!canSend)
                    .padding(.bottom, 4)
                    .animation(.easeOut(duration: 0.15), value: canSend)
                    .accessibilityLabel("Send")
                    .sensoryFeedback(.impact(weight: .light), trigger: sendCount)
                }
                .padding(.leading, 6)
                .padding(.trailing, 5)
            }
            .background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 22, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 22, style: .continuous)
                    .stroke(isFocused ? Color.accentColor.opacity(0.45) : Color.primary.opacity(0.06), lineWidth: 1)
            )
            .contentShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
            .onTapGesture {
                // The whole capsule focuses the field, not just its single text line.
                if !isDisabled { isFocused = true }
            }
        }
        .animation(.spring(duration: 0.28), value: mentionSuggestions.map(\.id))
        .animation(.spring(duration: 0.28), value: attachments.map(\.id))
        .onChange(of: activeMention?.tokenText) { _, newValue in
            if newValue != dismissedMentionToken {
                dismissedMentionToken = nil
            }
        }
        .onChange(of: focusTick) { _, _ in
            isFocused = true
        }
        .photosPicker(isPresented: $showPhotoPicker, selection: $photoSelection, maxSelectionCount: 10, matching: .any(of: [.images, .videos]))
        .onChange(of: photoSelection) { _, items in
            guard !items.isEmpty else { return }
            photoSelection = []
            Task {
                for item in items {
                    if let loaded = await AttachmentIntake.fromPhotoItem(item) {
                        attachments.append(loaded)
                    }
                }
                isFocused = true
            }
        }
        .fileImporter(isPresented: $showFileImporter, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            if case .success(let urls) = result {
                attachments.append(contentsOf: urls.compactMap(AttachmentIntake.fromFileURL))
                isFocused = true
            }
        }
    }

    private var attachMenu: some View {
        Menu {
            Button {
                showPhotoPicker = true
            } label: {
                Label("Photo Library", systemImage: "photo.on.rectangle")
            }
            Button {
                showFileImporter = true
            } label: {
                Label("Files", systemImage: "folder")
            }
            Button {
                let pasted = AttachmentIntake.fromPasteboard()
                if pasted.isEmpty {
                    sendError = "The clipboard has no images."
                } else {
                    attachments.append(contentsOf: pasted)
                }
            } label: {
                Label("Paste Image", systemImage: "doc.on.clipboard")
            }
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 16, weight: .semibold))
                .foregroundStyle(Color.secondary)
                .frame(width: 32, height: 32)
                .background(Color(uiColor: .tertiarySystemFill), in: Circle())
        }
        .disabled(isDisabled)
        .padding(.bottom, 4)
        .accessibilityLabel("Add Attachment")
    }

    private var attachmentStrip: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(attachments) { item in
                    ZStack(alignment: .topTrailing) {
                        Group {
                            if let thumbnail = item.thumbnail {
                                Image(uiImage: thumbnail)
                                    .resizable()
                                    .scaledToFill()
                                    .frame(width: 64, height: 64)
                            } else {
                                VStack(spacing: 4) {
                                    Image(systemName: AttachmentIntake.iconName(for: item))
                                        .font(.title3)
                                        .foregroundStyle(Color.accentColor)
                                    Text(item.filename)
                                        .font(.system(size: 9, weight: .medium))
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                    Text(item.formattedSize)
                                        .font(.system(size: 8))
                                        .foregroundStyle(Color.secondary)
                                }
                                .padding(4)
                                .frame(width: 96, height: 64)
                                .background(Color(uiColor: .tertiarySystemFill))
                            }
                        }
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))

                        Button {
                            attachments.removeAll { $0.id == item.id }
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .symbolRenderingMode(.palette)
                                .foregroundStyle(.white, Color.black.opacity(0.6))
                                .font(.system(size: 20))
                        }
                        .offset(x: 6, y: -6)
                        .accessibilityLabel("Remove \(item.filename)")
                    }
                    .transition(.scale.combined(with: .opacity))
                }
            }
            .padding(.horizontal, 10)
            .padding(.top, 12)
            .padding(.bottom, 4)
        }
    }

    private func accept(_ principal: FfiPrincipal) {
        guard let activeMention else { return }
        draft = MentionAutocomplete.applyMention(handle: principal.handle, to: draft, mention: activeMention)
        dismissedMentionToken = nil
    }

    private func send() {
        let body = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        let toSend = attachments
        guard canSend, let channelId = workspace.selectedChannelId else { return }

        draft = ""
        dismissedMentionToken = nil
        isSending = true
        sendError = nil
        sendCount += 1
        Task {
            do {
                let blocks = try await AttachmentIntake.upload(toSend, workspace: workspace, channelId: channelId)
                try await workspace.sendMessage(body: body, threadRootId: threadRootId, blocks: blocks)
                attachments.removeAll { sent in toSend.contains(where: { $0.id == sent.id }) }
            } catch {
                sendError = AltingFormatters.errorMessage(error)
                if draft.isEmpty {
                    draft = body
                }
            }
            isSending = false
        }
    }
}

private struct MentionSuggestionList: View {
    let suggestions: [FfiPrincipal]
    let workspace: WorkspaceStore
    let onSelect: (FfiPrincipal) -> Void
    let onDismiss: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Mention")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(Color.secondary)
                Spacer()
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(Color.secondary)
                        .frame(width: 28, height: 28)
                }
                .accessibilityLabel("Dismiss Suggestions")
            }
            .padding(.leading, 14)
            .padding(.trailing, 6)
            .padding(.top, 4)

            ScrollView {
                VStack(spacing: 0) {
                    ForEach(suggestions, id: \.id) { principal in
                        Button {
                            onSelect(principal)
                        } label: {
                            HStack(spacing: 10) {
                                PrincipalAvatarView(principal: principal, size: 28, workspace: workspace)
                                VStack(alignment: .leading, spacing: 1) {
                                    HStack(spacing: 5) {
                                        Text(AltingFormatters.principalLabel(principal))
                                            .font(.subheadline.weight(.medium))
                                            .foregroundStyle(Color.primary)
                                        PrincipalKindBadge(kind: principal.kind)
                                    }
                                    Text("@\(principal.handle)")
                                        .font(.caption)
                                        .foregroundStyle(Color.secondary)
                                }
                                Spacer()
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 7)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Mention @\(principal.handle)")
                    }
                }
            }
            .frame(maxHeight: 220)
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.bottom, 6)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).stroke(Color.primary.opacity(0.08), lineWidth: 0.5))
        .shadow(color: .black.opacity(0.1), radius: 14, y: 4)
    }
}
