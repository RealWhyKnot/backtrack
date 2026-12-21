use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

use bt_num::saturate;

pub(crate) fn create_segment(path: &Path, len: u64) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    os::unbuffered(&mut options, true);
    let file = options.open(path)?;
    file.set_len(len)?;
    Ok(file)
}

pub(crate) fn open_reader(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    os::unbuffered(&mut options, true);
    options.open(path)
}

pub(crate) fn is_unused(path: &Path) -> bool {
    let mut options = OpenOptions::new();
    options.read(true);
    os::unbuffered(&mut options, false);
    options.open(path).is_ok()
}

pub(crate) fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    while !buf.is_empty() {
        let written = os::write_at(file, buf, offset)?;
        if written == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "segment write stopped",
            ));
        }
        buf = &buf[written..];
        offset += saturate::<u64, _>(written);
    }
    Ok(())
}

pub(crate) fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    while !buf.is_empty() {
        let read_len = os::read_at(file, buf, offset)?;
        if read_len == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "segment ended early",
            ));
        }
        buf = &mut buf[read_len..];
        offset += saturate::<u64, _>(read_len);
    }
    Ok(())
}

pub(crate) fn sector_size(dir: &Path) -> io::Result<usize> {
    os::sector_size(dir)
}

#[cfg(windows)]
mod os {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::{FileExt, OpenOptionsExt};
    use std::path::Path;

    use bt_core::win::wide;
    use bt_num::saturate;
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_NO_BUFFERING, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceW,
        GetVolumePathNameW,
    };
    use windows::core::PCWSTR;

    pub(super) fn unbuffered(options: &mut OpenOptions, shared: bool) {
        options.custom_flags(FILE_FLAG_NO_BUFFERING.0);
        options.share_mode(if shared {
            (FILE_SHARE_READ | FILE_SHARE_WRITE).0
        } else {
            0
        });
    }

    pub(super) fn write_at(file: &File, buf: &[u8], offset: u64) -> io::Result<usize> {
        file.seek_write(buf, offset)
    }

    pub(super) fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        file.seek_read(buf, offset)
    }

    pub(super) fn sector_size(dir: &Path) -> io::Result<usize> {
        let dir = wide(dir);
        let mut volume = [0u16; 1024];
        let mut bytes_per_sector = 0u32;
        // SAFETY: `dir` is NUL-terminated, and `volume` and `bytes_per_sector` are writable locals.
        unsafe {
            GetVolumePathNameW(PCWSTR(dir.as_ptr()), &mut volume)?;
            GetDiskFreeSpaceW(
                PCWSTR(volume.as_ptr()),
                None,
                Some(&raw mut bytes_per_sector),
                None,
                None,
            )?;
        }
        Ok(saturate::<usize, _>(bytes_per_sector))
    }
}

#[cfg(not(windows))]
mod os {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::unix::fs::FileExt;
    use std::path::Path;

    pub(super) fn unbuffered(_options: &mut OpenOptions, _shared: bool) {}

    pub(super) fn write_at(file: &File, buf: &[u8], offset: u64) -> io::Result<usize> {
        file.write_at(buf, offset)
    }

    pub(super) fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        file.read_at(buf, offset)
    }

    pub(super) fn sector_size(_dir: &Path) -> io::Result<usize> {
        Ok(512)
    }
}
