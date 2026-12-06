import Foundation
import Network

/// Minimal HTTP/1.1 request parsing and response building for the loopback automation server.
/// Mirrors the parser in AltingMac/AutomationServer.swift so both apps speak the same protocol.
enum AutomationHTTP {
    struct Request: Sendable {
        let method: String
        let path: String
        let queryItems: [URLQueryItem]
        let body: Data

        func queryValue(_ name: String) -> String? {
            queryItems.first(where: { $0.name == name })?.value
        }
    }

    enum ParseResult {
        case needMoreData
        case invalid(String)
        case parsed(Request)
    }

    static func parse(_ buffer: Data) -> ParseResult {
        let separator = Data([0x0D, 0x0A, 0x0D, 0x0A])
        let altSeparator = Data([0x0A, 0x0A])

        guard let headerRange = buffer.range(of: separator) ?? buffer.range(of: altSeparator) else {
            return .needMoreData
        }
        guard let headerString = String(data: buffer[..<headerRange.lowerBound], encoding: .utf8) else {
            return .invalid("Invalid UTF-8 in HTTP headers")
        }

        let lines = headerString
            .replacingOccurrences(of: "\r\n", with: "\n")
            .split(separator: "\n", omittingEmptySubsequences: false)
        guard let requestLine = lines.first, !requestLine.isEmpty else {
            return .invalid("Missing request line")
        }
        let requestParts = requestLine.split(separator: " ", omittingEmptySubsequences: true)
        guard requestParts.count >= 2 else {
            return .invalid("Malformed request line")
        }

        var contentLength = 0
        for line in lines.dropFirst() {
            guard let colon = line.firstIndex(of: ":") else { continue }
            let key = line[..<colon].trimmingCharacters(in: .whitespaces).lowercased()
            let value = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
            if key == "content-length", let parsed = Int(value), parsed >= 0 {
                contentLength = parsed
            }
        }

        let bodyStart = headerRange.upperBound
        guard buffer.count >= bodyStart + contentLength else {
            return .needMoreData
        }

        let rawTarget = String(requestParts[1])
        let components = URLComponents(string: "http://127.0.0.1" + rawTarget)
        return .parsed(Request(
            method: String(requestParts[0]).uppercased(),
            path: components?.path ?? rawTarget,
            queryItems: components?.queryItems ?? [],
            body: Data(buffer[bodyStart..<(bodyStart + contentLength)])
        ))
    }

    static func response(status: Int, body: Data, contentType: String = "application/json") -> Data {
        var header = "HTTP/1.1 \(status) \(reasonPhrase(status))\r\n"
        header += "Content-Type: \(contentType)\r\n"
        header += "Content-Length: \(body.count)\r\n"
        header += "Connection: close\r\n\r\n"
        var data = Data(header.utf8)
        data.append(body)
        return data
    }

    static func json(status: Int = 200, _ object: [String: Any]) -> Data {
        let body = (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]))
            ?? Data("{\"ok\":false,\"error\":\"Failed to serialize JSON response\"}".utf8)
        return response(status: status, body: body)
    }

    static func error(status: Int, _ message: String) -> Data {
        json(status: status, ["ok": false, "error": message])
    }

    static func sendAndClose(_ connection: NWConnection, _ data: Data) {
        connection.send(content: data, completion: .contentProcessed { _ in
            connection.cancel()
        })
    }

    private static func reasonPhrase(_ status: Int) -> String {
        switch status {
        case 200: return "OK"
        case 400: return "Bad Request"
        case 404: return "Not Found"
        case 501: return "Not Implemented"
        default: return "Internal Server Error"
        }
    }
}
