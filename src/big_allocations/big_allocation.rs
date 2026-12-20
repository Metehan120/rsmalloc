use std::{
    os::raw::c_void,
    ptr::{null_mut, write},
    sync::atomic::AtomicPtr,
};

use rustix::mm::{Advice, MapFlags, ProtFlags, madvise, mmap_anonymous, munmap};

use crate::{
    BIG_MAGIC, BigAllocMeta, DISABLE_THP, Flags, Header, RSMallocError, SEGMENTED_BITMAP_INIT,
    big_allocations::segmented_bitmap::SEGMENTED_BITMAP_BACKEND,
    core_prim::wrappers::MaybeNull,
    internals::{big_meta_map::BIG_MAP, binder::NumaBind, radix_tree::RADIX},
    record_mmap_call,
    rseq_core::{rseq_offsets::get_rseq, slab_cache::SLAB_CACHE},
    utility::Alignment,
};

const TWO_MB: usize = 1024 * 1024 * 2;

pub fn estimate_and_align_2mb(size: usize) -> Option<usize> {
    if unsafe { !DISABLE_THP } {
        let remainder = size % TWO_MB;
        let alignment = size.checked_align_to(TWO_MB);

        if remainder > 0
            && (TWO_MB - remainder) <= 1024 * 64
            && let Some(alignment) = alignment
        {
            return Some(alignment);
        }
    }

    size.checked_align_to(4096)
}

#[inline(always)]
pub unsafe fn direct_mapping_size(size: usize) -> Option<usize> {
    estimate_and_align_2mb(size)
}

#[inline(never)]
pub unsafe fn big_malloc(size: usize, aligned: bool) -> MaybeNull<Header> {
    let Some(requested_total) = size.checked_add(Header::SIZE) else {
        return MaybeNull::NULL;
    };

    let Some(aligned_total) = estimate_and_align_2mb(requested_total) else {
        return MaybeNull::NULL;
    };

    let mut registered = false;
    let mut mapped_total = aligned_total;
    let mut actual_ptr: *mut u8 = null_mut();
    let mut segmented_bitmap_region = 0usize;
    let mut flags = Flags::Allocated;
    let cpu_id = get_rseq().cpu_id_start as usize;
    let inner = SLAB_CACHE.get_inner();
    let node_id = SLAB_CACHE.node_for_cpu(cpu_id, inner);

    if size <= 1024 * 1024 * 64 && SEGMENTED_BITMAP_INIT {
        let segmented_bitmap = SEGMENTED_BITMAP_BACKEND.alloc(aligned_total, node_id, cpu_id);

        if let Some((addr, order, state, region)) = segmented_bitmap {
            actual_ptr = addr as *mut u8;
            segmented_bitmap_region = region;
            registered = true;
            mapped_total = 1 << order;

            // calloc zeroes only Allocated/Reclaimed payloads. Never-used slots
            // are fresh zero pages. Trim advises whole slots, so MADV_DONTNEED
            // leaves them zero too; MADV_FREE (lazy-page-trim) may not.
            flags = match state {
                Flags::Reclaimed if !cfg!(feature = "lazy-page-trim") => Flags::NotAllocated,
                state => state,
            };
        }
    }

    if actual_ptr.is_null() {
        record_mmap_call(mapped_total);

        if let Ok(pointer) = mmap_anonymous(
            null_mut(),
            mapped_total,
            ProtFlags::READ | ProtFlags::WRITE,
            MapFlags::PRIVATE,
        ) {
            if inner.is_numa {
                NumaBind.prefer_node(pointer, mapped_total, node_id);
            }

            flags = Flags::NotAllocated;
            actual_ptr = pointer as *mut u8;
        } else {
            return MaybeNull::NULL;
        }
    }

    if !registered && mapped_total.is_multiple_of(TWO_MB) && !DISABLE_THP {
        let _ = madvise(
            actual_ptr as *mut c_void,
            mapped_total,
            Advice::LinuxHugepage,
        );
    }

    write(
        actual_ptr as *mut Header,
        Header {
            next: AtomicPtr::new(null_mut()),
            class: 100,
            magic: BIG_MAGIC,
            life_time: 0,
            flags,
        },
    );

    let payload_ptr = actual_ptr.add(Header::SIZE);

    if registered {
    } else if !registered && !aligned {
        RADIX.set_single_big(actual_ptr as usize, true)
    } else {
        RADIX.set(actual_ptr as usize, mapped_total, true)
    };

    BIG_MAP.insert(
        payload_ptr as usize,
        BigAllocMeta {
            size,
            order: mapped_total.next_power_of_two().trailing_zeros() as usize,
            segmented_bitmap_region,
            aligned,
        },
    );

    MaybeNull::new(actual_ptr as *mut Header).walk_header()
}

#[inline(never)]
pub unsafe fn big_free(ptr: usize) {
    let header = BIG_MAP.remove(ptr).unwrap_or_else(|| {
        RSMallocError::Corruption {
            ptr: ptr as *mut u8,
            reason: "missing header for big allocation, possible double free",
        }
        .log_and_abort()
    });
    let mapping_base = (ptr - Header::SIZE) as *mut u8;
    let payload_size = direct_mapping_size(header.size + Header::SIZE).unwrap_or_else(|| {
        RSMallocError::Corruption {
            ptr: ptr as *mut u8,
            reason: "impossible overflow recomputing size for already-live big allocation",
        }
        .log_and_abort()
    });

    if header.segmented_bitmap_region != 0 {
        SEGMENTED_BITMAP_BACKEND.free(
            header.segmented_bitmap_region,
            mapping_base as usize,
            header.order,
        );
        return;
    }

    if header.aligned {
        RADIX.set(mapping_base as usize, payload_size, false);
    } else {
        RADIX.set_single_big(mapping_base as usize, false);
    }

    let _ = munmap(mapping_base as *mut c_void, payload_size);
}
