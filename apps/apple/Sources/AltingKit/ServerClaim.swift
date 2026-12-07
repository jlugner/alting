import Foundation

public enum ServerClaim {
    public static let unclaimedSignInMessage = "this server has no owner yet; create one"

    /// True only when `GET /api/v1/auth/bootstrap` returns `{"bootstrapped": false}`.
    public static func isUnclaimed(serverUrl: String) async -> Bool {
        let trimmed = serverUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        let base = trimmed.hasSuffix("/") ? String(trimmed.dropLast()) : trimmed
        guard let url = URL(string: base + "/api/v1/auth/bootstrap") else {
            return false
        }

        var request = URLRequest(url: url, timeoutInterval: 3)
        request.httpMethod = "GET"
        request.cachePolicy = .reloadIgnoringLocalCacheData

        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 3
        configuration.timeoutIntervalForResource = 3
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        let session = URLSession(configuration: configuration)

        let unclaimed: Bool
        do {
            let (data, response) = try await session.data(for: request)
            unclaimed = bootstrapFlagIsFalse(data: data, response: response)
        } catch {
            unclaimed = false
        }
        session.finishTasksAndInvalidate()
        return unclaimed
    }

    private static func bootstrapFlagIsFalse(data: Data, response: URLResponse) -> Bool {
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            return false
        }
        let raw: Any
        do {
            raw = try JSONSerialization.jsonObject(with: data)
        } catch {
            return false
        }
        guard
            let object = raw as? [String: Any],
            let bootstrapped = jsonBool(object["bootstrapped"])
        else {
            return false
        }
        return bootstrapped == false
    }

    private static func jsonBool(_ value: Any?) -> Bool? {
        guard let number = value as? NSNumber else { return nil }
        if CFGetTypeID(number as CFTypeRef) != CFBooleanGetTypeID() {
            return nil
        }
        return number.boolValue
    }
}
