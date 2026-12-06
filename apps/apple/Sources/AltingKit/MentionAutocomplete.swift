import Foundation

public struct ActiveMentionQuery: Equatable, Sendable {
    public let query: String
    public let tokenRange: Range<String.Index>

    public init(query: String, tokenRange: Range<String.Index>) {
        self.query = query
        self.tokenRange = tokenRange
    }

    public var tokenText: String {
        "@\(query)"
    }
}

public enum MentionAutocomplete {
    private static let allowedPrefixChars: Set<Character> = ["(", "[", "{", "\""]

    public static func detectActiveMention(in text: String) -> ActiveMentionQuery? {
        var idx = text.endIndex
        while idx > text.startIndex {
            let prev = text.index(before: idx)
            let ch = text[prev]
            if isHandleQueryChar(ch) {
                idx = prev
                continue
            }
            if ch == "@" {
                if prev == text.startIndex {
                    return ActiveMentionQuery(
                        query: String(text[idx..<text.endIndex]),
                        tokenRange: prev..<text.endIndex
                    )
                }
                let beforeAt = text[text.index(before: prev)]
                if beforeAt.isWhitespace || beforeAt.isNewline || allowedPrefixChars.contains(beforeAt) {
                    return ActiveMentionQuery(
                        query: String(text[idx..<text.endIndex]),
                        tokenRange: prev..<text.endIndex
                    )
                }
                return nil
            }
            return nil
        }
        return nil
    }

    public static func applyMention(handle: String, to text: String, mention: ActiveMentionQuery) -> String {
        let trimmed = handle.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanHandle = trimmed.hasPrefix("@") ? String(trimmed.dropFirst()) : trimmed
        guard !cleanHandle.isEmpty else { return text }
        var updated = text
        updated.replaceSubrange(mention.tokenRange, with: "@\(cleanHandle) ")
        return updated
    }

    private static func isHandleQueryChar(_ ch: Character) -> Bool {
        ch.isLetter || ch.isNumber || ch == "-" || ch == "_" || ch == "."
    }
}
