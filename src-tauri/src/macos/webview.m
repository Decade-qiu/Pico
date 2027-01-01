#import <WebKit/WebKit.h>

// WebKit has no public API to close a page whose WKWebView outlives its window.
@interface WKWebView (PicoPageClose)
- (void)_close;
@end

// Both callbacks run on the main thread. Only one main window can be releasing.
static __weak WKWebView *releasingView;

void pico_prepare_webview_release(void *webview) {
    releasingView = (__bridge WKWebView *)webview;
}

void pico_finish_webview_release(void) {
    __weak WKWebView *oldView = releasingView;
    releasingView = nil;
    // Tauri delivers Destroyed before Wry drops and detaches the view. Let
    // normal teardown finish first. Writing Tools can keep a detached view
    // alive after a text selection, along with its entire WebContent process.
    dispatch_async(dispatch_get_main_queue(), ^{
        WKWebView *view = oldView;
        if (view && !view.window && !view.superview && [view respondsToSelector:@selector(_close)]) {
            [view _close];
        }
    });
}
