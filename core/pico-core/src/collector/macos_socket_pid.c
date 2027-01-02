// Fast, unprivileged macOS socket-to-PID fallback using libproc.
// On macOS 27+, sysctl("net.inet.tcp.pcblist_n") returns a truncated 48-byte header
// to non-Apple-signed, non-root processes (breaking Mihomo's built-in Darwin process lookup).
// libproc's PROC_PIDLISTFDS + PROC_PIDFDSOCKETINFO continues to expose all sockets owned
// by the current user without root privileges.
#include <arpa/inet.h>
#include <libproc.h>
#include <netinet/in.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/sysctl.h>
#include <unistd.h>

typedef struct {
    int32_t pid;
    uint16_t lport;
    uint16_t fport;
    uint8_t family;    // 4 = AF_INET, 6 = AF_INET6
    uint8_t is_udp;
    uint8_t laddr_any; // 1 when bound to INADDR_ANY / in6addr_any
    uint8_t faddr_any; // 1 when unconnected (fport == 0 and zero peer address)
    uint8_t laddr[16]; // IPv4 in bytes [0..4), IPv6 in [0..16), network byte order
    uint8_t faddr[16];
} PicoSocketEntry;

static int is_v4_zero(const uint8_t a[4]) {
    return a[0] == 0 && a[1] == 0 && a[2] == 0 && a[3] == 0;
}

static int is_v4_loopback(const uint8_t a[4]) {
    return a[0] == 127;
}

static int is_v4_tun(const uint8_t a[4]) {
    // RFC 2544 benchmark range (198.18.0.0/15), including Pico's 198.18.0.1 TUN address.
    return a[0] == 198 && (a[1] & 0xfe) == 18;
}

static int is_v6_zero(const uint8_t a[16]) {
    for (int i = 0; i < 16; i++) {
        if (a[i] != 0)
            return 0;
    }
    return 1;
}

static int is_v6_loopback(const uint8_t a[16]) {
    // ::1
    int is_lo = 1;
    for (int i = 0; i < 15; i++) {
        if (a[i] != 0) {
            is_lo = 0;
            break;
        }
    }
    if (is_lo && a[15] == 1)
        return 1;
    // IPv4-mapped ::ffff:127.0.0.0/8
    for (int i = 0; i < 10; i++) {
        if (a[i] != 0)
            return 0;
    }
    return a[10] == 0xff && a[11] == 0xff && a[12] == 127;
}

static int is_v6_tun(const uint8_t a[16]) {
    // Pico's IPv6 TUN prefix fdfe:dcba:9876::/126 (e.g. fdfe:dcba:9876::1).
    static const uint8_t prefix[15] = {
        0xfd, 0xfe, 0xdc, 0xba, 0x98, 0x76, 0, 0, 0, 0, 0, 0, 0, 0, 0};
    if (memcmp(a, prefix, sizeof(prefix)) == 0 && (a[15] & 0xfc) == 0)
        return 1;
    // IPv4-mapped ::ffff:198.18.0.0/15
    for (int i = 0; i < 10; i++) {
        if (a[i] != 0)
            return 0;
    }
    return a[10] == 0xff && a[11] == 0xff && a[12] == 198 && (a[13] & 0xfe) == 18;
}

int32_t pico_list_local_sockets(PicoSocketEntry *out, int32_t cap) {
    if (!out || cap <= 0)
        return 0;

    int est = proc_listallpids(NULL, 0);
    if (est <= 0)
        return 0;
    int pid_cap = est + 128;
    pid_t *pids = (pid_t *)calloc((size_t)pid_cap, sizeof(pid_t));
    if (!pids)
        return 0;

    int npids = proc_listallpids(pids, pid_cap * (int)sizeof(pid_t));
    if (npids > pid_cap)
        npids = pid_cap;

    int fd_cap_bytes = 8192;
    struct proc_fdinfo *fds = (struct proc_fdinfo *)malloc((size_t)fd_cap_bytes);
    if (!fds) {
        free(pids);
        return 0;
    }

    int32_t total = 0;
    for (int i = 0; i < npids && total < cap; i++) {
        pid_t pid = pids[i];
        if (pid <= 0)
            continue;

        int needed = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, NULL, 0);
        if (needed <= 0)
            continue;
        if (needed > fd_cap_bytes) {
            int next_cap = needed + 4096;
            struct proc_fdinfo *grown = (struct proc_fdinfo *)realloc(fds, (size_t)next_cap);
            if (!grown)
                continue;
            fds = grown;
            fd_cap_bytes = next_cap;
        }

        int used = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, fds, fd_cap_bytes);
        if (used <= 0)
            continue;
        int nfds = used / (int)sizeof(struct proc_fdinfo);

        for (int j = 0; j < nfds && total < cap; j++) {
            if (fds[j].proc_fdtype != PROX_FDTYPE_SOCKET)
                continue;

            struct socket_fdinfo si;
            int got = proc_pidfdinfo(
                pid, fds[j].proc_fd, PROC_PIDFDSOCKETINFO, &si, (int)sizeof(si));
            if (got != (int)sizeof(si))
                continue;

            int family = si.psi.soi_family;
            if (family != AF_INET && family != AF_INET6)
                continue;

            const struct in_sockinfo *ini = NULL;
            uint8_t is_udp = 0;
            if (si.psi.soi_kind == SOCKINFO_TCP) {
                ini = &si.psi.soi_proto.pri_tcp.tcpsi_ini;
            } else if (si.psi.soi_kind == SOCKINFO_IN &&
                       si.psi.soi_protocol == IPPROTO_UDP) {
                ini = &si.psi.soi_proto.pri_in;
                is_udp = 1;
            } else {
                continue;
            }

            uint16_t lport = ntohs((uint16_t)ini->insi_lport);
            uint16_t fport = ntohs((uint16_t)ini->insi_fport);
            if (lport == 0)
                continue;
            if (!is_udp && fport == 0)
                continue;

            PicoSocketEntry entry;
            memset(&entry, 0, sizeof(entry));
            entry.pid = (int32_t)pid;
            entry.lport = lport;
            entry.fport = fport;
            entry.family = (family == AF_INET) ? 4 : 6;
            entry.is_udp = is_udp;

            int l_loopback = 0;
            int f_loopback = 0;
            int l_tun = 0;
            if (family == AF_INET) {
                memcpy(entry.laddr, &ini->insi_laddr.ina_46.i46a_addr4, 4);
                memcpy(entry.faddr, &ini->insi_faddr.ina_46.i46a_addr4, 4);
                entry.laddr_any = (uint8_t)is_v4_zero(entry.laddr);
                entry.faddr_any = (uint8_t)(fport == 0 && is_v4_zero(entry.faddr));
                l_loopback = is_v4_loopback(entry.laddr);
                f_loopback = is_v4_loopback(entry.faddr);
                l_tun = is_v4_tun(entry.laddr);
            } else {
                memcpy(entry.laddr, &ini->insi_laddr.ina_6, 16);
                memcpy(entry.faddr, &ini->insi_faddr.ina_6, 16);
                entry.laddr_any = (uint8_t)is_v6_zero(entry.laddr);
                entry.faddr_any = (uint8_t)(fport == 0 && is_v6_zero(entry.faddr));
                l_loopback = is_v6_loopback(entry.laddr);
                f_loopback = is_v6_loopback(entry.faddr);
                l_tun = is_v6_tun(entry.laddr);
            }

            // Keep sockets belonging to a loopback proxy connection or Pico's local TUN interface.
            if (!is_udp) {
                if (!((l_loopback && f_loopback) || l_tun))
                    continue;
            } else if (fport != 0) {
                if (!((l_loopback && f_loopback) || l_tun))
                    continue;
            } else {
                if (!entry.faddr_any)
                    continue;
                if (!l_loopback && !l_tun && !entry.laddr_any)
                    continue;
            }

            out[total++] = entry;
        }
    }

    free(fds);
    free(pids);
    return total;
}

int32_t pico_pid_process_info(
    int32_t pid,
    char *path_buf,
    int32_t path_cap,
    char *name_buf,
    int32_t name_cap
) {
    if (pid <= 0)
        return 0;
    int32_t found = 0;
    if (path_buf && path_cap > 1) {
        path_buf[0] = '\0';
        int n = proc_pidpath((pid_t)pid, path_buf, (uint32_t)path_cap);
        if (n > 0) {
            if (n >= path_cap)
                path_buf[path_cap - 1] = '\0';
            found = 1;
        }
    }
    if (name_buf && name_cap > 1) {
        name_buf[0] = '\0';
        int n = proc_name((pid_t)pid, name_buf, (uint32_t)name_cap);
        if (n > 0) {
            if (n >= name_cap)
                name_buf[name_cap - 1] = '\0';
            found = 1;
        }
    }
    return found;
}

int32_t pico_is_macos27_unprivileged(void) {
    if (geteuid() == 0)
        return 0;
    char ver[64];
    size_t len = sizeof(ver) - 1;
    if (sysctlbyname("kern.osproductversion", ver, &len, NULL, 0) != 0 || len == 0)
        return 0;
    ver[len] = '\0';
    return atoi(ver) >= 27 ? 1 : 0;
}
