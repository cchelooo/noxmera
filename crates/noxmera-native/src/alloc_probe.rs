//! Diagnostic-only allocator (feature `alloc-probe`): live heap bytes and large
//! allocations with backtraces on stderr. Never enabled in normal builds.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};

const LARGE: usize = 512 * 1024;

pub struct Probe;

static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);
static COUNT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

fn record(size: usize) {
    let live = LIVE.fetch_add(size as isize, Ordering::Relaxed) + size as isize;
    PEAK.fetch_max(live, Ordering::Relaxed);
    COUNT.fetch_add(1, Ordering::Relaxed);
    if size >= LARGE {
        let _ = INSIDE.try_with(|inside| {
            if inside.replace(true) {
                return;
            }
            let trace = std::backtrace::Backtrace::force_capture();
            eprintln!("[alloc-probe] LARGE {size} bytes\n{trace}");
            inside.set(false);
        });
    }
}

unsafe impl GlobalAlloc for Probe {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            record(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if !new.is_null() {
            LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
            record(new_size);
        }
        new
    }
}

pub fn start_reporter() {
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            eprintln!(
                "[alloc-probe] live {:.2} MiB peak {:.2} MiB allocations {}",
                LIVE.load(Ordering::Relaxed) as f64 / 1048576.0,
                PEAK.load(Ordering::Relaxed) as f64 / 1048576.0,
                COUNT.load(Ordering::Relaxed)
            );
        }
    });
}
