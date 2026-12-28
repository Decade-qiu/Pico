// Exercise the real AppKit renderer without creating another status item or opening a window.
#import "../src-tauri/src/system_monitor/status.m"
#include <assert.h>

@interface PlainScreen : NSObject
@end
@implementation PlainScreen
- (NSRect)frame {
    return NSMakeRect(0, 0, 1920, 1080);
}
@end

@interface NarrowScreen : PlainScreen
@end
@implementation NarrowScreen
- (NSRect)auxiliaryTopRightArea {
    return NSMakeRect(0, 0, 310, 32);
}
@end

@interface MockStatusItem : NSObject
@property CGFloat length;
@property NSUInteger layouts;
@property CGFloat backingScaleFactor;
@property(strong) NSImage *image;
@property(strong) PlainScreen *screen;
@property(copy) NSString *title;
@property(copy) NSString *toolTip;
@property(copy) NSString *accessibilityLabel;
@end
@implementation MockStatusItem
- (id)button {
    return self;
}
- (id)window {
    return self;
}
- (void)layoutIfNeeded {
    self.layouts++;
}
- (id)subviews {
    return @[];
}
- (NSRect)frame {
    return NSMakeRect(0, 0, self.length, 22);
}
@end

static NSDictionary *column(int index, NSString *caption, NSString *value, int width, int compact) {
    return @{
        @"index" : @(index),
        @"caption" : caption,
        @"value" : value,
        @"width" : @(width),
        @"shortWidth" : @(compact)
    };
}

// Check the visible ink as well as the button frame. The icon and the first
// number have different natural side bearings, even with zero outer padding.
static void checkMargins(NSImage *image) {
    NSInteger pixels = image.size.width * 2;
    NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                       pixelsWide:pixels
                                                                       pixelsHigh:44
                                                                    bitsPerSample:8
                                                                  samplesPerPixel:4
                                                                         hasAlpha:YES
                                                                         isPlanar:NO
                                                                   colorSpaceName:NSDeviceRGBColorSpace
                                                                      bytesPerRow:0
                                                                     bitsPerPixel:0];
    bitmap.size = image.size;
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithBitmapImageRep:bitmap];
    NSRect bounds = NSMakeRect(0, 0, image.size.width, image.size.height);
    NSRectFillUsingOperation(bounds, NSCompositingOperationClear);
    [image drawInRect:bounds];
    [NSGraphicsContext restoreGraphicsState];
    NSInteger left = pixels, right = pixels;
    for (NSInteger y = 0; y < bitmap.pixelsHigh; y++) {
        for (NSInteger x = 0; x < pixels; x++) {
            if ([bitmap colorAtX:x y:y].alphaComponent > 0.2) {
                left = MIN(left, x);
                right = MIN(right, pixels - x - 1);
            }
        }
    }
    assert(MIN(left, right) >= 3 && MAX(left, right) <= 9 && labs(left - right) <= 2);
}

static void checkLayout(MockStatusItem *mock, NSArray *parts, NSUInteger count, BOOL compact,
                        BOOL showIcon) {
    NSStatusItem *item = (NSStatusItem *)mock;
    NSData *data = [NSJSONSerialization dataWithJSONObject:parts options:0 error:nil];
    NSString *text = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    assert(pico_render(item, text.UTF8String, "Pico", showIcon));
    assert(regions.count == count);
    assert(mock.image.template && [mock.accessibilityLabel isEqual:@"Pico"]);
    // The composed template must be reusable at the button's backing scale.
    assert(mock.image.representations.firstObject.pixelsWide == mock.image.size.width * mock.backingScaleFactor);
    assert(mock.image.TIFFRepresentation.length > 0);
    NSImage *cached = mock.image;
    assert(pico_render(item, text.UTF8String, "Pico", showIcon));
    assert(mock.image == cached);
    for (int scale = 1; scale <= 2; scale++) {
        mock.backingScaleFactor = scale;
        assert(pico_hit(item, -1, false, "") == -1);
        CGFloat x = showIcon ? 22 : 0;
        if (showIcon) {
            assert(pico_hit(item, 0, false, "") == -1);
            assert(pico_hit(item, x * scale - 1, false, "") == -1);
        }
        for (int i = 0; i < (int)count; i++) {
            int metric = [parts[i][@"index"] intValue];
            assert(pico_hit(item, x * scale, false, "") == metric);
            x += [parts[i][compact ? @"shortWidth" : @"width"] doubleValue];
            if (!showIcon && !compact && i == 0)
                x -= 3;
            if (!compact && i + 1 == (int)count)
                x -= 3;
            assert(pico_hit(item, x * scale - 1, false, "") == metric);
        }
        assert(mock.length == x && mock.image.size.width == x);
        assert(pico_hit(item, x * scale, false, "") == -1);
    }
}

int main(void) {
    @autoreleasepool {
        MockStatusItem *mock = [MockStatusItem new];
        NSImage *icon = [[NSImage alloc] initWithContentsOfFile:@"src-tauri/icons/tray-template@2x.png"];
        mock.image = icon;
        mock.backingScaleFactor = 2;
        mock.screen = [PlainScreen new];
        NSArray *sample = @[
            column(1, @"CPU", @"20%", 36, 31), column(2, @"MEM", @"76%", 36, 31),
            column(3, @"SEN", @"43°C", 39, 34)
        ];
        checkLayout(mock, sample, 3, NO, NO);
        assert(mock.length == 105);
        checkMargins(mock.image);
        // A lone column gets both trims. A left-trimmed first column and a
        // right-trimmed last one can share a width but not their cached text.
        NSBitmapImageRep *leftTile = regions[0][@"tile"];
        checkLayout(mock, @[ sample[0] ], 1, NO, YES);
        assert(regions[0][@"tile"] != leftTile);
        checkLayout(mock, @[ sample[0] ], 1, NO, NO);
        assert(mock.length == 30);
        checkMargins(mock.image);
        checkLayout(mock, @[ column(1, @"CPU", @"100%", 36, 31) ], 1, NO, NO);
        checkMargins(mock.image);
        checkLayout(mock, sample, 3, NO, YES);
        assert(mock.length == 130);
        checkMargins(mock.image);
        NSUInteger layouts = mock.layouts;
        NSArray *previous = regions;
        checkLayout(mock, @[ column(1, @"CPU", @"32%", 36, 31), sample[1], sample[2] ], 3, NO, YES);
        assert(mock.layouts == layouts);
        assert(regions[0][@"tile"] != previous[0][@"tile"]);
        assert(regions[1][@"tile"] == previous[1][@"tile"]);
        assert(regions[2][@"tile"] == previous[2][@"tile"]);
        checkLayout(mock, @[ sample[0], sample[1], column(3, @"SEN", @"100°C", 39, 34) ], 3, NO, YES);
        assert(mock.length == 130 && mock.layouts == layouts);
        checkMargins(mock.image);
        mock.backingScaleFactor = 1;
        checkLayout(mock, sample, 3, NO, YES);
        NSBitmapImageRep *singleScale = regions[1][@"tile"];
        assert(singleScale.pixelsWide == 36);
        NSArray *all = @[
            column(0, @"DOWN", @"1023.9 MB/s", 72, 56), column(0, @"UP", @"256.5 KB/s", 72, 56), sample[0],
            column(2, @"MEM", @"17.8 GB", 56, 48), sample[2], column(4, @"DISK", @"100%", 36, 31)
        ];
        checkLayout(mock, all, 6, NO, NO);
        checkLayout(mock, all, 6, YES, YES);
        mock.screen = [NarrowScreen new];
        checkLayout(mock, sample, 3, NO, YES);
        checkLayout(mock, all, 3, YES, YES);
        checkLayout(mock, all, 3, YES, NO);
        checkLayout(mock, @[ all[5], sample[2], sample[0] ], 3, NO, NO);
        assert(pico_render((NSStatusItem *)mock, "[]", "Pico · No active metrics", false));
        assert([mock.toolTip isEqual:@"Pico"] && [mock.accessibilityLabel isEqual:@"Pico"]);
        assert(!regions.count && mock.image == icon && mock.length == NSVariableStatusItemLength);
    }
    return 0;
}
