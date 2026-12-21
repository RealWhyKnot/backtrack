use std::io;
use std::ptr::NonNull;

pub(crate) const PAGE: usize = 4096;

pub(crate) struct AlignedBuf {
    ptr: NonNull<u8>,
    len: usize,
}

// SAFETY: the buffer owns its allocation outright, so moving it to another thread moves sole ownership.
unsafe impl Send for AlignedBuf {}
// SAFETY: shared access only hands out `&[u8]`, and mutation needs `&mut self`.
unsafe impl Sync for AlignedBuf {}

impl AlignedBuf {
    pub(crate) fn new(len: usize) -> io::Result<AlignedBuf> {
        let len = len.div_ceil(PAGE).max(1) * PAGE;
        let ptr = NonNull::new(os::alloc(len)).ok_or_else(io::Error::last_os_error)?;
        Ok(AlignedBuf { ptr, len })
    }

    pub(crate) fn as_slice(&self) -> &[u8] {
        // SAFETY: `ptr` points at `len` committed bytes owned by this buffer.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }

    pub(crate) fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: `ptr` points at `len` committed bytes owned by this buffer, and `&mut self` makes the borrow unique.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        os::free(self.ptr.as_ptr(), self.len);
    }
}

#[cfg(windows)]
mod os {
    use windows::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    };

    pub(super) fn alloc(len: usize) -> *mut u8 {
        // SAFETY: VirtualAlloc takes no input pointers and returns null on failure, which the caller checks.
        unsafe { VirtualAlloc(None, len, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE).cast::<u8>() }
    }

    pub(super) fn free(ptr: *mut u8, _len: usize) {
        // SAFETY: `ptr` came from VirtualAlloc and is released once, with size 0 as MEM_RELEASE requires.
        let _ = unsafe { VirtualFree(ptr.cast(), 0, MEM_RELEASE) };
    }
}

#[cfg(not(windows))]
mod os {
    use std::alloc::{Layout, alloc_zeroed, dealloc};

    fn layout(len: usize) -> Layout {
        Layout::from_size_align(len, super::PAGE)
            .expect("PAGE is a power of two and buffers stay far below isize::MAX")
    }

    pub(super) fn alloc(len: usize) -> *mut u8 {
        unsafe { alloc_zeroed(layout(len)) }
    }

    pub(super) fn free(ptr: *mut u8, len: usize) {
        unsafe { dealloc(ptr, layout(len)) }
    }
}
