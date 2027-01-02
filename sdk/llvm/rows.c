// Flat, unboxed rows. A compiler-owned layout byte per scalar describes
// integers (i), buffers of bytes or text (t), and nested rows (r).
// The header immediately precedes the common PBuf header. Array data
// therefore has the same address for one-column and multi-column layouts.
#include "runtime.h"
#include <stdlib.h>
#include <string.h>

typedef struct {
    int64_t capacity;
    size_t width;
    const uint8_t *layout;
} Rows;

static Rows *rows(PBuf *b) { return ((Rows *)b) - 1; }
static uint8_t *at(PBuf *b, int64_t i) {
    return b->data + (size_t)i * rows(b)->width * 8;
}

static uint64_t load(const void *row, size_t column) {
    uint64_t value;
    memcpy(&value, (const uint8_t *)row + column * 8, sizeof(value));
    return value;
}

// A slice has the common header followed by its root pointer and absolute
// offset. Only byte views cross an SDK boundary.
static PBuf *owner(const PBuf *view) {
    return (PBuf *)(uintptr_t)load(view->data, 0);
}

const uint8_t *p_view_data(const PBuf *b) {
    return b->refs == P_VIEW_REFS ? owner(b)->data + load(b->data, 1) : b->data;
}

static size_t storage_size(size_t width, int64_t capacity) {
    const size_t header = sizeof(Rows) + sizeof(PBuf);
    if (capacity < 0 || (width && (uint64_t)capacity > (SIZE_MAX - header) / 8 / width)) abort();
    return header + (size_t)capacity * width * 8;
}

static PBuf *make(const uint8_t *layout, size_t width, int64_t capacity) {
    Rows *meta = malloc(storage_size(width, capacity));
    if (!meta) abort();
    *meta = (Rows){capacity, width, layout};
    PBuf *b = (PBuf *)(meta + 1);
    b->refs = 1;
    b->len = 0;
    return b;
}

static void retain_row(Rows *meta, const void *row) {
    for (size_t i = 0; i < meta->width; ++i) {
        if (meta->layout[i] != 'i') p_retain((PBuf *)(uintptr_t)load(row, i));
    }
}

static void release_row(Rows *meta, const void *row) {
    for (size_t i = 0; i < meta->width; ++i) {
        uint8_t kind = meta->layout[i];
        if (kind != 'i') p_drop((PBuf *)(uintptr_t)load(row, i), kind == 'r');
    }
}

void p_drop(PBuf *b, int64_t array) {
    if (!b || !b->refs || b->refs == P_VIEW_REFS || --b->refs) return;
    if (!array) {
        free(b);
        return;
    }
    Rows *meta = rows(b);
    if (meta->width && !(meta->width == 1 && meta->layout[0] == 'i')) {
        for (int64_t i = 0; i < b->len; ++i) release_row(meta, at(b, i));
    }
    free(meta);
}

PBuf *p_array(int64_t n, int64_t strings) {
    PBuf *b = make((const uint8_t *)(strings ? "t" : "i"), 1, n);
    b->len = n;
    return b;
}

void p_put_string(PBuf *b, int64_t i, PBuf *value) {
    uint64_t word = (uint64_t)(uintptr_t)value;
    memcpy(at(b, i), &word, sizeof(word));
}

void p_put_int(PBuf *b, int64_t i, int64_t value) { memcpy(at(b, i), &value, sizeof(value)); }

// Every element transfers its references into the new owner. Empty rows
// (Unit) still count, even though they have no scalar fields.
PBuf *p_elements(PBuf *layout, int64_t count, const uint64_t *data) {
    PBuf *b = make(layout->data, (size_t)layout->len, count);
    memcpy(b->data, data, (size_t)count * rows(b)->width * 8);
    b->len = count;
    return b;
}

static void copy_row(PBuf *b, int64_t i, const uint64_t *input) {
    retain_row(rows(b), input);
    memcpy(at(b, i), input, rows(b)->width * 8);
}

PBuf *p_rows(PBuf *layout, int64_t count, const uint64_t *initial) {
    if (count < 0 || count > P_MAX_BYTES) return NULL;
    PBuf *b = make(layout->data, (size_t)layout->len, count);
    if (initial) {
        for (int64_t i = 0; i < count; ++i) copy_row(b, i, initial);
        b->len = count;
    }
    return b;
}

PBuf *p_bytes(int64_t n, int64_t value) {
    if (n < 0 || n > P_MAX_BYTES || (uint64_t)value > 255) return NULL;
    PBuf *b = p_alloc(n, 1);
    memset(b->data, (int)value, (size_t)n);
    return b;
}

int64_t p_write_byte(PBuf *b, int64_t i, int64_t value) {
    if ((uint64_t)i >= (uint64_t)b->len || (uint64_t)value > 255) return 0;
    b->data[i] = (uint8_t)value;
    return 1;
}

int64_t p_cell(PBuf *b, int64_t i, int64_t column) {
    if ((uint64_t)i >= (uint64_t)b->len) return 0;
    if (b->refs == P_VIEW_REFS) {
        i += (int64_t)load(b->data, 1);
        b = owner(b);
    }
    uint64_t value = load(at(b, i), (size_t)column);
    if (rows(b)->layout[column] != 'i') p_retain((PBuf *)(uintptr_t)value);
    return (int64_t)value;
}

static PBuf *copy(PBuf *source, int64_t start, int64_t length, int64_t capacity) {
    Rows *meta = rows(source);
    PBuf *b = make(meta->layout, meta->width, capacity);
    memcpy(b->data, at(source, start), (size_t)length * meta->width * 8);
    b->len = length;
    if (!(meta->width == 1 && meta->layout[0] == 'i')) {
        for (int64_t i = 0; i < length; ++i) retain_row(meta, at(b, i));
    }
    return b;
}

// Consume one reference, leaving all other observers unchanged.
static PBuf *unique(PBuf *b, int64_t capacity) {
    if (b->refs != 1) {
        PBuf *out = copy(b, 0, b->len, capacity);
        p_drop(b, 1);
        return out;
    }
    Rows *meta = rows(b);
    if (capacity <= meta->capacity) return b;
    meta = realloc(meta, storage_size(meta->width, capacity));
    if (!meta) abort();
    meta->capacity = capacity;
    return (PBuf *)(meta + 1);
}

PBuf *p_thaw(PBuf *b) { return unique(b, b->len); }

PBuf *p_slice(PBuf *b, int64_t start, int64_t end, PBuf *view) {
    if (start < 0 || start > end || end > b->len) return NULL;
    view->refs = P_VIEW_REFS;
    view->len = end - start;
    if (b->refs == P_VIEW_REFS) {
        start += (int64_t)load(b->data, 1);
        b = owner(b);
    }
    const uint64_t fields[] = {(uint64_t)(uintptr_t)b, (uint64_t)start};
    memcpy(view->data, fields, sizeof(fields));
    return view;
}

int64_t p_write(PBuf **slot, int64_t i, const uint64_t *value, int64_t exclusive) {
    PBuf *b = *slot;
    if ((uint64_t)i >= (uint64_t)b->len) return 0;
    if (!exclusive) b = *slot = unique(b, b->len);
    release_row(rows(b), at(b, i));
    copy_row(b, i, value);
    return 1;
}

void p_fill(PBuf **slot, const uint64_t *value, int64_t exclusive) {
    PBuf *b = *slot;
    if (!b->len || !rows(b)->width) return;
    if (!exclusive && b->refs != 1) {
        // A fill replaces every row. Only the new value needs retaining.
        PBuf *next = make(rows(b)->layout, rows(b)->width, b->len);
        next->len = b->len;
        for (int64_t i = 0; i < next->len; ++i) copy_row(next, i, value);
        p_drop(b, 1);
        *slot = next;
        return;
    }
    for (int64_t i = 0; i < b->len; ++i) {
        release_row(rows(b), at(b, i));
        copy_row(b, i, value);
    }
}

void p_append(PBuf **slot, const uint64_t *value, int64_t reserve) {
    PBuf *b = *slot;
    if (b->len == INT64_MAX) abort();
    // The library's growth hint applies only when a new allocation is
    // necessary. Calling realloc at every push would defeat amortization.
    if (b->refs != 1 || b->len == rows(b)->capacity) {
        int64_t capacity = b->len + 1;
        if (reserve > capacity) capacity = reserve;
        b = *slot = unique(b, capacity);
    }
    memcpy(at(b, b->len), value, rows(b)->width * 8);
    ++b->len;
}

// Only an exclusive array of buffers can be popped. Transfer the last
// handle to the result without incrementing its reference count.
PBuf *p_pop(PBuf **slot) {
    PBuf *b = *slot;
    if (!b->len) return NULL;
    b = *slot = unique(b, b->len);
    --b->len;
    return (PBuf *)(uintptr_t)load(at(b, b->len), 0);
}

void p_trim(PBuf **slot, int64_t n) {
    PBuf *b = *slot;
    if (n <= 0 || n > b->len) return;
    if (b->refs != 1) {
        *slot = copy(b, 0, b->len - n, b->len - n);
        p_drop(b, 1);
    } else {
        while (n--) {
            --b->len;
            release_row(rows(b), at(b, b->len));
        }
    }
}

int64_t p_hash_text(PBuf *b) {
    uint32_t hash = UINT32_C(0x811c9dc5);
    for (int64_t i = 0; i < b->len; ++i) {
        hash = (hash ^ b->data[i]) * UINT32_C(16777619);
    }
    return hash;
}

// All text has already passed UTF-8 validation. Walk bytes without
// allocating a temporary string for every scalar.
static uint32_t next_scalar(PBuf *s, int64_t *cursor) {
    uint8_t first = s->data[(*cursor)++];
    if (first < 128) return first;
    unsigned extra = first < 224 ? 1 : first < 240 ? 2 : 3;
    uint32_t cp = first & (0x3fu >> extra);
    while (extra--) cp = (cp << 6) | (s->data[(*cursor)++] & 63);
    return cp;
}

// The compiler provides the same pinned White_Space table as for Wasm.
static int next_word(PBuf *s, int64_t *cursor, int64_t *start, int64_t *end,
                     const uint8_t *indices, int64_t size, const uint32_t *masks) {
    *start = *cursor;
    *end = *start;
    while (*cursor < s->len) {
        uint32_t cp = next_scalar(s, cursor);
        uint32_t block = cp >> 5;
        if (block < size && (masks[indices[block]] & (UINT32_C(1) << (cp & 31)))) {
            if (*end != *start) return 1;
            *start = *cursor;
        }
        *end = *cursor;
    }
    return *end != *start;
}

int64_t p_word_count(PBuf *s, const uint8_t *indices, int64_t size, const uint32_t *masks) {
    int64_t i = 0, start, end, count = 0;
    while (next_word(s, &i, &start, &end, indices, size, masks)) ++count;
    return count;
}

PBuf *p_next_word(PBuf *s, int64_t *cursor, const uint8_t *indices, int64_t size,
                  const uint32_t *masks) {
    int64_t start, end;
    if (!next_word(s, cursor, &start, &end, indices, size, masks)) return NULL;
    return p_text(s->data + start, end - start);
}

PBuf *p_words(PBuf *s, const uint8_t *indices, int64_t size, const uint32_t *masks) {
    PBuf *result = p_array(p_word_count(s, indices, size, masks), 1);
    int64_t i = 0, start, end, index = 0;
    while (next_word(s, &i, &start, &end, indices, size, masks)) {
        p_put_string(result, index++, p_text(s->data + start, end - start));
    }
    return result;
}

// A range entry stores a scalar boundary in its high 24 bits and a
// category in its low byte. Edge values encode (next state << 1) | split.
static uint8_t category(uint32_t cp, const uint32_t *ranges, int64_t size) {
    int64_t lo = 0, hi = size;
    while (lo + 1 < hi) {
        int64_t middle = lo + (hi - lo) / 2;
        if ((ranges[middle] >> 8) <= cp) lo = middle;
        else hi = middle;
    }
    return (uint8_t)ranges[lo];
}

static int64_t cluster_end(PBuf *s, int64_t i, const uint32_t *ranges, int64_t size,
                           const uint8_t *edges, int64_t classes) {
    int64_t state = 0;
    while (i < s->len) {
        int64_t before = i;
        uint8_t group = category(next_scalar(s, &i), ranges, size);
        uint8_t edge = edges[state * classes + group];
        if (edge & 1) return before;
        state = edge >> 1;
    }
    return i;
}

PBuf *p_grapheme(PBuf *s, int64_t start, const uint32_t *ranges, int64_t size,
                 const uint8_t *edges, int64_t classes) {
    int64_t end = cluster_end(s, start, ranges, size, edges, classes);
    return p_text(s->data + start, end - start);
}

int64_t p_grapheme_count(PBuf *s, const uint32_t *ranges, int64_t size,
                         const uint8_t *edges, int64_t classes) {
    int64_t count = 0;
    for (int64_t i = 0; i < s->len; ++count) {
        i = cluster_end(s, i, ranges, size, edges, classes);
    }
    return count;
}
