import UIKit

/// Walks the live accessibility tree (UIKit views and SwiftUI-hosted elements) so agents can
/// read what is on screen and activate controls by label without synthesising touches.
@MainActor
enum AccessibilityWalker {
    struct Element {
        let object: NSObject
        let label: String
        let value: String
        let identifier: String
        let traits: UIAccessibilityTraits
        let frame: CGRect

        var isInteractive: Bool {
            traits.contains(.button) || traits.contains(.link) || traits.contains(.adjustable)
                || traits.contains(.searchField) || traits.contains(.keyboardKey)
                || isTextInput
        }

        var isTextInput: Bool {
            object is UITextField || object is UITextView
        }

        var json: [String: Any] {
            var traitNames: [String] = []
            let known: [(UIAccessibilityTraits, String)] = [
                (.button, "button"), (.link, "link"), (.header, "header"), (.searchField, "search_field"),
                (.image, "image"), (.selected, "selected"), (.staticText, "text"), (.adjustable, "adjustable"),
                (.notEnabled, "disabled"), (.tabBar, "tab_bar"), (.updatesFrequently, "updates_frequently"),
            ]
            for (trait, name) in known where traits.contains(trait) {
                traitNames.append(name)
            }
            if isTextInput {
                traitNames.append("text_input")
            }
            var json: [String: Any] = [
                "label": label,
                "traits": traitNames,
                "frame": [
                    "x": Double(frame.minX.rounded()), "y": Double(frame.minY.rounded()),
                    "width": Double(frame.width.rounded()), "height": Double(frame.height.rounded()),
                ],
            ]
            if !value.isEmpty { json["value"] = value }
            if !identifier.isEmpty { json["identifier"] = identifier }
            return json
        }
    }

    static func collect(in windows: [UIWindow]) -> [Element] {
        var elements: [Element] = []
        var visited = Set<ObjectIdentifier>()
        let screenBounds = windows.first?.screen.bounds ?? .zero

        func visit(_ object: NSObject, depth: Int) {
            guard depth < 80, visited.insert(ObjectIdentifier(object)).inserted else { return }
            if let view = object as? UIView, view.isHidden || view.alpha <= 0.01 {
                return
            }
            if object.accessibilityElementsHidden {
                return
            }

            if object.isAccessibilityElement {
                let frame = object.accessibilityFrame
                if frame.intersects(screenBounds) {
                    elements.append(Element(
                        object: object,
                        label: object.accessibilityLabel ?? "",
                        value: object.accessibilityValue ?? "",
                        identifier: (object as? UIAccessibilityIdentification)?.accessibilityIdentifier ?? "",
                        traits: object.accessibilityTraits,
                        frame: frame
                    ))
                }
                return
            }

            if let children = object.accessibilityElements as? [NSObject], !children.isEmpty {
                children.forEach { visit($0, depth: depth + 1) }
                return
            }
            let count = object.accessibilityElementCount()
            if count != NSNotFound && count > 0 {
                for index in 0..<count {
                    if let child = object.accessibilityElement(at: index) as? NSObject {
                        visit(child, depth: depth + 1)
                    }
                }
                return
            }
            if let view = object as? UIView {
                view.subviews.forEach { visit($0, depth: depth + 1) }
            }
        }

        for window in windows {
            visit(window, depth: 0)
        }
        return elements
    }
}
