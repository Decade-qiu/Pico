// Never run the daemon or request a virtual interface. Exercise its packet
// path and FD transfer with two anonymous datagram pairs and local XPC.
#define PICO_APP_VERSION "test"
#define PICO_CORE_HASH "test"
#define main unused_daemon_entry_point
#import "../src-tauri/tun/daemon.m"
#undef main
#include <assert.h>
#include <poll.h>

// Synthetic NET_RT_DUMP2 messages, including a non-word-sized link gateway
// and a compressed netmask. Never add routes to the host for this test.
static void appendRoute(NSMutableData *table, BOOL ipv6, uint8_t first, uint8_t mask) {
    size_t addrLen = ipv6 ? sizeof(struct sockaddr_in6) : sizeof(struct sockaddr_in);
    size_t offset = ipv6 ? offsetof(struct sockaddr_in6, sin6_addr) : offsetof(struct sockaddr_in, sin_addr);
    size_t pos = table.length;
    size_t len = sizeof(struct rt_msghdr2) + addrLen + 12 + offset + 4;
    [table increaseLengthBy:len];
    struct rt_msghdr2 *r = table.mutableBytes + pos;
    r->rtm_msglen = len;
    r->rtm_index = indexOwned;
    r->rtm_addrs = RTA_DST | RTA_GATEWAY | RTA_NETMASK;
    r->rtm_flags = RTF_UP | RTF_STATIC;
    uint8_t *dst = (uint8_t *)(r + 1);
    dst[0] = addrLen;
    dst[1] = ipv6 ? AF_INET6 : AF_INET;
    dst[offset] = first;
    dst[addrLen] = 10;
    uint8_t *netmask = dst + addrLen + 12;
    netmask[0] = offset + 1;
    netmask[offset] = mask;
}

static void checkSplitRoutes(void) {
    indexOwned = 1234;
    NSArray *prefixes = @[@"1.0.0.0/8", @"2.0.0.0/7", @"4.0.0.0/6", @"8.0.0.0/5",
                          @"16.0.0.0/4", @"32.0.0.0/3", @"64.0.0.0/2", @"128.0.0.0/1"];
    const uint8_t masks[] = {0xff, 0xfe, 0xfc, 0xf8, 0xf0, 0xe0, 0xc0, 0x80};
    assert(IPv4Count == prefixes.count);
    NSMutableData *table = [NSMutableData data];
    for (unsigned i = 0; i < IPv4Count; i++) {
        assert([ipv4Prefix(i) isEqual:prefixes[i]]);
        appendRoute(table, NO, 1u << i, masks[i]);
    }
    assert(checkRoutes(table.bytes, table.length, expectedRoutes(NO)));
    assert(!checkRoutes(table.bytes, table.length, expectedRoutes(YES)));
    NSMutableData *misdirected = table.mutableCopy;
    struct rt_msghdr2 *first = misdirected.mutableBytes;
    first->rtm_index = 0;
    assert(!checkRoutes(misdirected.bytes, misdirected.length, expectedRoutes(NO)));
    first->rtm_index = indexOwned;
    first->rtm_flags |= RTF_IFSCOPE;
    assert(!checkRoutes(misdirected.bytes, misdirected.length, expectedRoutes(NO)));
    size_t stride = table.length / IPv4Count;
    for (unsigned i = 0; i < IPv4Count; i++) {
        NSMutableData *missing = table.mutableCopy;
        [missing replaceBytesInRange:NSMakeRange(i * stride, stride) withBytes:NULL length:0];
        assert(!checkRoutes(missing.bytes, missing.length, expectedRoutes(NO)));
        appendRoute(missing, NO, 1u << i, masks[(i + 1) % IPv4Count]);
        assert(!checkRoutes(missing.bytes, missing.length, expectedRoutes(NO)));
    }
    NSMutableData *zero = table.mutableCopy;
    appendRoute(zero, NO, 0, 0x80);
    assert(!checkRoutes(zero.bytes, zero.length, expectedRoutes(NO)));
    appendRoute(table, YES, 0x20, 0xe0);
    assert(checkRoutes(table.bytes, table.length, expectedRoutes(YES)));
    assert(!checkRoutes(table.bytes, table.length - 1, expectedRoutes(YES)));
    indexOwned = 0;
}

static int requestAction(xpc_connection_t client, int action, BOOL foreign) {
    xpc_object_t msg = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_string(msg, "version", PICO_PROTOCOL);
    xpc_dictionary_set_int64(msg, "action", action);
    xpc_dictionary_set_bool(msg, "foreign", foreign);
    xpc_object_t reply = xpc_connection_send_message_with_reply_sync(client, msg);
    assert(xpc_get_type(reply) == XPC_TYPE_DICTIONARY && xpc_dictionary_get_value(reply, "result"));
    return (int)xpc_dictionary_get_int64(reply, "result");
}

static void checkPacket(int source, int target, uint8_t family) {
    uint8_t sent[1504] = {0, 0, 0, family};
    sent[1503] = 0xff;
    assert(write(source, sent, sizeof(sent)) == sizeof(sent));
    struct pollfd ready = { .fd = target, .events = POLLIN };
    assert(poll(&ready, 1, 2000) == 1);
    uint8_t received[1504];
    assert(read(target, received, sizeof(received)) == sizeof(received));
    assert(!memcmp(sent, received, sizeof(sent)));
}

static void checkPeerExit(xpc_connection_t client) {
    int a[2], b[2];
    assert(socketpair(AF_UNIX, SOCK_DGRAM, 0, a) == 0);
    assert(socketpair(AF_UNIX, SOCK_DGRAM, 0, b) == 0);
    owner = client;
    tunnel = a[0];
    packets = b[0];
    assert(fcntl(tunnel, F_SETFL, O_NONBLOCK) == 0);
    assert(fcntl(packets, F_SETFL, O_NONBLOCK) == 0);
    drains = dispatch_group_create();
    upstream = forward(tunnel, packets);
    close(b[1]);
    assert(write(a[1], "packet", 6) == 6);
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:2];
    while (owner && deadline.timeIntervalSinceNow > 0)
        [NSRunLoop.mainRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
    assert(!owner && tunnel == -1 && packets == -1);
    assert(requestAction(client, Release, NO) == Ready);
    close(a[1]);
}

int main(void) {
    @autoreleasepool {
        checkSplitRoutes();
        SecCodeRef self = NULL;
        SecStaticCodeRef executable = NULL;
        assert(SecCodeCopySelf(kSecCSDefaultFlags, &self) == errSecSuccess);
        assert(SecCodeCopyStaticCode(self, kSecCSDefaultFlags, &executable) == errSecSuccess);
        NSString *hash = codeHash(executable);
        CFRelease(executable);
        CFRelease(self);
        assert(processMatches(getpid(), hash.UTF8String));
        assert(!processMatches(getpid(), "0000000000000000000000000000000000000000"));
        assert(!validHash("invalid"));
        packetQueue = dispatch_queue_create("test.pico.packets", DISPATCH_QUEUE_SERIAL);
        xpc_connection_t server = xpc_connection_create(NULL, NULL);
        assert(pinPeer(server, hash.UTF8String));
        xpc_connection_set_event_handler(server, ^(xpc_object_t peer) {
            if (xpc_get_type(peer) != XPC_TYPE_CONNECTION) return;
            xpc_connection_set_event_handler(peer, ^(xpc_object_t msg) {
                if (xpc_get_type(msg) != XPC_TYPE_DICTIONARY) return;
                int action = (int)xpc_dictionary_get_int64(msg, "action");
                if (action == Health || action == Release) {
                    // An uncommitted session fails Health without touching the network.
                    if (action == Health) owner = peer;
                    if (xpc_dictionary_get_bool(msg, "foreign")) owner = server;
                    handle(peer, msg);
                    return;
                }
                xpc_object_t response = xpc_dictionary_create_reply(msg);
                int fd = xpc_dictionary_dup_fd(msg, "packet");
                assert(fd >= 0);
                xpc_dictionary_set_fd(response, "packet", fd);
                close(fd);
                xpc_connection_send_message(peer, response);
            });
            xpc_connection_activate(peer);
        });
        xpc_connection_activate(server);
        xpc_connection_t client = xpc_connection_create_from_endpoint(xpc_endpoint_create(server));
        assert(pinPeer(client, hash.UTF8String));
        xpc_connection_set_event_handler(client, ^(xpc_object_t event) { (void)event; });
        xpc_connection_activate(client);
        assert(requestAction(client, Health, NO) == Conflict);
        assert(requestAction(client, Release, NO) == Ready);
        assert(requestAction(client, Release, NO) == Ready);
        assert(requestAction(client, Release, YES) == WrongOwner);
        assert(requestAction(client, Release, NO) == WrongOwner);
        assert(restore() == Ready);
        // A stable, read-only interface lookup simulates a device that failed
        // to disappear. Retrying Release must not hide that cleanup failure.
        device = @"lo0";
        indexOwned = if_nametoindex(device.UTF8String);
        assert(indexOwned);
        assert(requestAction(client, Health, NO) == CleanupRequired);
        assert(requestAction(client, Release, NO) == CleanupRequired);
        indexOwned = 0;
        assert(requestAction(client, Release, NO) == Ready);
        checkPeerExit(client);
        for (int i = 0; i < 20; i++) {
            int a[2], b[2];
            assert(socketpair(AF_UNIX, SOCK_DGRAM, 0, a) == 0);
            assert(socketpair(AF_UNIX, SOCK_DGRAM, 0, b) == 0);
            tunnel = a[0];
            packets = b[0];
            assert(fcntl(tunnel, F_SETFL, O_NONBLOCK) == 0);
            assert(fcntl(packets, F_SETFL, O_NONBLOCK) == 0);
            xpc_object_t msg = xpc_dictionary_create(NULL, NULL, 0);
            xpc_dictionary_set_fd(msg, "packet", b[1]);
            close(b[1]);
            xpc_object_t response = xpc_connection_send_message_with_reply_sync(client, msg);
            if (xpc_get_type(response) == XPC_TYPE_ERROR) { fprintf(stderr, "%s\n", xpc_dictionary_get_string(response, XPC_ERROR_KEY_DESCRIPTION)); return 1; }
            assert(xpc_get_type(response) == XPC_TYPE_DICTIONARY);
            int received = xpc_dictionary_dup_fd(response, "packet");
            assert(received >= 0);
            drains = dispatch_group_create();
            upstream = forward(tunnel, packets);
            downstream = forward(packets, tunnel);
            checkPacket(a[1], received, AF_INET);
            checkPacket(received, a[1], AF_INET6);
            assert(restore() == Ready);
            assert(restore() == Ready);
            close(a[1]);
            close(received);
        }
        xpc_connection_cancel(client);
        xpc_connection_cancel(server);
        puts("TUN split routes, simulated XPC and 20 packet relay cycles passed");
    }
    return 0;
}
