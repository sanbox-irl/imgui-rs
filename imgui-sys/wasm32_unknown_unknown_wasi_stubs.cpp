// Only compiled for wasm32-unknown-unknown; see `configure_wasm32_unknown_unknown` in build.rs.
//
// imgui gets `vsnprintf` from wasi-libc. musl's printf core is statically wired to stdio's file
// locking (which can wait on a futex, with a clock) and to stdio's exit path (which writes,
// seeks and closes stdout/stderr), so linking it references these four WASI calls. None of them
// run for `vsnprintf`, which writes into a string with locking turned off, but referencing them
// is enough to make them imports of the final module, and a browser can't satisfy those.
//
// Defining them here resolves them inside the module instead. If one ever is reached, it fails
// the way any WASI call does on a system without it: with ENOSYS, which libc already handles.

#include <stdint.h>

#define WASI_ERRNO_NOSYS 52

#define WASI_STUB extern "C" __attribute__((visibility("hidden"))) int32_t

WASI_STUB __imported_wasi_snapshot_preview1_clock_time_get(int32_t, int64_t, int32_t) {
    return WASI_ERRNO_NOSYS;
}

WASI_STUB __imported_wasi_snapshot_preview1_fd_close(int32_t) {
    return WASI_ERRNO_NOSYS;
}

WASI_STUB __imported_wasi_snapshot_preview1_fd_seek(int32_t, int64_t, int32_t, int32_t) {
    return WASI_ERRNO_NOSYS;
}

WASI_STUB __imported_wasi_snapshot_preview1_fd_write(int32_t, int32_t, int32_t, int32_t) {
    return WASI_ERRNO_NOSYS;
}
