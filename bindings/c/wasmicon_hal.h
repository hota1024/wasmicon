// Guest-side bindings of the Wasmicon HAL and device layer (C).
//
// generated.h is the output of wasmicon-gen; do not edit it by hand.
// This header adds thin helpers over the generated import declarations.
//
// C has no Drop, so release a handle by calling `wasmicon_*_drop` explicitly.
// (Handles still open when run returns are dropped by the host, docs/abi-spec.md §5.2.)
// The build flags live in build.sh (feature set and memory limit of docs/abi-spec.md §6.1).

#ifndef WASMICON_HAL_H
#define WASMICON_HAL_H

#include "generated.h"

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Attribute for a guest export. The entry point is
 * `WASMICON_EXPORT("run") void run(void)` (docs/abi-spec.md §3.3).
 */
#define WASMICON_EXPORT(name) __attribute__((export_name(name)))

/**
 * Length of a NUL-terminated string. There is no strlen without libc (-nostdlib).
 * A literal folds to a constant at -O2.
 */
static inline uint32_t wasmicon_strlen(const char *s) {
    uint32_t n = 0;
    while (s[n] != '\0') {
        n++;
    }
    return n;
}

/** Sends a NUL-terminated string to the console as it is (wit/console.wit). */
static inline void wasmicon_console_write_str(const char *text) {
    wasmicon_console_write((const uint8_t *)text, wasmicon_strlen(text));
}

/** How important a log message is. */
typedef enum {
    WASMICON_LOG_LEVEL_ERROR = 0,
    WASMICON_LOG_LEVEL_WARN = 1,
    WASMICON_LOG_LEVEL_INFO = 2,
    WASMICON_LOG_LEVEL_DEBUG = 3
} wasmicon_log_level_t;

/** The longest log line written in one piece, line end included (docs/console-proposal.md §6). */
#define WASMICON_LOG_LINE_MAX 256

/**
 * Logs `len` bytes as `[<level>] <message>` and a line end. As in the Rust binding, a line
 * of up to WASMICON_LOG_LINE_MAX bytes goes out in one write and a longer one in three, so
 * an app traces the same in every language.
 */
static inline void wasmicon_log_write_bytes(wasmicon_log_level_t level, const uint8_t *message,
                                            uint32_t len) {
    static const char *const prefixes[] = {"[error] ", "[warn] ", "[info] ", "[debug] "};
    const char *prefix = prefixes[(uint32_t)level & 3u];
    uint32_t head = wasmicon_strlen(prefix);
    if (head + len + 2u > WASMICON_LOG_LINE_MAX) {
        wasmicon_console_write((const uint8_t *)prefix, head);
        wasmicon_console_write(message, len);
        wasmicon_console_write((const uint8_t *)"\r\n", 2u);
        return;
    }
    uint8_t line[WASMICON_LOG_LINE_MAX];
    uint32_t n = 0;
    for (uint32_t i = 0; i < head; i++) {
        line[n++] = (uint8_t)prefix[i];
    }
    for (uint32_t i = 0; i < len; i++) {
        line[n++] = message[i];
    }
    line[n++] = '\r';
    line[n++] = '\n';
    wasmicon_console_write(line, n);
}

/** Logs a NUL-terminated string (wasmicon_log_write_bytes). */
static inline void wasmicon_log_write(wasmicon_log_level_t level, const char *message) {
    wasmicon_log_write_bytes(level, (const uint8_t *)message, wasmicon_strlen(message));
}

static inline void wasmicon_log_error(const char *message) {
    wasmicon_log_write(WASMICON_LOG_LEVEL_ERROR, message);
}

static inline void wasmicon_log_warn(const char *message) {
    wasmicon_log_write(WASMICON_LOG_LEVEL_WARN, message);
}

static inline void wasmicon_log_info(const char *message) {
    wasmicon_log_write(WASMICON_LOG_LEVEL_INFO, message);
}

static inline void wasmicon_log_debug(const char *message) {
    wasmicon_log_write(WASMICON_LOG_LEVEL_DEBUG, message);
}

/** Looks up the GPIO number of a NUL-terminated role name. Returns the status (0 = success). */
static inline uint32_t wasmicon_board_pin_by_role_str(const char *role, uint32_t *out) {
    return wasmicon_board_pin_by_role(role, wasmicon_strlen(role), out);
}

/**
 * Opens the asset with a NUL-terminated name (docs/app-workflow.md §3.10). Returns the
 * status (0 = success) and writes the handle to `out`. Release it with
 * `wasmicon_assets_blob_drop`.
 */
static inline uint32_t wasmicon_assets_blob_open_str(const char *name, uint32_t *out) {
    return wasmicon_assets_blob_open(name, wasmicon_strlen(name), out);
}

#ifdef __cplusplus
}
#endif

#endif // WASMICON_HAL_H
