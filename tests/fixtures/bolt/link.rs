use std::sync::atomic::{AtomicU8, Ordering};

// The manylinux startup objects carry a build note for code the linker discards.
core::arch::global_asm!(
    ".pushsection .text.unused,\"ax\",@progbits",
    ".Lunused:",
    ".byte 0",
    ".popsection",
    ".pushsection .gnu.build.attributes,\"\",@note",
    ".quad .Lunused",
    ".popsection",
);

// Zeroed memory past a 2 MiB boundary puts BOLT's segment at an address above the end of the file's data.
static ZEROED: [AtomicU8; 4 << 20] = [const { AtomicU8::new(0) }; 4 << 20];

fn main() {
    std::process::exit(i32::from(ZEROED[std::env::args().count()].load(Ordering::Relaxed)));
}
