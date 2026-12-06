import SwiftUI

extension View {
    /// Grows a compact control's hit area to roughly 44pt on touch devices without changing its layout.
    /// No-op on macOS, where pointer targets can stay tight.
    public func expandedTouchTarget(horizontal: CGFloat = 8, vertical: CGFloat = 14) -> some View {
        #if os(iOS)
        self
            .padding(.horizontal, horizontal)
            .padding(.vertical, vertical)
            .contentShape(Rectangle())
            .padding(.horizontal, -horizontal)
            .padding(.vertical, -vertical)
        #else
        self
        #endif
    }
}

/// A header action label (e.g. "Copy") that drops its title at accessibility text sizes,
/// where the title would otherwise wrap letter by letter next to the block's header text.
public struct AdaptiveHeaderLabelStyle: LabelStyle {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        if dynamicTypeSize.isAccessibilitySize {
            Label(configuration).labelStyle(.iconOnly)
        } else {
            Label(configuration).labelStyle(.titleAndIcon).lineLimit(1)
        }
    }
}
