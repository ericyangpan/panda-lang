// The only platform-dependent symbols are supplied by the linked driver.
// The trusted driver copies borrowed strings before returning. It has no
// access to the runtime's reference counts or internal array representation.
#include "runtime.h"

extern int panda_window_open(const uint8_t *, size_t, const uint8_t *, size_t,
                             int64_t, int64_t, int64_t, int64_t);
extern int panda_window_poll(uint8_t *, size_t, size_t *);
extern int panda_window_apply(const uint8_t *, size_t);

static PBuf empty = {0, 0};

PBuf *p_window_open(PBuf *title, PBuf *host, int64_t width, int64_t height,
                    int64_t min_width, int64_t min_height) {
    int status = panda_window_open(title->data, (size_t)title->len, host->data,
                                   (size_t)host->len, width, height, min_width, min_height);
    return status == 0 ? &empty : NULL;
}

PBuf *p_window_poll(void) {
    uint8_t buffer[4096] = {0};
    size_t n = 0;
    if (panda_window_poll(buffer, sizeof(buffer), &n) || n > sizeof(buffer) ||
        !p_utf8(buffer, n)) return NULL;
    return p_text(buffer, (int64_t)n);
}

PBuf *p_window_apply(PBuf *command) {
    return panda_window_apply(command->data, (size_t)command->len) == 0 ? &empty : NULL;
}
