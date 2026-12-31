/* Compiler-owned adapter for c-values-1. No user paths, flags or source. */
#include <errno.h>
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

enum { panda_bridge_limit = 16 * 1024 * 1024 };
static uint8_t panda_bridge_bytes[panda_bridge_limit + 16u];
static size_t panda_bridge_total;
static uint8_t panda_bridge_output[panda_bridge_limit];
static struct {
    const uint8_t *data;
    size_t length;
    int64_t number;
} panda_bridge_args[16];

static int panda_bridge_read(size_t i, int integer) {
    uint8_t prefix[4];
    if (fread(prefix, 1, 4, stdin) != 4) return 0;
    uint32_t n = (uint32_t)prefix[0] | ((uint32_t)prefix[1] << 8) |
        ((uint32_t)prefix[2] << 16) | ((uint32_t)prefix[3] << 24);
    if (n > panda_bridge_limit - panda_bridge_total) return 0;
    uint8_t *ptr = panda_bridge_bytes + panda_bridge_total + i;
    if (fread(ptr, 1, n, stdin) != n) return 0;
    ptr[n] = 0;
    panda_bridge_args[i].data = ptr;
    panda_bridge_args[i].length = n;
    panda_bridge_total += n;
    if (integer) {
        if (n == 0 || n > 20) return 0;
        char *end = NULL;
        errno = 0;
        intmax_t v = strtoimax((const char *)ptr, &end, 10);
        if (errno || !end || end != (const char *)ptr + n || v < INT64_MIN || v > INT64_MAX) return 0;
        panda_bridge_args[i].number = (int64_t)v;
    }
    return 1;
}
