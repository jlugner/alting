import Foundation

public enum ServerClaim {
    public static let unclaimedSignInMessage = "This server has no owner yet."

    /// Replaces a failed sign-in message when `GET /health` reports `bootstrapped == false`.
    public static func signInFailureMessage(serverUrl: String, loginError: String) async -> String {
        guard let bootstrapped = await bootstrapped(serverUrl: serverUrl) else {
            return loginError
        }
        return bootstrapped ? loginError : unclaimedSignInMessage
    }

    static func bootstrapped(serverUrl: String) async -> Bool? {
        let trimmed = serverUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        guard var components = URLComponents(string: trimmed),
              let scheme = components.scheme,
              scheme == "http" || scheme == "https",
              components.host != nil
        else {
            return nil
        }
        components.path = "/health"
        components.query = nil
        components.fragment = nil
        guard let url = components.url else { return nil }

        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.timeoutInterval = 3
        do {
            let (data, response) = try await URLSession.shared.data(for: request)
            guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
                return nil
            }
            let json = try JSONSerialization.jsonObject(with: data) as? [String: Any]
            return json?["bootstrapped"] as? Bool
        } catch {
            return nil
        }
    }
}
