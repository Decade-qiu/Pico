#import "protocol.h"
#import "identity.h"
#include <fcntl.h>
#include <unistd.h>

// Called on blocking workers only. A timed-out connection is cancelled rather
// than re-used, so even a late commit loses its session and all its routes.
static xpc_connection_t connectService(void) {
    if (@available(macOS 14.4, *)) {
        xpc_connection_t c = xpc_connection_create_mach_service(
            PICO_SERVICE, NULL, XPC_CONNECTION_MACH_SERVICE_PRIVILEGED);
        if (!pinPeer(c, PICO_HELPER_CDHASH)) return nil;
        xpc_connection_set_event_handler(c, ^(xpc_object_t event) { (void)event; });
        xpc_connection_activate(c);
        return c;
    }
    return nil;
}

static int request(xpc_connection_t c, int action, int pid, int *fd, int *unit, int *outlet) {
    if (!c) return Unavailable;
    xpc_object_t msg = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_int64(msg, "action", action);
    xpc_dictionary_set_int64(msg, "pid", pid);
    xpc_dictionary_set_string(msg, "version", PICO_PROTOCOL);
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    __block xpc_object_t reply = nil;
    xpc_connection_send_message_with_reply(c, msg, dispatch_get_global_queue(0, 0), ^(xpc_object_t r) {
        reply = r;
        dispatch_semaphore_signal(done);
    });
    if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) ||
        !reply || xpc_get_type(reply) != XPC_TYPE_DICTIONARY ||
        !xpc_dictionary_get_value(reply, "result")) return Unavailable;
    int result = (int)xpc_dictionary_get_int64(reply, "result");
    if (result == Ready && action == Prepare) {
        *fd = xpc_dictionary_dup_fd(reply, "packet");
        if (*fd < 0) return Unavailable;
        if (*fd < 3 || fcntl(*fd, F_SETFD, FD_CLOEXEC)) {
            close(*fd);
            return Unavailable;
        }
        *unit = (int)xpc_dictionary_get_int64(reply, "unit");
        *outlet = (int)xpc_dictionary_get_int64(reply, "outlet");
    }
    return result;
}

static NSString *identity(NSURL *url, BOOL verify) {
    SecStaticCodeRef code = NULL;
    if (SecStaticCodeCreateWithPath((__bridge CFURLRef)url, kSecCSDefaultFlags, &code)) return nil;
    NSString *hash = codeHash(code);
    if (verify && SecStaticCodeCheckValidity(code, kSecCSStrictValidate | kSecCSCheckNestedCode, NULL))
        hash = nil;
    CFRelease(code);
    return hash;
}

int pico_tun_identity(int verify, char appHash[41], char coreHash[41]) {
    @autoreleasepool {
        if (@available(macOS 14.4, *)) {
            NSBundle *bundle = NSBundle.mainBundle;
            if (![bundle.bundleIdentifier isEqualToString:@"com.qzj.pico"]) return InvalidBundle;
            NSURL *core = [bundle.executableURL.URLByDeletingLastPathComponent
                URLByAppendingPathComponent:@"pico-mihomo"];
            NSString *app = identity(bundle.bundleURL, verify);
            NSString *mihomo = identity(core, verify);
            if (!validHash(mihomo.UTF8String) || !processMatches(getpid(), app.UTF8String))
                return InvalidBundle;
            strlcpy(appHash, app.UTF8String, 41);
            strlcpy(coreHash, mihomo.UTF8String, 41);
            return Ready;
        }
        return Unsupported;
    }
}

int pico_tun_probe(void) {
    @autoreleasepool {
        xpc_connection_t c = connectService();
        int rc = request(c, Probe, 0, NULL, NULL, NULL);
        if (c) xpc_connection_cancel(c);
        return rc;
    }
}

int pico_tun_open(void **session, int *fd, int *unit, int *outlet) {
    @autoreleasepool {
        xpc_connection_t c = connectService();
        int rc = request(c, Prepare, 0, fd, unit, outlet);
        if (rc == Ready) *session = (__bridge_retained void *)c;
        else if (c) xpc_connection_cancel(c);
        return rc;
    }
}

int pico_tun_check(void *session, int pid) {
    @autoreleasepool {
        return request((__bridge xpc_connection_t)session, pid ? Commit : Health, pid, NULL, NULL, NULL);
    }
}

int pico_tun_close(void *session) {
    @autoreleasepool {
        xpc_connection_t c = (__bridge_transfer xpc_connection_t)session;
        int rc = request(c, Release, 0, NULL, NULL, NULL);
        xpc_connection_cancel(c);
        return rc;
    }
}
