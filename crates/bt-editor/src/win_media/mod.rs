#[cfg(windows)]
mod peaks;
#[cfg(windows)]
mod thumb;

#[cfg(windows)]
pub(crate) use peaks::peaks_native;
#[cfg(windows)]
pub(crate) use thumb::thumbnail_native;

#[cfg(windows)]
pub(super) mod session {
    use std::path::Path;

    use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::Media::MediaFoundation::{
        IMFAttributes, IMFSourceReader, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
        MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_VERSION, MFCreateAttributes,
        MFCreateSourceReaderFromURL, MFSTARTUP_LITE, MFShutdown, MFStartup,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::core::HSTRING;

    pub(super) struct MfGuard {
        uninit_com: bool,
    }

    impl MfGuard {
        pub(super) fn start() -> Option<Self> {
            // SAFETY: balanced by CoUninitialize in Drop only when CoInitializeEx succeeds on this thread.
            let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let uninit_com = if com_hr == S_OK || com_hr == S_FALSE {
                true
            } else if com_hr == RPC_E_CHANGED_MODE {
                false
            } else {
                return None;
            };
            // SAFETY: COM is initialized on this thread; MFShutdown in Drop balances MFStartup.
            if unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.is_err() {
                if uninit_com {
                    // SAFETY: balances the successful CoInitializeEx above on this thread.
                    unsafe { CoUninitialize() };
                }
                return None;
            }
            Some(Self { uninit_com })
        }
    }

    impl Drop for MfGuard {
        fn drop(&mut self) {
            // SAFETY: balances MFStartup in MfGuard::start.
            let _ = unsafe { MFShutdown() };
            if self.uninit_com {
                // SAFETY: balances CoInitializeEx in MfGuard::start on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    pub(super) fn open_reader(path: &Path, video_processing: bool) -> Option<IMFSourceReader> {
        let url = HSTRING::from(path.as_os_str());
        let attrs: Option<IMFAttributes> = if video_processing {
            let mut created = None;
            // SAFETY: out-pointer is valid for the duration of the call.
            unsafe { MFCreateAttributes(&raw mut created, 2) }.ok()?;
            let attrs = created?;
            // SAFETY: `attrs` is a valid IMFAttributes COM object.
            unsafe {
                attrs
                    .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                    .ok()?;
                let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
            }
            Some(attrs)
        } else {
            None
        };
        // SAFETY: `url` and optional `attrs` are valid COM inputs while MF is started.
        unsafe { MFCreateSourceReaderFromURL(&url, attrs.as_ref()) }.ok()
    }
}

#[cfg(not(windows))]
pub(crate) fn peaks_native(
    _path: &std::path::Path,
    _audio_index: u32,
    _buckets: usize,
) -> Option<Vec<f32>> {
    None
}

#[cfg(not(windows))]
pub(crate) fn thumbnail_native(_path: &std::path::Path, _at: f64, _width: u32) -> Option<Vec<u8>> {
    None
}
