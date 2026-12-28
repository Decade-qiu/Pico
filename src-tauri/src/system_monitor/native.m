// Narrow, read-only Darwin bridge. No Foundation/IOKit objects cross the ABI.
#import <AppKit/AppKit.h>
#import <SystemConfiguration/SystemConfiguration.h>
#import <IOKit/IOKitLib.h>
#import <IOKit/ps/IOPowerSources.h>
#import <IOKit/ps/IOPSKeys.h>
#import <mach/mach.h>
#import <mach/mach_time.h>
#import <libproc.h>
#import <pwd.h>
#import <sys/sysctl.h>
#import <sys/mount.h>
#import <net/if.h>
#import <net/route.h>
#import <net/if_types.h>

char *pico_json(id value) {
    if (!value)
        return NULL;
    NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:nil];
    return data ? strdup([[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] UTF8String])
                : NULL;
}
static BOOL readSys(const char *name, void *out, size_t size) {
    size_t actual = size;
    return !sysctlbyname(name, out, &actual, NULL, 0) && actual == size;
}

int pico_cpu(bool detail, uint64_t *out, unsigned capacity) {
    host_t h = mach_host_self();
    natural_t count = 0;
    mach_msg_type_number_t n = 0;
    processor_info_array_t info = NULL;
    if (detail) {
        if (host_processor_info(h, PROCESSOR_CPU_LOAD_INFO, &count, &info, &n) == KERN_SUCCESS) {
            if (count <= capacity && n == count * CPU_STATE_MAX) {
                for (unsigned i = 0; i < n; ++i)
                    out[i] = (natural_t)info[i];
            } else
                count = 0;
            vm_deallocate(mach_task_self(), (vm_address_t)info, n * sizeof(integer_t));
        }
    } else {
        host_cpu_load_info_data_t cpu;
        n = HOST_CPU_LOAD_INFO_COUNT;
        if (host_statistics(h, HOST_CPU_LOAD_INFO, (host_info_t)&cpu, &n) == KERN_SUCCESS &&
            n == HOST_CPU_LOAD_INFO_COUNT) {
            count = 1;
            for (unsigned i = 0; i < CPU_STATE_MAX; ++i)
                out[i] = cpu.cpu_ticks[i];
        }
    }
    mach_port_deallocate(mach_task_self(), h);
    return count;
}

id pico_prop(io_registry_entry_t entry, NSString *name) {
    return CFBridgingRelease(IORegistryEntryCreateCFProperty(entry, (__bridge CFStringRef)name, NULL, 0));
}
char *pico_topology(unsigned cores) {
    @autoreleasepool {
        int levels = 0;
        NSMutableArray *groups = [NSMutableArray array];
        NSMutableDictionary *expected = [NSMutableDictionary dictionary],
                            *observed = [NSMutableDictionary dictionary],
                            *types = [NSMutableDictionary dictionary];
        readSys("hw.nperflevels", &levels, sizeof(levels));
        for (int i = 0; i < MIN(levels, 32); i++) {
            char key[64], name[64] = {};
            int n = 0;
            size_t len = sizeof(name) - 1;
            snprintf(key, sizeof(key), "hw.perflevel%d.logicalcpu", i);
            if (!readSys(key, &n, sizeof(n)) || n <= 0)
                continue;
            snprintf(key, sizeof(key), "hw.perflevel%d.name", i);
            if (sysctlbyname(key, name, &len, NULL, 0))
                name[0] = 0;
            NSString *kind = !strcmp(name, "Performance")  ? @"P"
                             : !strcmp(name, "Efficiency") ? @"E"
                                                           : @"?";
            [groups addObject:@{@"kind" : kind, @"count" : @(n)}];
            expected[kind] = @(n);
        }
        io_registry_entry_t root = IORegistryEntryFromPath(MACH_PORT_NULL, "IODeviceTree:/cpus");
        io_iterator_t it = 0;
        if (root && !IORegistryEntryGetChildIterator(root, "IODeviceTree", &it)) {
            io_registry_entry_t node;
            while ((node = IOIteratorNext(it))) {
                id idx = pico_prop(node, @"logical-cpu-id");
                NSData *type = pico_prop(node, @"cluster-type");
                if (([idx isKindOfClass:NSNumber.class] ||
                     ([idx isKindOfClass:NSData.class] && [idx length] == 4)) &&
                    [type isKindOfClass:NSData.class] && type.length) {
                    unsigned slot;
                    if ([idx isKindOfClass:NSNumber.class])
                        slot = [idx unsignedIntValue];
                    else
                        [idx getBytes:&slot length:4];
                    NSString *kind = [[NSString alloc] initWithBytes:type.bytes
                                                              length:1
                                                            encoding:NSASCIIStringEncoding];
                    if (slot < cores && ([kind isEqual:@"P"] || [kind isEqual:@"E"])) {
                        types[@(slot).stringValue] = kind;
                        observed[kind] = @([observed[kind] intValue] + 1);
                    }
                }
                IOObjectRelease(node);
            }
            IOObjectRelease(it);
        }
        if (root)
            IOObjectRelease(root);
        // Require both logical IDs and Mach slot numbers, never infer order from perflevel.
        processor_info_array_t info = NULL;
        mach_msg_type_number_t n = 0;
        natural_t count = 0;
        host_t host = mach_host_self();
        BOOL matched = NO;
        if (types.count == cores && [observed isEqual:expected] &&
            host_processor_info(host, PROCESSOR_BASIC_INFO, &count, &info, &n) == KERN_SUCCESS) {
            matched = count == cores && n == count * PROCESSOR_BASIC_INFO_COUNT;
            for (unsigned i = 0; matched && i < count; i++) {
                processor_basic_info_t basic =
                    (processor_basic_info_t)(info + i * PROCESSOR_BASIC_INFO_COUNT);
                matched = basic->slot_num == (int)i;
            }
            vm_deallocate(mach_task_self(), (vm_address_t)info, n * sizeof(*info));
        }
        mach_port_deallocate(mach_task_self(), host);
        return pico_json(@{@"groups" : groups, @"types" : matched ? types : @{}});
    }
}

bool pico_memory(uint64_t *out) {
    host_t h = mach_host_self();
    vm_size_t page = 0;
    vm_statistics64_data_t vm;
    mach_msg_type_number_t n = HOST_VM_INFO64_COUNT;
    BOOL ok = readSys("hw.memsize", out, 8) && host_page_size(h, &page) == KERN_SUCCESS &&
              host_statistics64(h, HOST_VM_INFO64, (host_info64_t)&vm, &n) == KERN_SUCCESS &&
              n == HOST_VM_INFO64_COUNT;
    mach_port_deallocate(mach_task_self(), h);
    if (!ok)
        return false;
    out[1] = page;
    out[2] = vm.internal_page_count;
    out[3] = vm.purgeable_count;
    out[4] = vm.wire_count;
    out[5] = vm.compressor_page_count;
    out[6] = vm.external_page_count;
    return true;
}
int pico_swap(uint64_t *out) {
    struct xsw_usage s;
    if (!readSys("vm.swapusage", &s, sizeof(s)))
        return errno == EPERM || errno == EACCES ? -1 : 0;
    *out = s.xsu_used;
    return 1;
}

typedef struct {
    uint64_t pid, start, cpu, bytes, read, written;
    uint32_t uid, threads;
    uint8_t has_uid, has_info;
    uint8_t name[62];
} Proc;
int pico_processes(Proc *out, int cap, bool include_info) {
    if (!out)
        return proc_listallpids(NULL, 0);
    pid_t *pids = calloc(cap, sizeof(pid_t));
    if (!pids)
        return 0;
    int n = proc_listallpids(pids, cap * sizeof(pid_t)), total = 0;
    mach_timebase_info_data_t tb;
    if (!mach_timebase_info(&tb) && tb.denom) {
        for (int i = 0; i < MIN(n, cap); i++) {
            pid_t pid = pids[i];
            if (pid <= 0)
                continue;
            struct rusage_info_v2 r;
            if (proc_pid_rusage(pid, RUSAGE_INFO_V2, (rusage_info_t *)&r))
                continue;
            __uint128_t ns = ((__uint128_t)r.ri_user_time + r.ri_system_time) * tb.numer / tb.denom;
            Proc row = {
                .pid = (uint64_t)pid,
                .start = r.ri_proc_start_abstime,
                .cpu = (uint64_t)ns,
                .bytes = r.ri_phys_footprint,
                .read = r.ri_diskio_bytesread,
                .written = r.ri_diskio_byteswritten,
            };
            if (include_info) {
                struct proc_taskallinfo info;
                if (proc_pidinfo(pid, PROC_PIDTASKALLINFO, 0, &info, sizeof(info)) == sizeof(info)) {
                    row.uid = info.pbsd.pbi_uid;
                    row.has_uid = 1;
                    row.has_info = 1;
                    if (info.ptinfo.pti_threadnum > 0)
                        row.threads = (uint32_t)info.ptinfo.pti_threadnum;
                    if (info.pbsd.pbi_name[0])
                        strlcpy((char *)row.name, info.pbsd.pbi_name, sizeof(row.name));
                    else if (info.pbsd.pbi_comm[0])
                        strlcpy((char *)row.name, info.pbsd.pbi_comm, sizeof(row.name));
                }
                if (!row.name[0])
                    proc_name(pid, (char *)row.name, (int)sizeof(row.name));
            }
            out[total++] = row;
        }
    }
    free(pids);
    return total;
}
// XPC helpers normally have launchd as their parent. AppKit supplies their
// localized, host-qualified names without reading arguments or page URLs.
char *pico_application_names(void) {
    @autoreleasepool {
        NSMutableDictionary *names = [NSMutableDictionary dictionary];
        for (NSRunningApplication *app in NSWorkspace.sharedWorkspace.runningApplications) {
            pid_t pid = app.processIdentifier;
            NSString *name = app.localizedName;
            if (pid > 0 && name.length && !app.terminated)
                names[@(pid).stringValue] = name;
        }
        return pico_json(names);
    }
}
bool pico_user_name(uint32_t uid, char *out, int size) {
    struct passwd pwd, *result = NULL;
    char buffer[16384];
    if (getpwuid_r(uid, &pwd, buffer, sizeof(buffer), &result) || !result || !result->pw_name)
        return false;
    strlcpy(out, result->pw_name, size);
    return true;
}

static NSData *routes(void) {
    int keys[] = {CTL_NET, PF_ROUTE, 0, 0, NET_RT_IFLIST2, 0};
    for (int i = 0; i < 3; i++) {
        size_t len = 0;
        if (sysctl(keys, 6, NULL, &len, NULL, 0) || !len || len > 16 * 1024 * 1024)
            break;
        NSMutableData *data = [NSMutableData dataWithLength:len];
        if (!sysctl(keys, 6, data.mutableBytes, &len, NULL, 0)) {
            data.length = len;
            return data;
        }
        if (errno != ENOMEM)
            break;
    }
    return nil;
}
// Interface type discovery walks the hardware registry. Cache only the stable
// mapping, never link state or byte counters. A new adapter invalidates it immediately.
static NSDictionary *interfaceKinds(NSDictionary *adapters) {
    static NSDictionary *known, *types;
    static NSTimeInterval expires;
    static NSObject *kindLock;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
      kindLock = [NSObject new];
    });
    @synchronized(kindLock) {
        NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
        if ([known isEqualToDictionary:adapters] && now < expires)
            return types;
        NSArray *all = CFBridgingRelease(SCNetworkInterfaceCopyAll());
        if (!all.count)
            return types ?: @{};
        NSMutableDictionary *kinds = [NSMutableDictionary dictionary];
        for (id obj in all) {
            SCNetworkInterfaceRef iface = (__bridge SCNetworkInterfaceRef)obj;
            NSString *name = (__bridge NSString *)SCNetworkInterfaceGetBSDName(iface);
            NSString *type = (__bridge NSString *)SCNetworkInterfaceGetInterfaceType(iface);
            if (!name)
                continue;
            if ([type isEqual:(__bridge NSString *)kSCNetworkInterfaceTypeIEEE80211])
                kinds[name] = @"wifi";
            if ([type isEqual:(__bridge NSString *)kSCNetworkInterfaceTypeEthernet])
                kinds[name] = @"ethernet";
        }
        known = [adapters copy];
        types = [kinds copy];
        expires = now + 300;
        return types;
    }
}

// Byte counters and kernel flags are always fresh. Refresh configd metadata
// on interface changes and at most every 30s while the interfaces are stable.
static NSDictionary *interfaceLinks(NSDictionary *names) {
    static NSDictionary *known, *links;
    static NSTimeInterval expires;
    static NSObject *lock;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ lock = [NSObject new]; });
    @synchronized(lock) {
        NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
        if (now >= expires || ![known isEqualToDictionary:names]) {
            links = CFBridgingRelease(SCDynamicStoreCopyMultiple(
                NULL, NULL, (__bridge CFArrayRef) @[ @"State:/Network/Interface/.*/Link" ]));
            known = [names copy];
            expires = now + 30;
        }
        return links;
    }
}

char *pico_interfaces(void) {
    @autoreleasepool {
        NSData *data = routes();
        if (!data)
            return NULL;
        // Resolve indexes once per snapshot. if_indextoname calls getifaddrs
        // for every single row, including all inactive and virtual interfaces.
        struct if_nameindex *list = if_nameindex();
        if (!list)
            return NULL;
        NSMutableDictionary *names = [NSMutableDictionary dictionary];
        NSMutableDictionary *adapters = [NSMutableDictionary dictionary];
        for (struct if_nameindex *it = list; it->if_index && it->if_name; ++it) {
            NSString *name = @(it->if_name);
            names[@(it->if_index)] = name;
            if ([name hasPrefix:@"en"])
                adapters[name] = @(it->if_index);
        }
        if_freenameindex(list);
        NSDictionary *kinds = interfaceKinds(adapters);
        NSDictionary *links = interfaceLinks(names);
        NSMutableArray *rows = [NSMutableArray array];
        const uint8_t *p = data.bytes;
        for (size_t off = 0; off < data.length;) {
            if (data.length - off < 4)
                return NULL;
            uint16_t len;
            memcpy(&len, p + off, sizeof(len));
            if (len < 4 || len > data.length - off || p[off + 2] != RTM_VERSION)
                return NULL;
            if (p[off + 3] == RTM_IFINFO2) {
                struct if_msghdr2 m;
                if (len < sizeof(m))
                    return NULL;
                memcpy(&m, p + off, sizeof(m));
                NSString *name = names[@(m.ifm_index)];
                if (name) {
                    NSNumber *active = links[
                        [NSString stringWithFormat:@"State:/Network/Interface/%@/Link", name]][@"Active"];
                    NSString *status = !(m.ifm_flags & IFF_UP)       ? @"disabled"
                                       : active                      ? (active.boolValue ? @"up" : @"down")
                                       : (m.ifm_flags & IFF_RUNNING) ? @"running"
                                                                     : @"unknown";
                    NSString *kind = kinds[name];
                    if (m.ifm_flags & IFF_LOOPBACK)
                        kind = @"loopback";
                    else if ((m.ifm_flags & IFF_POINTOPOINT) || ![name hasPrefix:@"en"] ||
                             m.ifm_data.ifi_type != IFT_ETHER)
                        kind = @"virtual";
                    [rows addObject:@{
                        @"key" : name,
                        @"index" : @(m.ifm_index),
                        @"kind" : kind ?: @"unknown",
                        @"status" : status,
                        @"rx" : @(m.ifm_data.ifi_ibytes),
                        @"tx" : @(m.ifm_data.ifi_obytes)
                    }];
                }
            }
            off += len;
        }
        return pico_json(rows);
    }
}

static dispatch_source_t pressure;
static id thermalToken;
static int pressureLevel, thermalLevel;
static NSObject *levelLock(void) {
    static NSObject *lock;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
      lock = [NSObject new];
    });
    return lock;
}
static void updateThermal(void) { thermalLevel = (int)NSProcessInfo.processInfo.thermalState; }
void pico_events(bool enable) {
    @autoreleasepool {
        @synchronized(levelLock()) {
            if (pressure) {
                dispatch_source_cancel(pressure);
                pressure = nil;
            }
            if (thermalToken) {
                [NSNotificationCenter.defaultCenter removeObserver:thermalToken];
                thermalToken = nil;
            }
            if (!enable)
                return;
            updateThermal();
            thermalToken = [NSNotificationCenter.defaultCenter
                addObserverForName:NSProcessInfoThermalStateDidChangeNotification
                            object:nil
                             queue:nil
                        usingBlock:^(NSNotification *__unused note) {
                          @synchronized(levelLock()) {
                              updateThermal();
                          }
                        }];
            pressureLevel = 0;
            pressure =
                dispatch_source_create(DISPATCH_SOURCE_TYPE_MEMORYPRESSURE, 0,
                                       DISPATCH_MEMORYPRESSURE_NORMAL | DISPATCH_MEMORYPRESSURE_WARN |
                                           DISPATCH_MEMORYPRESSURE_CRITICAL,
                                       dispatch_get_main_queue());
            if (pressure) {
                __weak dispatch_source_t weak = pressure;
                dispatch_source_set_event_handler(pressure, ^{
                  @synchronized(levelLock()) {
                      if (pressure && pressure == weak)
                          pressureLevel = (int)dispatch_source_get_data(pressure);
                  }
                });
                dispatch_resume(pressure);
            }
            readSys("kern.memorystatus_vm_pressure_level", &pressureLevel, sizeof(pressureLevel));
        }
    }
}
void pico_levels(int *p, int *t) {
    @autoreleasepool {
        @synchronized(levelLock()) {
            *p = pressureLevel;
            *t = thermalLevel;
        }
    }
}
void pico_observe(NSWindow *window, void (*change)(int)) {
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    static NSMutableArray *tokens;
    for (id token in tokens)
        [center removeObserver:token];
    tokens = [NSMutableArray array];
    __weak NSWindow *weak = window;
    for (NSString *name in @[
             NSWindowDidMiniaturizeNotification, NSWindowDidDeminiaturizeNotification,
             NSApplicationDidHideNotification, NSApplicationDidUnhideNotification
         ]) {
        [tokens addObject:[center addObserverForName:name
                                              object:[name hasPrefix:@"NSWindow"] ? window : NSApp
                                               queue:NSOperationQueue.mainQueue
                                          usingBlock:^(NSNotification *__unused note) {
                                            NSWindow *current = weak;
                                            if (current)
                                                change(current.visible && !current.miniaturized && !NSApp.hidden);
                                          }]];
    }
}
void pico_wake(void (*change)(int)) {
    [NSWorkspace.sharedWorkspace.notificationCenter addObserverForName:NSWorkspaceDidWakeNotification
                                                                object:nil
                                                                 queue:NSOperationQueue.mainQueue
                                                            usingBlock:^(NSNotification *__unused note) {
                                                              change(2);
                                                            }];
}

char *pico_volume(void) {
    @autoreleasepool {
        struct statfs v;
        if (statfs("/System/Volumes/Data", &v) && statfs("/", &v))
            return NULL;
        if (!(v.f_flags & MNT_LOCAL))
            return NULL;
        return pico_json(@{@"total" : @(v.f_blocks * v.f_bsize), @"available" : @(v.f_bavail * v.f_bsize)});
    }
}
char *pico_io(void) {
    @autoreleasepool {
        io_iterator_t it = 0;
        if (IOServiceGetMatchingServices(MACH_PORT_NULL, IOServiceMatching("IOBlockStorageDriver"), &it))
            return NULL;
        NSMutableArray *devices = [NSMutableArray array];
        io_object_t dev;
        while ((dev = IOIteratorNext(it))) {
            NSDictionary *stats = pico_prop(dev, @"Statistics");
            uint64_t key;
            if (!IORegistryEntryGetRegistryEntryID(dev, &key) && stats[@"Bytes (Read)"] &&
                stats[@"Bytes (Write)"])
                [devices addObject:@{
                    @"key" : @(key).stringValue,
                    @"index" : @(key),
                    @"rx" : stats[@"Bytes (Read)"],
                    @"tx" : stats[@"Bytes (Write)"]
                }];
            IOObjectRelease(dev);
        }
        IOObjectRelease(it);
        return pico_json(devices);
    }
}
char *pico_battery(void) {
    @autoreleasepool {
        id info = CFBridgingRelease(IOPSCopyPowerSourcesInfo());
        if (!info)
            return NULL;
        NSArray *sources = CFBridgingRelease(IOPSCopyPowerSourcesList((__bridge CFTypeRef)info));
        for (id source in sources) {
            NSDictionary *d = (__bridge NSDictionary *)IOPSGetPowerSourceDescription(
                (__bridge CFTypeRef)info, (__bridge CFTypeRef)source);
            if (![d[@kIOPSTypeKey] isEqual:@kIOPSInternalBatteryType] || ![d[@kIOPSIsPresentKey] boolValue])
                continue;
            double max = [d[@kIOPSMaxCapacityKey] doubleValue];
            if (!d[@kIOPSCurrentCapacityKey] || max <= 0)
                return NULL;
            double pct = [d[@kIOPSCurrentCapacityKey] doubleValue] * 100 / max;
            if (pct < 0 || pct > 100)
                return NULL;
            BOOL ac = [d[@kIOPSPowerSourceStateKey] isEqual:@kIOPSACPowerValue];
            NSString *status = !ac                                  ? @"discharging"
                               : [d[@kIOPSIsChargingKey] boolValue] ? @"charging"
                               : pct >= 100                         ? @"full"
                                                                    : @"plugged";
            NSMutableDictionary *b = [@{@"percent" : @(pct), @"status" : status} mutableCopy];
            if (d[@"BatteryHealth"])
                b[@"health"] = d[@"BatteryHealth"];
            io_service_t bat =
                IOServiceGetMatchingService(MACH_PORT_NULL, IOServiceMatching("AppleSmartBattery"));
            if (bat && sources.count == 1) {
                CFMutableDictionaryRef properties = NULL;
                IORegistryEntryCreateCFProperties(bat, &properties, NULL, 0);
                NSDictionary *p = CFBridgingRelease(properties);
                if (p[@"CycleCount"])
                    b[@"cycles"] = p[@"CycleCount"];
                NSDictionary *cells = p[@"DesignCapacity"] ? p : p[@"BatteryData"];
                double design = [cells[@"DesignCapacity"] doubleValue],
                       full =
                           [(cells[@"NominalChargeCapacity"] ?: cells[@"AppleRawMaxCapacity"]) doubleValue];
                if (design > 100 && full > 100 && full / design < 1.5)
                    b[@"healthPct"] = @(100 * full / design);
                if (p[@"Voltage"] && p[@"Amperage"]) {
                    double w = [p[@"Voltage"] doubleValue] * [p[@"Amperage"] intValue] / 1e6;
                    if (fabs(w) < 300 && (w <= 0 || [status isEqual:@"charging"]))
                        b[@"watts"] = @(w);
                }
            }
            if (bat)
                IOObjectRelease(bat);
            return pico_json(b);
        }
        return pico_json(@{});
    }
}
