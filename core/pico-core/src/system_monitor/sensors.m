#import <Foundation/Foundation.h>
#import <IOKit/IOKitLib.h>
#import <sys/sysctl.h>
extern char *pico_json(id);
extern id pico_prop(io_registry_entry_t, NSString *);

// AppleSMC user client method 2. The only commands issued are key info (9) and read bytes (5).
typedef struct {
    uint32_t key;
    uint8_t version[6], pad[2], limits[16];
    struct {
        uint32_t size, type;
        uint8_t flags;
    } info;
    uint8_t result, status, command;
    uint32_t index;
    uint8_t bytes[32];
} Packet;
_Static_assert(sizeof(Packet) == 80 && offsetof(Packet, bytes) == 48, "SMC ABI");
// Access is serialized by pico_sensors. Missing keys are normal, while
// transport failures invalidate the user client and must be retried.
static io_connect_t port;
static BOOL disconnected;
static void closeSMC(void) {
    if (port) {
        IOServiceClose(port);
        port = 0;
    }
}
static BOOL call(Packet *in, Packet *out) {
    size_t size = sizeof(Packet);
    if (disconnected || IOConnectCallStructMethod(port, 2, in, sizeof(Packet), out, &size) != KERN_SUCCESS ||
        size != sizeof(Packet)) {
        disconnected = YES;
        return NO;
    }
    return !out->result;
}
static NSNumber *readKey(NSString *key, BOOL rpm, NSMutableDictionary *cache) {
    Packet in = {}, out = {};
    if (key.length != 4)
        return nil;
    in.key = OSReadBigInt32(key.UTF8String, 0);
    NSData *meta = cache[key];
    if (meta)
        [meta getBytes:&in.info length:sizeof(in.info)];
    else {
        in.command = 9;
        if (!call(&in, &out))
            return nil;
        in.info = out.info;
        cache[key] = [NSData dataWithBytes:&in.info length:sizeof(in.info)];
    }
    in.command = 5;
    if (in.info.size > 32 || !call(&in, &out))
        return nil;
    if ([key isEqual:@"FNum"])
        return in.info.size == 1 && in.info.type == 'ui8 ' ? @(out.bytes[0]) : nil;
    float v;
    if (in.info.size == 4 && in.info.type == 'flt ')
        memcpy(&v, out.bytes, sizeof(v));
    else if (rpm && in.info.size == 2 && in.info.type == 'fpe2')
        v = OSReadBigInt16(out.bytes, 0) / 4.f;
    else
        return nil;
    if (!isfinite(v) || (rpm ? (v < 0 || v > 20000) : (v < 15 || v > 120 || v == 40)))
        return nil;
    return @(v);
}

// Keep the allowlist explicit. Never infer a die temperature from a prefix or a thermal state.
static NSDictionary *profile(void) {
    char model[64] = {};
    size_t n = sizeof(model) - 1;
    if (sysctlbyname("hw.model", model, &n, NULL, 0))
        return nil;
    if (!strcmp(model, "Mac15,12") || !strcmp(model, "Mac15,13") || !strcmp(model, "Mac15,3"))
        return @{
            @"cpuMax" : @"Tp04 Tp05 Tp06 Tp0C Tp0D Tp0E Tp0K Tp0L Tp0M Tp0a Tp0b Tp0c Te04 Te05 Te06 Te0G "
                        @"Te0H Te0I Te0P Te0Q Te0R Te0S Te0T Te0U",
            @"gpuMax" : @"Tg04 Tg05 Tg0C Tg0D Tg0K Tg0L",
            @"ssd" : @"TH0x"
        };
    if (!strcmp(model, "MacBookAir10,1") || !strcmp(model, "MacBookPro17,1"))
        return @{
            @"cpuMax" : @"Tp01 Tp05 Tp0D Tp0H Tp0L Tp0P Tp0X Tp0b Tp09 Tp0T",
            @"gpuMax" : @"Tg05 Tg0D Tg0L Tg0T"
        };
    if (!strcmp(model, "Mac14,2") || !strcmp(model, "Mac14,7") || !strcmp(model, "Mac14,15"))
        return @{
            @"cpuMax" : @"Tp01 Tp05 Tp09 Tp0D Tp0X Tp0b Tp0f Tp0j Tp1h Tp1t Tp1p Tp1l",
            @"gpuMax" : @"Tg0f Tg0j"
        };
    return nil;
}
char *pico_sensors(unsigned mask, uint64_t generation) {
    @autoreleasepool {
        static NSMutableDictionary *meta, *known;
        static uint64_t cached;
        @synchronized([NSProcessInfo class]) {
            static NSDictionary *keys;
            static dispatch_once_t once;
            dispatch_once(&once, ^{ keys = profile(); });
            if (!meta || cached != generation) {
                closeSMC();
                meta = [NSMutableDictionary dictionary];
                known = [NSMutableDictionary dictionary];
                cached = generation;
            }
            NSMutableDictionary *values = [NSMutableDictionary dictionary];
            if (!keys)
                return pico_json(values);
            if (mask & 8) {
                io_service_t bat =
                    IOServiceGetMatchingService(MACH_PORT_NULL, IOServiceMatching("AppleSmartBattery"));
                if (bat) {
                    double temp = [pico_prop(bat, @"Temperature") doubleValue] / 100;
                    if (temp > 0 && temp <= 85)
                        values[@"battery"] = @(temp);
                    IOObjectRelease(bat);
                }
            }
            if ((mask & 8) && !values[@"battery"]) {
                io_service_t pack =
                    IOServiceGetMatchingService(MACH_PORT_NULL, IOServiceMatching("AppleSmartBatteryPack"));
                if (pack) {
                    NSDictionary *data = pico_prop(pack, @"BatteryData");
                    double temp = [data[@"Temperature"] doubleValue] / 100;
                    if (temp > 0 && temp <= 85)
                        values[@"battery"] = @(temp);
                    IOObjectRelease(pack);
                }
            }
            if (!(mask & 23))
                return pico_json(values);
            if (!port) {
                io_service_t service =
                    IOServiceGetMatchingService(MACH_PORT_NULL, IOServiceMatching("AppleSMC"));
                if (!service)
                    return pico_json(values);
                kern_return_t code = IOServiceOpen(service, mach_task_self(), 0, &port);
                IOObjectRelease(service);
                if (code != KERN_SUCCESS) {
                    port = 0;
                    return pico_json(values.count ? values : @{@"denied" : @YES});
                }
                disconnected = NO;
            }
            // A known key can return a temporary invalid value after wake. Allow
            // the scheduler to retry it without polling unknown hardware.
            BOOL foundKey = NO;
            unsigned bit = 1;
            for (NSString *name in @[ @"cpuMax", @"gpuMax", @"ssd" ]) {
                if (mask & bit) {
                    NSArray *candidates = known[name] ?: [keys[name] componentsSeparatedByString:@" "];
                    NSMutableArray *available = [NSMutableArray array];
                    for (NSString *key in candidates) {
                        NSNumber *value = readKey(key, NO, meta);
                        if (meta[key])
                            [available addObject:key];
                        if (value && [value doubleValue] > [values[name] doubleValue])
                            values[name] = value;
                    }
                    known[name] = available;
                    foundKey |= available.count > 0;
                }
                bit <<= 1;
            }
            if (mask & 16) {
                int n = [readKey(@"FNum", YES, meta) intValue];
                foundKey |= n > 0;
                for (int i = 0; i < MIN(n, 10); i++) {
                    NSNumber *rpm = readKey([NSString stringWithFormat:@"F%dAc", i], YES, meta);
                    if (rpm)
                        values[[NSString stringWithFormat:@"fan%d", i + 1]] = rpm;
                }
            }
            if (disconnected || (foundKey && !values.count)) {
                closeSMC();
                meta = nil;
                return pico_json(@{@"retry" : @YES});
            }
            return pico_json(values);
        }
    }
}
