//! Full speed for an NVIDIA card while somebody speaks.
//!
//! Without work the driver slows the card down within 2 s, and it takes
//! 0.3 s to come back: a short text then needs 417 ms instead of 138 ms
//! (RTX 3090). Vulkan cannot ask for anything else, but a CUDA context can:
//! the driver keeps the card ready while there is one, without any work.
//! It takes 80 ms and about 260 MB of its memory, and ends with the process.
//! `libcuda` belongs to the driver; other cards do without.

use std::ffi::{c_int, c_uint, c_void};
use std::sync::Mutex;

/// The context, as a number so that it may change threads.
type Context = usize;

#[derive(Default)]
struct Holds {
    /// Requests may overtake each other, so this can be negative.
    wanted: i32,
    context: Option<Context>,
}

/// One recording more (`on`) or less that needs full speed.
pub(super) fn hold(on: bool) {
    static HOLDS: Mutex<Holds> = Mutex::new(Holds {
        wanted: 0,
        context: None,
    });
    // Tests must not touch the card.
    if !cfg!(test) {
        super::lock(&HOLDS).change(on, open, close);
    }
}

impl Holds {
    fn change(&mut self, on: bool, open: impl Fn() -> Option<Context>, close: impl Fn(Context)) {
        self.wanted += if on { 1 } else { -1 };
        if self.wanted > 0 && self.context.is_none() {
            self.context = open();
        } else if self.wanted <= 0
            && let Some(context) = self.context.take()
        {
            close(context);
        }
    }
}

fn symbol(name: &std::ffi::CStr) -> Option<*mut c_void> {
    // SAFETY: NUL-terminated names; the library stays open.
    unsafe {
        let library = libc::dlopen(c"libcuda.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if library.is_null() {
            return None;
        }
        let address = libc::dlsym(library, name.as_ptr());
        (!address.is_null()).then_some(address)
    }
}

/// shortcut: the first NVIDIA card, which may not be the one that computes
/// in a computer with several; compare PCI addresses if that comes up.
fn open() -> Option<Context> {
    /// Waiting threads sleep.
    const BLOCKING: c_uint = 4;
    let (init, get, create) = (
        symbol(c"cuInit")?,
        symbol(c"cuDeviceGet")?,
        symbol(c"cuCtxCreate_v2")?,
    );
    // SAFETY: the signatures in cuda.h, and pointers valid for each call.
    unsafe {
        let init: extern "C" fn(c_uint) -> c_int = std::mem::transmute(init);
        let get: extern "C" fn(*mut c_int, c_int) -> c_int = std::mem::transmute(get);
        let create: extern "C" fn(*mut *mut c_void, c_uint, c_int) -> c_int =
            std::mem::transmute(create);
        let (mut device, mut context) = (0, std::ptr::null_mut());
        let opened =
            init(0) == 0 && get(&mut device, 0) == 0 && create(&mut context, BLOCKING, device) == 0;
        opened.then_some(context as Context)
    }
}

fn close(context: Context) {
    if let Some(destroy) = symbol(c"cuCtxDestroy_v2") {
        // SAFETY: the signature in cuda.h, and a context from `open`.
        unsafe {
            let destroy: extern "C" fn(*mut c_void) -> c_int = std::mem::transmute(destroy);
            destroy(context as *mut c_void);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn one_context_lasts_from_the_first_recording_to_the_last() {
        let (opened, closed) = (Cell::new(0), Cell::new(0));
        let mut holds = Holds::default();
        let mut change = |on| {
            holds.change(
                on,
                || {
                    opened.set(opened.get() + 1);
                    Some(7)
                },
                |context| {
                    assert_eq!(context, 7);
                    closed.set(closed.get() + 1);
                },
            );
            (opened.get(), closed.get())
        };
        assert_eq!(change(true), (1, 0));
        assert_eq!(change(true), (1, 0));
        assert_eq!(change(false), (1, 0));
        assert_eq!(change(false), (1, 1));
        // The end of a very short one can come first.
        assert_eq!(change(false), (1, 1));
        assert_eq!(change(true), (1, 1));
        assert_eq!(change(true), (2, 1));
    }
}
