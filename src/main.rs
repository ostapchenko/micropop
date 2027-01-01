//! Starts Micropop.

use mimalloc::MiMalloc;

/// Faster than the allocator of macOS where much is allocated.
#[global_allocator]
static ALLOCATOR: MiMalloc = MiMalloc;

fn main() {
    micropop::app::run()
}
