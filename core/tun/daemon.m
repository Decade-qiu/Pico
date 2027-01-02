// launchd owns the Mach service. All mutations are serialized on the main queue.
// Only the daemon holds the utun control socket. Passing that socket directly to
// Mihomo would leave routes alive if Pico died and its child became an orphan.
#import "protocol.h"
#import "identity.h"
#import <SystemConfiguration/SystemConfiguration.h>
#include <fcntl.h>
#include <libproc.h>
#include <net/if.h>
#include <net/if_utun.h>
#include <net/route.h>
#include <netinet/in.h>
#include <stddef.h>
#include <sys/ioctl.h>
#include <sys/kern_control.h>
#include <sys/sys_domain.h>
#include <sys/sysctl.h>
#include <unistd.h>

static xpc_connection_t owner;
static uid_t approvedUser;
static const char *approvedCore;
static int tunnel = -1, packets = -1;
static dispatch_source_t upstream, downstream, childExit;
static dispatch_queue_t packetQueue;
static dispatch_group_t drains;
static NSString *device, *outlet;
static unsigned int indexOwned;
static BOOL committed;
static NSArray *baseline;
static NSMutableArray *writes;
static dispatch_source_t idle;

static BOOL consoleUser(xpc_connection_t peer) {
    uid_t uid = 0;
    CFStringRef user = SCDynamicStoreCopyConsoleUser(NULL, &uid, NULL);
    if (!user) return NO;
    CFRelease(user);
    return uid != 0 && uid == approvedUser && uid == xpc_connection_get_euid(peer);
}

// Remain launch-on-demand after checking status or releasing a session.
static void armIdleExit(void) {
    if (!idle) return;
    dispatch_source_set_timer(idle, dispatch_time(DISPATCH_TIME_NOW, 30 * NSEC_PER_SEC),
                              DISPATCH_TIME_FOREVER, NSEC_PER_SEC);
}

static NSDictionary *state(NSString *key) {
    return CFBridgingRelease(SCDynamicStoreCopyValue(NULL, (__bridge CFStringRef)key));
}

static NSArray *network(void) {
    NSDictionary *v4 = state(@"State:/Network/Global/IPv4");
    NSDictionary *v6 = state(@"State:/Network/Global/IPv6");
    NSString *name = v4[@"PrimaryInterface"];
    if (![name hasPrefix:@"en"] || name.length < 3 ||
        [name substringFromIndex:2].integerValue < 0 ||
        ![name isEqualToString:[NSString stringWithFormat:@"en%ld", (long)[name substringFromIndex:2].integerValue]] ||
        !if_nametoindex(name.UTF8String) ||
        (v6[@"PrimaryInterface"] && ![v6[@"PrimaryInterface"] isEqual:name])) return nil;
    // Keep the snapshot private and in memory. No global DNS or proxy writes.
    return @[v4, v6 ?: @{}, state(@"State:/Network/Global/DNS") ?: @{}];
}

// Leave the all-zero key to the physical default route. Darwin uses that
// key for scoped fallback when Mihomo binds an outbound socket to enN.
// Each bit i covers first octets [2^i, 2^(i+1)), excluding only 0/8.
enum { IPv4Count = 8, IPv6Route = 1u << IPv4Count, IPv4Routes = IPv6Route - 1 };

static NSString *ipv4Prefix(unsigned i) {
    return [NSString stringWithFormat:@"%u.0.0.0/%u", 1u << i, 8 - i];
}

static unsigned expectedRoutes(BOOL ipv6) {
    return IPv4Routes | (ipv6 ? IPv6Route : 0);
}

// NET_RT_DUMP2 packs sockaddrs in bit order on 4-byte boundaries. Netmasks
// may omit trailing zero bytes. All managed prefixes fit in one mask byte.
static BOOL maskMatches(const struct rt_msghdr2 *r, size_t offset, size_t width, unsigned prefix) {
    if (!(r->rtm_addrs & RTA_NETMASK)) return NO;
    const uint8_t *p = (const uint8_t *)(r + 1);
    const uint8_t *end = (const uint8_t *)r + r->rtm_msglen;
    for (int bit = RTA_DST; bit < RTA_NETMASK; bit <<= 1) {
        if (!(r->rtm_addrs & bit)) continue;
        if (p >= end) return NO;
        size_t step = *p ? ((*p + 3u) & ~3u) : 4u;
        if (step > (size_t)(end - p)) return NO;
        p += step;
    }
    if (p >= end || *p > end - p || *p <= offset ||
        p[offset] != (uint8_t)(0xffu << (8 - prefix))) return NO;
    for (size_t i = offset + 1; i < *p && i < offset + width; i++)
        if (p[i]) return NO;
    return YES;
}

// Reject another unscoped VPN route and verify the installed split routes.
// Link-local IPv6 routes on idle Apple utun devices are normally present.
static BOOL checkRoutes(const uint8_t *bytes, size_t size, unsigned expected) {
    unsigned found = 0;
    for (size_t pos = 0; pos < size;) {
        const struct rt_msghdr2 *r = (const void *)(bytes + pos);
        if (size - pos < sizeof(*r) || r->rtm_msglen < sizeof(*r) ||
            r->rtm_msglen > size - pos) return NO;
        pos += r->rtm_msglen;
        if (!(r->rtm_addrs & RTA_DST) || !(r->rtm_flags & RTF_UP) ||
            (r->rtm_flags & (RTF_IFSCOPE | RTF_HOST | RTF_LLINFO))) continue;
        const struct sockaddr *dst = (const void *)(r + 1);
        if (r->rtm_msglen < sizeof(*r) + 2) return NO;
        BOOL ours = r->rtm_index && r->rtm_index == indexOwned;
        char name[IF_NAMESIZE] = {0};
        if (!ours && (!if_indextoname(r->rtm_index, name) ||
            (strncmp(name, "utun", 4) && strncmp(name, "ppp", 3) && strncmp(name, "ipsec", 5)))) continue;
        if (dst->sa_family == AF_INET && r->rtm_msglen >= sizeof(*r) + sizeof(struct sockaddr_in)) {
            uint32_t address = ntohl(((const struct sockaddr_in *)dst)->sin_addr.s_addr);
            if (address >= 0xe0000000) continue;
            if (!ours || !address) return NO;
            for (unsigned i = 0; i < IPv4Count; i++) {
                if (address == (1u << (24 + i)) &&
                    maskMatches(r, offsetof(struct sockaddr_in, sin_addr), 4, 8 - i))
                    found |= 1u << i;
            }
        }
        if (dst->sa_family == AF_INET6 && r->rtm_msglen >= sizeof(*r) + sizeof(struct sockaddr_in6)) {
            const struct in6_addr *address = &((const struct sockaddr_in6 *)dst)->sin6_addr;
            if (IN6_IS_ADDR_LINKLOCAL(address) || IN6_IS_ADDR_MULTICAST(address) ||
                (address->s6_addr[0] & 0xfe) == 0xfc) continue;
            if (!ours) return NO;
            static const uint8_t global[16] = {0x20};
            if (!memcmp(address->s6_addr, global, sizeof(global)) &&
                maskMatches(r, offsetof(struct sockaddr_in6, sin6_addr), 16, 3))
                found |= IPv6Route;
        }
    }
    return found == expected;
}

static BOOL routesHealthy(unsigned expected) {
    int mib[] = {CTL_NET, PF_ROUTE, 0, AF_UNSPEC, NET_RT_DUMP2, 0};
    size_t size = 0;
    if (sysctl(mib, 6, NULL, &size, NULL, 0) || size > 32 * 1024 * 1024) return NO;
    size += 16384;
    NSMutableData *data = [NSMutableData dataWithLength:size];
    if (sysctl(mib, 6, data.mutableBytes, &size, NULL, 0)) return NO;
    return checkRoutes(data.bytes, size, expected);
}

static BOOL ownsCore(xpc_connection_t peer, pid_t pid) {
    struct proc_bsdinfo info = {0};
    char core[PROC_PIDPATHINFO_MAXSIZE], app[PROC_PIDPATHINFO_MAXSIZE];
    pid_t parent = xpc_connection_get_pid(peer);
    if (pid <= 1 || proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, sizeof(info)) != sizeof(info) ||
        info.pbi_ppid != (uint32_t)parent || info.pbi_uid != xpc_connection_get_euid(peer) ||
        proc_pidpath(parent, app, sizeof(app)) <= 0 || proc_pidpath(pid, core, sizeof(core)) <= 0)
        return NO;
    NSString *expected = [[@(app) stringByDeletingLastPathComponent] stringByAppendingPathComponent:@"pico-mihomo"];
    return [expected isEqualToString:@(core)] && processMatches(pid, approvedCore);
}

static BOOL run(NSString *tool, NSArray *args) {
    // Only fixed tools, fixed prefixes and the kernel-assigned utun name.
    NSTask *task = [NSTask new];
    task.executableURL = [NSURL fileURLWithPath:tool];
    task.arguments = args;
    task.environment = @{};
    task.standardOutput = NSFileHandle.fileHandleWithNullDevice;
    task.standardError = NSFileHandle.fileHandleWithNullDevice;
    if (![task launchAndReturnError:NULL]) return NO;
    [task waitUntilExit];
    if (task.terminationStatus) return NO;
    [writes addObject:args];
    return YES;
}

static int restore(void) {
    // Never issue a route delete by prefix. The kernel detaches only routes
    // still bound to this interface when its last descriptor closes.
    if (childExit) { dispatch_source_cancel(childExit); childExit = nil; }
    if (upstream) { dispatch_source_cancel(upstream); upstream = nil; }
    if (downstream) { dispatch_source_cancel(downstream); downstream = nil; }
    // Dispatch must finish unregistering the sockets before they can be closed
    // or their descriptor numbers reused by another session.
    if (drains) {
        dispatch_group_wait(drains, DISPATCH_TIME_FOREVER);
        drains = nil;
    }
    if (packets >= 0) close(packets);
    if (tunnel >= 0) close(tunnel);
    packets = tunnel = -1;
    for (int i = 0; i < 50 && indexOwned && if_nametoindex(device.UTF8String) == indexOwned; i++)
        usleep(10000);
    BOOL residual = indexOwned && if_nametoindex(device.UTF8String) == indexOwned;
    committed = NO;
    owner = nil;
    baseline = nil;
    writes = nil;
    // Keep an unconfirmed interface for a later Release to recheck.
    if (!residual) indexOwned = 0;
    armIdleExit();
    return residual ? CleanupRequired : Ready;
}

static int prepare(xpc_connection_t peer, xpc_object_t reply) {
    if (owner) return Conflict;
    if (!consoleUser(peer)) return Denied;
    if (indexOwned && restore() != Ready) return CleanupRequired;
    baseline = network();
    if (!baseline || !routesHealthy(0)) return Conflict;
    outlet = baseline[0][@"PrimaryInterface"];
    writes = [NSMutableArray array];
    owner = peer;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 30 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
        if (owner == peer && !committed) restore();
    });
    struct ctl_info ctl = {0};
    strlcpy(ctl.ctl_name, UTUN_CONTROL_NAME, sizeof(ctl.ctl_name));
    tunnel = socket(PF_SYSTEM, SOCK_DGRAM, SYSPROTO_CONTROL);
    if (tunnel < 0 || fcntl(tunnel, F_SETFD, FD_CLOEXEC) || ioctl(tunnel, CTLIOCGINFO, &ctl)) return NetworkFailure;
    struct sockaddr_ctl addr = {.sc_len = sizeof(addr), .sc_family = AF_SYSTEM,
        .ss_sysaddr = AF_SYS_CONTROL, .sc_id = ctl.ctl_id};
    char name[IF_NAMESIZE] = {0};
    socklen_t len = sizeof(name);
    if (connect(tunnel, (struct sockaddr *)&addr, sizeof(addr)) ||
        getsockopt(tunnel, SYSPROTO_CONTROL, UTUN_OPT_IFNAME, name, &len) ||
        strncmp(name, "utun", 4) || !(indexOwned = if_nametoindex(name))) return NetworkFailure;
    device = @(name);
    int pair[2];
    if (socketpair(AF_UNIX, SOCK_DGRAM, 0, pair)) return NetworkFailure;
    packets = pair[0];
    int size = 512 * 1024;
    for (int i = 0; i < 2; i++) {
        setsockopt(pair[i], SOL_SOCKET, SO_RCVBUF, &size, sizeof(size));
        setsockopt(pair[i], SOL_SOCKET, SO_SNDBUF, &size, sizeof(size));
    }
    xpc_dictionary_set_fd(reply, "packet", pair[1]);
    close(pair[1]);
    xpc_dictionary_set_int64(reply, "unit", atoi(name + 4));
    xpc_dictionary_set_int64(reply, "outlet", [outlet substringFromIndex:2].integerValue);
    if (fcntl(packets, F_SETFD, FD_CLOEXEC) || fcntl(tunnel, F_SETFL, O_NONBLOCK) ||
        fcntl(packets, F_SETFL, O_NONBLOCK)) return NetworkFailure;
    return Ready;
}

static dispatch_source_t forward(int from, int to) {
    xpc_connection_t session = owner;
    dispatch_source_t source = dispatch_source_create(DISPATCH_SOURCE_TYPE_READ, from, 0, packetQueue);
    dispatch_group_enter(drains);
    dispatch_source_set_cancel_handler(source, ^{ dispatch_group_leave(drains); });
    dispatch_source_set_event_handler(source, ^{
        // Bounded batches keep health checks and disconnects responsive.
        uint8_t packet[1504];
        for (int i = 0; i < 128; ++i) {
            ssize_t n = read(from, packet, sizeof(packet));
            if (n <= 0) break;
            if (n > 4 && write(to, packet, n) < 0 && errno != EAGAIN && errno != ENOBUFS) {
                dispatch_async(dispatch_get_main_queue(), ^{
                    if (owner == session) restore();
                });
                return;
            }
        }
    });
    dispatch_activate(source);
    return source;
}

static int commit(xpc_connection_t peer, int pid) {
    if (committed || !consoleUser(peer) || !ownsCore(peer, pid)) return WrongOwner;
    if (![network() isEqual:baseline] || !routesHealthy(0)) return Conflict;
    childExit = dispatch_source_create(DISPATCH_SOURCE_TYPE_PROC, pid, DISPATCH_PROC_EXIT, dispatch_get_main_queue());
    if (!childExit) return WrongOwner;
    dispatch_source_set_event_handler(childExit, ^{ if (owner == peer) restore(); });
    dispatch_activate(childExit);
    if (!ownsCore(peer, pid)) return WrongOwner;
    BOOL ipv6 = baseline[1][@"PrimaryInterface"] != nil;
    if (!run(@"/sbin/ifconfig", @[device, @"inet", @"198.18.0.1", @"198.18.0.1",
                                @"netmask", @"255.255.255.252", @"mtu", @"1500", @"up"]) ||
        (ipv6 && !run(@"/sbin/ifconfig", @[device, @"inet6", @"fdfe:dcba:9876::1", @"prefixlen", @"126", @"alias"])))
        return NetworkFailure;
    for (unsigned i = 0; i < IPv4Count; i++) {
        if (!run(@"/sbin/route", @[@"-n", @"add", @"-net", ipv4Prefix(i), @"-interface", device]))
            return NetworkFailure;
    }
    if ((ipv6 && !run(@"/sbin/route", @[@"-n", @"add", @"-inet6", @"2000::/3", @"-interface", device])) ||
        !routesHealthy(expectedRoutes(ipv6))) return NetworkFailure;
    drains = dispatch_group_create();
    upstream = forward(tunnel, packets);
    downstream = forward(packets, tunnel);
    committed = YES;
    return Ready;
}

static void handle(xpc_connection_t peer, xpc_object_t msg) {
    if (xpc_get_type(msg) != XPC_TYPE_DICTIONARY) {
        if (owner == peer) restore();
        return;
    }
    xpc_object_t reply = xpc_dictionary_create_reply(msg);
    if (!reply) return;
    const char *version = xpc_dictionary_get_string(msg, "version");
    int rc = Incompatible;
    if (version && !strcmp(version, PICO_PROTOCOL)) {
        int action = (int)xpc_dictionary_get_int64(msg, "action");
        if (action == Probe) {
            if (!owner) armIdleExit();
            rc = Ready;
        }
        else if (action == Prepare) rc = prepare(peer, reply);
        // Health, child exit or a failed write may already have released this session.
        else if (action == Release) rc = owner && owner != peer ? WrongOwner : restore();
        else if (owner != peer) rc = WrongOwner;
        else if (action == Commit) rc = commit(peer, (int)xpc_dictionary_get_int64(msg, "pid"));
        else if (action == Health)
            rc = committed && consoleUser(peer) && [network() isEqual:baseline] &&
                routesHealthy(expectedRoutes(baseline[1][@"PrimaryInterface"] != nil)) ? Ready : Conflict;
    }
    if (rc != Ready && owner == peer && restore() != Ready) rc = CleanupRequired;
    xpc_dictionary_set_int64(reply, "result", rc);
    xpc_connection_send_message(peer, reply);
}

int main(int argc, const char *argv[]) {
    if (@available(macOS 14.4, *)) {
        // launchd reads these pins from the administrator-installed, root-owned plist.
        if (geteuid() != 0 || argc != 4 || !validHash(argv[1]) || !validHash(argv[2])) return 1;
        char *end = NULL;
        unsigned long uid = strtoul(argv[3], &end, 10);
        if (!uid || uid >= UINT32_MAX || *end) return 1;
        approvedUser = (uid_t)uid;
        approvedCore = argv[2];
        packetQueue = dispatch_queue_create(PICO_SERVICE ".packets", DISPATCH_QUEUE_SERIAL);
        idle = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
        dispatch_source_set_event_handler(idle, ^{ if (!owner) _exit(0); });
        armIdleExit();
        dispatch_activate(idle);
        xpc_connection_t listener = xpc_connection_create_mach_service(
            PICO_SERVICE, dispatch_get_main_queue(), XPC_CONNECTION_MACH_SERVICE_LISTENER);
        if (!pinPeer(listener, argv[1])) return 1;
        xpc_connection_set_event_handler(listener, ^(xpc_object_t peer) {
            if (xpc_get_type(peer) != XPC_TYPE_CONNECTION) return;
            xpc_connection_set_target_queue(peer, dispatch_get_main_queue());
            xpc_connection_set_event_handler(peer, ^(xpc_object_t msg) {
                @autoreleasepool { handle(peer, msg); }
            });
            xpc_connection_activate(peer);
        });
        xpc_connection_activate(listener);
        dispatch_main();
    }
    return 1;
}
