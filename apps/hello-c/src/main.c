// Hello, world on the board's console (wit/console.wit), in C.
// Makes the same single host call as hello-rs and hello-as.

#include "wasmicon_hal.h"

/** Entry point. The host calls it once, right after instantiation (docs/abi-spec.md §3.3). */
WASMICON_EXPORT("run") void run(void) {
    wasmicon_console_write_str("hello, world\r\n");
}
