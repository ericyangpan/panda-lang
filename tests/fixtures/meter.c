#include <stdint.h>
#include <stdlib.h>
#include <string.h>

int64_t meter_min(int64_t a, int64_t b) { return a < b ? a : b; }

int meter_value(int64_t *number) {
    *number = INT64_MAX;
    return 0;
}

int meter_confirm(void) { return 0; }

int meter_echo(const uint8_t *bytes, size_t size, int64_t mode,
               uint8_t *out, size_t capacity, size_t *written) {
    if (size > capacity) return 1;
    memcpy(out, bytes, size);
    *written = size;
    switch (mode) {
        case 1: return 42;
        case 2: *written = capacity + 1; break;
        case 3: out[0] = 255; *written = 1; break;
        case 4: _Exit(7);
    }
    return 0;
}
