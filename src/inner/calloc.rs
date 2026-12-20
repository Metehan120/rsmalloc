use std::{alloc::Layout, os::raw::c_void};

#[cfg(feature = "preload")]
use crate::inner::preload::libc_int::set_nomem;
use crate::{
    Flags, Header, RSMallocError,
    core_prim::wrappers::MaybeNull,
    inner::alloc::rs_alloc_no_flag,
    internals::big_meta_map::BIG_META_MAP,
    utility::{SIZE_CLASSES, match_size_class, unlikely},
};

pub unsafe fn zero(pointer: *mut u8, len: usize) {
    if cfg!(feature = "explicit-zero") {
        unsafe extern "C" {
            fn explicit_bzero(s: *mut c_void, len: usize);
        }

        explicit_bzero(pointer as *mut c_void, len);
    } else {
        std::ptr::write_bytes(pointer, 0, len);
    }
}

macro_rules! calloc_zero {
    ($header:expr, $ptr:expr, $actual_size:expr, $effective_size:expr) => {
        let flags = unsafe { (*$header.as_ptr()).flags };

        if flags == Flags::Allocated || flags == Flags::Reclaimed {
            zero(
                $ptr.cast_as_ptr() as *mut u8,
                $actual_size.min($effective_size),
            )
        }
    };
}

// A trimmed small block had only the whole pages inside its payload advised
// away (see `SlabCache::release_memory`). With MADV_DONTNEED those read back
// as zero, and nothing writes a free block's payload, so only the partial
// edge pages still hold old bytes. Zeroing just the edges avoids faulting the
// released interior pages straight back in.
#[inline(never)]
unsafe fn zero_reclaimed_edges(payload: *mut u8, class_size: usize, len: usize) {
    const PAGE: usize = 4096;
    let start = payload as usize;
    let page_start = (start + PAGE - 1) & !(PAGE - 1);
    let page_end = (start + class_size) & !(PAGE - 1);
    let end = start + len.min(class_size);

    if page_start >= page_end {
        zero(payload, end - start);
        return;
    }

    zero(payload, page_start.min(end) - start);
    if end > page_end {
        zero(page_end as *mut u8, end - page_end);
    }
}

#[inline(never)]
unsafe fn calc_and_get(size: Layout, nmem: usize) -> Option<(MaybeNull<Header>, usize)> {
    let size = size.size();
    let total_size = match nmem.checked_mul(size) {
        Some(s) => s,
        None => {
            #[cfg(feature = "preload")]
            set_nomem();

            return None;
        }
    };

    let effective_size = total_size.max(1);

    let ptr = rs_alloc_no_flag(effective_size, false);
    if unlikely(ptr.is_null()) {
        return None;
    }
    Some((ptr, effective_size))
}

#[inline(always)]
pub unsafe fn rs_calloc_inner(size: usize, zero_size: usize) -> MaybeNull<Header> {
    let layout = match Layout::array::<u8>(size) {
        Ok(layout) => layout,
        Err(_) => {
            #[cfg(feature = "preload")]
            set_nomem();
            return MaybeNull::NULL;
        }
    };

    let (ptr, effective_size) = match calc_and_get(layout, zero_size) {
        Some(ptr) => ptr,
        None => return MaybeNull::NULL,
    };

    let mut header = ptr.get_actual_header().apply_safe();

    match match_size_class(effective_size) {
        Some(class) => {
            let actual_size = SIZE_CLASSES[class];

            if !cfg!(feature = "lazy-page-trim") && header.flags == Flags::Reclaimed {
                zero_reclaimed_edges(ptr.cast_as_ptr(), actual_size, effective_size);
            } else {
                calloc_zero!(header, ptr, actual_size, effective_size);
            }
            header.flags = Flags::Allocated;

            ptr
        }
        None => {
            let payload_size = BIG_META_MAP
                .get(ptr.cast_usize())
                .map(|meta| meta.size)
                .unwrap_or_else(|| {
                    RSMallocError::Corruption {
                        ptr: header.cast_as_ptr(),
                        reason: "missing big allocation metadata during calloc, possible double free",
                    }
                    .log_and_abort()
                });

            calloc_zero!(header, ptr, payload_size, effective_size);

            ptr
        }
    }
}

pub fn rs_calloc(size: usize, zero_size: usize) -> MaybeNull<Header> {
    unsafe { rs_calloc_inner(size, zero_size) }
}
