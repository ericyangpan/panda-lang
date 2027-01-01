import AppKit
import WebKit

@MainActor
final class Browser: NSObject, WKNavigationDelegate, WKUIDelegate {
    let window: NSWindow
    let web: WKWebView
    let home: URL
    private let core: Panda
    private let progress = NSProgressIndicator()
    private let notice = NSStackView()
    private let reason = NSTextField(wrappingLabelWithString: "")
    private var observer: NSKeyValueObservation?

    init(setup: Launch, core: Panda) throws {
        guard let url = setup.home else { throw CoreError.invalidResponse }
        self.home = url
        self.core = core
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .default()
        configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
        web = WKWebView(frame: .zero, configuration: configuration)
        let frame = NSRect(x: 0, y: 0, width: setup.width, height: setup.height)
        window = NSWindow(contentRect: frame, styleMask: [.titled, .resizable, .miniaturizable, .closable],
                          backing: .buffered, defer: false)
        super.init()
        window.isReleasedWhenClosed = false
        window.title = setup.title
        window.contentMinSize = NSSize(width: setup.minWidth, height: setup.minHeight)
        window.center()
        window.setFrameAutosaveName("Main")
        window.toolbarStyle = .unifiedCompact
        let toolbar = NSToolbar(identifier: "Navigation")
        toolbar.delegate = self
        toolbar.displayMode = .iconOnly
        window.toolbar = toolbar
        web.navigationDelegate = self
        web.uiDelegate = self
        web.allowsBackForwardNavigationGestures = true
        let content = NSView(frame: frame)
        window.contentView = content
        web.frame = content.bounds
        web.autoresizingMask = [.width, .height]
        content.addSubview(web)
        installStatusUI(in: content)
        observer = web.observe(\.estimatedProgress, options: .new) { [weak self] _, _ in
            Task { @MainActor in
                guard let self else { return }
                self.progress.doubleValue = self.web.estimatedProgress
            }
        }
    }

    private func installStatusUI(in content: NSView) {
        progress.isIndeterminate = false
        progress.maxValue = 1
        progress.controlSize = .small
        progress.isHidden = true
        progress.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(progress)

        let icon = NSImageView(image: NSImage(systemSymbolName: "wifi.exclamationmark", accessibilityDescription: nil) ?? NSImage())
        icon.symbolConfiguration = .init(pointSize: 36, weight: .regular)
        icon.contentTintColor = .secondaryLabelColor
        let heading = NSTextField(labelWithString: String(localized: "Unable to open the page"))
        heading.font = .preferredFont(forTextStyle: .title2)
        reason.alignment = .center
        reason.textColor = .secondaryLabelColor
        let retry = NSButton(title: String(localized: "Try Again"), target: self, action: #selector(goHome))
        retry.bezelStyle = .rounded
        let browser = NSButton(title: String(localized: "Open in Browser"), target: self,
                               action: #selector(openInBrowser))
        notice.orientation = .vertical
        notice.spacing = 12
        notice.isHidden = true
        notice.translatesAutoresizingMaskIntoConstraints = false
        for item in [icon, heading, reason, NSStackView(views: [browser, retry])] {
            notice.addArrangedSubview(item)
        }
        content.addSubview(notice)
        NSLayoutConstraint.activate([
            progress.leadingAnchor.constraint(equalTo: web.leadingAnchor),
            progress.trailingAnchor.constraint(equalTo: web.trailingAnchor),
            progress.topAnchor.constraint(equalTo: web.topAnchor),
            reason.widthAnchor.constraint(lessThanOrEqualToConstant: 380),
            reason.widthAnchor.constraint(lessThanOrEqualTo: content.widthAnchor, constant: -32),
            notice.centerXAnchor.constraint(equalTo: web.centerXAnchor),
            notice.centerYAnchor.constraint(equalTo: web.centerYAnchor)
        ])
    }

    @objc func goHome() { web.load(URLRequest(url: home)) }
    @objc func back() { web.goBack() }
    @objc func forward() { web.goForward() }
    @objc func refresh() {
        if web.url != nil && notice.isHidden { web.reload() } else { goHome() }
    }
    @objc func openInBrowser() { NSWorkspace.shared.open(home) }
    @objc func zoomIn() { web.pageZoom = min(web.pageZoom + 0.1, 2.5) }
    @objc func zoomOut() { web.pageZoom = max(web.pageZoom - 0.1, 0.5) }
    @objc func actualSize() { web.pageZoom = 1 }

    private func failure(_ message: String) {
        progress.isHidden = true
        web.isHidden = true
        reason.stringValue = message
        notice.isHidden = false
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        // A top-level policy is not a filter for the site's subresources.
        if action.targetFrame?.isMainFrame == false { return .allow }
        guard let url = action.request.url else { return .cancel }
        let click = action.navigationType == .linkActivated && action.sourceFrame.isMainFrame
        do {
            switch try await core.action(url, click: click, popup: action.targetFrame == nil) {
            case .allow: return .allow
            case .current: webView.load(action.request)
            case .external: NSWorkspace.shared.open(url)
            case .block: break
            }
        } catch {
            failure(String(localized: "The app could not verify this link."))
        }
        return .cancel
    }

    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        guard response.isForMainFrame else { return .allow }
        guard let url = response.response.url, (try? await core.action(url)) == .allow else {
            failure(String(localized: "This page redirected outside the app."))
            return .cancel
        }
        guard response.canShowMIMEType else {
            progress.isHidden = true
            return .cancel
        }
        return .allow
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        progress.isHidden = false
        notice.isHidden = true
        web.isHidden = false
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        progress.isHidden = true
        window.toolbar?.validateVisibleItems()
    }

    private func failedNavigation(_ error: Error) {
        let issue = error as NSError
        if issue.domain == NSURLErrorDomain && issue.code == NSURLErrorCancelled { return }
        failure(issue.localizedDescription)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        failedNavigation(error)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        failedNavigation(error)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        failure(String(localized: "The web content process stopped. Reload the page to continue."))
    }

    func webView(_ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters,
                 initiatedByFrame frame: WKFrameInfo) async -> [URL]? {
        guard frame.isMainFrame else { return nil }
        let picker = NSOpenPanel()
        picker.allowsMultipleSelection = parameters.allowsMultipleSelection
        picker.canChooseDirectories = parameters.allowsDirectories
        return await picker.beginSheetModal(for: window) == .OK ? picker.urls : nil
    }
}
