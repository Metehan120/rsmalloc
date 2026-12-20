# Updates

## v0.3.1-alpha

v0.3.1-alpha (alpha-3.1) is a point release ahead of alpha-4, following the project's revival. It makes confidence-based transfer batching the only transfer policy, so batching keeps adapting to supply under memory pressure, and fixes bugs found while auditing the allocator: NUMA placement that never applied, `realloc` needlessly taking the aligned path, and `calloc` committing memory that was already zero. No public API changes.

### Behavior changes

- Confidence-based transfer batching is now the only transfer policy. The original inventory-smoothing policy (`AdaptiveBatching::update_transfer`) is removed. Bulk-fill and trim-lifetime predictors are unchanged. The `confidence-predictor` Cargo feature is kept as a no-op placeholder so existing feature lists still build; it will be removed in a later release.

### Fixes

- NUMA binding never took effect: `mbind` received `maxnode = node + 1`, which the kernel truncates to an empty mask, so every NUMA preference failed with `EINVAL` and was silently ignored. It now passes `node + 2`.
- `realloc` promoted ordinary allocations to the aligned path. `GlobalAlloc::realloc` ignored its `Layout`, and `rs_realloc` with no alignment used the pointer's incidental address alignment (often 32–512 bytes), so moving reallocs went through `memalign`, wasted space, and lost in-place growth afterwards. `GlobalAlloc::realloc` now passes the layout's alignment, and `None` keeps 16 for ordinary allocations while still preserving the alignment of over-aligned ones.
- Zeroed allocations from the segmented bitmap no longer memset memory that is already zero. `big_malloc` discarded the slot state and always tagged the block for zeroing, so `calloc`/`alloc_zeroed` committed every page of a fresh 4–64 MiB block. Never-used slots, and trimmed slots when trimming uses `MADV_DONTNEED`, now skip zeroing; dirty slots and `lazy-page-trim` (`MADV_FREE`) slots are still zeroed. Removed the internal `Flags::BigAlloc` state.
- `calloc` reusing a trimmed small block (classes of 4096 bytes and up) now zeroes only the partial edge pages. The interior pages were discarded with `MADV_DONTNEED` and already read as zero, so zeroing them faulted released memory straight back in. `lazy-page-trim` (`MADV_FREE`) still zeroes the whole block.
- Pending-queue initialization now aborts with an out-of-memory error if its mapping fails. Previously the failure was ignored, and partially consumed refill spans that missed their per-CPU slot were silently dropped.
- Preload: `aligned_alloc` no longer rejects sizes that are not a multiple of the alignment. C17 dropped that requirement and glibc and musl accept such sizes; only a non-power-of-two alignment returns `EINVAL`.
- Per-CPU cache bootstrap recorded its bitmap mapping as three times the bitmap size instead of the two it maps, inflating mmap accounting.

### Hardening

- `abort-on-rseq-failure` now also aborts on `cpu_id == -2` (`RSEQ_CPU_ID_REGISTRATION_FAILED`), not only `-1` (uninitialized).
- Added a compile-time assertion that `Header::next` is at offset 0, which the RSEQ assembly relies on, for both header layouts.

## v0.3.0-alpha

v0.3.0-alpha (alpha-3) is RSMalloc's biggest update yet, reworking how it exposes configuration, manages refill memory, and caches large allocations. The default Rust global allocator and C preload builds now support stable Rust: partially consumed refill spans move from thread-local storage into per-CPU slots, removing allocator-owned TLS and thread-exit cleanup. The new `rsmalloc::v2` API separates ordinary tuning from security-sensitive settings and offers an optional stable native allocation interface without requiring callers to retain a Rust `Layout`.

Internally, a segmented-bitmap backend replaces the buddy cache for 4–64 MiB allocations, using atomic slot claims instead of tree traversal or per-order free lists. Page-arena reservations now use a lock-free bump fast path, pending refill metadata uses sharded ABA-tagged atomic stacks, and exact large-allocation metadata is split across independent hash-table shards. These changes reduce reliance on shared locks while preserving NUMA-local reuse. Slab and large-allocation trimming also get separate background schedules and revised large-block lifetime estimation.

Alpha-3 also strengthens transfer-cache ABA protection, addresses fork and background-worker signal-handling gaps, and expands structured diagnostics. Public frontend code is separated from allocator internals, with clearer API and architecture documentation. This is still an experimental alpha release: the new backend and public API may evolve, and the changes are not a blanket performance or production-readiness guarantee.

### Header links and memory-pressure relief

- Changed `Header::next` to `AtomicPtr<Header>` in both header layouts. Slab allocation, refill, transfer, and reclamation paths now initialize atomic links and use acquire loads and release stores when following or updating them. This makes concurrent link accesses atomic while preserving the existing header layout and tagged transfer-head protocol.
- Removed system-memory-pressure sampling and the automatic segmented-bitmap disable, drain, and re-enable policy. Eligible large allocations continue to use the initialized segmented-bitmap backend; background age- and threshold-based trimming remains available.
- Removed relief settings from the legacy and v2 Rust configuration APIs and stopped parsing `RS_ENABLE_RELIEF`, `RS_SEGMENTED_BITMAP_RELIEF_DISABLE_PERCENTAGE`, and `RS_SEGMENTED_BITMAP_RELIEF_ENABLE_PERCENTAGE` in preload builds. Existing Rust configurations using these settings must remove them; the preload variables no longer control allocator behavior.
- Removed relief-specific debug reporting, preload parsing tests, and the memory-pressure sampling benchmark, and updated the README, architecture notes, and user guide to match.

### Stable Rust and lock-free refill metadata

- Removed RSMalloc's remaining Rust TLS dependency by moving partially consumed refill `MetaData` from `ThreadBulk` into per-CPU/per-class `MainCache` slots. Refill workers atomically claim a slot before mutating its metadata and return it with release publication; collisions fall back to the NUMA-aware pending queue.
- Removed the `ThreadBulk` TLS destructor, `__cxa_thread_atexit_impl` registration, thread-exit draining, `#![feature(thread_local)]`, and the obsolete `-Z tls-model=initial-exec` build flag.
- Replaced unstable branch-prediction intrinsics with stable `likely`/`unlikely` wrappers built on `std::hint::cold_path`. The unlikely branch calls `cold_path()` before returning, matching the cold-path shaping strategy used by Rust's intrinsic implementation without requiring a nightly feature gate.
- Replaced the pending metadata queue's per-node/per-class `SpinLock` heads with ABA-tagged `AtomicU128` Treiber stacks. The low word preserves the complete 64-bit pointer and the high word carries a 64-bit generation counter. `MetaData::next_page` is now an `AtomicPtr` so node reuse cannot race with a competing pop's intrusive-link read. Each node/class queue has four fixed, cache-line-separated lanes selected by CPU ID; pop checks the preferred lane first and then the remaining three, reducing same-class CAS contention and eliminating false sharing without dynamic lane tables or bitmap maintenance.
- Removed pending-queue fork lock/reset handling; the atomic queue head is inherited in a complete pre- or post-CAS state instead of carrying a lock that can remain owned by a vanished thread.
- Removed the repository's nightly toolchain pin and made the default Cargo feature set stable-compatible. The default Rust `GlobalAlloc` and C `LD_PRELOAD` configurations support stable Rust 1.96 and newer. The optional `allocator-api` interface works on stable Rust 1.100 and newer; earlier toolchains require nightly with `allocator-api-feature-gate`, or an upgrade to Rust 1.100 or newer.
- Added a compile-time assertion that `MainCache` remains exactly 4096 bytes, preserving the RSEQ CPU-cache stride after adding per-CPU refill slots, plus a concurrent pending-stack regression test that verifies every metadata node is returned exactly once.

### Asynchronous trim requests

- The v2 `RSMallocCoreAPI::trim` frontend posts a coalesced request to the background reclaimer. `SimpleTrimSize::All` requests an unbounded pass; `Bytes` supplies a best-effort reclaim target. The Rust API returns `RSTrimStatus::Requested` or `AlreadyRequested`, not reclaimed bytes.
- A newly posted request attempts to unpark the existing worker, whose `park_timeout` still permits periodic maintenance. Explicit requests do not start a worker; startup remains subject to the existing cache thresholds. The worker checks segmented-bitmap blocks first and scans slab caches if needed, subject to their existing eligibility gates. The bitmap pass receives the requested target; if more is needed, the slab pass receives the remaining target. Unbounded requests and periodic passes use an unbounded target for both backends.
- Preload `malloc_trim` runs synchronously: it calls age- and threshold-gated bitmap `trim_old(requested_size)` first, then slab `trim_small` with the remaining target if needed, or zero for an unbounded request. It returns `1` if total advised bytes are nonzero, otherwise `0`. The argument is a reclaim target rather than glibc's retained padding; zero is unbounded. Both passes use a try-lock and are best-effort, with no guarantee of an immediate RSS reduction. The legacy Rust and v2 raw trim APIs also remain synchronous.

### Bootstrap sequencing and configuration

- Split bootstrap configuration preparation from applying allocator-wide settings. Preparation checks arena-size page alignment and segmented-region power-of-two rounding for overflow, preserves the 256 KiB minimum arena and 64 MiB minimum initial bitmap region and disables explicit segmented-region huge-page requests when global THP support is disabled.
- Moved randomized header magic and alignment-tag initialization ahead of radix, slab, page-backend, and segmented-bitmap initialization. Configuration application is centralized, and the radix is initialized in place rather than replaced.
- Prevented subsystem initialization from triggering allocation-capable background-worker startup while the outer allocation initialization gate is still running. Both trim thresholds temporarily remain at `usize::MAX`; bootstrap restores the effective thresholds only after subsystem initialization and preload fork-handler registration finish. Worker startup remains lazy on a later refill or region growth; no post-initialization callback or extra allocation/cache-hit bookkeeping was added.
- Added a shared initial-footprint calculator for the normalized bitmap region, page-rounded region/segment metadata, and NUMA node/CPU hint-lane tables. Initialization uses the same metadata-sizing helpers. The effective big-trim threshold is at least this complete footprint plus one byte, because the worker-start predicate triggers at equality; a larger configured threshold is preserved. This replaces fixed metadata allowances and coarse multiples of the configured cache size.

### Sharded large-allocation metadata

- Replaced the single-lock red-black tree used for exact large-allocation metadata with a 64-shard hash table. Each shard has independent bucket chains, locking, and reusable node storage, so unrelated large allocations no longer serialize on one global lock.

### Module layout

- Split public-surface code out of the crate root into `frontend/`: `global_alloc.rs` (Rust `GlobalAlloc` impl) and `abi/` (C ABI) now live under `frontend/global_alloc.rs` and `frontend/abi/`, mirroring the existing `backend/` (page arenas) naming. `global_alloc` compiles only without `preload`; `abi` only with it.
- Split the old top-level `trim.rs`: slab-list reclamation now lives beside the cache in `rseq_core/slab_cache/reclaim.rs`, while the background trimmer lives in `backend/background_thread.rs`. RSEQ assembly likewise moved under `rseq_core/slab_cache/`, next to the data structure whose invariants it implements.

### New Rust API surface

- Renamed the opt-in `semi-hardened` feature to `extra-checks` to avoid implying that RSMalloc is a hardened allocator. The bundle still enables `extended-header`, `check-owned-on-alloc`, `zero-small-on-free`, and `validate-foreign-first`; protection behavior is unchanged. Update Cargo feature lists and build commands to the new name; the previous name is not retained as an alias.
- Added the `rsmalloc::v2` API and moved the preferred Rust global allocator to `v2::alloc::RSMalloc`. The new configuration model separates ordinary tuning (`Tuning`, THP policy, refill retries, cache sizing, and trimming) from settings that weaken safety; security-critical controls are only exposed with `expose-security-critical-settings` and require an explicit unsafe acknowledgement where applicable. The original root-level global-allocator API remains re-exported but is deprecated.
- Added the temporary `legacy_config_to_v2!(legacy_config)` compatibility macro for migrating legacy `RSMallocConfig` values to v2 `Config`, including const contexts such as `#[global_allocator]`. It preserves ordinary tuning and uses the v2 default big-allocation trim threshold (the legacy API has no separate setting). Arena sizes accept zero and 4 KiB page multiples, with initialization preserving the historical 256 KiB minimum and the 256 MiB default. Legacy migration clamps sizes below 256 KiB before validation. Fixed magic, ignored foreign pointers, and larger legacy arena sizes that are not 4 KiB multiples are rejected rather than silently changing their behavior; migrate those settings explicitly.
- Added a native `AllocationAPI` for metadata-owning malloc-style allocations. `AllocationSize` represents checked byte counts, including overflow-checked array sizing; allocation, aligned allocation, zeroed allocation, usable-size queries, alignment-preserving reallocation, and `aligned_reallocate` for requesting a new alignment return typed `AllocationError` values. Both aligned operations take `NonZero<usize>` alignments. Deallocation and reallocation take raw pointers so null can be used for no-op deallocation or allocation-style reallocation; zero-size reallocation frees the block and returns `Ok(null_mut())`. Callers do not need to retain a Rust `Layout`.
- Added `RSMallocCoreAPI` for manual initialization, usable-size queries, and simple trimming, plus `RSMalloc::raw()`/`RawInterface` for callers that deliberately need unsafe raw-pointer operations. The raw trimming API can target slab memory, segmented-bitmap memory, or both and returns the reclaimed byte counts separately.
- Added public v2 alignment helpers and constants for constructing typed, SIMD, and page-oriented alignment requests. Expanded the v2 API documentation around allocation ownership, alignment, zero-size reallocation, configuration, and trimming.
- Split the background trim trigger into independently configurable small- and big-allocation thresholds. Rust configuration defaults to 10 MiB for slab memory and 512 MiB for segmented-bitmap memory; preload builds expose the latter through `RS_BIG_TRIMMER_THRESHOLD` alongside the existing `RS_TRIMMER_THRESHOLD` small-cache setting.

### Segmented-bitmap large-allocation backend

- Replaced the old large-allocation buddy cache with a segmented-bitmap allocator for the 4–64 MiB range. Each 64 MiB segment is divided into sixteen 4 MiB slots; one atomic word records occupancy, dirty/reused state, historical use, and trim claims, preserving buddy-style power-of-two orders without tree traversal or per-order free lists.
- Added NUMA-local region lists and per-CPU-sharded hint lanes. Allocation first probes the hinted segment for its node/order, then scans local regions before growing under a node-local lock; ordinary allocation/free operates through atomic bitmap updates without taking that growth lock.
- Added in-place growth, age-aware trimming, never-allocated/reused/trimmed state reporting, and page-backend-backed region reservation.
- Rebalanced segmented-bitmap trim timing: the lifetime estimate starts at 5.5 seconds, adapts within a 1–8.5-second range, and counts never-allocated slots as long-lived samples instead of letting untouched capacity skew the estimate downward. Slab and segmented-bitmap background trim passes now have independent last-run timestamps and use their respective lifetime estimates for scheduling.
- Audited bitmap synchronization and weakened successful CAS operations from `AcqRel` to `Acquire` where the atomic update publishes no preceding writes. Split the preferred-segment allocation path from the cold region scan so the common result stays in registers instead of crossing the slow-path call ABI.
- Segment bitmap trim claims are revocable until advice begins: allocation and in-place growth can take claimed slots, while slots undergoing `madvise` remain unavailable. When normal reuse is exhausted, allocation briefly polls suitable advising slots before falling back.
- The backend's internal layout and policy are not a stable API.

### Lock-free page-backend fast path

- Promoted `PageAllocator` into the allocator's central memory-reservation backend. Slab refills, segmented-bitmap region growth, radix ownership tables, and large-allocation metadata now request arena-backed memory through it before falling back to their own direct mappings.
- Reworked each NUMA node's current page arena around an atomic arena pointer and an atomic bump offset. Ordinary page-backed allocations now reserve space with a CAS loop without taking the node lock; the lock is restricted to exhausted-arena removal, searches through older arenas, and mapping/publishing a new arena.
- Moved NUMA selection and the bounded refill retry policy into `PageAllocator::alloc`, giving those consumers one shared reservation policy. Requests now use checked page alignment and fall back to direct mappings when they are too large for the configured arena or the arena path cannot satisfy them.

### Radix tree initialization and optimizations

- Replaced the mutable global radix tree and whole-object bootstrap assignment with an immutable `RADIX` static whose root pointer is stored in `UnsafeCell`. The existing metadata-allocation lock serializes root creation, a release/acquire initialization flag publishes the completed root, and repeated initialization leaves the existing root and ownership bits intact. Early ownership lookups return false until publication instead of reading a root pointer concurrently with an ordinary bootstrap assignment. The embedded fork lock also keeps its identity across initialization.
- Removed redundant root-null checks after initialization is established. Registration relies on bootstrap completion; ownership queries and debug reports check publication before reading the cell. Sparse lower-level tables retain their missing-branch checks. No reader lock or generation counter is introduced.
- Allocate radix metadata from page-backend arenas when available, falling back to direct mappings. Lazy node allocation is serialized under a metadata-allocation lock to avoid duplicate allocations, while readers use acquire loads without taking the lock.
- Skip redundant ownership ORs when a relaxed bitmap load finds the requested bits already set. Range updates batch masks by bitmap word and leaf, with a single-page fast path for ranges contained within one ownership chunk.

### NUMA memory-policy correction

- Corrected the `mbind` syscall argument placement in `internals/binder.rs`: `MPOL_F_STATIC_NODES` is now combined with `MPOL_PREFERRED` or `MPOL_BIND` in the mode argument, while the final migration-flags argument is zero. Previously the mode flag was passed as a migration flag, allowing Linux to reject the policy request with `EINVAL` while allocation continued.
- This restores the intended preferred-node/bind policy requests for CPU-cache storage, page arenas, and direct large mappings where those calls are used. It does not request migration of already-faulted pages, remove cpuset/kernel restrictions, or turn best-effort preferred placement into a hard placement guarantee.

### Metadata-first free and optional ownership validation

- Changed the default free path to classify alignment tags and header magic before checking radix ownership. Successful small and large frees skip the upfront lookup and assume non-null inputs are live RSMalloc allocations.
- Added the opt-in `validate-foreign-first` Cargo feature to restore ownership validation before metadata reads. Without it, the remaining late foreign-pointer check/fallback is best-effort: a foreign pointer can fault or be misclassified before reaching that check. The feature is disabled by default and is included in `extra-checks`.
- Gated radix validation of recovered aligned-allocation bases before dereferencing their headers on `validate-foreign-first`, alongside input-address validation. Coarse ownership validation does not establish allocation boundaries or make invalid frees safe.
- Added an unconditional supported-address-range check to free: non-null input addresses at or above `2^56` abort before alignment/header metadata reads, independently of `validate-foreign-first`. This range check does not establish mapping or ownership. Radix ownership queries now separate address validation from bitmap lookup so free's input check is not repeated; the default late ownership lookup stays out of line, and corruption/invalid-pointer reporting uses cold helpers.

### Transfer-cache ABA hardening

- Widened the transfer cache's ABA protection from an 8-bit tag packed into the pointer's high byte to a full 64-bit generation counter, by switching `TransferCache::list`/`trimmed` from a tagged `AtomicUsize` to a 128-bit `AtomicU128` (via the `portable-atomic` crate) holding the full 64-bit pointer in the low word and the tag in the high word. The old scheme needed only 256 same-slot push/pop cycles between a thread's stale load and its retried CAS to spuriously succeed; the new one needs `2^64`, which isn't reachable at any real hardware throughput.
- As a side effect, this also removes an implicit LA57 canonical-address assumption the old high-byte tag depended on — the pointer field is no longer masked at all.
- `Tagging::pack` extracts and increments the tag as a plain `u64` (`wrapping_add`) instead of doing wrapping arithmetic across the full `u128`, since a 128-bit add costs an add+adc pair for no benefit when only the high word ever changes; this restored throughput to parity with the old 8-bit-tag scheme in benchmarking.
- Changed single and batch transfer pushes to acquire the existing list head before linking it, preserving publication of the prior chain through the new head.
- Enabled `portable-atomic`'s `require-cas` feature; its default features remain enabled. The implementation selected for 128-bit atomics depends on the target and build configuration.

### Debug/stats API parity

- Added `alloc_calls`/`free_calls` counters (`debug-full-critic`) to `RSMallocExactStats`, closing a gap where the text-based exit report had allocation/free call counts but the structured Rust stats API didn't.
- Added `pid`, `uptime_ms`, `clock_ms`, `mmap_calls`, `mmap_bytes_requested`, `total_arenas`, `arenas_lived`, `arenas_removed`, and `arena_size` to `RSMallocStats`, and `trimmed_blocks_small`/`avg_madvise_cycles_small` (`debug-exact`) to `RSMallocExactStats` — bringing the structured stats API closer to parity with what the exit-time text report already exposed.
- Expanded large-backend reporting with segmented-bitmap region usage and per-order never-allocated/reused/trimmed block counts, and expanded radix reporting with ownership and metadata-density measurements.
- The `debug-print-trim-calls` feature reports wall time, thread CPU time, and trimmed bytes for each background slab and segmented-bitmap trim pass.

### Lock redesign 

- Reworked `SpinLock` from a bare `AtomicBool` plus separately-managed data into a generic `SpinLock<T>` that owns its data behind an `UnsafeCell`, guarded by a `SpinLockGuard<'a, T>` implementing `Deref`/`DerefMut`. Introduced a shared `Lock` trait (`lock`, `try_lock`, `spin_until_unlock`, `get_lock`) so lock types can be used more uniformly across the allocator, and a `LockState`/`LockGuard<G>` pair for `try_lock` call sites.

- Removed manual `unlock(&self)` from the common lock trait and both ordinary and preload fork-aware lock implementations. Ordinary critical sections now release through their guards, preventing a safe explicit unlock from releasing a lock while its original data guard remains usable. Fork freeze/thaw operations remain separate.

### Fork safety

- Added `PAGE_ALLOCATOR` to fork-prepare/parent/child lock handling alongside the large-allocation backend and `BIG_MAP`. The pending metadata queue uses ABA-tagged lock-free `AtomicU128` stacks and does not require fork lock/reset handling.

- Fixed allocation deadlocks in application `pthread_atfork` callbacks registered before allocator initialization. Preload page, segmented-growth, large-metadata, and radix locks now freeze without retaining a data reference and allow the fork-owning thread to acquire a temporary guard; other threads remain excluded until recovery completes. Ordinary uncontended acquisition still uses one CAS, without identity syscalls or Rust TLS on the normal path.
- Added a native preload regression covering earlier prepare/parent/child callbacks, allocation/refill, large reallocation, trimming, and concurrent forks. Recursive forks from callbacks and callbacks waiting on allocator-blocked threads remain unsupported; POSIX restrictions on multithreaded child callbacks still apply.

### Background-worker signal isolation

- Fixed a MariaDB shutdown hang caused by the allocator's background worker inheriting an unblocked signal mask and interfering with application signal handling. Signals are now blocked before worker creation, avoiding a startup race, and the caller's original mask is restored by an RAII guard on success, spawn failure, or unwinding.
- Uses Linux `rt_sigprocmask` through the existing `syscalls` dependency, without adding a direct `libc` dependency. Glibc's internal signals 32 and 33 are excluded from blocking.
- Keeps the lifetime/trimming worker running throughout normal operation; no `atexit` hook, worker retirement, or disabled background maintenance is needed. Added signal-mask inheritance/restoration tests and verified clean MariaDB shutdown through both `mariadb-admin shutdown` and `SIGTERM` after read/write smoke workloads.

### Error handling

- Added a centralized `RSMallocError` error model, derived with `thiserror`, for out-of-memory failures, double frees, metadata corruption, invalid or foreign pointers, unavailable RSEQ state, and security violations. Fatal allocator paths now print consistent subsystem, pointer, reason, errno, and OS-error context before aborting instead of assembling unrelated messages at each call site.
- Updated allocation, reallocation, random initialization, radix/tree metadata allocation, bootstrap, and RSEQ setup paths to propagate checked failures into the centralized handler or return allocation failure where the public contract permits it.

- Added `RSMallocError::Bootstrap { reason }` for configuration-size and initial-footprint/threshold overflow failures, replacing silent bootstrap aborts. This variant writes its static diagnostic directly to stderr with the existing syscall dependency, handles partial writes, and then aborts without heap allocation or taking Rust's stderr lock while initialization is incomplete.
- The `posix_memalign` allocation path returns `ENOMEM` without explicitly setting `errno` when a slab refill fails; the `memalign`-style wrappers continue to set `errno` on failure.
- C `malloc` and `calloc` now set `ENOMEM` when allocation fails; `realloc` does so for a nonzero requested size, preserving zero-size free semantics. `pvalloc` also reports `ENOMEM` when page rounding overflows. Added ABI regression tests without adding per-size allocation special cases.

### Realloc hardening

- Added a magic-value check (`MAGIC`/`BIG_MAGIC`) on the header found via `find_original_ptr` during `rs_realloc`'s owned-pointer path, aborting as a double-free/corruption if it doesn't match either expected value, instead of trusting whatever the search returned.
- Replaced the manual overflow guard in `big_realloc`'s 2MB-aligned size estimate with a proper `Option`-returning `estimate_and_align_2mb`, built on new `checked_align_to`/`checked_align_of_page` helpers (see Alignment helpers below). `big_malloc`, `big_realloc`, and `big_free` all now propagate `None` instead of proceeding with a wrapped/undersized aligned size.
- Replaced bare `.unwrap()` calls on recomputed big-allocation sizes (`big_free`, `big_realloc`) with `unwrap_or_else(|| RSMallocError::MemoryCorruption.log_and_abort(...))`, matching the rest of the big-allocation path's error handling instead of panicking on corrupted metadata.

- Corrected `recallocarray` to erase discarded bytes on shrink and explicitly erase the old array before freeing it on growth or zero-size requests, independent of the `explicit-zero` feature. Growth allocates a zeroed replacement and preserves the original allocation on failure; new-size overflow reports `ENOMEM`, while old-size overflow reports `EINVAL`.
- Fixed Rust `GlobalAlloc::realloc` trimming so a zero-size request is handled explicitly instead of being treated as ordinary retained capacity.

### Hardware-feature abstraction

- Added `src/core_prim/hw.rs`, centralizing per-architecture hardware hints behind a single `HardwareFeature` type instead of raw `std::arch` calls scattered across call sites.
- `HardwareFeature::prefetch` takes a `SafeToPrefetch<T>` pointer wrapper and a `PrefetchHint` (`PreferL1`/`PreferL2`/`PreferL3`).
- Added `HardwareFeature::new_cycle_clock()` / `CycleClock` (`debug-exact` only), wrapping `__rdtscp`-based timing that was previously called directly in the slab reclaimer's per-block trim timing.

### Type-safety modernization

- Replaced raw `u8` header flags with a `#[repr(u8)]` `Flags` enum (`NotAllocated`/`Allocated`/`Reclaimed`/`BigAlloc`) with explicit discriminants.
- Replaced the RSEQ push/pop asm result convention (raw `usize`/`*mut Header` with `-1`/`1` sentinels) with `RseqResult`, a `#[repr(transparent)]` struct wrapping `usize` with `is_success()`/`is_failed()`/`get()` accessors — sound for arbitrary pointer bit patterns (verified under Miri) and compiles to identical codegen to the raw sentinel version.
- Introduced `TransferReturn` (`start`/`end`/`total`/`available`) as a named return type for transfer-cache pop paths (`try_pop`, `transfer_pop_batch`, `first_nonempty_cpu_in_range`, `slowest_numa_steal_path`, `pop_slow`), replacing an unnamed tuple return.
- Replaced raw pointer arithmetic in `slab_cache.rs` with `Owned<T>`/`MaybeNull<T>`, `#[repr(transparent)]` newtype wrappers (`core_prim::wrappers`) providing `get_offset`/`walk_header`/`get_actual_header`/`cast_as_ptr`; `Owned<T>` also implements indexed access so cache-array call sites retain ordinary reference semantics. The wrapper refactor was checked against generated `malloc` code to avoid adding fast-path overhead.

- The internal `Owned<T>`/`MaybeNull<T>` pointer wrappers are used throughout allocator internals, frontends, and debug stats, and `Owned::cast` supports transparent casts. These wrappers do not provide runtime ownership validation or change pointer representation.
- The native `rs_usable_size` API is unsafe and requires a live allocator-owned pointer.

### Trim/transfer-cache correctness

- Added separate `normal_blocks` and `trimmed_blocks` counters to each transfer-cache slot. Successful pushes and pops update the counter belonging to the selected list; trimming subtracts only the detached normal-list inventory, leaving already-trimmed blocks accounted for independently. This keeps the batching predictor's inventory feedback tied to the list actually supplying blocks.

- Per-slot `TrimMessage` ticket handshakes coordinate transfer operations with globally serialized trimmers. Ordinary pops observing an active trim return `None`; forced pops attempt a request and poll readiness for at most 5120 iterations before cancelling. The trimmer publishes a retained batch to the shared normal head before signaling readiness; if the batch is empty, it retains the current block even when trim-eligible. A request still pending at the end of classification is cancelled. Its ready wait is also bounded, but once claimed, the request cannot be cancelled and the trimmer waits strictly for completion, potentially indefinitely if the requester stalls. A claim does not reserve the shared batch or guarantee a handoff. Tickets come from a global counter, are consumed even by failed attempts, and wrap after the maximum encodable value; avoiding stale-ticket ABA assumes no old exchange survives a full counter cycle.
- Fixed `trim_small`'s average-life update being incorrectly gated behind `total_push > 0` — it now correctly runs whenever `total > 0`, independent of whether any nodes were push-eligible that pass.
- Added separate cached-VA threshold early-outs to `trim_small` and the large-allocation backend, skipping the global trim-lock acquisition and scan when that backend is below its threshold. Explicit bitmap backend trims bypass its guard.
- Replaced `trim_small`'s fixed `TRIM_REPUSH_BATCH` (16) periodic-flush threshold with `ITERATIONS[class] + ITERATIONS[class] / 2`, tying republished batches to per-class refill granularity and reducing transfer-head CAS frequency during classification.
- Fixed transfer-cache pop retries to reload the selected head when switching from the normal list to the trimmed list.
- Corrected the debug slab-usage load to use the atomic ordering import, restoring `preload,debug-exact` compilation.
- Slab reclamation finishes the mailbox handshake after retained batches are republished and before advising private trim candidates; `finish` cancels unclaimed requests and waits for claimed requesters. Empty-list exits also finish the handshake. The tagged normal-list detach loop remains separate, and candidate advice preserves headers and publishes successful trims to the reclaimed list.

### Calloc zero-skip correctness

- `rs_alloc` unconditionally stamped `Flags::Allocated` onto a popped slab header before `rs_calloc` ever got to inspect it, so the existing `calloc_zero!` skip-zero fast path (gated on `Flags::NotAllocated`, i.e. memory never handed to a caller before and therefore still kernel-zeroed) was permanently dead — every calloc on a slab-class size always saw `Allocated` and always paid the explicit zero, even on virgin memory. Split `rs_alloc` into `rs_alloc_inner(size, aligned, is_calloc)`; `rs_calloc` now goes through a new `rs_alloc_no_flag` entry point that skips the stamp so the original flag value survives long enough for `calloc_zero!` to read it, then restamps `Flags::Allocated` itself right after the zero check. `malloc`/`realloc`/`memalign` are unaffected (still go through the original `rs_alloc` wrapper, which stamps unconditionally as before).
- Extended the same state-preserving zero decision to segmented-bitmap allocations: virgin blocks retain `Flags::NotAllocated` and can use kernel-zeroed memory directly, while reused, reclaimed, or direct-mapped big blocks are explicitly zeroed before return.

### Alignment helpers

- Added an `Alignment<T>` trait (`utility.rs`) implemented for `usize`/`u64`/`u32`/`u16`, providing `align_to` (existing unchecked fast path), `checked_align_to` (overflow-checked, returns `None` instead of silently wrapping), and `checked_align_of_page` (additionally requires the alignment to be a multiple of the OS page size).
- `estimate_and_align_2mb` now short-circuits the 2MB/THP-eligible branch entirely when `RS_DISABLE_THP` is set, instead of always computing it and discarding the result.


### CPU-ID-aware cache sizing

- Per-CPU cache, NUMA, and bitmap storage uses the highest Linux possible CPU ID plus one, including gaps and CPUs that can be brought online later. The possible CPU list is parsed without heap allocation; if it cannot be read or parsed, initialization falls back to the configured CPU count.

### Important RSEQ contract fix

- Corrected the CPU-field pairing to follow the Linux RSEQ ABI: sample `cpu_id_start` outside the critical section to select the per-CPU cache, then compare that same sample against `cpu_id` inside the critical section before modifying the list and committing. Single push, batch push, and pop now validate `cpu_id`, rather than comparing against `cpu_id_start` again.
- This check validates the cache selection made before the protected section, including migration before descriptor publication; RSEQ restart handling protects execution inside the section up to the commit point. `cpu_id_start` alone is not the validation field and can contain a plausible CPU index even when RSEQ is uninitialized. The `cpu_id` field carries the uninitialized/registration-failed sentinel values and remains the field used for availability checks.

### RSEQ/slab fast path

- Rewrote the successful RSEQ pop sequence to reuse its result register for descriptor setup and the list head, validate the sampled CPU through constant offsets from the RSEQ base, remove the guarded next-node prefetch and final result copy, and keep the list-head store immediately adjacent to `post_commit_ip`.
- Stopped clearing `rseq_cs` on ordinary success, empty-list, mismatch, and abort exits. Linux only requires explicit clearing before reclaiming the descriptor or referenced code; rsmalloc's descriptors and assembly have process lifetime, and every new operation still installs its own descriptor.
- Moved `AdaptiveBatching` from thread-local state to the page-aligned per-CPU slab cache so each `(CPU, size class)` predictor follows the cache whose transfer availability it models, rather than fragmenting history across threads. Transfer and bulk-fill predictors remain separate; each packs its batch and low-demand streak into one `AtomicUsize`, uses relaxed loads and a single non-retrying relaxed CAS for advisory feedback, and interprets zero-initialized mapped storage through the configured initial batch without per-instance `Once` initialization.
- Made transfer batching inventory-aware instead of inferring availability from the number of blocks returned. A successful pop passes the selected list's pre-subtraction block count from its counter RMW to the requesting CPU's predictor, including when blocks are stolen from another CPU. The target is one quarter of that sampled inventory, bounded by the per-class batch limit; growth and shrinkage each close one quarter of the gap, smoothing adjustments without immediately jumping to the target. Feedback still uses a single non-retrying relaxed CAS, and obtaining the inventory snapshot needs no extra counter load.
- Removed transfer-miss feedback and the synthetic growth signal previously supplied by a full transfer batch. The transfer predictor now adjusts on successful inventory observations; the separate bulk-fill predictor retains its own demand-based policy.
- Adjusted the separate bulk-fill predictor's feedback after a transfer miss: `refill` discounts the number of blocks observed from a successful bulk fill by at least one and otherwise by half of the missed transfer batch (clamped to a minimum observation of one). A full bulk batch still supplies the existing bounded growth signal, but the transfer miss no longer looks like unqualified bulk demand.
- Moved partially consumed bulk-fill metadata from thread-local `ThreadBulk` storage into per-CPU/per-class atomic slots in `MainCache`, eliminating the remaining Rust TLS and thread-destructor dependency while retaining the NUMA-aware pending queue as the collision/overflow path.

### Opt-in confidence-based transfer batching

- Added the opt-in `confidence-predictor` feature as an alternative to the original inventory-based adaptive transfer policy. It remains excluded from default features and `extra-checks`; bulk-fill prediction and trim lifetime estimation are unchanged.
- Packs the normal batch candidate and two saturating 0–10 scores (normal confidence and back-off evidence) into the policy `AtomicUsize`. The independent, opt-in `experimental-predictive-demand` feature adds a 32-byte demand tracker to each predictor; bulk-fill predictors leave it unused. `MainCache` is 4096 bytes without the feature and 8192 bytes with it, retaining 4096-byte alignment. Policy feedback uses a single best-effort, non-retrying relaxed CAS.
- Starts with confidence 5 and no back-off evidence. A full normal request raises confidence by one and removes one point of back-off evidence; a nonempty short return lowers confidence by one and adds two points of evidence. Empty transfer outcomes are ignored rather than training the predictor toward minimum batches.
- Selects low-confidence mode when back-off evidence is nonzero and at least half the normal confidence. Low requests use two thirds of the bounded normal candidate, rounded down with a minimum of one for a positive candidate. Successful low requests drain evidence without lowering the stored normal candidate or increasing normal confidence, preventing repeated back-off from compounding into permanent batch shrinkage. Short returns reduce the candidate to the obtained count; full normal feedback grows at confidence 8 or above by one eighth of the candidate (at least one block), bounded by sampled inventory and the per-class limit. With `experimental-predictive-demand`, it instead eases toward lower demand by one eighth of the gap, or grows by one eighth of expected demand. Inventory is historical feedback, not a reservation or a guarantee of current availability.
- Added independent `PREDICTOR_BATCHING` limits of `CACHE_HIGH_BLOCKS[class] + 1`, allowing a transfer refill to fill an empty CPU cache to its per-class high-water mark after returning one block to the caller. The original transfer policy and bulk refills retain `ITERATIONS` limits.
- The independent, opt-in `experimental-predictive-demand` feature supplies a next-demand forecast to either transfer policy; it remains disabled by default. With the original policy, the target is the arithmetic mean of expected demand and one quarter of sampled inventory, clamped to class limits. Quarter-gap batch smoothing remains in place. The completion-based forecasting mechanism is described below.
- With `predictor-debug` and `experimental-predictive-demand`, both policies log `expected_demand`; confidence builds additionally log `is_low`, recording the selected mode before supply feedback.
- This policy may affect overall allocator performance: throughput, latency, and memory usage can improve or regress depending on the workload. Its additional prediction cost does not translate one-to-one into allocation overhead, since the policy runs on refills and changes batch sizes and refill frequency. Benchmark representative workloads before enabling it.

### Completion-based predictive demand

- The experimental predictor uses direct demand forecasting in `src/core_prim/predictor_demand.rs`. An observation estimates blocks consumed over a 50 µs horizon: `previous_delivery * 50_000 / depletion_interval_ns`. The interval runs from the previous refill's completion to the current refill's start, excluding the current refill's own work.
- Forecasts the next demand as the latest observation plus its change from the previous observation, with the trend bounded to approximately half the latest observation in either direction. The first observation has no trend. Forecasts are bounded by the class transfer limit and a 64 KiB block-stride budget, with a one-block minimum. This branch uses bounded extrapolation, not the learned three-parameter model from `experiments`.
- Checks the 50 µs recomputation gate at every refill completion, including successful transfer refills and bulk fallback. Accepted completions record actual delivered blocks even when recomputation is skipped, so the next observation uses the latest delivery. Forecast recomputation is `#[inline(never)]`; no allocation/free cache-hit bookkeeping, per-pop counters, background polling, or scans of other classes are added. Feature-disabled builds omit the tracker and sampling work.
- Requires an empty cache at sample start and checks the completion CPU and cached remainder before accepting a delivery. Generation-tagged sample ownership rejects overlapping refills, and a drop guard releases abandoned samples. These checks filter unreliable observations; concurrent frees and migration away and back can still affect the estimate.
- Depletion intervals of at least 100 ms reset the forecast history to its initial state. Preload child reset clears demand history, sample ownership, and the recomputation timestamp while preserving generation counters.

### Instruction and codegen optimization

- Changed x86-64 RSEQ pointer construction from `add` to `lea`, preserving flags as declared by the inline-assembly contract without increasing the instruction count.
- Made RSEQ pop take a `RseqCache` pointer and address its usage counter relative to the list head. The displacement is derived with `offset_of!`, removing a separate address calculation and assembly input register while retaining the locked decrement after the head-store commit point.
- Folded single-node RSEQ push's descriptor publication into a store at `offset_of!(rseq, rseq_cs)` from the RSEQ base, eliminating the separate descriptor-field address calculation. CPU validation, commit/abort handling, and atomic usage accounting remain unchanged.
- Replaced selected slab/transfer-cache class indexing with unchecked indexing under the existing valid-size-class invariant. Removing the slab pop bounds check also allowed LLVM to fold LUT indexing into the load and simplify CPU-field addressing in the inspected release build.
- Transfer-cache single/batch pushes and batch pops now reuse the head/tag returned by a failed CAS instead of issuing a separate acquire head load on each CAS retry. Push retains release publication, and failed CAS operations use acquire ordering to preserve the previous acquire reload semantics. Pop retraverses the observed list to recompute batch boundaries; ABA tags, per-list accounting, and retry backoff remain in place.

### Small branch/overhead cleanups

- Consolidated radix ownership reads around the initialized root and shared lookup helper; the direct `Radix::get` entry point is now test-only, and the shared traversal retains its chunk-index bounds check.
- Simplified the RSEQ pop empty-list exit to jump directly to the shared exit label, removing the redundant intermediate label and jump without decrementing usage for an empty pop.
- Changed slab batch admission to test current occupancy against the high-water mark rather than current occupancy plus the incoming batch. A batch can therefore be admitted when the cache is at or below the mark even if it crosses the mark; an already-overfull cache routes the batch to transfer storage.

### Bounded allocation and API regression tests

- Expanded `tests/global_test.rs` with representative size-class/page edges and alignments through 4 KiB, dirty-free/zeroed-allocation cycles, same-size/grow/shrink reallocations, incompatible alignment moves, failure preservation, and simultaneously live nonoverlapping ranges. Live-data checks also span best-effort trim calls without requiring specific reuse addresses or reclaimed-byte totals.
- Added `tests/native_api.rs` behind `native-allocation-api`, deliberately leaving the test executable's global allocator unchanged. Cases cover standalone native allocation, slab/large boundaries, usable-size queries, counted-zeroing overflow rejection, alignment helpers and invalid alignments, null/zero-size realloc semantics, explicit alignment changes, and preservation of the original block on failure. The current native error behavior is unchanged.
- Extended `tests/allocator_api.rs` coverage for requested-size reporting, simultaneously live boundary allocations, zero-sized layouts, retained and moved growth, `grow_zeroed` tails across alignment/backend changes, and original-block preservation after failed growth. Removed the older inline C ABI realloc/recallocarray test modules without changing those ABI implementations.
- Replaced the old libc-driven stress checks with deterministic tests that explicitly allocate through v2 RSMalloc while the harness uses the system allocator. Four workers exercise mixed sizes and cross-thread resize/free ownership transfers, checking initialized patterns and live-range separation. Defaults retain bounded batches rather than tens of GiB of large allocations; `RS_TEST_LOOP` now controls rounds clamped to 1–64. Removed timing output from correctness tests, and exclude these Rust integration targets under preload rather than accidentally measuring/testing libc. The separate C fork regression remains available.

### Fuzzing

- Added a `fuzz/` crate (`cargo-fuzz`/`libfuzzer-sys`, `arbitrary`-derived op sequences) with two targets: `alloc_ops` (single-threaded alloc/dealloc/realloc/alloc_zeroed sequences against tracked live allocations, checking pattern-filled content survives untouched and calloc'd memory reads back zero) and `concurrent_alloc_ops` (the same op space driven across up to 12 threads via a shared `rayon` pool, exercising the transfer cache's cross-CPU stealing and NUMA paths under concurrent load).
- Added `RS_FUZZ_TYPE` modes to the concurrent target so fuzz runs can concentrate on small allocations, the 4-64 MiB segmented-bitmap band, mixed boundary cases, or the wider full range without maintaining separate targets.
- Removed `tests/loom_transfer.rs` in favor of the above — direct fuzzing over the real transfer-cache/RSEQ paths in place of a `loom`-modeled subset of the same logic.

### User guide and architecture documentation

- Added an mdBook under `book/`, linked from the README, with integration guides for Rust global allocation, native/raw APIs, and `LD_PRELOAD`, plus configuration, diagnostics, benchmarking, security, and troubleshooting guidance.
- Added detailed architecture chapters covering bootstrap, RSEQ caches, transfer storage, deferred refill initialization, backing memory, large allocations, ownership and resizing, reclamation, and concurrency. The introduction and book navigation link to these chapters.
- Documented workload fit and failure modes, including where CPU-local caching and cross-thread reuse can help and where local fast-path cost or retained memory can outweigh those benefits. Build the guide with `mdbook build book`.

### Benchmarks

- Refreshed alpha-3 measurements using column-wise medians across ten runs and updated the overview and detailed comparison tables/charts. The current comparison covers 21 workloads across five allocators, including refreshed ten-run `z3` results; removed the older `rbstressN` entries. Separate column medians need not describe one actual run, and these tables do not establish performance of the ML experiment.
- Added `size_class_matching_*` cases to `book_speed`'s `alloc_free` group, covering both fixed repeated sizes and a genuinely randomized-size variant, for measuring `match_size_class` dispatch cost in isolation.
- Added `malloc_only` and `free_only` benchmark groups using `iter_custom` to separate untimed setup/teardown from the timed operation, instead of only measuring paired `malloc`+`free` round trips.

## v0.2.0-alpha

v0.2.0-alpha is a full allocator overhaul relative to the `main` branch's `0.1.0-alpha` line. It reworks the RSEQ/slab path, transfer-cache reuse, refill metadata ownership, NUMA placement, buddy backend, trimming and relief, preload ABI behavior, debug reporting, benchmarks, and the public Rust configuration surface.

Major themes are: fewer mapping/VMA slow paths, NUMA-aware locality, lower refill overhead, bounded cache pressure, stronger diagnostics, and making alpha debug modes explicit enough that benchmark/debug behavior is not confused with normal allocator behavior.

### Release layout and breaking alpha changes

- Bumped the crate to `0.2.0-alpha` and updated Cargo metadata/features for the new allocator architecture.
- Removed old feature paths that no longer match the allocator design, including `canary`, `legacy-glibc-support`, `cpu-refill-paths`, and `disable-thread-pending`.
- Removed the allocator canary feature and decoupled `extended-header` from canary-specific metadata/checking.
- Removed the old RSEQ thread-failure fallback path. Current `0.2.0-alpha` treats working per-thread RSEQ state as an allocator invariant instead of silently redirecting invalid CPU IDs through a fallback slot.
- Renamed major internals around the new architecture:
  - `RSEQ_CACHE` -> `SLAB_CACHE`
  - `RseqInner` -> `SlabCacheInner`
  - `SelfMail` -> `TransferCache`
  - `mail_*` APIs -> `transfer_*`
  - `BIG_BUDDY_ALLOCATOR` -> `BUDDY_BACKEND`
  - `L3_RADIX` -> `RADIX`
  - big-allocation metadata naming toward `BIG_META_MAP` / `BIG_MAP`
- Added `syscalls` and expanded `rustix` feature usage for NUMA binding, system memory-pressure sampling, thread CPU lookup, filesystem/sysfs topology parsing, and memory advice paths.

### Slab/RSEQ allocation path

- Kept `try_pop_single(...)` as a direct current-CPU transfer-cache probe after repeated RSEQ pop aborts.
- Renamed `RSEQ_MAX_BLOCKS` to `CACHE_HIGH_BLOCKS` and split cache byte targets into `SMALL_CLASS_BYTES`, `MEDIUM_CLASS_BYTES`, and `BIG_CLASS_BYTES`.
- Added `CACHE_LOW_BLOCKS` as a derived half-watermark table for future cache pressure policy.
- Added global `NCPU` initialized during `SLAB_CACHE.ensure_cache()` and reused by trim/debug paths.
- Added `get_size_4096_class()` and cached lookup support for selecting trim-eligible size classes.
- Updated larger slab/cache pressure behavior so oversized batches spill through transfer caches instead of overfilling CPU-local class caches.

### Fast-path register pressure

- Marked `SlabCache::transfer_pop_single` `#[inline(never)]` to keep it out of `malloc`'s inlined body.
- Split `rs_calloc`'s size/overflow computation into a separate `#[inline(never)] calc_and_get`, avoiding a second full inline of the `rs_alloc` fast path inside `calloc`.
- Added `#[inline(never)]` wrappers (`alloc_non_inline`, `memalign_non_inline`) around the rare large-alignment paths in `GlobalAlloc::alloc` and `GlobalAlloc::alloc_zeroed`, keeping the common aligned fast path lean.
- Extracted the shared clear-bit/recheck-and-remark sequence used after draining a transfer-cache mailbox into one `#[inline(never)] clear_hint` helper, instead of duplicating it inline at every call site.
- Split the cold NUMA steal-fallback scan and the CPU-to-node lookup out of `try_pop` into separate `#[inline(never)]` functions, and added a cheap relaxed nonempty-bit check before attempting the CAS-based pop on a CPU's own mailbox, keeping `try_pop`'s hot inlined body leaner in the common own-cache-empty case.

### Transfer cache balancing

- Added NUMA-aware transfer-cache victim stealing for batch `try_pop(...)`: local CPU transfer cache first, same-node CPU ranges next, then remote node ranges when NUMA is active.
- Added relaxed per-class transfer-cache nonempty CPU hints, stored as CPU-word bitmaps, so batch stealing can skip ranges that have no nonempty hint for the requested class.
- Updated hint maintenance to mark a class/CPU bit only on transfer-cache empty-to-nonempty transitions, and to clear/recheck the hint whenever a pop leaves a mailbox empty, whether that pop returned nothing or successfully drained the list's last block.
- Kept the hint bitmap deliberately approximate: correctness remains in the ABA-tagged transfer-list CAS path.
- Expanded the transfer-list head generation to eight bits in the unused high byte of the allocator's 56-bit user-address representation. The pointer and generation remain in one 64-bit atomic word, preserving the existing CAS width and low pointer bits.
- Each successful update advances the generation, rejecting a stale CAS across 1–255 intervening successful updates to the same CPU/class shard. The packed value can repeat after 256 updates; alpha-2 explicitly treats this as a bounded-tag limitation rather than claiming an unbounded ABA proof.
- CPU/class sharding keeps ordinary mutations local. Reaching the wrap schedule requires exceptional cross-CPU activity such as stealing or trim handling, plus reuse of the same head pointer with a changed successor while an operation is stalled. This substantially reduces practical exposure without making the schedule formally impossible.
- Added a cold `trimmed` transfer-cache list beside the normal transfer list. Normal transfer blocks are preferred; successfully madvised small blocks are returned through the trimmed list as a cold fallback. Transfer class hints deliberately prioritize the hot normal list and remain approximate.
- Added a per-class "being stolen" bitmap alongside the nonempty hint bitmap. A stealer marks its candidate CPU busy before attempting the pop; other concurrent stealers skip busy CPUs and route to a different candidate instead of converging on the same lowest-numbered nonempty CPU, and the flag is cleared right after the attempt finishes either way.
- Added a fallback second pass that ignores the "being stolen" flag once a full scan (local range, then NUMA fallback) comes up empty, so real contention degrades to the old best-effort behavior instead of returning nothing. The fallback pass re-reads the nonempty bitmap fresh instead of reusing the first pass's snapshot, so it doesn't retry CPUs that drained in the meantime or miss ones that just turned nonempty.
- Moved the bit/word math for all per-CPU bitmaps into shared `rseq_core::bitmap` helpers (`cpu_bit_set`, `cpu_bit_clear`, `cpu_is_empty`, `cpu_try_marking`) instead of duplicating it per bitmap.

### Hybrid slab page backend and pending metadata

- Added `src/backend/page_allocator.rs`, a hybrid page backend for bulk-fill/refill memory so small allocation refill spans are served from larger NUMA-preferred arenas instead of direct per-refill mappings.
- Set the default minimum page-backend arena data size to 256 MiB and made it configurable through Rust `RSMallocConfig::arena_min_size` or the preload `RS_ARENA_SIZE` byte value. Arena creation still grows beyond the minimum when required by a refill request.
- Reworked page-backend arenas from bitmap-tracked reusable page runs to a pure bump allocator: each `PageArena` tracks only `base`/`end`/`current`, and a node's arenas form a doubly-linked list so an exhausted arena can be unlinked in O(1) from either the head or the middle of the chain.
- Added `utility::MIN_REFILL_BYTES`, a compile-time constant mirroring the real refill-size formula across every size class and taking the minimum. An arena is proactively unlinked and `MADV_DONTNEED`'d once its remaining span drops below this floor, instead of waiting for it to hit exactly zero.
- Replaced bitmap-based in-place growth with the classic "still last-bumped" bump-allocator check: `try_grow_inplace` only succeeds when the allocation being grown is still the most recent thing bumped in its arena (`ptr + old_size == arena.current`), and can then grow by any amount that fits in the remaining arena. No fixed growth cap and no memory reserved up front, falling back to a normal copy whenever anything else has been allocated after it.
- Removed `PAGE_ALLOCATOR.release(...)`; the bump-only design has no bitmap to clear, so span reclaim now happens entirely through the `MIN_REFILL_BYTES`-driven arena eviction above.
- Added `debug`-gated `TOTAL_LIVED`/`TOTAL_REMOVED` arena counters and an `arena_counts()` walk surfaced in the debug report, showing live arena counts per NUMA node alongside lifetime created/removed totals.
- `bulk_fill()` still initializes headers lazily for only the requested adaptive batch and leaves remaining span space tracked by thread-local or pending `MetaData`.
- `RADIX` ownership and cached-VA accounting still apply to the allocated metadata span, not to every byte of page-backend arena slack.
- Added a locked per-node/per-class global pending metadata queue, with thread-exit draining of thread-local pending refill metadata into it so abandoned metadata can be reused by local-node threads.
- Added low-level TLS destructor registration for `ThreadBulk` cleanup on thread exit (regression test listed under Benchmarks, tests, and documentation).
- Added page-backend THP advice knobs:
  - `page-backend-no-huge-page` asks Linux not to use huge pages for page-backend arenas, useful on THP-aggressive systems where arena slack inflates RSS.
  - `page-backend-huge-page` requests huge-page advice for TLB-sensitive experiments when `page-backend-no-huge-page` is not also enabled.
  - enabling both page-backend advice features intentionally results in no explicit page-backend THP advice.

### Adaptive refill batcher

- Replaced the old EMA refill predictor with a small integer adaptive batcher for per-thread/per-class refill sizing.
- Split normal refill prediction from bulk-fill prediction so cache-pop/steal behavior does not force page/list initialization into tiny batches.
- The batcher grows quickly when a refill fully satisfies the requested batch, then shrinks only after repeated low-demand observations.
- Growth uses the larger of observed demand and roughly 1.5x the current batch, while sustained low demand halves the batch after several samples.
- Kept the implementation integer-only: no floating point and no EMA alpha knob.
- Renamed the Rust configuration API from `EMASettings`/`with_ema_settings` to `RefillPredictorSettings`/`with_refill_predictor_settings`.
- Preload builds keep `RS_PREDICTOR_INIT_BATCH` as the initial batch-size knob.

### NUMA-aware allocation and binding

- Added NUMA topology parsing from sysfs with CPU-to-node mapping, direct `cpu_ranges[node_id]` lookup, malformed-list handling, overflow checks, CPU clipping, and fallback to node `0` for missing/invalid CPU entries.
- Added `internals::binder` for NUMA placement helpers:
  - `prefer_node(...)` using `MPOL_PREFERRED`
  - `bind_node(...)` using `MPOL_BIND`
- Bulk-bound contiguous per-CPU `SLAB_CACHE` / transfer-cache ranges to their NUMA node when topology is available, instead of issuing per-CPU binding calls.
- Added preferred NUMA placement through `prefer_node(...)`, currently using the `syscalls` crate's `mbind` wrapper with `MPOL_PREFERRED | MPOL_F_STATIC_NODES`; used for page-backend arena creation alongside buddy regions and direct big mappings (each detailed in their own sections).
- Added `node_id` to small refill `MetaData` so abandoned pending metadata returns to the correct NUMA queue.
- Added bootstrap allocation for the pending queue's node/class head table using parsed NUMA range count, with non-NUMA systems using node slot `0`.

### Buddy backend and big allocations

- Added NUMA-aware buddy region tagging, local-node-first allocation, local-node growth, and remote-node fallback scanning.
- Added preferred NUMA placement for buddy regions and direct big mapping fallback.
- Changed buddy region `nonempty_mask` from a plain `u8` to `AtomicU8`.
- Replaced the single per-region buddy free-list lock with `order_locks: [SpinLock; NUM_ORDERS]`.
- Made configured buddy regions larger than the 64 MiB maximum allocation order usable by partitioning each mapping into independent 64 MiB top-order blocks. Region sizing now uses checked power-of-two normalization without widening the fixed order tables or allowing coalescing above the cached-allocation limit.
- Replaced the hashmap-based big-allocation metadata map with `internals::rbtree`, a hand-rolled red-black tree (`RBTree`), keeping metadata lookups lock-protected behind one global `SpinLock`.
- Fixed buddy free-block lifetime stamping: newly created region blocks and bootstrap/global-allocator init now seed `CURRENT_STAMP` from `get_clock()` instead of leaving fresh blocks stamped `0`, so trim-eligibility timing is correct from process start.
- Stored the stable owning buddy-region token in large-allocation metadata. Buddy free and in-place realloc growth now address their region directly instead of linearly scanning the append-only region list; direct mappings retain a zero owner token.
- Added per-region, per-order free-block bitmaps and backward free-list links. Buddy coalescing and in-place growth now test exact buddy membership through the bitmap and unlink known free buddies in constant time instead of linearly searching an order list; existing lifetime and trim-state traversal remains intact.
- Updated buddy allocation, free/coalescing, in-place growth, trim, and fork-child lock reset paths to use per-order locks.
- Added buddy free-block lifetime/trim state tracking and background old-block trimming for buddy cached blocks, with successful trim accounting based on `madvise` success.
- Routed realloc copy/fallback paths through shared inner `rs_alloc`/`rs_free` operations so big-block transitions reuse normal ownership, buddy, metadata-map, and optional semi-hardening checks.
- Updated direct/aligned big allocation ownership tracking so `RADIX` uses the correct direct-big or full-range shape.

### Trim, relief, calloc, and memory advice

- Added small-allocation trimming for size classes equal to or greater than 4096 bytes.
- Updated `malloc_trim(...)` and Rust-facing trim support to combine buddy-cache trimming with eligible small-allocation cache trimming.
- Added `should_trim` and lifetime tracking to allocation headers so trimmed blocks are not repeatedly advised without reuse.
- Added a background trim worker with `RS_DISABLE_TRIM_THREAD` runtime control.
- Added `RS_TRIMMER_THRESHOLD`, defaulting to 10 MiB of cached virtual address space, so the background trim worker is not started during fragile early preload/bootstrap paths.
- Added `lazy-page-trim` to use lazy page-free advice for eligible small-allocation and buddy trim paths.
- Added a global non-blocking trim lock so manual trim, background trim, small trim, and buddy trim do not overlap.
- Updated calloc zeroing to distinguish full zero-state from trimmed/cold state. `TRIMMED_FLAG` means the block went through trim/cold handling, not that the entire user payload is guaranteed zero, so calloc still zeroes as needed.
- Updated Rust global-allocator configuration with `TrimThreadSettings`, `TrimThread`, `Bytes`, `ReliefSettings`, `ReliefState`, and `Percentage` for background trim worker and opt-in system-memory-pressure relief control.
- Replaced the small-allocation trim-eligibility average, previously a single global `AtomicU32` overwritten with a fresh raw batch average on every `(cpu, class)` pair scanned during a trim pass, with a per-size-class `EmaSmoothing` (`TRIM_SMOOTHING`, `EMA_ALPHA = 0.25`). Each class now blends new observations into its own smoothed estimate instead of the last-scanned class clobbering the shared threshold used by every other class and CPU.
- Added the same EMA-blend treatment to the buddy backend's `BUDDY_AVERAGE_BLOCK_TIMES`, so buddy trim eligibility also blends with its prior estimate rather than overwriting it each pass.
- Nudge a class's `TRIM_SMOOTHING` toward its ceiling when a trim pass finds nothing to scan for that class, so a quiet class doesn't get stuck at a stale low average and make the next block that appears there look instantly trim-eligible. Gated behind the new `trim-aggressively` Cargo feature, which skips the nudge and keeps trim eligibility tighter for workloads that want more aggressive reclamation.
- Added a real cross-class global average: `AVERAGE_BLOCK_TIMES` (read by the background trimmer's scheduling gate, `RSMallocStats`, and `debug_exit_printer`) is now computed once per `trim_small()` call as the mean of every trim-eligible class's current `TRIM_SMOOTHING` value, instead of holding whatever the last-processed class happened to leave behind.
- Added a 3-second floor to the background trimmer's scheduling gate so it never re-checks trim eligibility more often than every 3 seconds, regardless of how low the computed average trends.
- Switched `CURRENT_STAMP` and all lifetime/average-lifetime bookkeeping (`trim.rs`, buddy trim, `TRIM_SMOOTHING` seed and clamps) from raw milliseconds to 100ms ticks, quadrupling `AtomicU32`'s wraparound headroom. Every `CURRENT_STAMP` writer (`get_clock()`, preload bootstrap, Rust `RSMalloc::init()`) and every millisecond-scale clamp/threshold was rescaled to match (`/100` for constants that were already in milliseconds), and display/reporting paths (`debug_exit_printer`, `RSMallocStats::avg_small_life_ms`/`avg_buddy_life_ms`) multiply back by 100 so externally visible values remain true milliseconds.

### Semi-hardening and safety diagnostics

- Added `check-owned-on-alloc`, an opt-in semi-hardening diagnostic feature that verifies non-null popped small/big allocation pointers are still owned by `RADIX` before stamping them allocated.
- The ownership check is intended to catch some freelist/transfer-cache metadata-injection style corruption earlier; it is not a full pointer-integrity or class/header validation proof.
- Strengthened aligned-pointer recovery by checking that recovered original pointers are owned by `RADIX` before trusting aligned metadata.
- Added an invalid-user-address abort, centralized into `RadixTree::is_owned` itself so every ownership check (`free`, `realloc`, `usable_size`) gets the same out-of-range abort for free instead of duplicating the range check at each call site; the standalone `is_valid_user_addr` method was removed.
- Batched `RADIX` ownership range updates by 64-bit bitmap word and L3 leaf. Contiguous registration and removal now resolve the radix hierarchy once per 16 MiB leaf and update up to 64 adjacent 4 KiB ownership chunks with one Release atomic RMW, while masked boundary words preserve unrelated ownership bits.
- Kept weakened magic-value modes behind explicit unsafe acknowledgement in the Rust configuration surface.
- Fixed magic-value randomization to draw `MAGIC`, `FREED_MAGIC`, and `BIG_MAGIC` from independent `getrandom()` calls with uniqueness retries, instead of deriving `FREED_MAGIC`/`BIG_MAGIC` from `MAGIC` via `wrapping_sub(1)`, so leaking one magic value no longer trivially reveals the other two. Applies to both the standard and `extended-header` magic widths.
- Moved disabling magic-value double-free/corruption checks from a runtime `RSMallocConfig` toggle (`MagicSafety::Disabled`) to the compile-time-only `disable-magic-security-checks` Cargo feature. There is no longer a code path that can weaken magic validation at runtime, making the check harder to defeat from a process that only controls allocator inputs/config, not the build.

### Concurrency and ordering fixes

- Fixed `SpinLock::get_lock()` to use `Acquire` instead of `Relaxed`, closing a data race where `BuddyAllocator::regions_head()` could observe a partially-published region list after only polling the lock state.
- Fixed `Once::call_once()`'s fast path to use `Acquire` instead of `Relaxed`, ensuring initialization side effects are properly visible once the fast path is taken.

### Preload, C ABI, fork, and runtime configuration

- Added preload errno helpers and improved C ABI errno behavior for calloc overflow/failure and alignment API failures.
- Updated C alignment APIs toward standard behavior, including `posix_memalign` validation, `aligned_alloc` size-multiple checks, checked `pvalloc` page rounding, and `memalign` errno reporting.
- Added fork-child reset handling for trim locks, buddy backend locks, `BIG_META_MAP` locks, fallback symbol initialization, and background trim state.
- Added `SerialLock::try_lock()` and fork-reset helpers for allocator-internal locks.
- Updated preload runtime configuration documentation for `RS_DISABLE_TRIM_THREAD`, `RS_TRIMMER_THRESHOLD`, default-disabled `RS_ENABLE_RELIEF` where `0` enables relief in the current alpha preload path, buddy relief pressure thresholds, adaptive refill predictor initialization, and buddy-cache sizing behavior.

### Debug modes, reporting, and telemetry

Debug mode behavior is a major part of `0.2.0-alpha` because several allocator subsystems now have separate low-overhead, exact, and high-overhead diagnostic modes:

- Added `debug` as the base instrumentation mode for refill/RSEQ counters such as abort and predictor-miss tracking.
- Added `debug-print`, which enables `debug` and prints an exit-time internal report through a plain `.fini_array` path using `eprintln!`.
- Added `debug-printer-thread`, which enables `debug-print` and starts a simple once-only background thread for repeated live allocator reports.
- Added `debug-exact`, which enables `debug-print` and records higher-overhead lock telemetry: lock calls, retries, try-lock calls/misses, and spin waits.
- Added `debug-predictor-exact`, which enables `debug-print` and uses more intrusive refill-prediction accounting that can probe transfer caches to distinguish over/under prediction more accurately.
- Added `predictor-debug`, which logs per-class predictor batch decisions directly from the predictor path with `eprintln!`.
- Added `transfer-debug`, which enables `debug-exact` and tracks transfer-cache steals, dry steals, and CAS retries.
- Added `transfer-debug-exact`, which enables `transfer-debug` and additionally counts transfer push/pop calls.
- Added convenience feature groups `debug-full` and `debug-full-critic` for broad allocator instrumentation; `debug-full-critic` also enables exact predictor diagnostics.
- Added debug mmap telemetry: total allocator `mmap` calls and requested bytes.
- Added transfer class hint dumps, printing per-class CPU hint strings where `1 = hinted nonempty` and `0 = no nonempty hint`.
- Added trim/relief report fields for trim calls, trimmed VA, small trimmed block counts under `debug-exact`, and average small `madvise` cycles under `debug-exact`.
- Added human-readable byte formatting for report fields, including raw byte counts alongside KiB/MiB/GiB-style units.
- Added report sections for process state, NUMA topology, RSEQ refill counters, lock counters, transfer-cache counters, cached virtual address usage, trim/relief state, buddy backend state, radix ownership metadata, mmap counters, and transfer class hints.
- Added per-CPU RSEQ cache usage reporting in bytes, including total/min/max/non-empty CPU summaries.
- Added per-size-class refill telemetry through `REFILLS_BY_CLASS` and report output for every size class, including payload size, refill count, total cached bytes, active CPU count, and per-active-CPU min/max/average cached bytes.
- Added detailed buddy backend report fields for per-order free-block state breakdowns: never allocated, reused, and trimmed blocks.
- Expanded buddy report output with used/free bytes, used/free percentages, free block totals, state-specific byte totals, and a per-order free-list breakdown.
- Expanded radix reporting with chunk size, owned bytes, metadata bytes, and metadata-per-owned-chunk estimates.

### Benchmarks, tests, and documentation

- Replaced the old `speed` benchmark with `book_speed`, later extended with a multi-threaded `alloc_free_mt` benchmark group to measure bookkeeping speed under concurrent per-CPU cache contention across several thread counts and sizes.
- Added the large `rstress` benchmark covering thread churn, allocator edge cases, SIMD-style allocation patterns, teardown behavior, and trim pressure.
- Added `rstress_app.rs`, a larger multi-threaded stress/application-shaped benchmark harness with producer/processor/aggregator thread roles, later refined alongside a page-backend arena overhaul.
- Added checked-in benchmark notes/results for the updated benchmark suite.
- Added NUMA parser tests for range parsing, whitespace, malformed lists, overflow rejection, CPU clipping, sparse `cpu_ranges[node_id]` behavior, and missing/invalid CPU fallback.
- Added a thread-exit pending metadata drain regression test for refill `ThreadBulk` cleanup.
- Added radix range batching tests covering bitmap-word boundaries, L3-leaf boundaries, masked clearing, and unaligned byte ranges.
- Updated README, TODO, and architecture documentation for current trim capabilities, NUMA-aware subsystems, hybrid slab page-backend behavior, transfer-cache behavior, pending metadata queue behavior, internal component naming, feature flags, and detailed allocation/free lifecycle diagrams.

## v0.1.1-alpha

- Hardened aligned pointer recovery: corrupted or forged aligned-allocation metadata that resolves to a non-rsmalloc-owned pointer now triggers a fatal corruption abort instead of being trusted.

## v0.1.0-alpha

### Release layout

- Bumped the release line to `0.1.0-alpha`.
- Added package metadata for description, repository, README, and license-file fields.
- Added Cargo feature gating for preload-specific code through the new `preload` feature.
- Added explicit feature flags for legacy raw-RSEQ fallback support and opt-in predictor/RSEQ debug logging.
- Added `rlib` output alongside `cdylib`, allowing Rust global-allocator usage and preload builds from the same crate.
- Added an explicit x86-64-only compile guard for the current assembly-backed implementation.
- Replaced the generated release `build.rs` configuration flow with static Cargo configuration.

### Rust global allocator API

- Added `global_alloc` support with `RSMalloc`, `RSMallocConfig`, and `GlobalAlloc` integration for non-preload usage.
- Added `RSMalloc::new_default()` and `RSMalloc::new_with_config(...)` for default and explicit const configuration.
- Added `RSMALLOC_VERSION` as an allocation-free crate version string exposed from Cargo package metadata.
- Added `RSMallocCapabilities` and `RSMalloc::get_capabilities()` for querying configured THP state, current NUMA support status, and allocator version.
- Added direct Rust-facing helper methods on `RSMalloc` for malloc-style allocation, calloc, aligned allocation, realloc, buddy trimming, free, and usable-size queries.
- Added `Size::RS` and `Size::NotRS` usable-size result variants for the Rust-facing API.
- Added `RSMallocTrim` and `RSTrimStatus` for the Rust-facing buddy trim API.
- Added public non-preload configuration exports for `RSMallocConfig`, `THPSettings`, `THP`, `BuddyTHP`, `RefillPredictorSettings`, `MagicSafety`, `MagicSafetyDisable`, `DisableMagic`, `ForeignPointerSettings`, `ForeignPointerPolicy`, `PerCacheLimit`, `ExperimentalFeatures`, `RSMallocTrim`, `RSTrimStatus`, `Size`, `RSMallocCapabilities`, and `RSMalloc`.

### Runtime configuration

- Added grouped runtime configuration for the Rust global allocator:
  - `THPSettings`, `THP`, and `BuddyTHP` control general THP behavior and buddy-region huge-page requests without raw boolean arguments.
  - `RefillPredictorSettings` controls the initial refill predictor batch.
  - `MagicSafety` controls randomized magic values, fixed magic values, or disabled magic validation.
  - `ForeignPointerSettings` controls whether foreign pointers in non-preload/global-allocator mode are ignored or abort.
  - `max_refill_retries` controls refill and mapping retry counts.
  - `PerCacheLimit` and `max_per_buddy_cache` control initial buddy cache sizing.
  - `ExperimentalFeatures::with_buddy_trim()` enables the experimental Rust-mode buddy trim surface.
- Added `ForeignPointerSettings::new(...)` and `RSMallocConfig::with_foreign_pointer_policy(...)` convenience constructors.
- Added configurable refill retry behavior through `RS_MAX_REFILL_RETRIES`, defaulting to `3`.
- Added `RS_ENABLE_TRIM` to enable preload `malloc_trim(...)` buddy trimming; it is disabled by default.
- Moved allocator bootstrap configuration into reusable runtime state for buddy cache sizing, huge-page attempts, THP disabling, EMA alpha, predictor initial batch size, foreign-pointer handling, magic behavior, and refill retries.
- Clamped custom EMA alpha values to a sane range during global-allocator initialization.

### Safety and hardening

- Added unsafe acknowledgement tokens for weakened magic behavior:
  - `MagicSafetyDisable::acknowledge_safety_risk()` keeps fixed built-in magic values.
  - `DisableMagic::acknowledge_safety_risk()` disables magic checks and randomization for security research, allocator experiments, and tightly controlled debugging.
- Added randomized aligned-allocation tags during normal allocator bootstrap, reducing reliance on a fixed `ALIGN_TAG` value for detecting over-aligned allocation metadata.
- Added optional `extended-header` Cargo feature for wider allocator metadata during experiments and stress testing.
- Changed global-allocator foreign-pointer handling to default to aborting on foreign pointers in non-preload mode, with `ForeignPointerSettings::IGNORE` available for explicit ignore behavior.
- Added non-preload foreign-pointer abort handling in `free`, `realloc`, and usable-size queries.
- Fixed big-allocation usable-size lookup to query metadata by the original payload pointer.
- Updated `RADIX`, the ownership map, to a lazy multi-level atomic tree covering the low canonical 56-bit user address range, with checked range bounds instead of modulo-wrapped indices.
- Added checked size arithmetic in the big-allocation path so oversized allocation requests fail cleanly instead of wrapping.
- Replaced the `SLAB_CACHE` initialization panic with allocator error reporting on mmap failure.

### Preload and C ABI

- Updated preload-only fallback, libc, fork, and errno handling to compile only when the `preload` feature is enabled.
- Updated calloc and malloc failure paths so errno writes are only used in preload builds.
- Updated fork-child handling to re-register internal RSEQ state when libc RSEQ symbols are unavailable and `legacy-glibc-support` is enabled.
- Preserved the existing preload `free_sized` and `free_aligned_sized` symbols as compatibility shims over normal `free`, avoiding loader-constructor and GLib sized-free mismatches during preload startup.
- Updated preload C ABI coverage around alignment and realloc-family entry points, including `posix_memalign`, `memalign`, `aligned_alloc`, `valloc`, `pvalloc`, `reallocarray`, and `recallocarray`.

### Free and Realloc behavior

- Rust `GlobalAlloc::dealloc` delegates through the shared `rs_free` path; preload sized-free symbols remain compatibility shims over normal `free`.
- Updated Rust `GlobalAlloc::realloc` to delegate through the shared `rs_realloc` path, including over-aligned allocation handling.
- Fixed the small-allocation `realloc` `mremap` path to use the slab mapping base and metadata-inclusive mapping sizes, and limited that fast path to in-place remaps before falling back to allocate/copy/free.
- Updated realloc unit tests to run only in preload builds, matching their direct internal allocation path.

### Big allocations

- Updated aligned big allocation ownership tracking so direct aligned big mappings mark and clear full radix ranges instead of only one radix page.
- Updated big allocation metadata to track whether an allocation came from an aligned request, so free can clear the correct ownership shape.
- Optimized direct big-allocation realloc bookkeeping by avoiding map remove/insert and radix updates when `mremap` keeps the mapping in place.
- Restricted direct big-allocation `mremap` growth to in-place remaps.
- Fixed buddy-backed big realloc growth to use the buddy block base instead of the payload pointer, and to preserve the enlarged buddy order when fallback allocation is needed after partial in-place growth.
- Added retry loops for buddy backend metadata and region mapping attempts.
- Added requested-size buddy trimming through `malloc_trim(...)` gated by `RS_ENABLE_TRIM` in preload mode and opt-in `RSMalloc::rs_trim_buddy(...)` in Rust mode; the Rust API uses `RSMallocTrim::Request(bytes)` or `RSMallocTrim::All` and returns `RSTrimStatus`, while C ABI `malloc_trim(0)` requests trimming all currently free buddy blocks when preload trimming is enabled.

### EMA refill prediction

- Added EMA-based small-allocation refill prediction to smooth recent allocation activity and estimate current per-size-class demand, allowing refill batch sizes to adapt to workload pressure without overreacting to one-off bursts.
- Added an observed-demand uplift fix: when a refill path returns exactly the requested batch and the class has headroom, observed demand is bumped by +25% (clamped to class max) before feeding the EMA so predictors can recover faster after saturation bursts.
- Kept bulk-fill prediction separate from cache-pop/steal demand so page/list initialization can still happen in practical batches.

### RSEQ and performance

- Optimized refill behavior by making retry counts configurable and reusing the same retry setting across small refills and buddy mapping attempts.
- Optimized RSEQ fast paths by simplifying retry loops, reducing extra spinning, and trimming unused pop/cache trait indirection.
- Added next-node prefetching in the RSEQ pop inline-assembly fast path.
- Updated `SLAB_CACHE` layout to 4096-byte alignment to keep per-CPU cache structures page-separated and reduce false sharing risk.
- Changed the hot-path `SLAB_CACHE` usage counter into an approximate pressure signal to avoid stale-high transfer-routing cliffs while allowing recoverable stale-low drift.
- Fixed low-level x86-64 RSEQ registration syscall clobber handling and documented the weak libc RSEQ symbol pointer pattern used for fallback detection.
- Added failure handling for per-thread internal RSEQ registration before returning thread-local RSEQ state.
- Added default `rseq-thread-failure-fallback` handling for invalid/unregistered RSEQ CPU IDs, using the extra overflow cache slot instead of indexing per-CPU state directly.
- Removed the experimental per-CPU pending-refill metadata path in favor of the thread-local pending refill path.
- Added `debug-predictor-exact` instrumentation mode for exact refill prediction miss accounting when high-overhead diagnostics are needed.
- Simplified `SLAB_CACHE`/RSEQ core retry paths and removed unused cache trait/API surface.

### Testing and validation

- Added Rust global-allocator integration tests covering standard collections, usable-size queries, zeroed allocation, over-aligned realloc behavior, big allocation usable size, and direct `RSMalloc` helper methods.
- Added C ABI stress/correctness tests for multithreaded malloc/free/realloc behavior, random realloc sizes, and slab growth/shrink prefix preservation.
- Added checked-in benchmark snapshot notes under `benchmarks/` as development signals rather than stable performance claims.

### Documentation and cleanup

- Added crate-level Rust documentation with quick-start examples for default and explicitly configured global allocator usage.
- Added `CONTRIBUTING.md` with safety-sensitive contribution guidance and recommended checks.
- Reworked the README around the current alpha architecture, supported modes, configuration, limitations, and benchmark caveats.
- Added `architecture.md` as a fuller alpha architecture walkthrough covering `SLAB_CACHE` flow, `TransferCache`, refill metadata, EMA prediction, big allocations, buddy trimming, and current tradeoffs; linked it from the README.
- Cleaned up pointer wrapper helpers and internal unused APIs.
- Removed unused radix collision helpers and related tests from the main radix implementation.
- Removed unused build flags from generated Rust configuration.

## v0.0.2-pre-alpha

- Reworked the big allocation path into the `big_allocations` module.
- Added a buddy backend for 4 MiB to 64 MiB big allocations, with pool growth, block splitting/coalescing, and in-place growth support for eligible reallocations.
- Added configurable big-allocation bootstrap settings:
  - `RS_BUDDY_PER_CACHE_SIZE`
  - `RS_BUDDY_ATTEMPT_HUGEPAGE`
  - `RS_DISABLE_THP`
  - `RS_DISABLE_RANDOMIZING`
- Added `RS_PREDICTOR_INIT_BATCH` to configure the initial predictor batch size for small allocation refills.
- Added early refill predictor runtime tuning. Current alpha releases use `RS_PREDICTOR_INIT_BATCH` instead of an EMA alpha knob.
- Updated big allocation metadata to track allocation order so pooled blocks can be returned to the buddy backend correctly.
- Changed big allocation ownership tracking to use single `RADIX` entries for direct mappings and full ranges for buddy regions.
- Added raw RSEQ registration support with an internal thread-local `rseq` fallback when libc TLS RSEQ symbols are unavailable.
- Added CPU migration checks to the RSEQ assembly fast path and reduced retry loops before falling back to transfer-cache paths.
- Added dynamic CPU count detection for `SLAB_CACHE` initialization through `get_nprocs_conf`.
- Added ABA-tagged transfer-cache pointers and a single-item transfer-cache pop path.
- Added adaptive per-thread refill prediction for small allocation batches.
- Changed small allocation refill flow so `bulk_fill` returns initialized batches directly instead of pushing them to the transfer cache first.
- Updated `free` to detect big allocations before fallback ownership checks, and preserve double-free/corruption abort behavior.
- Updated `realloc` handling for in-place small shrink/no-op cases, null-pointer allocation behavior, big allocation in-place growth, and out-of-memory propagation.
- Added `malloc_trim` ABI stub, just a no-op stub that returns success.
- Added fork handlers to reset fallback symbol initialization in forked children.
- Set `errno` to `ENOMEM` on small allocation failure.

### Small Note From dev: I've been testing this update through my personal computer via preloading through `/etc/ld.so.preload` for days by now so should be stable enough for use but not yet ready for production also COME ON NAME ALSO TELLS PRE-ALPHA.

## v0.0.1-pre-alpha

- Initial public development baseline.
