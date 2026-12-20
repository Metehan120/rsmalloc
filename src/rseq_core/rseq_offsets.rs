use std::arch::asm;

#[cfg(feature = "abort-on-rseq-failure")]
use crate::RSMallocError;
#[cfg(feature = "abort-on-rseq-failure")]
use crate::utility::unlikely;

#[repr(C, align(32))]
#[derive(Debug, Clone, Copy)]
pub struct rseq {
    pub cpu_id_start: u32,
    pub cpu_id: u32,
    pub rseq_cs: u64,
    pub flags: u32,
    pub node_id: u32,
    pub mm_cid: u32,
}

unsafe extern "C" {
    pub static __rseq_offset: isize;
    pub static __rseq_size: u32;
}

#[cfg(feature = "abort-on-rseq-failure")]
const RSEQ_CPU_ID_REGISTRATION_FAILED: u32 = -2i32 as u32;

#[inline(always)]
pub fn get_rseq() -> &'static rseq {
    let rseq_ptr: *mut rseq;

    unsafe {
        asm!(
            "mov {tp}, fs:[0]",
            "lea {tp}, [{tp} + {offset}]",
            tp = out(reg) rseq_ptr,
            offset = in(reg) __rseq_offset,
            options(pure, nomem, nostack, preserves_flags)
        )
    };

    #[cfg(target_arch = "aarch64")]
    {
        unsafe {
            let tp: usize;
            asm!(
                "mrs {tp}, tpidr_el0",
                "add {rseq_ptr}, {tp}, {offset}",
                tp = out(reg) tp,
                offset = in(reg) __rseq_offset,
                rseq_ptr = out(reg) rseq_ptr,
                options(pure, nomem, nostack, preserves_flags)
            );
        }
    }

    let pointer = unsafe { &*rseq_ptr };
    // Linux uses -1 (RSEQ_CPU_ID_UNINITIALIZED) and -2
    // (RSEQ_CPU_ID_REGISTRATION_FAILED) as invalid CPU IDs.
    #[cfg(feature = "abort-on-rseq-failure")]
    if unlikely(pointer.cpu_id >= RSEQ_CPU_ID_REGISTRATION_FAILED) {
        RSMallocError::RseqUnavailable.log_and_abort();
    }

    pointer
}

#[inline(always)]
pub fn get_cs_ptr(rseq: &rseq) -> *mut usize {
    core::ptr::addr_of!((*rseq).rseq_cs) as *mut usize
}
