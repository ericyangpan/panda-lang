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

#define PND_LIMIT (16u * 1024u * 1024u)
static uint8_t pnd_bytes[PND_LIMIT + 16u];
static size_t pnd_total;
static uint8_t pnd_output[PND_LIMIT];
static struct {
    const uint8_t *data;
    size_t length;
    int64_t number;
} pnd_args[16];

static int pnd_read(size_t i, int integer) {
    uint8_t prefix[4];
    if (fread(prefix, 1, 4, stdin) != 4) return 0;
    uint32_t n = (uint32_t)prefix[0] | ((uint32_t)prefix[1] << 8) |
        ((uint32_t)prefix[2] << 16) | ((uint32_t)prefix[3] << 24);
    if (n > PND_LIMIT - pnd_total) return 0;
    uint8_t *ptr = pnd_bytes + pnd_total + i;
    if (fread(ptr, 1, n, stdin) != n) return 0;
    ptr[n] = 0;
    pnd_args[i].data = ptr;
    pnd_args[i].length = n;
    pnd_total += n;
    if (integer) {
        if (n == 0 || n > 20) return 0;
        char *end = NULL;
        errno = 0;
        intmax_t v = strtoimax((const char *)ptr, &end, 10);
        if (errno || !end || end != (const char *)ptr + n || v < INT64_MIN || v > INT64_MAX) return 0;
        pnd_args[i].number = (int64_t)v;
    }
    return 1;
}
