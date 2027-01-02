// Narrow macOS SystemConfiguration + NSWorkspace bridge for system proxy readback and event observation.
// Strictly read-only: OS proxy writes use unprivileged /usr/sbin/networksetup from Rust.
#import <AppKit/AppKit.h>
#import <SystemConfiguration/SystemConfiguration.h>
#import <dispatch/dispatch.h>
#include <stdatomic.h>

static char *sysproxy_json(id value) {
    if (!value)
        return NULL;
    NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:nil];
    if (!data)
        return NULL;
    NSString *str = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return str ? strdup([str UTF8String]) : NULL;
}

static BOOL dict_bool(NSDictionary *dict, NSString *key) {
    id val = dict[key];
    if ([val isKindOfClass:NSNumber.class])
        return [val intValue] != 0;
    return NO;
}

static NSString *dict_string(NSDictionary *dict, NSString *key) {
    id val = dict[key];
    if ([val isKindOfClass:NSString.class])
        return (NSString *)val;
    return @"";
}

static NSNumber *dict_port(NSDictionary *dict, NSString *key) {
    id val = dict[key];
    if ([val isKindOfClass:NSNumber.class]) {
        int port = [val intValue];
        if (port > 0 && port <= 65535)
            return @(port);
    }
    return @(0);
}

static BOOL dict_has_secret_field(NSDictionary *dict, NSString *userKey, NSString *passKey) {
    id user = dict[userKey];
    if ([user isKindOfClass:NSString.class] && [(NSString *)user length] > 0)
        return YES;
    id pass = dict[passKey];
    if ([pass isKindOfClass:NSString.class] && [(NSString *)pass length] > 0)
        return YES;
    if ([pass isKindOfClass:NSData.class] && [(NSData *)pass length] > 0)
        return YES;
    return NO;
}

static BOOL interface_is_vpn(SCNetworkInterfaceRef iface, NSString *bsdDevice) {
    if (bsdDevice.length > 0) {
        if ([bsdDevice hasPrefix:@"utun"] || [bsdDevice hasPrefix:@"ppp"] ||
            [bsdDevice hasPrefix:@"ipsec"]) {
            return YES;
        }
    }
    SCNetworkInterfaceRef cur = iface;
    for (int depth = 0; cur != NULL && depth < 6; depth++) {
        CFStringRef typeRef = SCNetworkInterfaceGetInterfaceType(cur);
        if (typeRef) {
            NSString *type = (__bridge NSString *)typeRef;
            if ([type isEqualToString:@"PPP"] || [type isEqualToString:@"IPSec"] ||
                [type isEqualToString:@"L2TP"] || [type isEqualToString:@"PPTP"] ||
                [type isEqualToString:@"IKEv2"] || [type isEqualToString:@"VPN"] ||
                [type isEqualToString:@"WWAN"]) {
                return YES;
            }
        }
        cur = SCNetworkInterfaceGetInterface(cur);
    }
    return NO;
}

static NSDictionary *parse_proxy_snapshot(NSDictionary *dict) {
    NSDictionary *d = [dict isKindOfClass:NSDictionary.class] ? dict : @{};

    NSDictionary *http = @{
        @"enabled" : @(dict_bool(d, @"HTTPEnable")),
        @"host" : dict_string(d, @"HTTPProxy"),
        @"port" : dict_port(d, @"HTTPPort"),
        @"authenticated" : @(dict_has_secret_field(d, @"HTTPUser", @"HTTPPassword")),
    };
    NSDictionary *https = @{
        @"enabled" : @(dict_bool(d, @"HTTPSEnable")),
        @"host" : dict_string(d, @"HTTPSProxy"),
        @"port" : dict_port(d, @"HTTPSPort"),
        @"authenticated" : @(dict_has_secret_field(d, @"HTTPSUser", @"HTTPSPassword")),
    };
    NSDictionary *socks = @{
        @"enabled" : @(dict_bool(d, @"SOCKSEnable")),
        @"host" : dict_string(d, @"SOCKSProxy"),
        @"port" : dict_port(d, @"SOCKSPort"),
        @"authenticated" : @(dict_has_secret_field(d, @"SOCKSUser", @"SOCKSPassword")),
    };
    NSDictionary *pac = @{
        @"enabled" : @(dict_bool(d, @"ProxyAutoConfigEnable")),
        @"url" : dict_string(d, @"ProxyAutoConfigURLString"),
    };

    NSMutableArray *bypass = [NSMutableArray array];
    id exceptions = d[@"ExceptionsList"];
    if ([exceptions isKindOfClass:NSArray.class]) {
        for (id item in (NSArray *)exceptions) {
            if ([item isKindOfClass:NSString.class]) {
                NSString *s = (NSString *)item;
                if (s.length > 0)
                    [bypass addObject:s];
            }
        }
    }

    return @{
        @"http" : http,
        @"https" : https,
        @"socks" : socks,
        @"pac" : pac,
        @"autoDiscovery" : @(dict_bool(d, @"ProxyAutoDiscoveryEnable")),
        @"bypass" : bypass,
        @"excludeSimpleHostnames" : @(dict_bool(d, @"ExcludeSimpleHostnames")),
    };
}

char *pico_sysproxy_list_services(void) {
    @autoreleasepool {
        SCPreferencesRef prefs = SCPreferencesCreate(kCFAllocatorDefault, CFSTR("PicoSysProxy"), NULL);
        if (!prefs)
            return NULL;

        SCDynamicStoreRef store = SCDynamicStoreCreate(kCFAllocatorDefault, CFSTR("PicoSysProxy"), NULL, NULL);
        NSString *primaryServiceId = nil;
        NSString *primaryInterface = nil;

        if (store) {
            NSDictionary *v4 = CFBridgingRelease(
                SCDynamicStoreCopyValue(store, CFSTR("State:/Network/Global/IPv4")));
            if ([v4 isKindOfClass:NSDictionary.class]) {
                id ps = v4[@"PrimaryService"];
                id pi = v4[@"PrimaryInterface"];
                if ([ps isKindOfClass:NSString.class] && [(NSString *)ps length] > 0)
                    primaryServiceId = (NSString *)ps;
                if ([pi isKindOfClass:NSString.class] && [(NSString *)pi length] > 0)
                    primaryInterface = (NSString *)pi;
            }
            if (!primaryServiceId) {
                NSDictionary *v6 = CFBridgingRelease(
                    SCDynamicStoreCopyValue(store, CFSTR("State:/Network/Global/IPv6")));
                if ([v6 isKindOfClass:NSDictionary.class]) {
                    id ps = v6[@"PrimaryService"];
                    id pi = v6[@"PrimaryInterface"];
                    if ([ps isKindOfClass:NSString.class] && [(NSString *)ps length] > 0)
                        primaryServiceId = (NSString *)ps;
                    if (!primaryInterface && [pi isKindOfClass:NSString.class] &&
                        [(NSString *)pi length] > 0)
                        primaryInterface = (NSString *)pi;
                }
            }
        }

        SCNetworkSetRef currentSet = SCNetworkSetCopyCurrent(prefs);
        if (!currentSet) {
            if (store)
                CFRelease(store);
            CFRelease(prefs);
            return NULL;
        }

        NSMutableDictionary<NSString *, NSNumber *> *orderMap = [NSMutableDictionary dictionary];
        CFArrayRef orderRef = SCNetworkSetGetServiceOrder(currentSet);
        if (orderRef) {
            NSArray *order = (__bridge NSArray *)orderRef;
            for (NSUInteger i = 0; i < order.count; i++) {
                id item = order[i];
                if ([item isKindOfClass:NSString.class]) {
                    orderMap[(NSString *)item] = @(i);
                }
            }
        }

        NSArray *services = CFBridgingRelease(SCNetworkSetCopyServices(currentSet));
        NSMutableArray *resultServices = [NSMutableArray array];

        if ([services isKindOfClass:NSArray.class]) {
            NSUInteger fallbackOrder = orderMap.count;
            for (id obj in services) {
                SCNetworkServiceRef svc = (__bridge SCNetworkServiceRef)obj;
                CFStringRef idRef = SCNetworkServiceGetServiceID(svc);
                CFStringRef nameRef = SCNetworkServiceGetName(svc);
                if (!idRef || !nameRef)
                    continue;
                NSString *svcId = (__bridge NSString *)idRef;
                NSString *name = (__bridge NSString *)nameRef;
                BOOL enabled = SCNetworkServiceGetEnabled(svc) ? YES : NO;

                SCNetworkInterfaceRef iface = SCNetworkServiceGetInterface(svc);
                NSString *bsdDevice = nil;
                NSString *ifaceType = nil;
                if (iface) {
                    CFStringRef bsdRef = SCNetworkInterfaceGetBSDName(iface);
                    if (bsdRef)
                        bsdDevice = (__bridge NSString *)bsdRef;
                    CFStringRef typeRef = SCNetworkInterfaceGetInterfaceType(iface);
                    if (typeRef)
                        ifaceType = (__bridge NSString *)typeRef;
                }
                BOOL isVpn = interface_is_vpn(iface, bsdDevice);

                BOOL hasActiveIp = NO;
                if (store) {
                    NSString *v4Key = [NSString stringWithFormat:@"State:/Network/Service/%@/IPv4", svcId];
                    NSDictionary *svcV4 = CFBridgingRelease(
                        SCDynamicStoreCopyValue(store, (__bridge CFStringRef)v4Key));
                    if ([svcV4 isKindOfClass:NSDictionary.class] &&
                        [svcV4[@"Addresses"] isKindOfClass:NSArray.class] &&
                        [(NSArray *)svcV4[@"Addresses"] count] > 0) {
                        hasActiveIp = YES;
                    } else {
                        NSString *v6Key =
                            [NSString stringWithFormat:@"State:/Network/Service/%@/IPv6", svcId];
                        NSDictionary *svcV6 = CFBridgingRelease(
                            SCDynamicStoreCopyValue(store, (__bridge CFStringRef)v6Key));
                        if ([svcV6 isKindOfClass:NSDictionary.class] &&
                            [svcV6[@"Addresses"] isKindOfClass:NSArray.class] &&
                            [(NSArray *)svcV6[@"Addresses"] count] > 0) {
                            hasActiveIp = YES;
                        }
                    }
                }

                NSDictionary *proxyDict = nil;
                SCNetworkProtocolRef proto =
                    SCNetworkServiceCopyProtocol(svc, kSCNetworkProtocolTypeProxies);
                if (proto) {
                    CFDictionaryRef cfgRef = SCNetworkProtocolGetConfiguration(proto);
                    if (cfgRef)
                        proxyDict = (__bridge NSDictionary *)cfgRef;
                }
                NSDictionary *snapshot = parse_proxy_snapshot(proxyDict);
                if (proto)
                    CFRelease(proto);

                NSNumber *orderNum = orderMap[svcId];
                NSUInteger orderVal = orderNum ? [orderNum unsignedIntegerValue] : fallbackOrder++;
                BOOL isPrimary = primaryServiceId && [primaryServiceId isEqualToString:svcId];

                NSMutableDictionary *entry = [@{
                    @"serviceId" : svcId,
                    @"name" : name,
                    @"enabled" : @(enabled),
                    @"isPrimary" : @(isPrimary),
                    @"hasActiveIp" : @(hasActiveIp),
                    @"isVpn" : @(isVpn),
                    @"serviceOrder" : @(orderVal),
                    @"snapshot" : snapshot,
                } mutableCopy];
                if (bsdDevice)
                    entry[@"bsdDevice"] = bsdDevice;
                if (ifaceType)
                    entry[@"interfaceType"] = ifaceType;

                [resultServices addObject:entry];
            }
        }

        [resultServices sortUsingComparator:^NSComparisonResult(NSDictionary *a, NSDictionary *b) {
            return [a[@"serviceOrder"] compare:b[@"serviceOrder"]];
        }];

        NSMutableDictionary *payload = [@{
            @"services" : resultServices,
        } mutableCopy];
        NSArray *allServices = CFBridgingRelease(SCNetworkServiceCopyAll(prefs));
        if ([allServices isKindOfClass:NSArray.class]) {
            NSMutableArray *allServiceIds = [NSMutableArray array];
            for (id obj in allServices) {
                SCNetworkServiceRef svc = (__bridge SCNetworkServiceRef)obj;
                CFStringRef idRef = SCNetworkServiceGetServiceID(svc);
                if (idRef) {
                    [allServiceIds addObject:(__bridge NSString *)idRef];
                }
            }
            payload[@"allServiceIds"] = allServiceIds;
        }
        if (primaryServiceId)
            payload[@"primaryServiceId"] = primaryServiceId;
        if (primaryInterface)
            payload[@"primaryInterface"] = primaryInterface;

        CFRelease(currentSet);
        if (store)
            CFRelease(store);
        CFRelease(prefs);

        return sysproxy_json(payload);
    }
}

typedef void (*PicoSysProxyEventCallback)(int32_t reason);

static dispatch_queue_t g_sysproxy_queue = NULL;
static SCDynamicStoreRef g_sysproxy_store = NULL;
static id<NSObject> g_wake_observer = nil;
static _Atomic(PicoSysProxyEventCallback) g_event_cb = NULL;

static void sc_store_callback(SCDynamicStoreRef store, CFArrayRef changedKeys, void *info) {
    (void)store;
    (void)changedKeys;
    (void)info;
    PicoSysProxyEventCallback cb = atomic_load_explicit(&g_event_cb, memory_order_acquire);
    if (cb)
        cb(2);
}

void pico_sysproxy_stop_observer(void) {
    atomic_store_explicit(&g_event_cb, NULL, memory_order_release);
    if (g_sysproxy_store) {
        SCDynamicStoreSetDispatchQueue(g_sysproxy_store, NULL);
        CFRelease(g_sysproxy_store);
        g_sysproxy_store = NULL;
    }
    if (g_wake_observer) {
        [NSWorkspace.sharedWorkspace.notificationCenter removeObserver:g_wake_observer];
        g_wake_observer = nil;
    }
}

bool pico_sysproxy_start_observer(PicoSysProxyEventCallback callback) {
    @autoreleasepool {
        pico_sysproxy_stop_observer();
        if (!callback)
            return false;
        atomic_store_explicit(&g_event_cb, callback, memory_order_release);

        if (!g_sysproxy_queue) {
            g_sysproxy_queue =
                dispatch_queue_create("com.pico.sysproxy.observer", DISPATCH_QUEUE_SERIAL);
        }

        SCDynamicStoreContext ctx = {0, NULL, NULL, NULL, NULL};
        SCDynamicStoreRef store =
            SCDynamicStoreCreate(kCFAllocatorDefault, CFSTR("PicoSysProxyObserver"), sc_store_callback, &ctx);
        if (store) {
            NSArray *keys = @[
                @"State:/Network/Global/IPv4",
                @"State:/Network/Global/IPv6",
                @"State:/Network/Global/Proxies",
            ];
            NSArray *patterns = @[
                @"Setup:/Network/Service/[^/]+/Proxies",
                @"State:/Network/Service/[^/]+/IPv4",
            ];
            if (SCDynamicStoreSetNotificationKeys(
                    store, (__bridge CFArrayRef)keys, (__bridge CFArrayRef)patterns) &&
                SCDynamicStoreSetDispatchQueue(store, g_sysproxy_queue)) {
                g_sysproxy_store = store;
            } else {
                CFRelease(store);
            }
        }

        g_wake_observer = [NSWorkspace.sharedWorkspace.notificationCenter
            addObserverForName:NSWorkspaceDidWakeNotification
                        object:nil
                         queue:nil
                    usingBlock:^(__unused NSNotification *note) {
                        PicoSysProxyEventCallback cb =
                            atomic_load_explicit(&g_event_cb, memory_order_acquire);
                        if (cb)
                            cb(1);
                    }];

        return g_sysproxy_store != NULL || g_wake_observer != nil;
    }
}
