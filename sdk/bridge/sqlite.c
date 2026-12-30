/* A bounded, in-memory aggregation. SQL and the database name are fixed.
 * Labels are parameters with explicit byte lengths, including interior NUL. */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sqlite3.h>

int sqlite_frequencies(const uint8_t *rows, size_t length, int64_t minimum,
                       uint8_t *out, size_t capacity, size_t *written) {
    sqlite3 *db = NULL;
    sqlite3_stmt *insert = NULL;
    sqlite3_stmt *query = NULL;
    int result = 1;
    if (minimum < 1 || length > 16u * 1024u * 1024u) return 1;
    if (sqlite3_open_v2(":memory:", &db, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE |
                        SQLITE_OPEN_MEMORY, NULL) != SQLITE_OK) goto cleanup;
    if (sqlite3_exec(db, "PRAGMA temp_store=MEMORY; CREATE TABLE events(label TEXT); BEGIN",
                     NULL, NULL, NULL) != SQLITE_OK) goto cleanup;
    if (sqlite3_prepare_v2(db, "INSERT INTO events VALUES(?1)", -1, &insert, NULL) != SQLITE_OK)
        goto cleanup;
    size_t count = 0;
    for (size_t i = 0; i < length;) {
        size_t start = i;
        while (i < length && rows[i] != '\n') ++i;
        size_t end = i;
        if (i < length) {
            if (end > start && rows[end - 1] == '\r') --end;
            ++i;
        }
        if (end == start) continue;
        if (++count > 250000) goto cleanup;
        if (sqlite3_bind_text(insert, 1, (const char *)rows + start, (int)(end - start),
                              SQLITE_TRANSIENT) != SQLITE_OK ||
            sqlite3_step(insert) != SQLITE_DONE ||
            sqlite3_reset(insert) != SQLITE_OK) goto cleanup;
    }
    if (sqlite3_exec(db, "COMMIT", NULL, NULL, NULL) != SQLITE_OK) goto cleanup;
    if (sqlite3_prepare_v2(db, "SELECT count(*), label FROM events GROUP BY label "
                           "HAVING count(*) >= ?1 ORDER BY count(*) DESC, label COLLATE BINARY",
                           -1, &query, NULL) != SQLITE_OK ||
        sqlite3_bind_int64(query, 1, minimum) != SQLITE_OK) goto cleanup;
    size_t offset = 0;
    int status;
    while ((status = sqlite3_step(query)) == SQLITE_ROW) {
        char prefix[32];
        int len = snprintf(prefix, sizeof prefix, "%s%d ", offset ? "\n" : "",
                           sqlite3_column_int(query, 0));
        const unsigned char *label = sqlite3_column_text(query, 1);
        size_t bytes = (size_t)sqlite3_column_bytes(query, 1);
        if (!label || len < 0 || (size_t)len >= sizeof prefix ||
            (size_t)len > capacity - offset || bytes > capacity - offset - (size_t)len)
            goto cleanup;
        memcpy(out + offset, prefix, (size_t)len);
        offset += (size_t)len;
        memcpy(out + offset, label, bytes);
        offset += bytes;
    }
    if (status == SQLITE_DONE) {
        *written = offset;
        result = 0;
    }
cleanup:
    if (sqlite3_finalize(insert) != SQLITE_OK) result = 1;
    if (sqlite3_finalize(query) != SQLITE_OK) result = 1;
    if (db && sqlite3_close(db) != SQLITE_OK) result = 1;
    return result;
}
