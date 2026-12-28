// Native macOS traffic light alignment for Pico's unified top bar.
// Measures standard NSWindow button geometry for the running macOS version and
// keeps the buttons vertically centered across resize, appearance, title, and
// fullscreen transitions without disturbing native fullscreen behavior.
#import <AppKit/AppKit.h>
#import <objc/runtime.h>

typedef struct {
    double close_origin_y;
    double close_width;
    double close_height;
    double button_spacing;
} PicoTrafficLightMetrics;

static const void *kPicoTitlebarGuardKey = &kPicoTitlebarGuardKey;

@interface PicoTitlebarGuard : NSObject
@property (nonatomic, weak) NSWindow *window;
@property (nonatomic, assign) double x;
@property (nonatomic, assign) double targetH;
@property (nonatomic, assign) double buttonY;
@property (nonatomic, assign) double spacing;
@property (nonatomic, assign) BOOL applying;
@property (nonatomic, assign) BOOL asyncScheduled;
@end

@implementation PicoTitlebarGuard

- (void)applyNow {
    NSWindow *w = self.window;
    if (!w || self.applying || (w.styleMask & NSWindowStyleMaskFullScreen) != 0) {
        return;
    }
    NSButton *close = [w standardWindowButton:NSWindowCloseButton];
    NSButton *mini  = [w standardWindowButton:NSWindowMiniaturizeButton];
    NSButton *zoom  = [w standardWindowButton:NSWindowZoomButton];
    if (!close || !mini || !zoom) {
        return;
    }
    NSView *titlebar = close.superview;
    NSView *container = titlebar.superview;
    if (!titlebar || !container) {
        return;
    }

    double targetY = w.frame.size.height - self.targetH;
    BOOL needContainer = fabs(container.frame.size.height - self.targetH) > 0.25 ||
                         fabs(container.frame.origin.y - targetY) > 0.25;
    NSButton *buttons[3] = { close, mini, zoom };
    BOOL needButtons = NO;
    for (int i = 0; i < 3; i++) {
        NSRect r = buttons[i].frame;
        double tx = self.x + i * self.spacing;
        if (fabs(r.origin.x - tx) > 0.25 || fabs(r.origin.y - self.buttonY) > 0.25) {
            needButtons = YES;
            break;
        }
    }
    if (!needContainer && !needButtons) {
        return;
    }

    self.applying = YES;
    if (needContainer) {
        NSRect tbr = container.frame;
        tbr.size.height = self.targetH;
        tbr.origin.y = targetY;
        container.frame = tbr;
    }
    for (int i = 0; i < 3; i++) {
        NSRect r = buttons[i].frame;
        double tx = self.x + i * self.spacing;
        if (fabs(r.origin.x - tx) > 0.25 || fabs(r.origin.y - self.buttonY) > 0.25) {
            r.origin.x = tx;
            r.origin.y = self.buttonY;
            [buttons[i] setFrameOrigin:r.origin];
        }
    }
    self.applying = NO;
}

- (void)scheduleApply {
    [self applyNow];
    if (self.asyncScheduled) {
        return;
    }
    self.asyncScheduled = YES;
    __weak typeof(self) weakSelf = self;
    dispatch_async(dispatch_get_main_queue(), ^{
        PicoTitlebarGuard *strongSelf = weakSelf;
        if (!strongSelf) {
            return;
        }
        strongSelf.asyncScheduled = NO;
        [strongSelf applyNow];
    });
}

- (void)handleNotification:(NSNotification *)note {
    (void)note;
    [self scheduleApply];
}

- (void)dealloc {
    [[NSNotificationCenter defaultCenter] removeObserver:self];
}

@end

static PicoTrafficLightMetrics measure_on_main(void) {
    PicoTrafficLightMetrics m = { 6.0, 12.0, 12.0, 20.0 };
    @autoreleasepool {
        NSWindowStyleMask mask = NSWindowStyleMaskTitled |
                                 NSWindowStyleMaskClosable |
                                 NSWindowStyleMaskMiniaturizable |
                                 NSWindowStyleMaskResizable |
                                 NSWindowStyleMaskFullSizeContentView;
        NSWindow *probe = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 200, 100)
                                                      styleMask:mask
                                                        backing:NSBackingStoreBuffered
                                                          defer:YES];
        probe.releasedWhenClosed = NO;
        probe.titlebarAppearsTransparent = YES;
        probe.titleVisibility = NSWindowTitleHidden;
        NSButton *close = [probe standardWindowButton:NSWindowCloseButton];
        NSButton *mini  = [probe standardWindowButton:NSWindowMiniaturizeButton];
        if (close && mini) {
            NSRect cr = close.frame;
            NSRect mr = mini.frame;
            double spacing = mr.origin.x - cr.origin.x;
            if (cr.size.width > 0.0 && cr.size.height > 0.0 && spacing > 0.0) {
                m.close_origin_y = cr.origin.y;
                m.close_width = cr.size.width;
                m.close_height = cr.size.height;
                m.button_spacing = spacing;
            }
        }
        [probe close];
    }
    return m;
}

PicoTrafficLightMetrics pico_measure_traffic_lights(void) {
    if ([NSThread isMainThread]) {
        return measure_on_main();
    }
    __block PicoTrafficLightMetrics m = { 6.0, 12.0, 12.0, 20.0 };
    dispatch_sync(dispatch_get_main_queue(), ^{
        m = measure_on_main();
    });
    return m;
}

static void install_guard_on_main(NSWindow *window, double x, double target_h, double button_y,
                                  double spacing) {
    if (!window) {
        return;
    }
    PicoTitlebarGuard *existing = objc_getAssociatedObject(window, kPicoTitlebarGuardKey);
    if (existing) {
        existing.x = x;
        existing.targetH = target_h;
        existing.buttonY = button_y;
        existing.spacing = spacing;
        [existing scheduleApply];
        return;
    }

    NSButton *close = [window standardWindowButton:NSWindowCloseButton];
    NSView *container = close.superview.superview;
    if (!close || !container) {
        return;
    }

    PicoTitlebarGuard *guard = [PicoTitlebarGuard new];
    guard.window = window;
    guard.x = x;
    guard.targetH = target_h;
    guard.buttonY = button_y;
    guard.spacing = spacing;
    objc_setAssociatedObject(window, kPicoTitlebarGuardKey, guard, OBJC_ASSOCIATION_RETAIN_NONATOMIC);

    container.postsFrameChangedNotifications = YES;
    close.postsFrameChangedNotifications = YES;

    NSNotificationCenter *nc = [NSNotificationCenter defaultCenter];
    [nc addObserver:guard
           selector:@selector(handleNotification:)
               name:NSViewFrameDidChangeNotification
             object:container];
    [nc addObserver:guard
           selector:@selector(handleNotification:)
               name:NSViewFrameDidChangeNotification
             object:close];
    [nc addObserver:guard
           selector:@selector(handleNotification:)
               name:NSWindowDidResizeNotification
             object:window];
    [nc addObserver:guard
           selector:@selector(handleNotification:)
               name:NSWindowDidEndLiveResizeNotification
             object:window];
    [nc addObserver:guard
           selector:@selector(handleNotification:)
               name:NSWindowDidExitFullScreenNotification
             object:window];
    [nc addObserver:guard
           selector:@selector(handleNotification:)
               name:NSWindowDidBecomeKeyNotification
             object:window];
    [nc addObserver:guard
           selector:@selector(handleNotification:)
               name:NSWindowDidDeminiaturizeNotification
             object:window];

    [guard scheduleApply];
}

void pico_install_titlebar_guard(void *ns_window, double x, double target_h, double button_y,
                                 double spacing) {
    if (!ns_window) {
        return;
    }
    NSWindow *window = (__bridge NSWindow *)ns_window;
    if ([NSThread isMainThread]) {
        install_guard_on_main(window, x, target_h, button_y, spacing);
        return;
    }
    dispatch_async(dispatch_get_main_queue(), ^{
        install_guard_on_main(window, x, target_h, button_y, spacing);
    });
}

void pico_reapply_traffic_lights(void *ns_window) {
    if (!ns_window) {
        return;
    }
    NSWindow *window = (__bridge NSWindow *)ns_window;
    void (^run)(void) = ^{
        PicoTitlebarGuard *guard = objc_getAssociatedObject(window, kPicoTitlebarGuardKey);
        if (guard) {
            [guard scheduleApply];
        }
    };
    if ([NSThread isMainThread]) {
        run();
    } else {
        dispatch_async(dispatch_get_main_queue(), run);
    }
}
