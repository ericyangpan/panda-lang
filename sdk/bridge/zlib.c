/* Fixed SDK adapter. Only this translation unit sees zlib's ABI. */
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <zlib.h>

#if ZLIB_VERNUM < 0x1290 || ZLIB_VERNUM >= 0x2000
#error "Panda requires zlib headers from 1.2.9 through 1.x"
#endif

#define TYPE_OK(symbol, signature) _Static_assert(_Generic(&(symbol), signature: 1, default: 0), "unexpected " #symbol " ABI")
TYPE_OK(compressBound, uLong (*)(uLong));
TYPE_OK(compress2, int (*)(Bytef *, uLongf *, const Bytef *, uLong, int));
TYPE_OK(uncompress2, int (*)(Bytef *, uLongf *, const Bytef *, uLong *));
_Static_assert(CHAR_BIT == 8 && sizeof(Bytef) == 1, "expected byte data");
_Static_assert(sizeof(int) == 4 && sizeof(uLong) == sizeof(unsigned long), "unexpected C widths");

static int compatible(void) {
    unsigned major = 0, minor = 0, patch = 0;
    const char *version = zlibVersion();
    if (version == NULL || sscanf(version, "%u.%u.%u", &major, &minor, &patch) < 2 ||
        major != 1 || minor < 2 || (minor == 2 && patch < 9)) {
        return 0;
    }
    /* zlibCompileFlags uses two bits each for uInt, uLong and voidpf. */
    const uLong flags = zlibCompileFlags();
    return !(flags & (1UL << 10)) && (flags & 3) == 1 &&
        ((flags >> 2) & 3) == (sizeof(uLong) == 8 ? 2UL : 1UL) &&
        ((flags >> 4) & 3) == (sizeof(voidpf) == 8 ? 2UL : 1UL);
}

size_t panda_zlib_bound(size_t length) {
    if (!compatible() || length > ULONG_MAX) return 0;
    const uLong bound = compressBound((uLong)length);
    return bound < length || bound > SIZE_MAX ? 0 : (size_t)bound;
}

/* Status 0 commits. A nonzero status leaves the caller's length at zero,
   including when zlib has already filled a prefix of the private output. */
int panda_zlib_convert(int operation, const uint8_t *input, size_t length,
                       int level, uint8_t *output, size_t capacity, size_t *written) {
    *written = 0;
    if (!compatible() || length > ULONG_MAX || capacity > ULONG_MAX) return 3;
    uLong consumed = (uLong)length;
    uLongf produced = (uLongf)capacity;
    int status;
    if (operation == 0) {
        status = compress2(output, &produced, input, consumed, level);
    } else {
        status = uncompress2(output, &produced, input, &consumed);
    }
    if (status == Z_BUF_ERROR) return 1;
    if (status == Z_DATA_ERROR || (status == Z_OK && consumed != length)) return 2;
    if (status != Z_OK || produced > capacity) return 3;
    *written = (size_t)produced;
    return 0;
}
