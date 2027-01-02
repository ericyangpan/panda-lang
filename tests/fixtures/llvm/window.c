// Offline platform double for the real GUI entry. The executable receives
// one driver event per line and prints exactly what the Panda loop applies.
#include <stdint.h>
#include <stdio.h>
#include <string.h>

int panda_window_open(const uint8_t *title, size_t title_size,
                      const uint8_t *host, size_t host_size,
                      int64_t w, int64_t h, int64_t min_w, int64_t min_h) {
    return !(title_size == 8 && !memcmp(title, "DeepSeek", 8) &&
             host_size == 17 && !memcmp(host, "chat.deepseek.com", 17) &&
             w == 1140 && h == 800 && min_w == 600 && min_h == 440);
}

int panda_window_poll(uint8_t *out, size_t capacity, size_t *written) {
    size_t n = 0;
    int c;
    while ((c = getchar()) != EOF && c != '\n') {
        if (n == capacity) {
            *written = capacity + 1;
            return 0;
        }
        out[n++] = (uint8_t)c;
    }
    if (c == EOF && !n) return 1;
    *written = n;
    return 0;
}

int panda_window_apply(const uint8_t *command, size_t len) {
    if (fwrite(command, 1, len, stdout) != len) return 1;
    return putchar('\n') == EOF;
}
