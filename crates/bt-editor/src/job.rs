use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use bt_num::{float_to_int, int_to_f64, saturate};

use crate::failure::Failure;
use crate::proc::{Progress, command, run};
use crate::{ExportPlan, Ffmpeg, MediaInfo, OutCodec, OutFormat, Project, Span};

const RATE_FLAGS: [&str; 3] = ["-b:v", "-maxrate", "-bufsize"];
const RETRY_SHARE: f64 = 0.97;
const RETRY_START: f64 = 0.95;
const MAX_RETRIES: usize = 2;
const TOO_BIG: &str = "The export is still over the size limit after three tries. Try a shorter clip or a higher size limit.";

pub(crate) fn default_output_path(source: &Path, format: OutFormat) -> PathBuf {
    let dir = source.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "Clip".into());
    let ext = format.extension();
    let first = dir.join(format!("{stem} (edit).{ext}"));
    if !first.exists() {
        return first;
    }
    (2..10_000)
        .map(|num| dir.join(format!("{stem} (edit) ({num}).{ext}")))
        .find(|path| !path.exists())
        .unwrap_or(first)
}

pub(crate) fn partial_path(output: &Path) -> PathBuf {
    bt_core::temp::part_path(output)
}

pub(crate) const OVERWRITES_SOURCE: &str =
    "Pick a different file name so the original isn't overwritten.";

pub(crate) fn check_output(source: &Path, output: &Path, format: OutFormat) -> Result<(), String> {
    let extension = output
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    if !format.matches(extension) {
        return Err(format.wrong_extension());
    }
    if same_file(source, output) {
        return Err(OVERWRITES_SOURCE.into());
    }
    Ok(())
}

pub(crate) fn same_file(first: &Path, second: &Path) -> bool {
    match (file_id(first), file_id(second)) {
        (Some(first_id), Some(second_id)) => first_id == second_id,
        _ => spelled(first) == spelled(second),
    }
}

fn spelled(path: &Path) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let parent = full
        .parent()
        .and_then(|dir| std::fs::canonicalize(dir).ok());
    let resolved = match (parent, full.file_name()) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => full,
    };
    resolved.to_string_lossy().to_lowercase()
}

#[derive(PartialEq, Eq)]
enum FileId {
    Full(u64, [u8; 16]),
    Short(u32, u64),
}

#[cfg(windows)]
fn file_id(path: &Path) -> Option<FileId> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_INFO, FileIdInfo,
        GetFileInformationByHandle, GetFileInformationByHandleEx,
    };
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .ok()?;
    let handle = HANDLE(file.as_raw_handle());
    let mut full = FILE_ID_INFO::default();
    let size = saturate::<u32, _>(std::mem::size_of::<FILE_ID_INFO>());
    // SAFETY: `full` is a writable FILE_ID_INFO and `size` is its size.
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            std::ptr::from_mut(&mut full).cast(),
            size,
        )
    }
    .is_ok()
    {
        return Some(FileId::Full(
            full.VolumeSerialNumber,
            full.FileId.Identifier,
        ));
    }
    let mut short = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `handle` is an open file handle, and `short` is writable.
    unsafe { GetFileInformationByHandle(handle, &raw mut short) }.ok()?;
    let index = (u64::from(short.nFileIndexHigh) << 32) | u64::from(short.nFileIndexLow);
    Some(FileId::Short(short.dwVolumeSerialNumber, index))
}

#[cfg(not(windows))]
fn file_id(path: &Path) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    Some(FileId::Full(
        meta.dev(),
        u128::from(meta.ino()).to_le_bytes(),
    ))
}

pub(crate) struct Runner {
    cancel: Arc<AtomicBool>,
    handle: Result<JoinHandle<Result<PathBuf, Failure>>, Failure>,
}

impl Runner {
    pub(crate) fn start(
        ff: &Ffmpeg,
        plan: ExportPlan,
        on_progress: Box<dyn Fn(f64) + Send>,
    ) -> Runner {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let exe = ff.exe.clone();
        let handle = std::thread::Builder::new()
            .name("export".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    execute(&exe, &plan, on_progress.as_ref(), &flag)
                }))
                .unwrap_or_else(|_| Err(Failure::other(STOPPED)));
                for file in &plan.temp_files {
                    let _ = std::fs::remove_file(file);
                }
                if result.is_err() {
                    let _ = std::fs::remove_file(&plan.partial);
                }
                result
            })
            .map_err(|err| Failure::other(format!("Couldn't start the export: {err}")));
        Runner { cancel, handle }
    }

    pub(crate) fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub(crate) fn wait(self) -> Result<PathBuf, Failure> {
        self.handle?
            .join()
            .unwrap_or_else(|_| Err(Failure::other(STOPPED)))
    }
}

fn execute(
    exe: &Path,
    plan: &ExportPlan,
    on_progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<PathBuf, Failure> {
    if let Some(dir) = plan
        .output
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
    {
        std::fs::create_dir_all(dir).map_err(save_error(&plan.output))?;
    }
    for (path, text) in &plan.work_files {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(save_error(path))?;
        }
        std::fs::write(path, text).map_err(save_error(path))?;
    }
    let high = std::cell::Cell::new(0.0_f64);
    let report = |prog: f64| {
        high.set(high.get().max(prog));
        on_progress(high.get());
    };
    report(0.0);
    let limited = plan.size_limit.is_some();
    encode_within(plan.size_limit, &plan.passes, &mut |passes, attempt| {
        let share = |prog: f64| {
            if !limited {
                prog
            } else if attempt == 0 {
                prog * RETRY_START
            } else {
                RETRY_START
                    + (1.0 - RETRY_START) * (int_to_f64(attempt - 1) + prog)
                        / int_to_f64(MAX_RETRIES)
            }
        };
        run_passes(
            exe,
            plan,
            passes,
            &|progress| report(share(progress)),
            cancel,
        )?;
        Ok(std::fs::metadata(&plan.partial).map_or(0, |meta| meta.len()))
    })?;
    on_progress(1.0);
    std::fs::rename(&plan.partial, &plan.output).map_err(save_error(&plan.output))?;
    Ok(plan.output.clone())
}

pub(crate) type EncodePasses<'pass> =
    dyn FnMut(&[Vec<String>], usize) -> Result<u64, Failure> + 'pass;

pub(crate) fn encode_within(
    limit: Option<u64>,
    first: &[Vec<String>],
    encode: &mut EncodePasses<'_>,
) -> Result<(), Failure> {
    let mut made = encode(first, 0)?;
    let Some(limit) = limit else {
        return Ok(());
    };
    let mut passes = first.to_vec();
    for attempt in 1..=MAX_RETRIES {
        if made <= limit {
            return Ok(());
        }
        tracing::info!("export came out at {made} bytes for a {limit} byte limit; encoding again");
        passes = shrunk(&passes, int_to_f64(limit) / int_to_f64(made) * RETRY_SHARE);
        made = encode(&passes, attempt)?;
    }
    if made <= limit {
        Ok(())
    } else {
        Err(Failure::other(TOO_BIG))
    }
}

fn run_passes(
    exe: &Path,
    plan: &ExportPlan,
    passes: &[Vec<String>],
    on_progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<(), Failure> {
    let count = int_to_f64(passes.len().max(1));
    for (idx, args) in passes.iter().enumerate() {
        let report = |prog: f64| on_progress(((int_to_f64(idx) + prog) / count).min(0.99));
        let mut tracker = Progress::new(plan.duration, &report);
        run(command(exe).args(args), Some(cancel), None, |chunk| {
            tracker.feed(chunk);
        })
        .map_err(|err| Failure::from_run(err, &plan.source, &plan.output))?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(Failure::Canceled);
    }
    Ok(())
}

pub(crate) fn shrunk(passes: &[Vec<String>], scale: f64) -> Vec<Vec<String>> {
    passes
        .iter()
        .map(|args| {
            let mut out = args.clone();
            for idx in 1..out.len() {
                if !RATE_FLAGS.contains(&out[idx - 1].as_str()) {
                    continue;
                }
                let Some(kbps) = out[idx]
                    .strip_suffix('k')
                    .and_then(|val| val.parse::<f64>().ok())
                else {
                    continue;
                };
                out[idx] = format!("{}k", float_to_int::<u64, _>((kbps * scale).floor()).max(1));
            }
            out
        })
        .collect()
}

pub(crate) fn can_fast_trim(project: &Project, info: &MediaInfo) -> bool {
    let codec_matches = matches!(
        (info.video_codec.as_str(), project.output.codec),
        ("h264", OutCodec::H264) | ("hevc", OutCodec::Hevc) | ("av1", OutCodec::Av1)
    );
    let output = &project.output;
    info.container == "mp4"
        && codec_matches
        && project.normal_speed()
        && project.rotation == 0
        && !project.flip_x
        && !project.flip_y
        && project.cuts.is_empty()
        && project.crop.is_none()
        && project.zoom.is_empty()
        && project.texts.is_empty()
        && project
            .audio
            .iter()
            .all(|audio| !audio.mute && (audio.volume - 1.0).abs() < 1e-6)
        && project.fade_in <= 0.0
        && project.fade_out <= 0.0
        && output.height.is_none_or(|height| height == info.height)
        && output.aspect.is_none()
        && output.fps.is_none()
        && output.target_mb.is_none()
        && !project.kept(info.duration).is_empty()
}

pub(crate) fn fast_trim(source: &Path, output: &Path, span: Span) -> Result<PathBuf, Failure> {
    check_output(source, output, OutFormat::Mp4).map_err(Failure::other)?;
    let read_error = |err: std::io::Error| match err.kind() {
        std::io::ErrorKind::NotFound => Failure::SourceGone {
            path: source.to_path_buf(),
        },
        _ => Failure::other(format!("Couldn't read the clip for a quick trim: {err}")),
    };
    let mut packets = bt_mux::Mp4File::open(source)
        .map_err(read_error)?
        .range(span.start, span.end)
        .map_err(read_error)?;
    let title = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned());
    let options = bt_mux::MuxOptions {
        start: None,
        end: None,
        title,
    };
    if let Some(dir) = output.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|err| Failure::from_io(&err, output, TRIM_FAILED))?;
    }
    bt_mux::write_mp4(packets.as_mut(), output, &options)
        .map_err(|err| Failure::from_io(&err, output, TRIM_FAILED))?;
    if let Err(err) = bt_mux::flush_to_disk(output) {
        tracing::warn!("couldn't flush {} to disk: {err}", output.display());
    }
    Ok(output.to_path_buf())
}

fn save_error(path: &Path) -> impl Fn(std::io::Error) -> Failure + '_ {
    move |err| Failure::from_io(&err, path, SAVE_FAILED)
}

const STOPPED: &str = "The export stopped unexpectedly.";
const SAVE_FAILED: &str = "Couldn't save the export";
const TRIM_FAILED: &str = "Couldn't save the trimmed clip";
