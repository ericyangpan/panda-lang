import Foundation

// Invoke the exact Swift transport and Panda native helper without starting WebKit.
@main
struct PolicyTests {
    static func main() async throws {
        let helper = URL(fileURLWithPath: CommandLine.arguments[1])
        let app = Panda(executable: helper)
        let window = try await app.launch()
        guard let home = window.home else { throw CoreError.invalidResponse }
        let host = window.host
        func check(_ value: String, _ expected: Action, click: Bool = false, popup: Bool = false) async throws {
            guard let url = URL(string: value) else { fatalError("invalid test fixture") }
            let result = try await app.action(url, click: click, popup: popup)
            guard result == expected else { fatalError("wanted \(expected), received \(result) for \(value)") }
        }

        try await check(home.absoluteString, .allow)
        try await check("https://\(host.uppercased()):443/a?k=v#fragment", .allow)
        try await check("https://\(host)/popup", .current, click: true, popup: true)
        try await check("https://\(host)/another", .allow)
        try await check("https://\(host).example.org/", .block)
        try await check("https://other.example/", .block)
        try await check("https://other.example/", .external, click: true)
        try await check("https://other.example/path", .external, click: true, popup: true)
        for address in ["https://\(host):0/", "https://\(host):8080/", "https://\(host)@example.org/",
                        "https://name@\(host)/", "https://:value@\(host)/", "http://\(host)/",
                        "file:///tmp/example", "data:text/plain,test", "javascript:void(0)", "about:blank"] {
            try await check(address, .block, click: true)
        }

        let url = URL(string: "https://alice:secret@\(host)/private?q=token#fragment")!
        let event = Event.navigation(url, click: true, popup: false)!
        let bytes = try JSONEncoder().encode(event)
        let wire = String(decoding: bytes, as: UTF8.self)
        guard event.credentials, !["alice", "secret", "private", "token", "fragment"].contains(where: wire.contains)
            else { fatalError("unexpected URL data in the request") }
        do {
            _ = try await Panda(executable: helper.appendingPathComponent("missing")).launch()
            fatalError("a missing helper must stop startup")
        } catch {}
        print("Swift URL projection, origin policy, native transport and missing helper passed")
    }
}
