use std::os::raw::c_void;

use syscalls::{Sysno, syscall};

const MPOL_PREFERRED: usize = 1;
const MPOL_BIND: usize = 2;
const MPOL_F_STATIC_NODES: usize = 1 << 15;

#[inline(always)]
unsafe fn mbind_node(ptr: *mut c_void, len: usize, node_id: u16, mode: usize) -> bool {
    if node_id as usize >= usize::BITS as usize {
        return false;
    }

    // The kernel reads only `maxnode - 1` bits, so `node_id + 1` would drop the
    // node's own bit and fail with EINVAL. Pass `node_id + 2`; the second word
    // keeps node 63's 65-bit read inside the mask.
    let mut mask = [0usize; 2];
    mask[0] = 1usize << node_id;
    let maxnode = node_id as usize + 2;

    syscall!(
        Sysno::mbind,
        ptr as usize,
        len,
        mode | MPOL_F_STATIC_NODES,
        mask.as_ptr() as usize,
        maxnode,
        0usize
    )
    .is_ok()
}

pub struct NumaBind;

impl NumaBind {
    #[inline(always)]
    pub unsafe fn prefer_node(&self, ptr: *mut c_void, len: usize, node_id: u16) -> bool {
        mbind_node(ptr, len, node_id, MPOL_PREFERRED)
    }

    #[inline(always)]
    pub unsafe fn bind_node(&self, ptr: *mut c_void, len: usize, node_id: u16) -> bool {
        mbind_node(ptr, len, node_id, MPOL_BIND)
    }
}
