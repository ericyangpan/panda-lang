#include "runtime.h"
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#else
#include <signal.h>
#include <unistd.h>

// The generated entry point has no Rust startup code. Make a closed adapter
// pipe return EPIPE to the writer so the host can report NativeError.
void p_configure_adapter_pipes(void) {
    signal(SIGPIPE, SIG_IGN);
}
#endif

// Keep terminal feedback immediate. Redirected output is bounded and is
// drained by the SDK before a blocking stdin refill, and by libc on exit.
static int interactive = 1;

void p_configure_stdio(void) {
#ifdef _WIN32
    // The language specifies LF on every host, including redirected output.
    _setmode(_fileno(stdout), _O_BINARY);
    _setmode(_fileno(stderr), _O_BINARY);
    interactive = _isatty(_fileno(stdout));
#else
    interactive = isatty(STDOUT_FILENO);
#endif
    if (!interactive) {
        static char buffer[64 * 1024];
        setvbuf(stdout, buffer, _IOFBF, sizeof(buffer));
    }
}

void p_flush_stdout(void) {
    fflush(stdout);
}

PBuf *p_alloc(int64_t n, size_t width) {
    if (n < 0 || (uint64_t)n > (SIZE_MAX - sizeof(PBuf)) / width) abort();
    PBuf *b = malloc(sizeof(PBuf) + (size_t)n * width);
    if (!b) abort();
    b->refs = 1;
    b->len = n;
    return b;
}

PBuf *p_text(const uint8_t *bytes, int64_t n) {
    PBuf *b = p_alloc(n, 1);
    if (n) memcpy(b->data, bytes, (size_t)n);
    return b;
}

void p_retain(PBuf *b) {
    if (b && b->refs && b->refs != P_VIEW_REFS) {
        if (b->refs == P_VIEW_REFS - 1) abort();
        ++b->refs;
    }
}

int64_t p_len(PBuf *b) { return b->len; }

int64_t p_byte(PBuf *b, int64_t i) {
    return i >= 0 && i < b->len ? p_view_data(b)[i] : 0;
}

static int width(uint8_t c) {
    if (c < 0x80) return 1;
    if (c < 0xc2 || c > 0xf4) return 0;
    return c < 0xe0 ? 2 : c < 0xf0 ? 3 : 4;
}

// Reject overlong encodings, surrogate code points and values above U+10FFFF
// at the platform boundary. All internal strings are valid UTF-8.
int p_utf8(const uint8_t *data, size_t len) {
    for (size_t i = 0; i < len;) {
        uint8_t c = data[i];
        size_t n = (size_t)width(c);
        if (!n || n > len - i) return 0;
        for (size_t j = 1; j < n; ++j) {
            if ((data[i + j] & 0xc0) != 0x80) return 0;
        }
        if ((c == 0xe0 && data[i + 1] < 0xa0) || (c == 0xed && data[i + 1] >= 0xa0) ||
            (c == 0xf0 && data[i + 1] < 0x90) || (c == 0xf4 && data[i + 1] >= 0x90)) return 0;
        i += n;
    }
    return 1;
}

PBuf *p_scalar(PBuf *b, int64_t i) {
    return p_text(b->data + i, width(b->data[i]));
}

int64_t p_count(PBuf *b) {
    int64_t count = 0;
    for (int64_t i = 0; i < b->len; i += width(b->data[i])) ++count;
    return count;
}

int64_t p_blank(PBuf *b) {
    for (int64_t i = 0; i < b->len;) {
        uint8_t first = b->data[i++];
        int n = width(first);
        uint32_t c = n == 1 ? first : first & (0x7f >> n);
        for (int j = 1; j < n; ++j) c = (c << 6) | (b->data[i++] & 63);
        if (!((c >= 9 && c <= 13) || c == 32 || c == 0x85 || c == 0xa0 ||
              c == 0x1680 || (c >= 0x2000 && c <= 0x200a) || c == 0x2028 ||
              c == 0x2029 || c == 0x202f || c == 0x205f || c == 0x3000)) return 0;
    }
    return 1;
}

int64_t p_ascii(PBuf *b) {
    for (int64_t i = 0; i < b->len; ++i) if (b->data[i] >= 128) return 0;
    return 1;
}

static PBuf *change_case(PBuf *b, uint8_t start) {
    PBuf *out = p_text(b->data, b->len);
    for (int64_t i = 0; i < out->len; ++i) {
        if (out->data[i] >= start && out->data[i] < start + 26) out->data[i] ^= 32;
    }
    return out;
}

PBuf *p_lower(PBuf *b) { return change_case(b, 'A'); }
PBuf *p_upper(PBuf *b) { return change_case(b, 'a'); }

int64_t p_equal(PBuf *a, PBuf *b) {
    return a->len == b->len && !memcmp(a->data, b->data, (size_t)a->len);
}

int64_t p_starts(PBuf *a, PBuf *b) {
    return a->len >= b->len && !memcmp(a->data, b->data, (size_t)b->len);
}

int64_t p_ends(PBuf *a, PBuf *b) {
    return a->len >= b->len && !memcmp(a->data + (a->len - b->len), b->data, (size_t)b->len);
}

PBuf *p_concat(PBuf *a, PBuf *b) {
    if (a->len > P_MAX_BYTES - b->len) return NULL;
    PBuf *result = p_alloc(a->len + b->len, 1);
    memcpy(result->data, a->data, (size_t)a->len);
    memcpy(result->data + a->len, b->data, (size_t)b->len);
    return result;
}

// Non-overlapping literal matches in linear time, including repeated prefixes.
// A null output requests only the first match.
static int matches(PBuf *text, PBuf *by, int64_t *ends) {
    if (!by->len) return 1;
    if (text->len < by->len) return 0;
    uint32_t *prefix = NULL;
    if (by->len > 1) {
        prefix = calloc((size_t)by->len, sizeof(*prefix));
        if (!prefix) abort();
        for (int64_t i = 1, j = 0; i < by->len; ++i) {
            while (j && by->data[j] != by->data[i]) j = prefix[j - 1];
            if (by->data[j] == by->data[i]) ++j;
            prefix[i] = (uint32_t)j;
        }
    }
    int count = 0;
    for (int64_t i = 0, j = 0; i < text->len; ++i) {
        while (j && by->data[j] != text->data[i]) j = prefix[j - 1];
        if (by->data[j] == text->data[i]) ++j;
        if (j == by->len) {
            ++count;
            if (!ends || count == P_MAX_PARTS) break;
            ends[count - 1] = i + 1 - j;
            j = 0;
        }
    }
    free(prefix);
    return count;
}

int64_t p_contains(PBuf *a, PBuf *b) { return matches(a, b, NULL) != 0; }

PBuf *p_split(PBuf *text, PBuf *by) {
    if (!by->len) return NULL;
    int64_t capacity = text->len / by->len + 1;
    if (capacity > P_MAX_PARTS) capacity = P_MAX_PARTS;
    int64_t *ends = malloc((size_t)capacity * sizeof(*ends));
    if (!ends) abort();
    int count = matches(text, by, ends);
    if (count == P_MAX_PARTS || text->len - count * by->len > P_MAX_BYTES) {
        free(ends);
        return NULL;
    }
    ends[count] = text->len;
    PBuf *result = p_array(count + 1, 1);
    int64_t start = 0;
    for (int i = 0; i <= count; ++i) {
        p_put_string(result, i, p_text(text->data + start, ends[i] - start));
        start = ends[i] + by->len;
    }
    free(ends);
    return result;
}

PBuf *p_int_text(int64_t n) {
    char digits[32];
    int count = snprintf(digits, sizeof(digits), "%" PRId64, n);
    return p_text((const uint8_t *)digits, count);
}

void p_print_int(int64_t n) {
    printf("%" PRId64 "\n", n);
    if (interactive) p_flush_stdout();
}

void p_print_text(PBuf *value) {
    fwrite(value->data, 1, (size_t)value->len, stdout);
    putchar('\n');
    if (interactive) p_flush_stdout();
}

void p_assert(int64_t ok) {
    if (!ok) {
        p_flush_stdout();
        abort();
    }
}

void p_report(PBuf *name, int64_t tag) {
    (void)tag;
    p_flush_stdout();
    fputs("main failed: ", stderr);
    fwrite(name->data, 1, (size_t)name->len, stderr);
    fputc('\n', stderr);
}
