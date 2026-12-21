use std::path::Path;

pub trait Trash: Send + Sync {
    fn recycle(&self, path: &Path) -> Result<(), String>;
}

pub struct RecycleBin;

#[cfg(windows)]
impl Trash for RecycleBin {
    fn recycle(&self, path: &Path) -> Result<(), String> {
        let path = path.to_path_buf();
        std::thread::Builder::new()
            .name("recycle".into())
            .spawn(move || shell::recycle(&path))
            .map_err(|err| {
                tracing::debug!("start the recycle thread: {err}");
                shell::FAILED.to_string()
            })?
            .join()
            .unwrap_or_else(|_| Err(shell::FAILED.into()))
    }
}

#[cfg(not(windows))]
impl Trash for RecycleBin {
    fn recycle(&self, path: &Path) -> Result<(), String> {
        std::fs::remove_file(path).map_err(|e| format!("Couldn't delete {}: {e}", path.display()))
    }
}

#[cfg(windows)]
mod shell {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
        FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IShellItem,
        SHCreateItemFromParsingName,
    };
    use windows::core::PCWSTR;

    pub(super) const FAILED: &str = "Couldn't move the file to the Recycle Bin.";

    pub(super) fn recycle(path: &Path) -> Result<(), String> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: COM is uninitialised once on this thread only after CoInitializeEx succeeded.
        unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_err() {
                return Err(FAILED.into());
            }
            let result = perform(&wide);
            CoUninitialize();
            result
        }
    }

    unsafe fn perform(wide: &[u16]) -> Result<(), String> {
        let failed = |err: windows::core::Error| format!("{FAILED} {}", err.message().trim());
        // SAFETY: COM is initialised on this thread, and every path and item outlives its call.
        unsafe {
            let op: IFileOperation =
                CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(failed)?;
            op.SetOperationFlags(
                FOF_ALLOWUNDO
                    | FOFX_RECYCLEONDELETE
                    | FOF_NOCONFIRMATION
                    | FOF_SILENT
                    | FOF_NOERRORUI
                    | FOF_WANTNUKEWARNING,
            )
            .map_err(failed)?;
            let item: IShellItem =
                SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).map_err(failed)?;
            op.DeleteItem(&item, None).map_err(failed)?;
            op.PerformOperations().map_err(failed)?;
            if op.GetAnyOperationsAborted().map_err(failed)?.as_bool() {
                return Err(FAILED.into());
            }
        }
        Ok(())
    }
}
