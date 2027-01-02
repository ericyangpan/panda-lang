// Private C11 ABI of the portable Panda LLVM runtime. The emitter uses only
// pointers and signed 64-bit integers at this boundary. References are owned
// by Panda frames. Runtime calls borrow arguments and return owned results.
#ifndef PANDA_LLVM_RUNTIME_H
#define PANDA_LLVM_RUNTIME_H

#include <stddef.h>
#include <stdint.h>

enum { P_MAX_BYTES = 16 * 1024 * 1024, P_MAX_PARTS = 65535 };

// A stack-resident slice borrows its owner's storage for the verified loan.
#define P_VIEW_REFS UINT64_MAX

typedef struct {
    uint64_t refs;  // 0 denotes an immortal literal stored in read-only memory.
    int64_t len;    // UTF-8 bytes for strings, items for arrays.
    uint8_t data[];
} PBuf;

_Static_assert(offsetof(PBuf, data) == 16, "Panda LLVM literal layout");
_Static_assert(sizeof(void *) <= 8, "Panda LLVM array slot size");

PBuf *p_alloc(int64_t n, size_t width);
PBuf *p_text(const uint8_t *bytes, int64_t n);
void p_retain(PBuf *b);
void p_drop(PBuf *b, int64_t array);
const uint8_t *p_view_data(const PBuf *b);
PBuf *p_array(int64_t n, int64_t strings);
void p_put_string(PBuf *b, int64_t i, PBuf *value);
int64_t p_len(PBuf *b);
int64_t p_equal(PBuf *a, PBuf *b);
int p_utf8(const uint8_t *data, size_t len);
void p_flush_stdout(void);
void p_report(PBuf *name, int64_t tag);

#endif
