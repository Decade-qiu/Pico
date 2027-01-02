// launchd owns the Mach service. All session mutations run on the main queue.
// The only executable is a verified private copy of the administrator-pinned core.
#import "protocol.h"
#import "identity.h"
#import <SystemConfiguration/SystemConfiguration.h>
#include <fcntl.h>
#include <libproc.h>
#include <netinet/in.h>
#include <spawn.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>
#import "routes.h"

static uid_t approvedUser;
static const char *approvedCore;
static xpc_connection_t listener, owner;
static dispatch_source_t idle, appExit, childExit, output, term;
static pid_t child;
static int diagnostic;
static NSString *revision;
static NSString *home = @"/private/var/run/com.qzj.pico.tun";
static NSString *path(NSString *file) { return [home stringByAppendingPathComponent:file]; }

static BOOL consoleUser(xpc_connection_t peer) {
    uid_t uid = 0;
    CFStringRef user = SCDynamicStoreCopyConsoleUser(NULL, &uid, NULL);
    if (!user) return NO;
    CFRelease(user);
    return uid != 0 && uid == approvedUser && uid == xpc_connection_get_euid(peer);
}

static void armIdleExit(void) {
    if (idle) dispatch_source_set_timer(idle, dispatch_time(DISPATCH_TIME_NOW, 30 * NSEC_PER_SEC),
                                       DISPATCH_TIME_FOREVER, NSEC_PER_SEC);
}

static BOOL digestName(const char *s) {
    return s && strlen(s) == 64 && strspn(s, "0123456789abcdef") == 64;
}

static BOOL allowedAsset(const char *name) {
    if (!name) return NO;
    return digestName(name) || !strcmp(name, "geoip.dat") || !strcmp(name, "geosite.dat") ||
           !strcmp(name, "Country.mmdb") || !strcmp(name, "ASN.mmdb");
}

// Never open a caller-supplied path as root. Copy a bounded regular file
// from an already open descriptor. Publish only complete copies by rename.
static BOOL copyInput(xpc_object_t msg, NSString *dest, off_t limit, mode_t mode) {
    int in = xpc_dictionary_dup_fd(msg, "input");
    if (in < 0) return NO;
    struct stat st;
    BOOL ok = !fstat(in, &st) && S_ISREG(st.st_mode) && st.st_size > 0 && st.st_size <= limit;
    NSString *tmp = path(@".incoming");
    int out = ok ? open(tmp.fileSystemRepresentation, O_WRONLY|O_CREAT|O_EXCL|O_NOFOLLOW|O_CLOEXEC, mode) : -1;
    ok = out >= 0;
    char buffer[65536];
    for (off_t pos = 0; ok && pos < st.st_size;) {
        ssize_t n = pread(in, buffer, MIN(sizeof(buffer), st.st_size - pos), pos);
        ok = n > 0 && write(out, buffer, n) == n;
        pos += n;
    }
    close(in);
    if (out >= 0 && close(out)) ok = NO;
    if (ok && !rename(tmp.fileSystemRepresentation, path(dest).fileSystemRepresentation)) return YES;
    unlink(tmp.fileSystemRepresentation);
    return NO;
}

static BOOL trustedCore(NSString *file, const char *pin) {
    SecStaticCodeRef code = NULL;
    NSURL *url = [NSURL fileURLWithPath:file];
    if (!validHash(pin) || SecStaticCodeCreateWithPath((__bridge CFURLRef)url, 0, &code)) return NO;
    BOOL ok = [codeHash(code) isEqualToString:@(pin)] &&
        SecStaticCodeCheckValidity(code, kSecCSStrictValidate | kSecCSCheckAllArchitectures, NULL) == errSecSuccess;
    CFRelease(code);
    return ok;
}

static int controller(pid_t pid) {
    if (pid <= 1) return -1;
    struct sockaddr_un address = {.sun_family = AF_UNIX};
    if (strlcpy(address.sun_path, path(@"m.sock").fileSystemRepresentation, sizeof(address.sun_path))
            >= sizeof(address.sun_path)) return -1;
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    pid_t peer = 0;
    socklen_t len = sizeof(peer);
    if (fcntl(fd, F_SETFD, FD_CLOEXEC) || fcntl(fd, F_SETFL, O_NONBLOCK) ||
        connect(fd, (struct sockaddr *)&address, sizeof(address)) ||
        getsockopt(fd, SOL_LOCAL, LOCAL_PEERPID, &peer, &len) || peer != pid) {
        close(fd);
        return -1;
    }
    return fd;
}

static BOOL ownsPort(pid_t pid, int port) {
    if (pid <= 1 || port < 1 || port > UINT16_MAX) return NO;
    int n = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, NULL, 0);
    if (n <= 0 || n > 16 * 1024 * 1024) return NO;
    n += 4096;
    NSMutableData *data = [NSMutableData dataWithLength:n];
    struct proc_fdinfo *fds = data.mutableBytes;
    n = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, fds, n);
    BOOL tcp = NO, udp = NO;
    for (int i = 0; i < n / (int)sizeof(*fds); ++i) {
        if (fds[i].proc_fdtype != PROX_FDTYPE_SOCKET) continue;
        struct socket_fdinfo info = {0};
        if (proc_pidfdinfo(pid, fds[i].proc_fd, PROC_PIDFDSOCKETINFO, &info, sizeof(info)) != sizeof(info) ||
            info.psi.soi_family != AF_INET) continue;
        BOOL stream = info.psi.soi_kind == SOCKINFO_TCP && info.psi.soi_proto.pri_tcp.tcpsi_state == TSI_S_LISTEN;
        if (!stream && (info.psi.soi_kind != SOCKINFO_IN || info.psi.soi_protocol != IPPROTO_UDP)) continue;
        const struct in_sockinfo *addr = stream ? &info.psi.soi_proto.pri_tcp.tcpsi_ini : &info.psi.soi_proto.pri_in;
        if (ntohs(addr->insi_lport) != port || addr->insi_fport ||
            ntohl(addr->insi_laddr.ina_46.i46a_addr4.s_addr) != INADDR_LOOPBACK) continue;
        if (stream) tcp = YES;
        else udp = YES;
        if (tcp && udp) return YES;
    }
    return NO;
}

static void cancelSource(dispatch_source_t __strong *source) {
    if (*source) dispatch_source_cancel(*source);
    *source = nil;
}

static BOOL removeHome(void) {
    struct stat st;
    if (lstat(home.fileSystemRepresentation, &st)) return errno == ENOENT;
    if (!S_ISDIR(st.st_mode) || st.st_uid != geteuid() || (st.st_mode & 077)) return NO;
    return [NSFileManager.defaultManager removeItemAtPath:home error:nil];
}

// No signal is ever sent to a PID from a request or a user-owned journal.
// waitpid keeps the PID reserved until the child is reaped.
static int stop(void) {
    cancelSource(&appExit);
    cancelSource(&childExit);
    if (child > 1) {
        pid_t pid = child;
        kill(pid, SIGTERM);
        for (int i = 0; i < 100; ++i) {
            if (waitpid(pid, NULL, WNOHANG) == pid) { child = 0; break; }
            usleep(20000);
        }
        if (child) {
            kill(pid, SIGKILL);
            while (waitpid(pid, NULL, 0) < 0 && errno == EINTR) {}
            child = 0;
        }
    }
    cancelSource(&output);
    owner = nil;
    revision = nil;
    armIdleExit();
    return removeHome() ? Ready : CleanupRequired;
}

static int prepare(xpc_connection_t peer, xpc_object_t msg) {
    // A fast relaunch can race the previous connection's exit event.
    // Only reclaim our own child after the kernel confirms the owner is gone.
    if (owner) {
        pid_t previous = xpc_connection_get_pid(owner);
        if (previous <= 1 || kill(previous, 0) == 0 || errno != ESRCH) return WrongOwner;
        if (stop() != Ready) return CleanupRequired;
    }
    if (!removeHome() || mkdir(home.fileSystemRepresentation, 0700)) return CleanupRequired;
    owner = peer;
    diagnostic = Ready;
    appExit = dispatch_source_create(DISPATCH_SOURCE_TYPE_PROC, xpc_connection_get_pid(peer),
                                     DISPATCH_PROC_EXIT, dispatch_get_main_queue());
    if (!appExit) return WrongOwner;
    dispatch_source_set_event_handler(appExit, ^{ if (owner == peer) stop(); });
    dispatch_activate(appExit);
    if (!copyInput(msg, @"pico-mihomo", 128 * 1024 * 1024, 0700) ||
        !trustedCore(path(@"pico-mihomo"), approvedCore)) return InvalidBundle;
    return Ready;
}

static void watchOutput(int fd, pid_t pid) {
    fcntl(fd, F_SETFL, O_NONBLOCK);
    output = dispatch_source_create(DISPATCH_SOURCE_TYPE_READ, fd, 0, dispatch_get_main_queue());
    if (!output) { close(fd); return; }
    dispatch_source_set_cancel_handler(output, ^{ close(fd); });
    dispatch_source_set_event_handler(output, ^{
        if (child != pid) return;
        char buf[4097];
        for (int i = 0; i < 16; ++i) {
            ssize_t n = read(fd, buf, sizeof(buf) - 1);
            if (!n) { cancelSource(&output); break; }
            if (n < 0) break;
            buf[n] = 0;
            if (strstr(buf, "Mixed(http+socks) server error")) diagnostic = PortConflict;
            else if (strstr(buf, "level=fatal") && diagnostic != PortConflict) diagnostic = LaunchFailed;
            else if (strstr(buf, "level=error") && diagnostic != PortConflict && diagnostic != LaunchFailed)
                diagnostic = CoreError;
            else if (strstr(buf, "level=warning") && !diagnostic) diagnostic = CoreWarning;
        }
    });
    dispatch_activate(output);
}

static int startCore(xpc_object_t msg, const char *name) {
    if (child || !digestName(name) || !copyInput(msg, @"config.yaml", 32 * 1024 * 1024, 0600)) return LaunchFailed;
    const char *exe = path(@"pico-mihomo").fileSystemRepresentation;
    const char *argv[] = {exe, "-d", home.fileSystemRepresentation, "-f", path(@"config.yaml").fileSystemRepresentation,
                          "-ext-ctl-unix", path(@"m.sock").fileSystemRepresentation, NULL};
    const char *env[] = {"PATH=/usr/bin:/bin:/usr/sbin:/sbin", "HOME=/var/empty", NULL};
    int p[2];
    if (pipe(p)) return LaunchFailed;
    posix_spawn_file_actions_t actions;
    posix_spawnattr_t attr;
    posix_spawn_file_actions_init(&actions);
    posix_spawnattr_init(&attr);
    sigset_t signals;
    sigemptyset(&signals);
    sigaddset(&signals, SIGTERM);
    int err = posix_spawnattr_setflags(&attr, POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETSIGDEF) ||
              posix_spawnattr_setsigdefault(&attr, &signals) ||
              posix_spawn_file_actions_addchdir_np(&actions, home.fileSystemRepresentation) ||
              posix_spawn_file_actions_addopen(&actions, 0, "/dev/null", O_RDONLY, 0) ||
              posix_spawn_file_actions_adddup2(&actions, p[1], 1) ||
              posix_spawn_file_actions_adddup2(&actions, p[1], 2) ||
              posix_spawn(&child, exe, &actions, &attr, (char *const *)argv, (char *const *)env);
    posix_spawn_file_actions_destroy(&actions);
    posix_spawnattr_destroy(&attr);
    close(p[1]);
    if (err) { child = 0; close(p[0]); return LaunchFailed; }
    pid_t pid = child;
    revision = @(name);
    watchOutput(p[0], pid);
    childExit = dispatch_source_create(DISPATCH_SOURCE_TYPE_PROC, pid, DISPATCH_PROC_EXIT, dispatch_get_main_queue());
    if (!childExit) return LaunchFailed;
    dispatch_source_set_event_handler(childExit, ^{
        if (child == pid) {
            if (diagnostic != PortConflict && diagnostic != LaunchFailed) diagnostic = CoreExited;
            stop();
        }
    });
    dispatch_activate(childExit);
    return Ready;
}

static int checkNetwork(const char *name, xpc_object_t reply) {
    NSArray *snapshot = network();
    if (!snapshot) return NetworkFailure;
    BOOL v6 = snapshot[1][@"PrimaryInterface"] != nil;
    indexOwned = 0;
    if (name) {
        if (strncmp(name, "utun", 4) || !(indexOwned = if_nametoindex(name))) return NetworkFailure;
        return routesHealthy(expectedRoutes(v6)) ? Ready : Conflict;
    }
    if (!routesHealthy(0)) return Conflict;
    for (int i = 0; i < 256; i++) {
        if (!if_nametoindex([NSString stringWithFormat:@"utun%d", i].UTF8String)) {
            xpc_dictionary_set_int64(reply, "network", i | (v6 ? 256 : 0));
            return Ready;
        }
    }
    return Conflict;
}

static int handleAction(xpc_connection_t peer, xpc_object_t msg, xpc_object_t reply, BOOL authorized) {
    const char *version = xpc_dictionary_get_string(msg, "version");
    if (!version || strcmp(version, PICO_PROTOCOL)) return Incompatible;
    int action = (int)xpc_dictionary_get_int64(msg, "action");
    if (action == StopCore && owner == peer) return stop();
    if (!authorized) return Denied;
    if (action == Probe) { armIdleExit(); return Ready; }
    if (action == Prepare) return prepare(peer, msg);
    if (owner != peer) return owner ? WrongOwner : (diagnostic ?: CoreExited);
    const char *name = xpc_dictionary_get_string(msg, "name");
    if (action == StageAsset) {
        if (!allowedAsset(name)) return Denied;
        return copyInput(msg, @(name), 128 * 1024 * 1024, 0600) ? Ready : LaunchFailed;
    }
    if (action == StartCore) {
        int rc = startCore(msg, name);
        if (rc) return rc;
    }
    if (!child) return CoreExited;
    xpc_dictionary_set_int64(reply, "pid", child);
    if (action == CoreStatus || action == VerifyPortOwner)
        xpc_dictionary_set_int64(reply, "diagnostic", diagnostic);
    if (action == StartCore || action == CoreStatus) {
        xpc_dictionary_set_string(reply, "revision", revision.UTF8String);
        return Ready;
    }
    if (action == CommitConfig && digestName(name)) {
        revision = @(name);
        // Only the current snapshot remains after a verified reload.
        xpc_object_t keep = xpc_dictionary_get_value(msg, "keep");
        if (keep && xpc_get_type(keep) == XPC_TYPE_DICTIONARY) {
            for (NSString *file in [NSFileManager.defaultManager contentsOfDirectoryAtPath:home error:nil]) {
                if (digestName(file.UTF8String) && !xpc_dictionary_get_value(keep, file.UTF8String))
                    unlink(path(file).fileSystemRepresentation);
            }
        }
        return Ready;
    }
    if (action == NetworkStatus) return checkNetwork(name, reply);
    if (action == VerifyPortOwner || action == ConnectController) {
        int fd = controller(child);
        if (fd < 0) return Unavailable;
        if (action == ConnectController) xpc_dictionary_set_fd(reply, "controller", fd);
        close(fd);
        if (action == VerifyPortOwner && !ownsPort(child, (int)xpc_dictionary_get_int64(msg, "port")))
            return diagnostic == PortConflict ? PortConflict : WrongOwner;
        return Ready;
    }
    return Denied;
}

static void handle(xpc_connection_t peer, xpc_object_t msg) {
    if (xpc_get_type(msg) != XPC_TYPE_DICTIONARY) {
        if (owner == peer) stop();
        return;
    }
    xpc_object_t reply = xpc_dictionary_create_reply(msg);
    if (!reply) return;
    int rc = handleAction(peer, msg, reply, consoleUser(peer));
    if (rc != Ready && owner == peer && (!child || !childExit)) stop();
    xpc_dictionary_set_int64(reply, "result", rc);
    xpc_connection_send_message(peer, reply);
}

int main(int argc, const char *argv[]) {
    if (geteuid() != 0 || argc != 4 || !validHash(argv[1]) || !validHash(argv[2])) return 1;
    char *end = NULL;
    unsigned long uid = strtoul(argv[3], &end, 10);
    if (!uid || uid >= UINT32_MAX || *end) return 1;
    approvedUser = (uid_t)uid;
    approvedCore = argv[2];
    umask(077);
    signal(SIGTERM, SIG_IGN);
    term = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGTERM, 0, dispatch_get_main_queue());
    dispatch_source_set_event_handler(term, ^{ stop(); exit(0); });
    dispatch_activate(term);
    idle = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
    dispatch_source_set_event_handler(idle, ^{ if (!owner) _exit(0); });
    armIdleExit();
    dispatch_activate(idle);
    listener = xpc_connection_create_mach_service(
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
