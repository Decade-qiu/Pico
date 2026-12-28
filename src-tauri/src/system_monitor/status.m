// Called only through with_inner_tray_icon on the AppKit main thread.
#import <AppKit/AppKit.h>

static NSArray *regions;
static NSPopover *summary;
static NSTextField *caption;
static NSImage *original;

static CGFloat drawText(NSString *s, CGFloat w, CGFloat centerX, CGFloat centerY, CGFloat size) {
    NSFont *font = [NSFont monospacedDigitSystemFontOfSize:size weight:NSFontWeightMedium];
    NSMutableDictionary *attrs =
        [@{NSFontAttributeName : font, NSForegroundColorAttributeName : NSColor.blackColor} mutableCopy];
    NSSize measured = [s sizeWithAttributes:attrs];
    if (measured.width > w - 4) {
        attrs[NSFontAttributeName] = [NSFont monospacedDigitSystemFontOfSize:size * (w - 4) / measured.width
                                                                      weight:NSFontWeightMedium];
        measured = [s sizeWithAttributes:attrs];
    }
    // Preserve the column center after trimming its outside padding. Move both
    // lines inward together for wider readings such as 100% and 100°C.
    CGFloat inset = 2 + measured.width / 2;
    centerX = MAX(inset, MIN(centerX, w - inset));
    [s drawAtPoint:NSMakePoint(centerX - measured.width / 2, centerY - measured.height / 2)
        withAttributes:attrs];
    return centerX;
}

// AppKit can draw a status template several times per update. Rasterize only
// changed columns and keep just the last visible set at the window's scale.
static NSBitmapImageRep *bitmap(CGFloat width, CGFloat scale) {
    NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                    pixelsWide:width * scale
                                                                    pixelsHigh:22 * scale
                                                                 bitsPerSample:8
                                                               samplesPerPixel:4
                                                                      hasAlpha:YES
                                                                      isPlanar:NO
                                                                colorSpaceName:NSDeviceRGBColorSpace
                                                                   bytesPerRow:0
                                                                  bitsPerPixel:0];
    if (!rep)
        return nil;
    rep.size = NSMakeSize(width, 22);
    return rep;
}

static NSBitmapImageRep *metricImage(NSDictionary *part, CGFloat width, CGFloat scale, CGFloat centerX) {
    NSBitmapImageRep *rep = bitmap(width, scale);
    if (!rep)
        return nil;
    NSGraphicsContext *context = [NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
    if (!context)
        return nil;
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = context;
    NSRectFillUsingOperation(NSMakeRect(0, 0, width, 22), NSCompositingOperationClear);
    centerX = drawText(part[@"value"], width, centerX, 14, 10.5);
    drawText(part[@"caption"], width, centerX, 4, 7);
    [NSGraphicsContext restoreGraphicsState];
    return rep;
}

bool pico_render(NSStatusItem *item, const char *data, const char *label, bool showIcon) {
    NSStatusBarButton *button = item.button;
    if (!button)
        return false;
    if (!original)
        original = button.image;
    NSArray *parts = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:data length:strlen(data)]
                                                     options:0
                                                       error:nil];
    if (!parts || !original)
        return false;
    NSString *description = parts.count ? @(label) : @"Pico";
    if (![button.accessibilityLabel isEqualToString:description])
        [button setAccessibilityLabel:description];
    if (![button.toolTip isEqualToString:description])
        button.toolTip = description;
    if (summary.shown)
        caption.stringValue = @(label);
    NSScreen *screen = button.window.screen ?: NSScreen.mainScreen;
    CGFloat budget = screen ? MAX(120, MIN(320, screen.frame.size.width * 0.23)) : 320;
    // This NSScreen property is absent on macOS 11. Check the selector and
    // unbox its NSRect without requiring Clang's version-check runtime.
    NSString *areaKey = @"auxiliaryTopRightArea";
    if ([screen respondsToSelector:NSSelectorFromString(areaKey)]) {
        NSValue *area = [screen valueForKey:areaKey];
        CGFloat available = area.rectValue.size.width;
        if (available > 0)
            budget = MIN(budget, MAX(110, available * 0.58));
    }
    // Use the same 22 pt template as icon-only mode, including its own insets.
    // Starting the first hit region after it keeps icon clicks off the first metric.
    CGFloat leading = showIcon && parts.count ? 22 : 0;
    CGFloat width = leading, total = leading;
    for (NSDictionary *p in parts)
        total += [p[@"width"] doubleValue];
    // Trim regular columns only at exposed edges to match the icon's 3.5 pt
    // margin. Compact columns already use the narrower side bearing.
    const CGFloat edgeTrim = 3;
    BOOL compact = total - (leading ? 1 : 2) * edgeTrim > budget;
    CGFloat scale = MAX(1, button.window.backingScaleFactor);
    NSMutableArray *areas = [NSMutableArray array];
    for (NSDictionary *p in parts) {
        CGFloat leftTrim = !compact && !leading && !areas.count ? edgeTrim : 0;
        CGFloat rightTrim = !compact && areas.count + 1 == parts.count ? edgeTrim : 0;
        CGFloat columnWidth = [p[compact ? @"shortWidth" : @"width"] doubleValue];
        CGFloat w = columnWidth - leftTrim - rightTrim;
        CGFloat centerX = ceil(columnWidth / 2) - leftTrim;
        if (width + w > budget)
            break;
        NSDictionary *old = areas.count < regions.count ? regions[areas.count] : nil;
        NSBitmapImageRep *tile = old[@"tile"];
        if (![old[@"part"] isEqual:p] || [old[@"centerX"] doubleValue] != centerX || tile.size.width != w ||
            tile.pixelsWide != w * scale) {
            tile = metricImage(p, w, scale, centerX);
            if (!tile)
                return false;
        }
        [areas addObject:@{
            @"part" : p,
            @"start" : @(width),
            @"width" : @(w),
            @"centerX" : @(centerX),
            @"tile" : tile
        }];
        width += w;
    }
    if (regions && [regions isEqualToArray:areas])
        return true;
    if (button.title.length)
        button.title = @"";
    if (!areas.count) {
        button.image = original;
    } else {
        // AppKit snapshots the status item more than once (e.g. multiple displays).
        // Composite once at device scale; snapshots can then blit the same template.
        NSBitmapImageRep *rep = bitmap(width, scale);
        if (!rep)
            return false;
        NSGraphicsContext *context = [NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
        if (!context)
            return false;
        [NSGraphicsContext saveGraphicsState];
        NSGraphicsContext.currentContext = context;
        NSRectFillUsingOperation(NSMakeRect(0, 0, width, 22), NSCompositingOperationClear);
        if (leading)
            [original drawInRect:NSMakeRect(0, 0, leading, 22)];
        for (NSDictionary *a in areas) {
            CGFloat x = [a[@"start"] doubleValue], w = [a[@"width"] doubleValue];
            if (x > leading) {
                [[NSColor.blackColor colorWithAlphaComponent:0.7] setFill];
                NSRectFill(NSMakeRect(x - 0.5, 3, 1, 16));
            }
            NSBitmapImageRep *tile = a[@"tile"];
            [tile drawInRect:NSMakeRect(x, 0, w, 22)];
        }
        [NSGraphicsContext restoreGraphicsState];
        NSImage *img = [[NSImage alloc] initWithSize:rep.size];
        [img addRepresentation:rep];
        img.template = YES;
        button.image = img;
    }
    regions = areas;
    // AppKit spaces adjacent status items. The outer columns already pad their text.
    CGFloat length = areas.count ? width : NSVariableStatusItemLength;
    if (item.length == length)
        return true;
    item.length = length;
    [button.window layoutIfNeeded];
    for (NSView *view in button.subviews) {
        if ([NSStringFromClass(view.class) containsString:@"TrayTarget"]) {
            view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
            view.frame = button.bounds;
        }
    }
    return true;
}
int pico_hit(NSStatusItem *item, double offset, bool popover, const char *message) {
    NSStatusBarButton *button = item.button;
    if (!button)
        return -1;
    if (popover) {
        if (summary.shown) {
            [summary close];
            return -2;
        }
        if (!summary) {
            summary = [NSPopover new];
            summary.behavior = NSPopoverBehaviorTransient;
            NSViewController *vc = [NSViewController new];
            vc.view = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 272, 130)];
            caption = [NSTextField wrappingLabelWithString:@""];
            caption.font = [NSFont monospacedDigitSystemFontOfSize:13 weight:NSFontWeightMedium];
            caption.frame = NSInsetRect(vc.view.bounds, 16, 14);
            [vc.view addSubview:caption];
            summary.contentViewController = vc;
        }
        caption.stringValue = @(message);
        [summary showRelativeToRect:button.bounds ofView:button preferredEdge:NSRectEdgeMinY];
        return -2;
    }
    // Tauri passes the original mouse-up position in physical pixels. Normalize it
    // to the status button's drawing coordinates, including AppKit's centering inset.
    CGFloat x = offset / MAX(1, button.window.backingScaleFactor) -
                (button.window.frame.size.width - button.image.size.width) / 2;
    for (NSDictionary *a in regions) {
        CGFloat start = [a[@"start"] doubleValue];
        if (x >= start && x < start + [a[@"width"] doubleValue])
            return [a[@"part"][@"index"] intValue];
    }
    return -1;
}
