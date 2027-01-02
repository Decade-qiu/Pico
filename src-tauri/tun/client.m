#import "protocol.h"
#import "identity.h"
#include <fcntl.h>
#include <unistd.h>

static xpc_connection_t connectService(void) {
    xpc_connection_t c = xpc_connection_create_mach_service(
        PICO_SERVICE, NULL, XPC_CONNECTION_MACH_SERVICE_PRIVILEGED);
    if (!pinPeer(c, PICO_HELPER_CDHASH)) return nil;
    xpc_connection_set_event_handler(c, ^(xpc_object_t event) { (void)event; });
    xpc_connection_activate(c);
    return c;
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

int pico_core_service_identity(int verify, char appHash[41], char coreHash[41]) {
    @autoreleasepool {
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
}

// One connection owns a single instance. Never retry an ambiguous mutation
// against a new connection. Cancellation is also the daemon's death signal.
static int request(xpc_connection_t c, int action, int fd, const char *name, int port, int *value, int *startup) {
    if (!c) return Unavailable;
    xpc_object_t msg = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_int64(msg, "action", action);
    xpc_dictionary_set_string(msg, "version", PICO_PROTOCOL);
    if (action == CommitConfig && name) {
        NSArray *files = [@(name) componentsSeparatedByString:@","];
        xpc_dictionary_set_string(msg, "name", [files.firstObject UTF8String]);
        xpc_object_t keep = xpc_dictionary_create(NULL, NULL, 0);
        for (NSString *file in files) xpc_dictionary_set_bool(keep, file.UTF8String, true);
        xpc_dictionary_set_value(msg, "keep", keep);
    } else if (name) xpc_dictionary_set_string(msg, "name", name);
    if (fd >= 0) xpc_dictionary_set_fd(msg, "input", fd);
    xpc_dictionary_set_int64(msg, "port", port);
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    __block xpc_object_t reply = nil;
    xpc_connection_send_message_with_reply(c, msg, dispatch_get_global_queue(0, 0), ^(xpc_object_t r) {
        reply = r;
        dispatch_semaphore_signal(done);
    });
    if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 8 * NSEC_PER_SEC)) ||
        !reply || xpc_get_type(reply) != XPC_TYPE_DICTIONARY ||
        xpc_get_type(xpc_dictionary_get_value(reply, "result") ?: reply) != XPC_TYPE_INT64)
        return Unavailable;
    int rc = (int)xpc_dictionary_get_int64(reply, "result");
    if (startup) *startup = (int)xpc_dictionary_get_int64(reply, "diagnostic");
    if (rc == Ready && value) {
        if (action == ConnectController) {
            int sock = xpc_dictionary_dup_fd(reply, "controller");
            if (sock < 3 || fcntl(sock, F_SETFD, FD_CLOEXEC)) {
                if (sock >= 0) close(sock);
                return Unavailable;
            }
            *value = sock;
        } else {
            *value = (int)xpc_dictionary_get_int64(reply, action == NetworkStatus ? "network" : "pid");
        }
    }
    return rc;
}

int pico_core_service_probe(void) {
    @autoreleasepool {
        xpc_connection_t c = connectService();
        int rc = request(c, Probe, -1, NULL, 0, NULL, NULL);
        if (c) xpc_connection_cancel(c);
        return rc;
    }
}

int pico_core_service_prepare(void **handle, int exe) {
    @autoreleasepool {
        xpc_connection_t c = connectService();
        int rc = request(c, Prepare, exe, NULL, 0, NULL, NULL);
        if (rc == Ready) *handle = (__bridge_retained void *)c;
        else if (c) xpc_connection_cancel(c);
        return rc;
    }
}

int pico_core_service_request(void *handle, int action, int fd, const char *name, int port, int *value, int *startup) {
    @autoreleasepool {
        xpc_connection_t c = (__bridge xpc_connection_t)handle;
        int rc = request(c, action, fd, name, port, value, startup);
        if (action == StopCore) xpc_connection_cancel(c);
        return rc;
    }
}

void pico_core_service_release(void *handle) {
    @autoreleasepool {
        xpc_connection_t c = (__bridge_transfer xpc_connection_t)handle;
        xpc_connection_cancel(c);
    }
}
