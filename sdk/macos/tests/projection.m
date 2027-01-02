// Exercise the same WebKit request queue as the application without a display.
#import "../window.m"
#include <assert.h>

static void project(NSString *address, BOOL click, BOOL popup, NSDictionary *expected) {
    WindowDriver *window = [WindowDriver new];
    window.events = [NSMutableArray new];
    NSURL *url = [NSURL URLWithString:address];
    assert(url);
    __block NSUInteger denials = 0;
    [window enqueue:[NSURLRequest requestWithURL:url] click:click popup:popup reply:^(BOOL allow) {
        assert(!allow);
        denials++;
    }];
    if (expected) {
        assert(window.events.count == 1 && denials == 0);
        NSString *wire = [window nextEvent];
        NSData *data = [wire dataUsingEncoding:NSUTF8StringEncoding];
        NSDictionary *fields = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
        assert([fields isEqual:expected]);
        for (NSString *key in @[@"credentials", @"new_window", @"user_initiated"]) {
            assert(CFGetTypeID((__bridge CFTypeRef)fields[key]) == CFBooleanGetTypeID());
        }
        assert([window apply:@"block"]);
    }
    assert(window.events.count == 0 && denials == 1);
}

int main(void) {
    @autoreleasepool {
        project(@"https://CHAT.EXAMPLE.ORG/a?q=private#frag", NO, NO,
                @{@"scheme":@"https", @"host":@"chat.example.org", @"port":@0,
                  @"credentials":@NO, @"user_initiated":@NO, @"new_window":@NO});
        project(@"https://user:secret@chat.example.org:443/private?key=example", YES, YES,
                @{@"scheme":@"https", @"host":@"chat.example.org", @"port":@443,
                  @"credentials":@YES, @"user_initiated":@YES, @"new_window":@YES});
        project(@"https://example.org:8443/", YES, NO,
                @{@"scheme":@"https", @"host":@"example.org", @"port":@8443,
                  @"credentials":@NO, @"user_initiated":@YES, @"new_window":@NO});
        project(@"https://example.org:0/", YES, YES, nil);
        project(@"https://example.org:65536/", YES, YES, nil);
        project(@"about:blank", NO, NO, nil);
        project(@"data:text/plain,test", YES, NO, nil);
        project(@"file:///tmp/example", YES, NO, nil);
        puts("Origin fields, JSON booleans and navigation completions passed");
    }
}
