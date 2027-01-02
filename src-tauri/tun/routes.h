// Read-only checks. Mihomo owns the interface and routes.
#include <net/if.h>
#include <net/route.h>
#include <sys/sysctl.h>
static unsigned int indexOwned;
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

