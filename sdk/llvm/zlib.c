// The checked bridge owns the zlib ABI. This layer borrows a byte view and
// publishes a new Panda buffer only after the entire stream is accepted.
#include "runtime.h"
#include <string.h>

extern size_t panda_zlib_bound(size_t length);
extern int panda_zlib_convert(int operation, const uint8_t *input, size_t length,
                              int level, uint8_t *output, size_t capacity, size_t *written);

// One-based ordinals in ir::ZLIB_ERRORS. Program-specific tags stay in PIL.
enum { INVALID_LEVEL = 1, INVALID_LENGTH, OUTPUT_TOO_SMALL, INVALID_DATA, LIBRARY_FAILURE };

PBuf *p_zlib_convert(const PBuf *input, int64_t option, int64_t decompress, int64_t *error) {
    if (!decompress && (option < -1 || option > 9)) {
        *error = INVALID_LEVEL;
        return NULL;
    }
    if (input->len < 0 || input->len > P_MAX_BYTES ||
        (decompress && (option < 0 || option > P_MAX_BYTES))) {
        *error = INVALID_LENGTH;
        return NULL;
    }
    size_t n = (size_t)input->len;
    size_t limit = decompress ? (size_t)option : panda_zlib_bound(n);
    if (!decompress && (!limit || limit < n)) {
        *error = LIBRARY_FAILURE;
        return NULL;
    }
    if (limit > P_MAX_BYTES) {
        *error = INVALID_LENGTH;
        return NULL;
    }

    // A single scratch byte distinguishes an empty output from a short buffer.
    const uint8_t empty = 0;
    size_t capacity = limit ? limit : 1;
    PBuf *out = p_alloc((int64_t)capacity, 1);
    memset(out->data, 0, capacity);
    size_t written = 0;
    int status = panda_zlib_convert(decompress != 0, n ? p_view_data(input) : &empty, n,
                                    decompress ? 0 : (int)option, out->data, capacity, &written);
    if (status == 0 && written <= limit) {
        out->len = (int64_t)written;
        *error = 0;
        return out;
    }
    p_drop(out, 0);
    if (status == 1 || (status == 0 && written <= capacity)) *error = OUTPUT_TOO_SMALL;
    else if (status == 2) *error = INVALID_DATA;
    else *error = LIBRARY_FAILURE;
    return NULL;
}
