//! On `wasm32-unknown-unknown`, imgui-sys builds Dear ImGui with
//! `IMGUI_DISABLE_DEFAULT_ALLOCATORS`, so it never links a C `malloc` beside Rust's allocator.
//! That means imgui has no allocator at all until we give it one, which [`install`] does. It has
//! to run before anything that can allocate: creating a context or a shared font atlas.

use std::alloc::{self, Layout};
use std::ffi::c_void;
use std::sync::Once;

use crate::sys;

/// Every block starts with a header holding the requested size, since imgui's free callback
/// only gets the pointer back. 16 bytes keeps the memory after it as aligned as `malloc`'s.
const HEADER: usize = 16;
const ALIGN: usize = 16;

fn layout_for(size: usize) -> Option<Layout> {
    Layout::from_size_align(size.checked_add(HEADER)?, ALIGN).ok()
}

unsafe extern "C" fn imgui_alloc(size: usize, _user_data: *mut c_void) -> *mut c_void {
    let Some(layout) = layout_for(size) else {
        return std::ptr::null_mut();
    };
    // SAFETY: the layout is never zero-sized, because it always includes the header.
    let base = unsafe { alloc::alloc(layout) };
    if base.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: `base` is valid for `HEADER` bytes and aligned to `ALIGN`, which covers `usize`.
    unsafe {
        base.cast::<usize>().write(size);
        base.add(HEADER).cast()
    }
}

unsafe extern "C" fn imgui_free(ptr: *mut c_void, _user_data: *mut c_void) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: imgui only frees pointers `imgui_alloc` returned, which sit `HEADER` bytes past
    // the start of a block whose first word is the size it was allocated with.
    unsafe {
        let base = ptr.cast::<u8>().sub(HEADER);
        let size = base.cast::<usize>().read();
        let layout = layout_for(size).expect("imgui freed a block it never allocated");
        alloc::dealloc(base, layout);
    }
}

/// Hands imgui the Rust global allocator. Safe to call any number of times; only the first
/// call does anything, so imgui never sees its allocator change underneath live allocations.
pub(crate) fn install() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| unsafe {
        sys::igSetAllocatorFunctions(Some(imgui_alloc), Some(imgui_free), std::ptr::null_mut());
    });
}
