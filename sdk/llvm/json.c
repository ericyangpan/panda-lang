// Wire operations used by checked Panda JSON decoders. The generated PIL
// selects fields and constructs records. No application schema lives here.
#include "runtime.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { DECODE = 10, MAX_ITEMS = 65536, MAX_DEPTH = 64 };
typedef struct {
    const uint8_t *s;
    int64_t n, pos, items, error;
} Parser;

// A negative error carries an immutable path, even if another Result is
// decoded before it is inspected. Keep just the distinct paths until exit.
static PBuf **paths;
static size_t path_count;

static void free_paths(void) {
    for (size_t i = 0; i < path_count; ++i) p_drop(paths[i], 0);
    free(paths);
}

static PBuf *suffix(int64_t tag) {
    return tag < 0 && tag >= -(int64_t)path_count ? paths[-tag - 1] : NULL;
}

static int64_t intern(PBuf *path) {
    for (size_t i = 0; i < path_count; ++i) {
        if (p_equal(paths[i], path)) {
            p_drop(path, 0);
            return -(int64_t)(i + 1);
        }
    }
    if (!path_count && atexit(free_paths)) abort();
    if (path_count == 0x7fffff) {
        p_drop(path, 0);
        return -0x800000;
    }
    if (!(path_count % 32)) {
        paths = realloc(paths, (path_count + 32) * sizeof(*paths));
        if (!paths) abort();
    }
    paths[path_count++] = path;
    return -(int64_t)path_count;
}

static int64_t prepend(const uint8_t *prefix, int64_t n, int64_t tag) {
    PBuf *tail = suffix(tag);
    int64_t extra = tail ? tail->len : 0;
    if (n > P_MAX_BYTES - extra) return -0x800000;
    PBuf *path = p_alloc(n + extra, 1);
    memcpy(path->data, prefix, (size_t)n);
    if (tail) memcpy(path->data + n, tail->data, (size_t)extra);
    return intern(path);
}

static int letter(uint8_t c) {
    return c == '_' || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z');
}

int64_t p_json_prefix(int64_t tag, PBuf *key) {
    uint8_t part[128 * 6 + 5];
    if (key->len > 128) return prepend((const uint8_t *)"[…]", 5, tag);
    int plain = key->len > 0 && letter(key->data[0]);
    for (int64_t i = 1; i < key->len && plain; ++i) {
        uint8_t c = key->data[i];
        plain = letter(c) || (c >= '0' && c <= '9');
    }
    if (plain) {
        part[0] = '.';
        memcpy(part + 1, key->data, (size_t)key->len);
        return prepend(part, key->len + 1, tag);
    }
    int n = 0;
    part[n++] = '[';
    part[n++] = '"';
    for (int64_t i = 0; i < key->len; ++i) {
        uint8_t c = key->data[i];
        const char *controls = "\b\f\n\r\t";
        const char *escape = c ? strchr(controls, c) : NULL;
        if (escape) {
            part[n++] = '\\';
            part[n++] = (uint8_t)"bfnrt"[escape - controls];
        } else if (c < 32) {
            n += snprintf((char *)part + n, 7, "\\u%04x", (unsigned)c);
        } else {
            if (c == '"' || c == '\\') part[n++] = '\\';
            part[n++] = c;
        }
    }
    part[n++] = '"';
    part[n++] = ']';
    return prepend(part, n, tag);
}

PBuf *p_json_path(int64_t tag) {
    PBuf *tail = suffix(tag);
    if (!tail) return tag < 0 ? p_text((const uint8_t *)"$[…]", 6) : p_text((const uint8_t *)"$", 1);
    PBuf *path = p_alloc(tail->len + 1, 1);
    path->data[0] = '$';
    memcpy(path->data + 1, tail->data, (size_t)tail->len);
    return path;
}

void p_json_report(PBuf *name, int64_t tag) {
    p_flush_stdout();
    PBuf *path = p_json_path(tag);
    fputs("main failed: ", stderr);
    fwrite(name->data, 1, (size_t)name->len, stderr);
    fputs(" at ", stderr);
    fwrite(path->data, 1, (size_t)path->len, stderr);
    fputc('\n', stderr);
    p_drop(path, 0);
}

static int peek(Parser *p) { return p->pos < p->n ? p->s[p->pos] : -1; }
static int take(Parser *p, int c) {
    if (peek(p) != c) return 0;
    ++p->pos;
    return 1;
}

static void ws(Parser *p) {
    while (take(p, ' ') || take(p, '\n') || take(p, '\r') || take(p, '\t')) {}
}

static Parser parser(PBuf *text) {
    Parser p = {text->data, text->len, 0, 0, DECODE};
    ws(&p);
    return p;
}

static int end(Parser *p) {
    ws(p);
    return p->pos == p->n;
}

static int literal(Parser *p, const char *word) {
    int64_t n = (int64_t)strlen(word);
    if (p->n - p->pos < n || memcmp(p->s + p->pos, word, (size_t)n)) return 0;
    p->pos += n;
    return 1;
}

static int code(Parser *p) {
    int result = 0;
    for (int i = 0; i < 4; ++i) {
        int c = peek(p);
        if (c >= '0' && c <= '9') c -= '0';
        else if (c >= 'a' && c <= 'f') c -= 'a' - 10;
        else if (c >= 'A' && c <= 'F') c -= 'A' - 10;
        else return -1;
        result = (result << 4) | c;
        ++p->pos;
    }
    return result;
}

static int escaped(Parser *p, uint8_t *out) {
    int c = peek(p);
    if (c < 0) return 0;
    ++p->pos;
    switch (c) {
        case '"': case '/': case '\\': *out = (uint8_t)c; return 1;
        case 'b': *out = '\b'; return 1;
        case 'f': *out = '\f'; return 1;
        case 'n': *out = '\n'; return 1;
        case 'r': *out = '\r'; return 1;
        case 't': *out = '\t'; return 1;
        case 'u': break;
        default: return 0;
    }
    c = code(p);
    if (c < 0 || (c >= 0xdc00 && c <= 0xdfff)) return 0;
    if (c >= 0xd800 && c <= 0xdbff) {
        if (!take(p, '\\') || !take(p, 'u')) return 0;
        int low = code(p);
        if (low < 0xdc00 || low > 0xdfff) return 0;
        c = 0x10000 + ((c - 0xd800) << 10) + low - 0xdc00;
    }
    int n = c < 128 ? 1 : c < 2048 ? 2 : c < 65536 ? 3 : 4;
    for (int i = n - 1; i > 0; --i) {
        out[i] = (uint8_t)(0x80 | (c & 63));
        c >>= 6;
    }
    out[0] = (uint8_t)(c | (n == 1 ? 0 : n == 2 ? 0xc0 : n == 3 ? 0xe0 : 0xf0));
    return n;
}

static PBuf *string(Parser *p) {
    if (!take(p, '"')) return NULL;
    int64_t start = p->pos;
    while (peek(p) != '"') {
        if (peek(p) < 32) return NULL;
        if (take(p, '\\') && peek(p) < 0) return NULL;
        ++p->pos;
    }
    int64_t stop = p->pos;
    p->pos = start;
    PBuf *out = p_alloc(stop - start, 1);
    int64_t n = 0;
    while (p->pos < stop) {
        if (take(p, '\\')) {
            int bytes = escaped(p, out->data + n);
            if (!bytes) {
                p_drop(out, 0);
                return NULL;
            }
            n += bytes;
        } else {
            out->data[n++] = p->s[p->pos++];
        }
    }
    ++p->pos;
    out->len = n;
    return out;
}

static int digit(int c) { return c >= '0' && c <= '9'; }

static int digits(Parser *p) {
    if (!digit(peek(p))) return 0;
    while (digit(peek(p))) ++p->pos;
    return 1;
}

static int number(Parser *p) {
    take(p, '-');
    if (!take(p, '0') && !digits(p)) return 0;
    if (take(p, '.') && !digits(p)) return 0;
    if (take(p, 'e') || take(p, 'E')) {
        if (!take(p, '-')) take(p, '+');
        if (!digits(p)) return 0;
    }
    return 1;
}

// Decimal JSON tokens convert to Int only if the exact value fits, including
// exponent notation. Never round a port through a floating-point conversion.
int64_t p_json_int(PBuf *text, int64_t *result) {
    *result = 0;
    Parser p = parser(text);
    int64_t i = p.pos;
    if (!number(&p) || !end(&p)) return DECODE;
    int negative = text->data[i] == '-';
    i += negative;
    int64_t places = 0, exponent = 0, trailing = 0, decimal = 0;
    uint64_t magnitude = 0;
    uint64_t limit = (uint64_t)INT64_MAX + negative;
    for (; i < text->len; ++i) {
        int c = text->data[i];
        if (c == '.') { decimal = 1; continue; }
        if (!digit(c)) break;
        places += decimal;
        if (c == '0') {
            if (magnitude) ++trailing;
            continue;
        }
        while (trailing) {
            if (magnitude > limit / 10) return DECODE;
            magnitude *= 10;
            --trailing;
        }
        if (magnitude > (limit - (c - '0')) / 10) return DECODE;
        magnitude = magnitude * 10 + (c - '0');
    }
    if (!magnitude) return 0;
    if (i < text->len && (text->data[i] == 'e' || text->data[i] == 'E')) {
        int minus = text->data[++i] == '-';
        if (minus || text->data[i] == '+') ++i;
        while (i < text->len && digit(text->data[i])) {
            if (exponent > P_MAX_BYTES) return DECODE;
            exponent = exponent * 10 + text->data[i++] - '0';
        }
        if (minus) exponent = -exponent;
    }
    int64_t zeros = exponent + trailing - places;
    if (zeros < 0 || zeros > 18) return DECODE;
    while (zeros--) {
        if (magnitude > limit / 10) return DECODE;
        magnitude *= 10;
    }
    *result = magnitude > INT64_MAX ? INT64_MIN : negative ? -(int64_t)magnitude : (int64_t)magnitude;
    return 0;
}

int64_t p_json_bool(PBuf *text, int64_t *result) {
    Parser p = parser(text);
    *result = literal(&p, "true");
    return (*result || literal(&p, "false")) && end(&p) ? 0 : DECODE;
}

int64_t p_json_is_null(PBuf *text) {
    Parser p = parser(text);
    return literal(&p, "null") && end(&p);
}

PBuf *p_json_string(PBuf *text) {
    Parser p = parser(text);
    PBuf *out = string(&p);
    if (end(&p)) return out;
    p_drop(out, 0);
    return NULL;
}

typedef struct {
    PBuf *shape, *field;
    int64_t start, length;
} Query;

static int allowed(PBuf *names, PBuf *key) {
    for (int64_t i = 0, start = 0; i <= names->len; ++i) {
        if (i == names->len || names->data[i] == '|') {
            if (names->len && i - start == key->len &&
                !memcmp(names->data + start, key->data, (size_t)key->len)) return 1;
            start = i + 1;
        }
    }
    return 0;
}

typedef struct {
    PBuf *name;
    size_t index;
} Key;

static int compare(const void *left, const void *right) {
    const Key *a = left, *b = right;
    if (a->name->len != b->name->len) return a->name->len < b->name->len ? -1 : 1;
    int cmp = memcmp(a->name->data, b->name->data, (size_t)a->name->len);
    if (cmp) return cmp;
    return (a->index > b->index) - (a->index < b->index);
}

static int value(Parser *p, int depth, Query *query);

static int object(Parser *p, int depth, Query *query) {
    ws(p);
    if (take(p, '}')) return 1;
    Key *keys = NULL;
    size_t n = 0, capacity = 0;
    int ok = 0;
    for (;;) {
        PBuf *key = string(p);
        if (!key) break;
        if (n == capacity) {
            capacity = capacity ? capacity * 2 : 8;
            keys = realloc(keys, capacity * sizeof(*keys));
            if (!keys) abort();
        }
        keys[n] = (Key){key, n};
        ++n;
        ws(p);
        if (!take(p, ':') || (query && query->shape && !allowed(query->shape, key))) {
            p->error = p_json_prefix(DECODE, key);
            break;
        }
        ws(p);
        int64_t start = p->pos;
        if (!value(p, depth + 1, NULL)) {
            p->error = p_json_prefix(p->error, key);
            break;
        }
        if (query && query->field && p_equal(key, query->field)) {
            query->start = start;
            query->length = p->pos - start;
        }
        ws(p);
        if (take(p, '}')) {
            ok = 1;
            break;
        }
        if (!take(p, ',')) {
            p->error = p_json_prefix(DECODE, key);
            break;
        }
        ws(p);
    }
    // The first repeated name wins in source order, even when its value
    // or a later member is malformed. Sort ties by their original index.
    if (n > 1) {
        qsort(keys, n, sizeof(*keys), compare);
        const Key *duplicate = NULL;
        for (size_t i = 1; i < n; ++i) {
            if (p_equal(keys[i - 1].name, keys[i].name) &&
                (!duplicate || keys[i].index < duplicate->index)) duplicate = &keys[i];
        }
        if (duplicate) {
            p->error = p_json_prefix(DECODE, duplicate->name);
            ok = 0;
        }
    }
    for (size_t i = 0; i < n; ++i) p_drop(keys[i].name, 0);
    free(keys);
    return ok;
}

static int value(Parser *p, int depth, Query *query) {
    if (depth > MAX_DEPTH || ++p->items > MAX_ITEMS) return 0;
    if (take(p, '{')) return object(p, depth, query);
    if (query) return 0;
    if (take(p, '[')) {
        ws(p);
        if (take(p, ']')) return 1;
        for (int i = 0;; ++i) {
            if (value(p, depth + 1, NULL)) {
                ws(p);
                if (take(p, ']')) return 1;
                if (take(p, ',')) {
                    ws(p);
                    continue;
                }
            }
            char part[32];
            int n = snprintf(part, sizeof(part), "[%d]", i);
            p->error = prepend((const uint8_t *)part, n, p->error);
            return 0;
        }
    }
    if (peek(p) == '"') {
        PBuf *text = string(p);
        if (!text) return 0;
        p_drop(text, 0);
        return 1;
    }
    return literal(p, "true") || literal(p, "false") || literal(p, "null") || number(p);
}

static int64_t document(PBuf *text, Query *query) {
    if (text->len > P_MAX_BYTES) return DECODE;
    Parser p = parser(text);
    return value(&p, 0, query) && end(&p) ? 0 : p.error;
}

int64_t p_json_validate(PBuf *text) { return document(text, NULL); }

int64_t p_json_shape(PBuf *text, PBuf *names) {
    Query query = {.shape = names};
    return document(text, &query);
}

PBuf *p_json_field(PBuf *text, PBuf *key) {
    Query query = {.field = key};
    if (document(text, &query)) return NULL;
    return p_text(text->data + query.start, query.length);
}
