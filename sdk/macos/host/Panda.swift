import Foundation

// Only origin information crosses the process boundary. Never pass a URL,
// cookies, page text or a query string to the helper, even on its command line.
struct Event: Encodable, Hashable, Sendable {
    let event: String
    let scheme: String
    let host: String
    let port: Int
    let credentials: Bool
    let userInitiated: Bool
    let newWindow: Bool

    static let launch = Event(event: "launch", scheme: "", host: "", port: 0,
                              credentials: false, userInitiated: false, newWindow: false)

    static func navigation(_ url: URL, click: Bool, popup: Bool) -> Self? {
        guard let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let host = url.host, host.utf8.count <= 253, let scheme = parts.scheme,
              scheme.utf8.count <= 32, parts.port != 0 else { return nil }
        return Self(event: "navigate", scheme: scheme.lowercased(), host: host.lowercased(),
                    port: parts.port ?? 0, credentials: parts.user != nil || parts.password != nil,
                    userInitiated: click, newWindow: popup)
    }
}

struct Launch: Decodable, Sendable {
    let title: String
    let host: String
    var home: URL? {
        var url = URLComponents()
        url.scheme = "https"
        url.host = host
        url.path = "/"
        return url.url
    }
    let width, height, minWidth, minHeight: Int
}

enum Action: String, Decodable, Sendable {
    case allow, current, external, block
}

private struct Decision: Decodable { let action: Action }

enum CoreError: Error { case invalidResponse }

// The helper implements a single request per process. Serialize launches off
// the UI thread and keep a small cache of identical, pure policy decisions.
actor Panda {
    private let executable: URL
    private let queue = DispatchQueue(label: "dev.dotpanda.webview.core")
    private var decisions: [Event: Action] = [:]

    init(executable: URL = Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/PandaApp")) {
        self.executable = executable
    }

    func launch() async throws -> Launch {
        let setup: Launch = try await call(.launch)
        guard !setup.title.isEmpty, setup.minWidth >= 320, setup.minWidth <= setup.width,
              setup.minHeight >= 240, setup.minHeight <= setup.height,
              setup.width <= 8192, setup.height <= 8192,
              let home = setup.home, try await action(home) == .allow else { throw CoreError.invalidResponse }
        return setup
    }

    func action(_ url: URL, click: Bool = false, popup: Bool = false) async throws -> Action {
        guard let event = Event.navigation(url, click: click, popup: popup) else { return .block }
        if let cached = decisions[event] { return cached }
        let result: Decision = try await call(event)
        if decisions.count >= 64 { decisions.removeAll(keepingCapacity: true) }
        decisions[event] = result.action
        return result.action
    }

    private func call<T: Decodable & Sendable>(_ event: Event) async throws -> T {
        let path = executable
        return try await withCheckedThrowingContinuation { continuation in
            queue.async {
                continuation.resume(with: Result { try Self.exchange(event, at: path) })
            }
        }
    }

    private static func exchange<T: Decodable>(_ event: Event, at executable: URL) throws -> T {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        let payload = try encoder.encode(event)
        let process = Process()
        let input = Pipe(), output = Pipe()
        process.executableURL = executable
        process.environment = [:]
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        try process.run()
        let timeout = DispatchWorkItem { if process.isRunning { process.terminate() } }
        DispatchQueue.global().asyncAfter(deadline: .now() + 5, execute: timeout)
        defer {
            timeout.cancel()
            if process.isRunning {
                process.terminate()
                process.waitUntilExit()
            }
        }
        let writer = input.fileHandleForWriting
        _ = fcntl(writer.fileDescriptor, F_SETNOSIGPIPE, 1)
        do {
            defer { try? writer.close() }
            try writer.write(contentsOf: payload)
        }
        var reply = Data()
        while let chunk = try output.fileHandleForReading.read(upToCount: 4097), !chunk.isEmpty {
            reply.append(chunk)
            guard reply.count <= 4096 else { throw CoreError.invalidResponse }
        }
        process.waitUntilExit()
        guard process.terminationReason == .exit, process.terminationStatus == 0,
              !reply.isEmpty else { throw CoreError.invalidResponse }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return try decoder.decode(T.self, from: reply)
    }
}
