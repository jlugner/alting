import AltingKit
import SwiftUI
import UIKit

struct PrincipalAvatarView: View {
    let principal: FfiPrincipal
    var size: CGFloat = 32
    var workspace: WorkspaceStore? = nil
    var overrideImage: UIImage? = nil

    private static let humanGradients: [(Color, Color)] = [
        (Color(red: 0.30, green: 0.66, blue: 0.98), Color(red: 0.14, green: 0.44, blue: 0.88)),
        (Color(red: 0.24, green: 0.78, blue: 0.67), Color(red: 0.10, green: 0.56, blue: 0.49)),
        (Color(red: 0.54, green: 0.44, blue: 0.97), Color(red: 0.35, green: 0.24, blue: 0.81)),
        (Color(red: 0.98, green: 0.56, blue: 0.24), Color(red: 0.85, green: 0.35, blue: 0.14)),
        (Color(red: 0.95, green: 0.38, blue: 0.55), Color(red: 0.78, green: 0.20, blue: 0.42)),
        (Color(red: 0.34, green: 0.78, blue: 0.44), Color(red: 0.16, green: 0.57, blue: 0.28)),
    ]

    private var gradient: LinearGradient {
        let pair: (Color, Color)
        switch principal.kind {
        case .agent:
            pair = (Color(red: 0.65, green: 0.42, blue: 0.98), Color(red: 0.44, green: 0.23, blue: 0.84))
        case .system:
            pair = (Color(red: 0.55, green: 0.59, blue: 0.65), Color(red: 0.36, green: 0.40, blue: 0.46))
        case .human:
            let hash = Self.stableHash(principal.handle.isEmpty ? principal.id : principal.handle)
            pair = Self.humanGradients[hash % Self.humanGradients.count]
        }
        return LinearGradient(colors: [pair.0, pair.1], startPoint: .topLeading, endPoint: .bottomTrailing)
    }

    private static func stableHash(_ text: String) -> Int {
        var hash: UInt64 = 5381
        for byte in text.utf8 {
            hash = ((hash &<< 5) &+ hash) &+ UInt64(byte)
        }
        return Int(hash % UInt64(Int.max))
    }

    /// Humans are circles; bots and system principals are rounded squares.
    private var shape: AnyShape {
        principal.kind == .human
            ? AnyShape(Circle())
            : AnyShape(RoundedRectangle(cornerRadius: size * 0.30, style: .continuous))
    }

    var body: some View {
        Group {
            if let image = overrideImage ?? workspace?.avatarImage(for: principal) {
                Image(uiImage: image)
                    .resizable()
                    .scaledToFill()
            } else {
                ZStack {
                    gradient
                    switch principal.kind {
                    case .agent:
                        Image(systemName: "cpu")
                            .font(.system(size: size * 0.44, weight: .semibold))
                    case .system:
                        Image(systemName: "gearshape.fill")
                            .font(.system(size: size * 0.44, weight: .semibold))
                    case .human:
                        Text(AltingFormatters.initials(for: AltingFormatters.principalLabel(principal)))
                            .font(.system(size: size * 0.38, weight: .bold, design: .rounded))
                    }
                }
                .foregroundStyle(.white)
            }
        }
        .frame(width: size, height: size)
        .clipShape(shape)
        .overlay(shape.stroke(Color.primary.opacity(0.10), lineWidth: 0.5))
        .accessibilityHidden(true)
    }
}

/// Avatar with a small status dot in the bottom-trailing corner.
struct StatusAvatarView: View {
    let principal: FfiPrincipal
    let size: CGFloat
    let workspace: WorkspaceStore?
    let statusColor: Color

    var body: some View {
        PrincipalAvatarView(principal: principal, size: size, workspace: workspace)
            .overlay(alignment: .bottomTrailing) {
                Circle()
                    .fill(statusColor)
                    .frame(width: max(7, size * 0.3), height: max(7, size * 0.3))
                    .overlay(Circle().stroke(Color(uiColor: .systemBackground), lineWidth: 2))
                    .offset(x: 2, y: 2)
            }
    }
}

struct PrincipalKindBadge: View {
    let kind: FfiPrincipalKind

    var body: some View {
        switch kind {
        case .agent:
            badge("BOT", tint: .purple)
        case .system:
            badge("SYS", tint: .secondary)
        case .human:
            EmptyView()
        }
    }

    private func badge(_ text: String, tint: Color) -> some View {
        Text(text)
            .font(.system(size: 9, weight: .heavy, design: .rounded))
            .tracking(0.4)
            .padding(.horizontal, 5)
            .padding(.vertical, 2)
            .background(tint.opacity(0.15), in: Capsule())
            .foregroundStyle(tint)
    }
}

struct UnreadBadge: View {
    let count: Int

    var body: some View {
        Text(count > 99 ? "99+" : "\(count)")
            .font(.caption2.weight(.bold))
            .monospacedDigit()
            .foregroundStyle(.white)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(Color.accentColor, in: Capsule())
            .accessibilityLabel("\(count) unread")
    }
}

struct WorkspaceTile: View {
    let server: SavedServer
    var size: CGFloat = 30
    var status: FfiConnectionStatus? = nil

    var body: some View {
        Text(AltingFormatters.workspaceInitials(for: server))
            .font(.system(size: size * 0.4, weight: .bold, design: .rounded))
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background(
                LinearGradient(
                    colors: [Color.accentColor, Color.accentColor.opacity(0.72)],
                    startPoint: .topLeading,
                    endPoint: .bottomTrailing
                ),
                in: RoundedRectangle(cornerRadius: size * 0.28, style: .continuous)
            )
            .overlay(alignment: .bottomTrailing) {
                if let status {
                    Circle()
                        .fill(AltingFormatters.connectionColor(status))
                        .frame(width: size * 0.3, height: size * 0.3)
                        .overlay(Circle().stroke(Color(uiColor: .systemBackground), lineWidth: 2))
                        .offset(x: 3, y: 3)
                }
            }
    }
}

struct ReactionFlowLayout: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxWidth = proposal.width ?? .infinity
        var currentX: CGFloat = 0
        var currentY: CGFloat = 0
        var rowHeight: CGFloat = 0
        var maxRowWidth: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if currentX > 0 && currentX + size.width > maxWidth {
                maxRowWidth = max(maxRowWidth, currentX - spacing)
                currentX = 0
                currentY += rowHeight + spacing
                rowHeight = 0
            }
            currentX += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }

        maxRowWidth = max(maxRowWidth, max(0, currentX - spacing))
        return CGSize(width: proposal.width ?? maxRowWidth, height: currentY + rowHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var currentX = bounds.minX
        var currentY = bounds.minY
        var rowHeight: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if currentX > bounds.minX && currentX + size.width > bounds.maxX {
                currentX = bounds.minX
                currentY += rowHeight + spacing
                rowHeight = 0
            }
            subview.place(at: CGPoint(x: currentX, y: currentY), proposal: ProposedViewSize(size))
            currentX += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
    }
}

/// Monospaced, horizontally scrollable code card with a copy button.
struct SnippetCard: View {
    let title: String
    let subtitle: String
    let code: String

    @State private var didCopy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.subheadline.weight(.semibold))
                    Text(subtitle)
                        .font(.caption)
                        .foregroundStyle(Color.secondary)
                }
                Spacer()
                Button {
                    AltingFormatters.copyToClipboard(code)
                    didCopy = true
                    Task {
                        try? await Task.sleep(for: .seconds(2))
                        didCopy = false
                    }
                } label: {
                    Label(didCopy ? "Copied" : "Copy", systemImage: didCopy ? "checkmark" : "doc.on.doc")
                        .font(.caption.weight(.semibold))
                        .contentTransition(.symbolEffect(.replace))
                }
                .buttonStyle(.bordered)
                .buttonBorderShape(.capsule)
                .controlSize(.small)
                .sensoryFeedback(.success, trigger: didCopy) { _, new in new }
            }

            ScrollView(.horizontal, showsIndicators: false) {
                Text(code)
                    .font(.system(.caption, design: .monospaced))
                    .textSelection(.enabled)
                    .padding(12)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(uiColor: .tertiarySystemFill), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
    }
}

/// A pill describing what agents in the current channel are doing right now.
struct ActivityPill: View {
    let text: String

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "sparkles")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.purple)
                .symbolEffect(.pulse)
            Text(text)
                .font(.caption.weight(.medium))
                .foregroundStyle(Color.secondary)
                .lineLimit(1)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(.regularMaterial, in: Capsule())
        .overlay(Capsule().stroke(Color.purple.opacity(0.25), lineWidth: 0.5))
        .accessibilityElement(children: .combine)
    }
}
