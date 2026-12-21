use bt_num::saturate;
use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Media::MediaFoundation::IMFMediaBuffer;

pub(crate) struct LockedBuffer<'buf> {
    buffer: &'buf IMFMediaBuffer,
    data: *mut u8,
    capacity: usize,
    length: usize,
}

impl<'buf> LockedBuffer<'buf> {
    pub(crate) fn lock(buffer: &'buf IMFMediaBuffer) -> windows::core::Result<Self> {
        let mut data = std::ptr::null_mut();
        let mut capacity = 0u32;
        let mut length = 0u32;
        // SAFETY: the out pointers are live locals, and a successful lock is undone by `Drop`.
        unsafe {
            buffer.Lock(
                &raw mut data,
                Some(&raw mut capacity),
                Some(&raw mut length),
            )?;
        }
        let locked = LockedBuffer {
            buffer,
            data,
            capacity: saturate::<usize, _>(capacity),
            length: saturate::<usize, _>(length).min(saturate::<usize, _>(capacity)),
        };
        if locked.data.is_null() && locked.capacity > 0 {
            return Err(windows::core::Error::from_hresult(E_POINTER));
        }
        Ok(locked)
    }

    pub(crate) fn filled(&self) -> &[u8] {
        if self.length == 0 {
            return &[];
        }
        // SAFETY: `lock` checked `data` is non-null when `capacity > 0`, and `length <= capacity` bytes stay mapped while locked.
        unsafe { std::slice::from_raw_parts(self.data, self.length) }
    }

    pub(crate) fn space(&mut self) -> &mut [u8] {
        if self.capacity == 0 {
            return &mut [];
        }
        // SAFETY: `lock` checked `data` is non-null, and the locked `capacity` bytes are writable and borrowed only through `self`.
        unsafe { std::slice::from_raw_parts_mut(self.data, self.capacity) }
    }
}

impl Drop for LockedBuffer<'_> {
    fn drop(&mut self) {
        // SAFETY: a guard exists only after `Lock` succeeded, and `Drop` runs once.
        if let Err(err) = unsafe { self.buffer.Unlock() } {
            tracing::debug!("unlock a media buffer: {err}");
        }
    }
}

pub(crate) fn copy_pcm(dest: &mut [u8], pcm: &[i16]) -> usize {
    let mut copied = 0;
    for (chunk, sample) in dest.as_chunks_mut::<2>().0.iter_mut().zip(pcm) {
        *chunk = sample.to_ne_bytes();
        copied += 2;
    }
    copied
}
