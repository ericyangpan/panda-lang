// AppKit/WebKit implementation of the three window_driver operations.
// The Panda caller owns the event loop. No application entry point lives here.
#import <AppKit/AppKit.h>
#import <WebKit/WebKit.h>

static NSString *local(NSString *key) {
    return [NSBundle.mainBundle localizedStringForKey:key value:nil table:nil];
}

typedef void (^Completion)(BOOL);

// These private objects are confined to the AppKit thread. Only delegate
// methods and UI actions need dynamic dispatch from the system.
@interface WindowEvent : NSObject
@property(nonatomic, direct, copy) NSString *value;
@property(nonatomic, direct, strong) NSURLRequest *request;
@property(nonatomic, direct, copy) Completion reply;
@property(nonatomic, direct) BOOL popup;
@property(nonatomic, direct) BOOL click;
@end
@implementation WindowEvent
@end

@interface WindowDriver : NSObject <NSWindowDelegate, WKNavigationDelegate, WKUIDelegate, NSToolbarDelegate> {
@private
    NSWindow *_window;
    WKWebView *_web;
    NSURL *_home;
    WindowEvent *_active;
    NSProgressIndicator *_progress;
    NSStackView *_errorView;
    NSTextField *_errorDetails;
    NSDate *_deadline;
    BOOL _testing;
    BOOL _failed;
    BOOL _finished;
    BOOL _closed;
    BOOL _inspecting;
}
@property(nonatomic, direct, strong) NSMutableArray<WindowEvent *> *events;
@end

static WindowDriver *driver;

@implementation WindowDriver
- (void)send:(NSString *)value {
    if (_closed) return;
    WindowEvent *event = [WindowEvent new];
    event.value = value;
    [self.events addObject:event];
}
- (void)dispatchButton:(id)sender { [self send:[sender representedObject]]; }
- (void)dispatchToolbar:(NSToolbarItem *)sender { [self send:sender.itemIdentifier]; }
- (void)retry:(id)sender { (void)sender; [self send:@"home"]; }
- (void)openHome:(id)sender { (void)sender; [self send:@"open_home"]; }
- (void)windowWillClose:(NSNotification *)notification {
    (void)notification;
    [self send:@"close"];
    _closed = YES;
}
- (void)addMenu:(NSMenu *)bar name:(NSString *)name commands:(NSArray<NSArray<NSString *> *> *)commands {
    NSMenuItem *parent = [bar addItemWithTitle:local(name) action:nil keyEquivalent:@""];
    NSMenu *menu = [[NSMenu alloc] initWithTitle:local(name)];
    parent.submenu = menu;
    for (NSArray *spec in commands) {
        BOOL standard = [spec[1] hasSuffix:@":"];
        SEL action = standard ? NSSelectorFromString(spec[1]) : @selector(dispatchButton:);
        NSMenuItem *item = [menu addItemWithTitle:local(spec[0]) action:action keyEquivalent:spec[2]];
        if (!standard) { item.target = self; item.representedObject = spec[1]; }
    }
}
- (void)menus:(NSString *)title {
    NSMenu *bar = [NSMenu new];
    [self addMenu:bar name:title commands:@[
        @[[NSString localizedStringWithFormat:local(@"About %@"), title], @"orderFrontStandardAboutPanel:", @""],
        @[[NSString localizedStringWithFormat:local(@"Hide %@"), title], @"hide:", @"h"],
        @[@"Hide Others", @"hideOtherApplications:", @""], @[@"Show All", @"unhideAllApplications:", @""],
        @[[NSString localizedStringWithFormat:local(@"Quit %@"), title], @"close", @"q"]]];
    [self addMenu:bar name:@"Edit" commands:@[
        @[@"Undo",@"undo:",@"z"], @[@"Redo",@"redo:",@"Z"], @[@"Cut",@"cut:",@"x"],
        @[@"Copy",@"copy:",@"c"], @[@"Paste",@"paste:",@"v"], @[@"Select All",@"selectAll:",@"a"]]];
    [self addMenu:bar name:@"View" commands:@[
        @[@"Back",@"back",@"["], @[@"Forward",@"forward",@"]"], @[@"Home",@"home",@"H"],
        @[@"Reload",@"reload",@"r"], @[@"Open Home in Browser",@"open_home",@""], @[@"Zoom In",@"zoom_in",@"="], @[@"Zoom Out",@"zoom_out",@"-"],
        @[@"Actual Size",@"zoom_reset",@"0"]]];
    [self addMenu:bar name:@"Window" commands:@[
        @[@"Minimize",@"performMiniaturize:",@"m"], @[@"Close",@"close",@"w"]]];
    NSApp.mainMenu = bar;
}
- (NSArray *)toolbarDefaultItemIdentifiers:(NSToolbar *)toolbar {
    (void)toolbar;
    return @[@"back", @"forward", NSToolbarFlexibleSpaceItemIdentifier, @"home", @"reload", @"open_home"];
}
- (NSArray *)toolbarAllowedItemIdentifiers:(NSToolbar *)toolbar {
    return [self toolbarDefaultItemIdentifiers:toolbar];
}
- (NSToolbarItem *)toolbar:(NSToolbar *)toolbar itemForItemIdentifier:(NSString *)key
    willBeInsertedIntoToolbar:(BOOL)insert {
    (void)toolbar; (void)insert;
    NSDictionary *symbols = @{@"back":@"chevron.left", @"forward":@"chevron.right",
                              @"home":@"house", @"reload":@"arrow.clockwise", @"open_home":@"safari"};
    if (!symbols[key]) return nil;
    NSToolbarItem *item = [[NSToolbarItem alloc] initWithItemIdentifier:key];
    item.label = item.toolTip = local([key isEqual:@"open_home"] ? @"Open Home in Browser" : key.capitalizedString);
    item.image = [NSImage imageWithSystemSymbolName:symbols[key] accessibilityDescription:item.label];
    item.target = self;
    item.action = @selector(dispatchToolbar:);
    return item;
}
- (BOOL)validateToolbarItem:(NSToolbarItem *)item {
    if ([item.itemIdentifier isEqual:@"back"]) return _web.canGoBack;
    if ([item.itemIdentifier isEqual:@"forward"]) return _web.canGoForward;
    return YES;
}
- (BOOL)setup:(NSString *)title host:(NSString *)host size:(NSSize)size minimum:(NSSize)minimum {
    NSURLComponents *origin = [NSURLComponents new];
    origin.scheme = @"https"; origin.host = host; origin.path = @"/";
    _home = origin.URL;
    if (!_home || ![_home.host isEqual:host]) return NO;
    self.events = [NSMutableArray new];
    _testing = [NSProcessInfo.processInfo.arguments containsObject:@"--check-webview"];
    NSApplication *app = NSApplication.sharedApplication;
    NSApplicationActivationPolicy policy = _testing ? NSApplicationActivationPolicyProhibited : NSApplicationActivationPolicyRegular;
    if (app.activationPolicy != policy) [app setActivationPolicy:policy];
    if (app.activationPolicy != policy) return NO;
    if (!_testing) [self menus:title];
    [app finishLaunching];
    NSUInteger style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                       NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable;
    NSRect rect = NSMakeRect(0, 0, size.width, size.height);
    NSWindow *window = [[NSWindow alloc] initWithContentRect:rect styleMask:style backing:NSBackingStoreBuffered defer:NO];
    _window = window;
    window.releasedWhenClosed = NO;
    window.delegate = self;
    window.title = title;
    window.contentMinSize = minimum;
    window.toolbarStyle = NSWindowToolbarStyleUnifiedCompact;
    NSToolbar *bar = [[NSToolbar alloc] initWithIdentifier:@"Navigation"];
    bar.delegate = self;
    bar.displayMode = NSToolbarDisplayModeIconOnly;
    window.toolbar = bar;

    WKWebViewConfiguration *config = [WKWebViewConfiguration new];
    config.preferences.javaScriptCanOpenWindowsAutomatically = NO;
    if (_testing) config.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
    _web = [[WKWebView alloc] initWithFrame:window.contentView.bounds configuration:config];
    _web.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    _web.navigationDelegate = self;
    if (!_testing) _web.UIDelegate = self;
    _web.allowsBackForwardNavigationGestures = YES;
    [window.contentView addSubview:_web];
    _progress = [NSProgressIndicator new];
    _progress.controlSize = NSControlSizeSmall;
    _progress.translatesAutoresizingMaskIntoConstraints = NO;
    _progress.hidden = YES;
    [window.contentView addSubview:_progress];
    NSTextField *heading = [NSTextField labelWithString:local(@"Unable to open the page")];
    heading.font = [NSFont preferredFontForTextStyle:NSFontTextStyleTitle2 options:@{}];
    _errorDetails = [NSTextField wrappingLabelWithString:@""];
    _errorDetails.alignment = NSTextAlignmentCenter;
    _errorDetails.textColor = NSColor.secondaryLabelColor;
    NSButton *retry = [NSButton buttonWithTitle:local(@"Try Again") target:self action:@selector(retry:)];
    NSButton *browser = [NSButton buttonWithTitle:local(@"Open in Browser") target:self action:@selector(openHome:)];
    NSStackView *buttons = [NSStackView stackViewWithViews:@[browser, retry]];
    _errorView = [NSStackView stackViewWithViews:@[heading, _errorDetails, buttons]];
    _errorView.orientation = NSUserInterfaceLayoutOrientationVertical;
    _errorView.spacing = 14;
    _errorView.hidden = YES;
    _errorView.translatesAutoresizingMaskIntoConstraints = NO;
    [window.contentView addSubview:_errorView];
    [NSLayoutConstraint activateConstraints:@[
        [_progress.topAnchor constraintEqualToAnchor:_web.topAnchor],
        [_progress.leadingAnchor constraintEqualToAnchor:_web.leadingAnchor],
        [_progress.trailingAnchor constraintEqualToAnchor:_web.trailingAnchor],
        [_errorDetails.widthAnchor constraintLessThanOrEqualToAnchor:_web.widthAnchor constant:-40],
        [_errorDetails.widthAnchor constraintLessThanOrEqualToConstant:400],
        [_errorView.centerXAnchor constraintEqualToAnchor:_web.centerXAnchor],
        [_errorView.centerYAnchor constraintEqualToAnchor:_web.centerYAnchor]]];
    if (_testing) {
        _deadline = [NSDate dateWithTimeIntervalSinceNow:40];
        return !window.isVisible && !_web.configuration.websiteDataStore.isPersistent;
    }
    [window center];
    [window setFrameAutosaveName:@"MainWindow"];
    [window makeKeyAndOrderFront:nil];
    [window makeFirstResponder:_web];
    [app activateIgnoringOtherApps:YES];
    return YES;
}

// Store the platform request locally until Panda consumes the projected origin.
- (void)enqueue:(NSURLRequest *)request click:(BOOL)click popup:(BOOL)popup reply:(Completion)reply {
    NSURL *url = request.URL;
    NSURLComponents *parts = [NSURLComponents componentsWithURL:url resolvingAgainstBaseURL:NO];
    NSString *host = url.host.lowercaseString;
    NSString *scheme = parts.scheme.lowercaseString;
    if (_closed || !host.length || host.length > 253 || !scheme.length || scheme.length > 32 ||
        (parts.port && (parts.port.integerValue <= 0 || parts.port.integerValue > 65535)) ||
        self.events.count >= 64) { reply(NO); return; }
    NSDictionary *fields = @{@"scheme":scheme, @"host":host, @"port":parts.port ?: @0,
        @"credentials":(parts.user != nil || parts.password != nil ? @YES : @NO), @"user_initiated":(click ? @YES : @NO), @"new_window":(popup ? @YES : @NO)};
    NSData *data = [NSJSONSerialization dataWithJSONObject:fields options:0 error:nil];
    if (!data || data.length > 4096) { reply(NO); return; }
    WindowEvent *event = [WindowEvent new];
    event.value = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    event.request = request;
    event.reply = reply;
    event.popup = popup;
    event.click = click;
    [self.events addObject:event];
}
- (void)webView:(WKWebView *)web decidePolicyForNavigationAction:(WKNavigationAction *)action
       decisionHandler:(void (^)(WKNavigationActionPolicy))decide {
    (void)web;
    if (action.targetFrame && !action.targetFrame.isMainFrame) { decide(WKNavigationActionPolicyAllow); return; }
    BOOL click = action.navigationType == WKNavigationTypeLinkActivated && action.sourceFrame.isMainFrame;
    [self enqueue:action.request click:click popup:!action.targetFrame reply:^(BOOL allow){
        decide(allow ? WKNavigationActionPolicyAllow : WKNavigationActionPolicyCancel);
    }];
}
- (void)webView:(WKWebView *)web decidePolicyForNavigationResponse:(WKNavigationResponse *)response
       decisionHandler:(void (^)(WKNavigationResponsePolicy))decide {
    (void)web;
    if (!response.isForMainFrame) { decide(WKNavigationResponsePolicyAllow); return; }
    if (!response.canShowMIMEType || !response.response.URL) {
        decide(WKNavigationResponsePolicyCancel);
        [self failure:[NSError errorWithDomain:NSURLErrorDomain code:NSURLErrorCannotDecodeContentData userInfo:nil]];
        return;
    }
    __weak WindowDriver *owner = self;
    [self enqueue:[NSURLRequest requestWithURL:response.response.URL] click:NO popup:NO reply:^(BOOL allow){
        if (!allow) {
            NSString *reason = local(@"This page redirected outside the app.");
            [owner failure:[NSError errorWithDomain:NSURLErrorDomain code:NSURLErrorRedirectToNonExistentLocation
                userInfo:@{NSLocalizedDescriptionKey:reason}]];
        }
        decide(allow ? WKNavigationResponsePolicyAllow : WKNavigationResponsePolicyCancel);
    }];
}
- (void)webView:(WKWebView *)web didStartProvisionalNavigation:(WKNavigation *)navigation {
    (void)navigation;
    web.hidden = NO; _errorView.hidden = YES;
    _progress.hidden = NO;
    [_progress startAnimation:nil];
}
- (void)webView:(WKWebView *)web didFinishNavigation:(WKNavigation *)navigation {
    (void)web; (void)navigation;
    [_progress stopAnimation:nil];
    _progress.hidden = YES;
    _finished = YES;
    [_window.toolbar validateVisibleItems];
}
- (void)failure:(NSError *)error {
    if ([error.domain isEqual:NSURLErrorDomain] && error.code == NSURLErrorCancelled) return;
    [_progress stopAnimation:nil];
    _progress.hidden = YES;
    _web.hidden = YES;
    _errorDetails.stringValue = error.localizedDescription ?: local(@"The web content process stopped. Reload the page to continue.");
    _errorView.hidden = NO;
    if (_testing) _failed = YES;
}
- (void)webView:(WKWebView *)web didFailNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    (void)web; (void)navigation; [self failure:error];
}
- (void)webView:(WKWebView *)web didFailProvisionalNavigation:(WKNavigation *)navigation withError:(NSError *)error {
    (void)web; (void)navigation; [self failure:error];
}
- (void)webViewWebContentProcessDidTerminate:(WKWebView *)web {
    (void)web; [self failure:nil];
}
- (void)webView:(WKWebView *)web runOpenPanelWithParameters:(WKOpenPanelParameters *)parameters
       initiatedByFrame:(WKFrameInfo *)frame completionHandler:(void (^)(NSArray<NSURL *> *))completion {
    (void)web;
    if (!frame.isMainFrame) { completion(nil); return; }
    NSOpenPanel *panel = [NSOpenPanel openPanel];
    panel.allowsMultipleSelection = parameters.allowsMultipleSelection;
    panel.canChooseDirectories = parameters.allowsDirectories;
    [panel beginSheetModalForWindow:_window completionHandler:^(NSModalResponse answer){
        completion(answer == NSModalResponseOK ? panel.URLs : nil);
    }];
}

- (void)checkReadiness {
    if (_deadline.timeIntervalSinceNow <= 0 || _window.isVisible) { _failed = YES; return; }
    if (!_finished || _web.loading || _inspecting ||
        ![_web.URL.scheme isEqual:@"https"] || ![_web.URL.host isEqual:_home.host] ||
        !_web.title.length) return;
    _inspecting = YES;
    NSString *script = @"document.readyState === 'complete' && "
        "Array.from(document.querySelectorAll('textarea,input:not([type=hidden]),[contenteditable=true],[role=textbox],button,[role=button]'))"
        ".some(el => {const r = el.getBoundingClientRect(); return !el.disabled && r.width>1 && r.height>1 && "
        "r.bottom>0 && r.right>0 && r.left<innerWidth && r.top<innerHeight && getComputedStyle(el).visibility==='visible'})";
    [_web evaluateJavaScript:script inFrame:nil inContentWorld:WKContentWorld.defaultClientWorld
        completionHandler:^(id ok, NSError *error){
            self->_inspecting = NO;
            if (!error && [ok isEqual:@YES] && !self->_closed) {
                self->_finished = NO;
                puts("PASS hidden WebKit, nonpersistent session, HTTPS origin, ready document, enabled control");
                [self send:@"close"];
            }
        }];
}
- (NSString *)nextEvent {
    if (_active) return nil;
    while (!self.events.count) {
        @autoreleasepool {
            if (_testing) [self checkReadiness];
            if (_failed || _closed) return nil;
            NSDate *until = [NSDate dateWithTimeIntervalSinceNow:_testing ? 0.10 : 0.25];
            NSEvent *event = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:until inMode:NSDefaultRunLoopMode dequeue:YES];
            if (event) [NSApp sendEvent:event];
            [NSApp updateWindows];
        }
    }
    _active = self.events.firstObject;
    [self.events removeObjectAtIndex:0];
    return _active.value;
}
- (BOOL)apply:(NSString *)action {
    WindowEvent *event = _active;
    _active = nil;
    if (event.reply) {
        BOOL allow = [action isEqual:@"allow"] && !event.popup;
        BOOL current = [action isEqual:@"current"] && event.popup;
        BOOL external = [action isEqual:@"external"] && event.click;
        event.reply(allow);
        if (current) [_web loadRequest:event.request];
        if (external && !_testing) [NSWorkspace.sharedWorkspace openURL:event.request.URL];
        if (_testing) printf("Panda navigation: %s\n", action.UTF8String);
        return allow || current || external || [action isEqual:@"block"];
    }
    if (event ? ![event.value isEqual:action] : ![action isEqual:@"home"]) return NO;
    if ([action isEqual:@"close"]) {
        _closed = YES;
        for (WindowEvent *pending in self.events) if (pending.reply) pending.reply(NO);
        [self.events removeAllObjects];
        _web.navigationDelegate = nil;
        _web.UIDelegate = nil;
        [_web stopLoading];
        _window.delegate = nil;
        [_window close];
        driver = nil;
    } else if ([action isEqual:@"home"] || ([action isEqual:@"reload"] && _web.hidden)) {
        [_web loadRequest:[NSURLRequest requestWithURL:_home]];
    } else if ([action isEqual:@"open_home"]) {
        if (!_testing) [NSWorkspace.sharedWorkspace openURL:_home];
    } else if ([action isEqual:@"reload"]) [_web reload];
    else if ([action isEqual:@"back"]) [_web goBack];
    else if ([action isEqual:@"forward"]) [_web goForward];
    else if ([action isEqual:@"zoom_in"]) _web.pageZoom = MIN(2.5, _web.pageZoom + 0.1);
    else if ([action isEqual:@"zoom_out"]) _web.pageZoom = MAX(0.5, _web.pageZoom - 0.1);
    else if ([action isEqual:@"zoom_reset"]) _web.pageZoom = 1;
    else return NO;
    return YES;
}
@end

static NSString *string(const uint8_t *bytes, size_t count) {
    return [[NSString alloc] initWithBytes:bytes length:count encoding:NSUTF8StringEncoding];
}

int panda_window_open(const uint8_t *title, size_t titleSize, const uint8_t *host, size_t hostSize,
                      int64_t width, int64_t height, int64_t minWidth, int64_t minHeight) {
    @autoreleasepool {
        if (!NSThread.isMainThread || driver || !titleSize || titleSize > 256 || !hostSize || hostSize > 253 ||
            minWidth < 320 || minHeight < 240 || width < minWidth || height < minHeight ||
            width > 8192 || height > 8192) return 1;
        WindowDriver *instance = [WindowDriver new];
        if (![instance setup:string(title, titleSize) host:string(host, hostSize)
                       size:NSMakeSize(width, height) minimum:NSMakeSize(minWidth, minHeight)]) return 1;
        driver = instance;
        return 0;
    }
}

int panda_window_poll(uint8_t *out, size_t capacity, size_t *written) {
    @autoreleasepool {
        if (!NSThread.isMainThread || !driver) return 1;
        NSData *data = [[driver nextEvent] dataUsingEncoding:NSUTF8StringEncoding];
        if (!data.length || data.length > capacity) return 1;
        memcpy(out, data.bytes, data.length);
        *written = data.length;
        return 0;
    }
}

int panda_window_apply(const uint8_t *bytes, size_t length) {
    @autoreleasepool {
        if (!NSThread.isMainThread || !driver || length > 32) return 1;
        WindowDriver *instance = driver;
        return [instance apply:string(bytes, length)] ? 0 : 1;
    }
}
