import Foundation
import SwiftUI
#if os(macOS)
import AppKit
#elseif canImport(UIKit)
import UIKit
#endif

public enum ParsedBodySegment: Sendable {
    case richText(AttributedString)
    case codeBlock(language: String?, code: String)
    case quote(AttributedString)
}

@MainActor
public final class MarkdownBlockParser {
    public static let shared = MarkdownBlockParser()

    private static let maxCacheEntries = 2000
    private static let evictionBatchSize = 250
    private static let mentionRegex: NSRegularExpression? = try? NSRegularExpression(
        pattern: "(?<![A-Za-z0-9])@[a-z0-9_-]+"
    )

    private var cache: [String: [ParsedBodySegment]] = [:]
    private var insertionOrder: [String] = []

    private init() {}

    public func segments(for message: FfiMessage) -> [ParsedBodySegment] {
        let key = cacheKey(for: message)
        if let cached = cache[key] {
            return cached
        }
        let parsed = parse(message.body)
        store(parsed, forKey: key)
        return parsed
    }

    public func prewarm(_ messages: [FfiMessage]) {
        for message in messages {
            let key = cacheKey(for: message)
            if cache[key] == nil {
                store(parse(message.body), forKey: key)
            }
        }
    }

    private func cacheKey(for message: FfiMessage) -> String {
        "\(message.id):\(message.editedAt ?? 0):\(message.body.hashValue)"
    }

    private func store(_ segments: [ParsedBodySegment], forKey key: String) {
        if cache[key] == nil {
            if cache.count >= Self.maxCacheEntries {
                let evictCount = min(Self.evictionBatchSize, insertionOrder.count)
                for index in 0..<evictCount {
                    cache.removeValue(forKey: insertionOrder[index])
                }
                insertionOrder.removeFirst(evictCount)
            }
            insertionOrder.append(key)
        }
        cache[key] = segments
    }

    private func parse(_ rawBody: String) -> [ParsedBodySegment] {
        guard !rawBody.isEmpty else { return [] }

        let normalized = rawBody.replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
        let lines = normalized.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)

        var segments: [ParsedBodySegment] = []
        var richTextLines: [String] = []
        var quoteLines: [String] = []
        var codeLines: [String] = []
        var codeLanguage: String?
        var inCodeBlock = false

        func flushRichText() {
            while richTextLines.first?.trimmingCharacters(in: .whitespaces).isEmpty == true {
                richTextLines.removeFirst()
            }
            while richTextLines.last?.trimmingCharacters(in: .whitespaces).isEmpty == true {
                richTextLines.removeLast()
            }
            guard !richTextLines.isEmpty else { return }
            let joined = richTextLines.joined(separator: "\n")
            richTextLines.removeAll(keepingCapacity: true)
            segments.append(.richText(parseInlineMarkdown(joined, mentionFont: .body.weight(.semibold))))
        }

        func flushQuote() {
            guard !quoteLines.isEmpty else { return }
            let joined = quoteLines.joined(separator: "\n")
            quoteLines.removeAll(keepingCapacity: true)
            segments.append(.quote(parseInlineMarkdown(joined, mentionFont: .callout.weight(.semibold))))
        }

        for line in lines {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if inCodeBlock {
                if trimmed.hasPrefix("```") {
                    segments.append(.codeBlock(language: codeLanguage, code: codeLines.joined(separator: "\n")))
                    codeLines.removeAll(keepingCapacity: true)
                    codeLanguage = nil
                    inCodeBlock = false
                } else {
                    codeLines.append(line)
                }
                continue
            }

            if trimmed.hasPrefix("```") {
                flushRichText()
                flushQuote()
                let lang = String(trimmed.dropFirst(3)).trimmingCharacters(in: .whitespaces)
                codeLanguage = lang.isEmpty ? nil : lang
                inCodeBlock = true
                continue
            }

            if line.hasPrefix(">") {
                flushRichText()
                var stripped = String(line.dropFirst())
                if stripped.hasPrefix(" ") {
                    stripped.removeFirst()
                }
                quoteLines.append(stripped)
            } else {
                flushQuote()
                richTextLines.append(line)
            }
        }

        if inCodeBlock {
            segments.append(.codeBlock(language: codeLanguage, code: codeLines.joined(separator: "\n")))
        }
        flushQuote()
        flushRichText()

        return segments
    }

    private func parseInlineMarkdown(_ text: String, mentionFont: Font) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace
        )
        var attributed = (try? AttributedString(markdown: text, options: options)) ?? AttributedString(text)
        highlightMentions(in: &attributed, font: mentionFont)
        return attributed
    }

    private func highlightMentions(in attributed: inout AttributedString, font: Font) {
        guard let regex = Self.mentionRegex else { return }
        let plain = String(attributed.characters)
        let fullRange = NSRange(plain.startIndex..<plain.endIndex, in: plain)
        let matches = regex.matches(in: plain, options: [], range: fullRange)
        guard !matches.isEmpty else { return }

        var mentionStyle = AttributeContainer()
        mentionStyle.foregroundColor = .accentColor
        mentionStyle.font = font

        for match in matches {
            guard let stringRange = Range(match.range, in: plain),
                  let lower = AttributedString.Index(stringRange.lowerBound, within: attributed),
                  let upper = AttributedString.Index(stringRange.upperBound, within: attributed) else {
                continue
            }
            let attrRange = lower..<upper
            if attributed[attrRange].inlinePresentationIntent?.contains(.code) == true {
                continue
            }
            attributed[attrRange].mergeAttributes(mentionStyle)
        }
    }
}

public struct RichMessageBodyView: View {
    public let message: FfiMessage

    public init(message: FfiMessage) {
        self.message = message
    }

    public var body: some View {
        let segments = MarkdownBlockParser.shared.segments(for: message)
        VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(segments.enumerated()), id: \.offset) { _, segment in
                switch segment {
                case let .richText(attributed):
                    Text(attributed)
                        .font(.body)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)

                case let .codeBlock(language, code):
                    InlineCodeBlockView(language: language, code: code)

                case let .quote(attributed):
                    HStack(alignment: .top, spacing: 8) {
                        RoundedRectangle(cornerRadius: 1.5)
                            .fill(Color.accentColor.opacity(0.65))
                            .frame(width: 3)
                        Text(attributed)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.vertical, 3)
                    .padding(.horizontal, 8)
                    .background(quoteBackgroundColor, in: RoundedRectangle(cornerRadius: 6))
                }
            }
        }
    }

    private var quoteBackgroundColor: Color {
        #if os(macOS)
        Color(nsColor: .controlBackgroundColor).opacity(0.65)
        #else
        Color.secondary.opacity(0.08)
        #endif
    }
}

private struct InlineCodeBlockView: View {
    let language: String?
    let code: String

    @State private var copied = false

    private var headerLabel: String {
        if let language, !language.isEmpty {
            return language
        }
        return "code"
    }

    private var cardBackground: Color {
        #if os(macOS)
        Color(nsColor: .controlBackgroundColor)
        #else
        Color.secondary.opacity(0.08)
        #endif
    }

    private var headerBackground: Color {
        #if os(macOS)
        Color(nsColor: .windowBackgroundColor).opacity(0.55)
        #else
        Color.secondary.opacity(0.12)
        #endif
    }

    private var borderColor: Color {
        #if os(macOS)
        Color(nsColor: .separatorColor).opacity(0.6)
        #else
        Color.secondary.opacity(0.24)
        #endif
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Text(headerLabel)
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(.secondary)
                Spacer(minLength: 8)
                Button {
                    copyToPasteboard(code)
                    copied = true
                    Task {
                        try? await Task.sleep(for: .seconds(1.5))
                        copied = false
                    }
                } label: {
                    Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
                        .font(.caption2)
                        .foregroundStyle(copied ? Color.green : .secondary)
                        .labelStyle(AdaptiveHeaderLabelStyle())
                }
                .buttonStyle(.borderless)
                .expandedTouchTarget()
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(headerBackground)

            Divider()

            ScrollView(.horizontal, showsIndicators: true) {
                Text(code.isEmpty ? " " : code)
                    .font(.system(.caption, design: .monospaced))
                    .textSelection(.enabled)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
            }
        }
        .background(cardBackground, in: RoundedRectangle(cornerRadius: 8))
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .stroke(borderColor, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 8))
    }

    private func copyToPasteboard(_ text: String) {
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #elseif canImport(UIKit)
        UIPasteboard.general.string = text
        #endif
    }
}
