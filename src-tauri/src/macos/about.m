// Native macOS standard About panel invoked from the tray menu on the AppKit main thread.
#import <AppKit/AppKit.h>

void pico_show_about(const char *name, const char *version, const char *credits,
                     const uint8_t *icon_bytes, size_t icon_len) {
    @autoreleasepool {
        NSMutableDictionary<NSAboutPanelOptionKey, id> *options = [NSMutableDictionary dictionary];
        NSString *appName = (name && name[0]) ? [NSString stringWithUTF8String:name] : nil;
        if (appName.length) {
            options[NSAboutPanelOptionApplicationName] = appName;
        }
        NSString *appVersion = (version && version[0]) ? [NSString stringWithUTF8String:version] : nil;
        if (appVersion.length) {
            options[NSAboutPanelOptionApplicationVersion] = appVersion;
            // Suppress duplicate "(build)" when CFBundleVersion matches the marketing version.
            options[NSAboutPanelOptionVersion] = @"";
        }
        NSString *creditsText = (credits && credits[0]) ? [NSString stringWithUTF8String:credits] : nil;
        if (creditsText.length) {
            NSMutableParagraphStyle *style = [NSMutableParagraphStyle new];
            style.alignment = NSTextAlignmentCenter;
            NSDictionary *attrs = @{
                NSFontAttributeName : [NSFont systemFontOfSize:11],
                NSForegroundColorAttributeName : NSColor.secondaryLabelColor,
                NSParagraphStyleAttributeName : style,
            };
            options[NSAboutPanelOptionCredits] =
                [[NSAttributedString alloc] initWithString:creditsText attributes:attrs];
        }
        if (icon_bytes && icon_len > 0) {
            NSData *data = [NSData dataWithBytes:icon_bytes length:icon_len];
            NSImage *icon = [[NSImage alloc] initWithData:data];
            if (icon) {
                icon.size = NSMakeSize(128, 128);
                options[NSAboutPanelOptionApplicationIcon] = icon;
            }
        }
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        [NSApp activateIgnoringOtherApps:YES];
#pragma clang diagnostic pop
        [NSApp orderFrontStandardAboutPanelWithOptions:options];
    }
}
