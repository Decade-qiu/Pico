// Exercise real process and port ownership checks without administrator access.
#define PICO_APP_VERSION "test"
#define PICO_CORE_HASH "test"
#define main unused_daemon_entry_point
#import "../src-tauri/tun/daemon.m"
#undef main
#define PICO_HELPER_CDHASH "0000000000000000000000000000000000000000"
#import "../src-tauri/tun/client.m"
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

static NSString *controllerRequest(xpc_connection_t client, NSString *method, NSString *resource, NSData *body) {
    int fd = -1;
    for (int i = 0; i < 100 && fd < 0; i++) {
        usleep(50000);
        request(client, ConnectController, -1, NULL, 0, &fd, NULL);
    }
    assert(fd >= 3);
    NSString *headers = [NSString stringWithFormat:
        @"%@ /%@ HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: %lu\r\n\r\n",
        method, resource, (unsigned long)body.length];
    assert(write(fd, headers.UTF8String, headers.length) == headers.length);
    if (body) assert(write(fd, body.bytes, body.length) == body.length);
    struct pollfd wait = {.fd = fd, .events = POLLIN};
    NSMutableData *data = [NSMutableData data];
    for (;;) {
        char buf[4096];
        assert(poll(&wait, 1, 3000) == 1);
        ssize_t n = read(fd, buf, sizeof(buf));
        assert(n >= 0 && data.length < 1024 * 1024);
        if (!n) break;
        [data appendBytes:buf length:n];
    }
    close(fd);
    return [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
}

static void exerciseService(NSString *exe, int port) {
    char tmp[] = "/private/tmp/pico-svc-XXXXXX";
    assert(mkdtemp(tmp));
    home = [@(tmp) stringByAppendingPathComponent:@"run"];
    NSString *hash = identity([NSURL fileURLWithPath:exe], YES);
    assert(hash && trustedCore(exe, hash.UTF8String));
    assert(!trustedCore(exe, PICO_HELPER_CDHASH));
    approvedCore = hash.UTF8String;
    NSString *app = identity(NSBundle.mainBundle.executableURL, NO);
    assert(app && processMatches(getpid(), app.UTF8String));
    xpc_connection_t server = xpc_connection_create(NULL, NULL);
    assert(pinPeer(server, app.UTF8String));
    xpc_connection_set_event_handler(server, ^(xpc_object_t peer) {
        if (xpc_get_type(peer) != XPC_TYPE_CONNECTION) return;
        xpc_connection_set_target_queue(peer, dispatch_get_main_queue());
        xpc_connection_set_event_handler(peer, ^(xpc_object_t msg) {
            if (xpc_get_type(msg) != XPC_TYPE_DICTIONARY) {
                if (owner == peer) stop();
                return;
            }
            xpc_object_t reply = xpc_dictionary_create_reply(msg);
            BOOL authorized = xpc_connection_get_pid(peer) == getpid();
            int rc = handleAction(peer, msg, reply, authorized);
            xpc_dictionary_set_int64(reply, "result", rc);
            xpc_connection_send_message(peer, reply);
        });
        xpc_connection_activate(peer);
    });
    xpc_connection_activate(server);
    xpc_endpoint_t endpoint = xpc_endpoint_create(server);
    xpc_connection_t client = xpc_connection_create_from_endpoint(endpoint);
    assert(pinPeer(client, app.UTF8String));
    xpc_connection_set_event_handler(client, ^(xpc_object_t e) { (void)e; });
    xpc_connection_activate(client);
    int binary = open(exe.fileSystemRepresentation, O_RDONLY);
    assert(binary >= 0);
    int prep = request(client, Prepare, binary, NULL, 0, NULL, NULL);
    if (prep) fprintf(stderr, "prepare rc=%d %s\n",prep,strerror(errno));
    assert(prep == Ready);
    close(binary);
    const char *rev = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    NSString *config = [NSString stringWithFormat:@"{\"mixed-port\":%d,\"rules\":[\"MATCH,REJECT\"]}", port];
    FILE *f = tmpfile();
    assert(f && fputs(config.UTF8String, f) >= 0 && !fflush(f));
    assert(request(client, StageAsset, fileno(f), "../wrong", 0, NULL, NULL) == Denied);
    int pid = 0, current = 0;
    assert(request(client, StartCore, fileno(f), rev, 0, &pid, NULL) == Ready && pid > 1);
    assert(request(client, CoreStatus, -1, NULL, 0, &current, NULL) == Ready && current == pid);
    assert([controllerRequest(client, @"GET", @"version", nil) containsString:@"200 OK"]);
    assert(request(client, VerifyPortOwner, -1, NULL, port, &current, NULL) == Ready && current == pid);
    assert(request(client, VerifyPortOwner, -1, NULL, 0, NULL, NULL) == WrongOwner);
    NSData *payload = [NSJSONSerialization dataWithJSONObject:@{@"payload":config} options:0 error:nil];
    assert([controllerRequest(client, @"PUT", @"configs?force=true", payload) containsString:@"204 No Content"]);
    NSString *cfg = controllerRequest(client, @"GET", @"configs", nil);
    assert([cfg containsString:@"\"tun\":{\"enable\":false"]);
    assert(request(client, VerifyPortOwner, -1, NULL, port, &current, NULL) == Ready && current == pid);
    assert(request(client, StopCore, -1, NULL, 0, NULL, NULL) == Ready);
    assert(kill(pid, 0) == -1 && errno == ESRCH);
    assert(![NSFileManager.defaultManager fileExistsAtPath:home]);
    // A lost owner must release the child even without an explicit StopCore.
    binary = open(exe.fileSystemRepresentation, O_RDONLY);
    assert(binary >= 0 && request(client, Prepare, binary, NULL, 0, NULL, NULL) == Ready);
    close(binary);
    assert(request(client, StartCore, fileno(f), rev, 0, &pid, NULL) == Ready && pid > 1);
    fclose(f);
    xpc_connection_cancel(client);
    for (int i = 0; i < 80 && [NSFileManager.defaultManager fileExistsAtPath:home]; ++i)
        usleep(50000);
    assert(kill(pid, 0) == -1 && errno == ESRCH);
    assert(![NSFileManager.defaultManager fileExistsAtPath:home]);
    xpc_connection_cancel(server);
    assert(!rmdir(tmp));
}

int main(int argc, const char *argv[]) {
    @autoreleasepool {
        checkSplitRoutes();
        assert(!allowedAsset("../pico-mihomo") && !allowedAsset("cache.db"));
        assert(allowedAsset("Country.mmdb") && !allowedAsset("config.yaml"));
        assert(!digestName("0000") && !digestName(NULL));
        int tcp = socket(AF_INET, SOCK_STREAM, 0), udp = socket(AF_INET, SOCK_DGRAM, 0);
        struct sockaddr_in addr = {.sin_family=AF_INET, .sin_addr.s_addr=htonl(INADDR_LOOPBACK)};
        socklen_t len = sizeof(addr);
        assert(!bind(tcp, (struct sockaddr *)&addr, len));
        assert(!getsockname(tcp, (struct sockaddr *)&addr, &len));
        int port = ntohs(addr.sin_port);
        assert(!listen(tcp, 2));
        assert(!ownsPort(getpid(), port));
        assert(!bind(udp, (struct sockaddr *)&addr, len));
        assert(ownsPort(getpid(), port));
        close(tcp);
        assert(!ownsPort(getpid(), port));
        close(udp);
        assert(argc == 2 && getuid() != 0);
        NSString *exe = @(argv[1]);
        dispatch_async(dispatch_get_global_queue(0, 0), ^{
            @autoreleasepool {
                exerciseService(exe, port);
                exit(0);
            }
        });
    }
    dispatch_main();
}
