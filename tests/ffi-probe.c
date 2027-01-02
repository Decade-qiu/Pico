#include "pico_ffi.h"
#include <assert.h>
#include <stddef.h>
#include <stdio.h>

int main(void) {
    uint32_t ver = pico_abi_version();
    if (ver != PICO_ABI_VERSION_V1) {
        fprintf(stderr, "ABI version mismatch: got %u expected %u\n", ver, PICO_ABI_VERSION_V1);
        return 1;
    }
    if (sizeof(PicoWaveTickV1) != 80 || _Alignof(PicoWaveTickV1) != 8) {
        fprintf(stderr, "PicoWaveTickV1 layout mismatch: size=%zu align=%zu\n",
                sizeof(PicoWaveTickV1), _Alignof(PicoWaveTickV1));
        return 2;
    }
    /* Verify key static C ABI symbols link cleanly */
    if ((void *)pico_init == NULL ||
        (void *)pico_start_background == NULL ||
        (void *)pico_get_core_status == NULL ||
        (void *)pico_get_settings == NULL ||
        (void *)pico_subscribe_wave == NULL ||
        (void *)pico_subscribe_conns == NULL ||
        (void *)pico_subscribe_monitor == NULL ||
        (void *)pico_unsubscribe == NULL ||
        (void *)pico_begin_graceful_shutdown == NULL ||
        (void *)pico_destroy == NULL ||
        (void *)pico_run_script_worker_stdio == NULL) {
        fprintf(stderr, "Missing required FFI symbol\n");
        return 3;
    }
    int32_t rc = pico_core_link_probe();
    if (rc != 0) {
        fprintf(stderr, "pico_core_link_probe failed with %d\n", rc);
        return 4;
    }
    if (pico_real_os_write_count() != 0) {
        fprintf(stderr, "Unexpected non-zero real OS write count\n");
        return 5;
    }
    printf("pico_ffi C link probe OK (abi=%u, wave_tick_size=%zu)\n", ver, sizeof(PicoWaveTickV1));
    return 0;
}
