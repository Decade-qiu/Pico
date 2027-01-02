#include "pico_ffi.h"
#include <assert.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static _Atomic uint64_t g_handle = 0;
static _Atomic int32_t g_init_status = -999;
static _Atomic uint64_t g_req_callbacks = 0;
static _Atomic uint64_t g_stream_ends = 0;
static _Atomic int32_t g_shutdown_done = 0;
static _Atomic uint64_t g_next_req_id = 100;
static _Atomic uint64_t g_next_sub_id = 10000;

static void on_init(uint64_t token, int32_t status, uint64_t handle, const uint8_t *ptr, size_t len) {
    (void)token; (void)ptr; (void)len;
    atomic_store(&g_handle, handle);
    atomic_store(&g_init_status, status);
}

static void on_host_event(uint64_t handle, const uint8_t *ptr, size_t len) {
    (void)handle; (void)ptr; (void)len;
}

static void on_request(
    uint64_t handle,
    uint64_t req_id,
    int32_t status,
    const uint8_t *code_ptr,
    size_t code_len,
    const uint8_t *payload_ptr,
    size_t payload_len
) {
    (void)handle; (void)req_id; (void)status;
    (void)code_ptr; (void)code_len; (void)payload_ptr; (void)payload_len;
    atomic_fetch_add(&g_req_callbacks, 1);
}

static void on_stream_init(uint64_t h, uint64_t s, int32_t st, const uint8_t *p, size_t l) {
    (void)h; (void)s; (void)st; (void)p; (void)l;
}

static void on_wave_tick(uint64_t h, uint64_t s, PicoWaveTickV1 tick) {
    (void)h; (void)s; (void)tick;
}

static void on_stream_end(uint64_t h, uint64_t s, int32_t st, const uint8_t *p, size_t l) {
    (void)h; (void)s; (void)st; (void)p; (void)l;
    atomic_fetch_add(&g_stream_ends, 1);
}

static void on_shutdown(uint64_t h, uint64_t round, int32_t st, const uint8_t *p, size_t l) {
    (void)h; (void)round; (void)st; (void)p; (void)l;
    atomic_store(&g_shutdown_done, 1);
}

static void *worker_thread(void *arg) {
    int tid = *(int *)arg;
    uint64_t h = atomic_load(&g_handle);
    for (int i = 0; i < 200; i++) {
        uint64_t req1 = atomic_fetch_add(&g_next_req_id, 1);
        int32_t rc1 = pico_get_core_status(h, req1, NULL, 0, on_request);
        assert(rc1 == PICO_STATUS_ACCEPTED);
        if (i % 3 == 0) {
            (void)pico_cancel(h, req1);
            (void)pico_cancel(h, req1);
        }

        uint64_t req2 = atomic_fetch_add(&g_next_req_id, 1);
        int32_t rc2 = pico_get_tray_snapshot(h, req2, on_request);
        assert(rc2 == PICO_STATUS_ACCEPTED);

        uint64_t sub = atomic_fetch_add(&g_next_sub_id, 1);
        int32_t rcs = pico_subscribe_wave(h, sub, (i % 2) == 0, on_stream_init, on_wave_tick, on_stream_end);
        assert(rcs == PICO_STATUS_ACCEPTED);
        assert(pico_unsubscribe(h, sub) == PICO_STATUS_OK);
        assert(pico_unsubscribe(h, sub) == PICO_STATUS_OK);

        (void)pico_set_panel_state(h, (uint64_t)(tid + 1), (uint64_t)(i + 1), (uint32_t)(i % 2));
    }
    return NULL;
}

int main(int argc, char **argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <prod_dir> <iso_dir> <geo_dir>\n", argv[0]);
        return 2;
    }
    char cfg[4096];
    int n = snprintf(
        cfg, sizeof(cfg),
        "{\"productionRoot\":\"%s\",\"overrideDataDir\":\"%s\",\"bundleGeoDir\":\"%s\",\"isDevHost\":true,\"isTest\":true}",
        argv[1], argv[2], argv[3]
    );
    assert(n > 0 && (size_t)n < sizeof(cfg));

    int32_t rc = pico_init(1, (const uint8_t *)cfg, (size_t)n, on_host_event, on_init);
    assert(rc == PICO_STATUS_OK);
    assert(atomic_load(&g_init_status) == PICO_STATUS_OK);
    uint64_t h = atomic_load(&g_handle);
    assert(h != 0);
    assert(pico_start_background(h) == PICO_STATUS_OK);

    enum { THREADS = 8 };
    pthread_t tids[THREADS];
    int ids[THREADS];
    for (int t = 0; t < THREADS; t++) {
        ids[t] = t;
        assert(pthread_create(&tids[t], NULL, worker_thread, &ids[t]) == 0);
    }
    for (int t = 0; t < THREADS; t++) {
        assert(pthread_join(tids[t], NULL) == 0);
    }

    uint64_t expected_reqs = (uint64_t)THREADS * 200 * 2;
    uint64_t expected_subs = (uint64_t)THREADS * 200;

    for (int wait = 0; wait < 200; wait++) {
        if (atomic_load(&g_req_callbacks) >= expected_reqs &&
            atomic_load(&g_stream_ends) >= expected_subs &&
            pico_pending_request_count(h) == 0 &&
            pico_active_stream_count(h) == 0) {
            break;
        }
        usleep(25000);
    }

    uint64_t got_reqs = atomic_load(&g_req_callbacks);
    uint64_t got_ends = atomic_load(&g_stream_ends);
    uint64_t rem_reqs = pico_pending_request_count(h);
    uint64_t rem_subs = pico_active_stream_count(h);

    if (got_reqs != expected_reqs || got_ends != expected_subs || rem_reqs != 0 || rem_subs != 0) {
        fprintf(stderr, "FAIL: reqs=%llu/%llu ends=%llu/%llu rem_reqs=%llu rem_subs=%llu\n",
                got_reqs, expected_reqs, got_ends, expected_subs, rem_reqs, rem_subs);
        return 1;
    }

    assert(pico_begin_graceful_shutdown(h, 1, PICO_SHUTDOWN_USER_QUIT, on_shutdown) == PICO_STATUS_ACCEPTED);
    for (int wait = 0; wait < 200 && !atomic_load(&g_shutdown_done); wait++) {
        usleep(25000);
    }
    assert(atomic_load(&g_shutdown_done) == 1);
    assert(pico_destroy(h) == PICO_STATUS_OK);
    assert(pico_real_os_write_count() == 0);

    printf("PASS [ffi-race-stress]: %d threads, %llu requests, %llu stream cycles, 0 leaks, REAL_OS_WRITE_COUNT=0\n",
           THREADS, got_reqs, got_ends);
    return 0;
}
