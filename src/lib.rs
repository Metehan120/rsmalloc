//! rsmalloc is an experimental RSEQ-based Rust memory allocator built for
//! low-overhead concurrent allocation in real applications, not just
//! benchmark-shaped workloads.
//!
//! # Quick Start
//!
//! Use [`v2::alloc::RSMalloc`] as the process-wide global allocator:
//!
//! ```rust
//! use rsmalloc::v2::alloc::RSMalloc;
//!
//! #[global_allocator]
//! static GLOBAL: RSMalloc = RSMalloc::new_default();
//! ```
//!
//! Configure it explicitly when the defaults are not enough:
//!
//! ```rust
//! use rsmalloc::v2::{
//!     alloc::RSMalloc,
//!     config::{
//!         Config, PerCacheLimit, SegmentedBitmapTHP, Size, THP, THPSettings, Tuning,
//!     },
//! };
//!
//! const CONFIG: Config = Config::new(
//!     Tuning::DEFAULT
//!         .with_thp(THPSettings::new(THP::Enabled, SegmentedBitmapTHP::Force))
//!         .with_refill_init_batch(16)
//!         .with_max_refill_retries(4)
//!         .with_max_per_segmented_bitmap_cache(PerCacheLimit::Custom(Size::MiB(512))),
//! );
//!
//! #[global_allocator]
//! static GLOBAL: RSMalloc = RSMalloc::new(CONFIG);
//! ```
//!
//! # Native allocation API
//!
//! Enable the `native-allocation-api` feature for [`v2::allocation_api`]. It
//! provides fallible, byte-count allocation without retaining a `Layout` and
//! works on stable Rust. [`v2::allocation_api::AllocationSize`] holds the
//! requested byte count; [`v2::allocation_api::AllocationAPI`] provides
//! allocation, zeroing, alignment, usable-size queries, reallocation, and
//! deallocation. The caller owns the returned allocation until it is freed
//! or successfully reallocated. See the module documentation and README for
//! examples and the zero-size rules.
//!
//! rsmalloc also supports `LD_PRELOAD`-style use for C applications. See the
//! README for preload build and runtime details.
//!
//! This crate targets Rust 1.96 or newer, Linux, and `x86_64`. The optional
//! `allocator-api` feature works on stable Rust 1.100 and newer. Earlier
//! toolchains require nightly and the `allocator-api-feature-gate` feature.

#![cfg_attr(feature = "allocator-api-feature-gate", feature(allocator_api))]
#![allow(binary_asm_labels, unsafe_op_in_unsafe_fn, static_mut_refs)]

use std::{
    fmt::Debug,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering},
};

#[cfg(not(target_arch = "x86_64"))]
compile_error!(
    "RSMalloc is currently only supporting x86-64 due to assembly use, future updates may add arm64 support"
);

#[cfg(not(target_os = "linux"))]
compile_error!(
    "RSMalloc is only supported on Linux; RSEQ is a Linux-only syscall feature and cannot be replicated on other OSes. RSMalloc will only support Linux until other OSes support RSEQ-like syscall."
);

pub fn get_total_cached_va() -> usize {
    TOTAL_CACHED_VA.load(Ordering::Relaxed)
}

mod backend;
mod big_allocations;
mod core_prim;
#[cfg(feature = "debug-print")]
mod debug_exit_printer;
#[cfg(feature = "debug-printer-thread")]
mod debug_printer_thread;
mod frontend;
mod global_vals;
mod inner;
mod internals;
mod result_handling;
mod rseq_core;
mod traits;
mod utility;

use global_vals::*;
use result_handling::*;

#[allow(deprecated)]
#[cfg(any(all(feature = "debug-exact", not(feature = "preload")), doc))]
pub use frontend::global_alloc::RSMallocExactStats;
#[allow(deprecated)]
#[cfg(any(all(feature = "debug", not(feature = "preload")), doc))]
pub use frontend::global_alloc::RSMallocStats;

#[cfg(not(feature = "preload"))]
static GLOBAL_ALLOC_ONCE: Once = Once::new();

#[allow(deprecated)]
#[cfg(not(feature = "preload"))]
pub use frontend::global_alloc::*;
#[cfg(not(feature = "preload"))]
pub use frontend::global_alloc2 as v2;

#[cfg(not(feature = "preload"))]
use crate::internals::once::Once;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq)]
enum Flags {
    NotAllocated = 1,
    Allocated = 2,
    Reclaimed = 3,
}

enum Messages {
    Trim {
        requested: AtomicBool,
        requested_size: AtomicUsize,
    },
}

impl Messages {
    const fn get_trim<'a>(&'a self) -> (&'a AtomicBool, &'a AtomicUsize) {
        match self {
            Messages::Trim {
                requested,
                requested_size,
            } => (requested, requested_size),
        }
    }
}

#[repr(C, align(16))]
struct MetaData {
    pub next_page: AtomicPtr<MetaData>,
    pub start: usize,
    pub end: usize,
    pub next: usize,
    pub node_id: u16,
}

#[repr(C, align(16))]
#[derive(Copy, Clone, Default)]
struct BigAllocMeta {
    pub size: usize,
    pub order: usize,
    pub segmented_bitmap_region: usize,
    pub aligned: bool,
}

// DO NOT TOUCH HEADER POSITIONING, RSEQ DEPENDS ON IT
#[cfg(not(feature = "extended-header"))]
#[repr(C, align(16))]

struct Header {
    pub next: AtomicPtr<Header>,
    pub flags: Flags,
    pub class: u8,
    pub magic: u16,
    pub life_time: u32,
}

// DO NOT TOUCH HEADER POSITIONING, RSEQ DEPENDS ON IT
#[cfg(feature = "extended-header")]
#[repr(C, align(16))]

struct Header {
    pub next: AtomicPtr<Header>,
    pub magic: u64,
    pub flags: Flags,
    pub life_time: u32,
    pub class: u8,
}

#[cfg(not(feature = "extended-header"))]
const _: () = assert!(size_of::<Header>() == 16);
#[cfg(feature = "extended-header")]
const _: () = assert!(size_of::<Header>() == 32);
// The RSEQ assembly loads and stores `next` at offset 0 of the header.
const _: () = assert!(std::mem::offset_of!(Header, next) == 0);

impl Header {
    pub const SIZE: usize = size_of::<Self>();
}
