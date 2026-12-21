import { either, isBoolean, isNumber, isString, isUnknown, list, nullable, object, oneOf, optional, type Infer } from "./shape.ts";

export const isEmptyResponse = object({});

export const isInvalid = object({ field: isString, message: isString });
export type Invalid = Infer<typeof isInvalid>;

export const isApiErrorBody = object({
  error: isString,
  exists: optional(isBoolean),
  job: optional(isNumber),
  invalid: optional(list(isInvalid)),
});
export type ApiErrorBody = Infer<typeof isApiErrorBody>;

export const isUpdateState = oneOf("idle", "checking", "up_to_date", "downloading", "ready", "unreachable", "failed");
export type UpdateState = Infer<typeof isUpdateState>;

export const isUpdateStatus = object({
  state: isUpdateState,
  current: isString,
  can_update: isBoolean,
  version: nullable(isString),
  notes: isString,
});
export type UpdateStatus = Infer<typeof isUpdateStatus>;

export const isGame = object({
  pid: isNumber,
  exe: isString,
  name: isString,
  window: isNumber,
  score: isNumber,
  reasons: list(isString),
});
export type Game = Infer<typeof isGame>;

export const isCandidate = object({
  pid: isNumber,
  exe: isString,
  name: isString,
  score: isNumber,
  reasons: list(isString),
  is_game: isBoolean,
});
export type Candidate = Infer<typeof isCandidate>;

export const isProblem = object({ key: isString, text: isString, urgent: isBoolean });
export type Problem = Infer<typeof isProblem>;

export const isRecorderState = oneOf("idle", "starting", "recording", "paused", "error");
export type RecorderState = Infer<typeof isRecorderState>;

export const isStatus = object({
  state: isRecorderState,
  game: nullable(isGame),
  buffered_seconds: isNumber,
  buffer_bytes: isNumber,
  encoder: nullable(isString),
  width: isNumber,
  height: isNumber,
  fps: isNumber,
  dropped_frames: isNumber,
  problems: list(isProblem),
  update: isUpdateStatus,
});
export type Status = Infer<typeof isStatus>;

export const isStatusEvent = object({ type: oneOf("status"), running: isBoolean, status: isStatus });
export type StatusEvent = Infer<typeof isStatusEvent>;

export const isStatusResponse = isStatusEvent;
export type StatusResponse = StatusEvent;

export const isCaptureMode = oneOf("game", "desktop", "off");
export const isCaptureTarget = oneOf("window", "monitor");
export const isResolution = oneOf("native", "2160p", "1440p", "1080p", "720p");
export const isCodecChoice = oneOf("auto", "h264", "hevc", "av1");
export const isEncodeDevice = oneOf("auto", "gpu", "cpu");
export const isQuality = oneOf("low", "medium", "high", "ultra");
export const isStorage = oneOf("disk", "memory");
export const isUpdateChannel = oneOf("stable", "beta");
export type CaptureMode = Infer<typeof isCaptureMode>;
export type CaptureTarget = Infer<typeof isCaptureTarget>;
export type Resolution = Infer<typeof isResolution>;
export type CodecChoice = Infer<typeof isCodecChoice>;
export type EncodeDevice = Infer<typeof isEncodeDevice>;
export type Quality = Infer<typeof isQuality>;
export type Storage = Infer<typeof isStorage>;
export type UpdateChannel = Infer<typeof isUpdateChannel>;

export const isSettings = object({
  version: isNumber,
  general: object({
    start_with_windows: isBoolean,
    notify_on_save: isBoolean,
    save_sound: isBoolean,
    open_library_after_save: isBoolean,
    first_run_done: isBoolean,
    debug: nullable(isBoolean),
  }),
  capture: object({
    mode: isCaptureMode,
    target: isCaptureTarget,
    fps: isNumber,
    resolution: isResolution,
    capture_cursor: isBoolean,
    restore_minimized: isBoolean,
  }),
  encoder: object({
    device: isEncodeDevice,
    adapter: isString,
    codec: isCodecChoice,
    quality: isQuality,
    keyframe_interval_s: isNumber,
  }),
  buffer: object({
    seconds: isNumber,
    storage: isStorage,
    keep_after_game_s: isNumber,
  }),
  audio: object({
    system: isBoolean,
    game_only: isBoolean,
    extra_apps: list(isString),
    microphone: isBoolean,
    microphone_device: isString,
    microphone_volume: isNumber,
    separate_tracks: isBoolean,
    bitrate_kbps: isNumber,
  }),
  hotkeys: object({
    save_clip: isString,
    toggle_recording: isString,
    open_library: isString,
    gamepad_save: isBoolean,
  }),
  voice: object({
    enabled: isBoolean,
    microphone_device: isString,
  }),
  detection: object({
    enabled: isBoolean,
    always: list(isString),
    never: list(isString),
    use_launcher_libraries: isBoolean,
    use_game_bar_list: isBoolean,
    use_discord_list: isBoolean,
  }),
  library: object({
    clips_folder: isString,
    watch_folders: list(isString),
  }),
  editor: object({
    ffmpeg: isString,
    export_device: isEncodeDevice,
    fade_in_s: isNumber,
    fade_out_s: isNumber,
    snap_to_quiet: isBoolean,
  }),
  updates: object({
    check: isBoolean,
    channel: isUpdateChannel,
  }),
});
export type Settings = Infer<typeof isSettings>;

export const isDebugMode = object({ on: isBoolean, default: isBoolean, forced: nullable(isBoolean) });
export type DebugMode = Infer<typeof isDebugMode>;

export const isSettingsResponse = object({
  settings: isSettings,
  load_error: nullable(isString),
  default_clips_folder: isString,
  invalid: list(isInvalid),
  debug: isDebugMode,
});
export type SettingsResponse = Infer<typeof isSettingsResponse>;

export const isSettingsSavedResponse = object({
  settings: isSettings,
  note: nullable(isString),
  invalid: list(isInvalid),
  debug: isDebugMode,
});
export type SettingsSavedResponse = Infer<typeof isSettingsSavedResponse>;

export const isVideoCodec = oneOf("h264", "hevc", "av1");
export type VideoCodec = Infer<typeof isVideoCodec>;

export const isAdapter = object({
  luid: isString,
  name: isString,
  dedicated_vram: isNumber,
  integrated: isBoolean,
  encoders: list(object({ codec: isVideoCodec, name: isString, hardware: isBoolean })),
});
export type Adapter = Infer<typeof isAdapter>;

export const isMicrophone = object({ id: isString, name: isString, is_default: isBoolean });
export type Microphone = Infer<typeof isMicrophone>;

export const isSystem = object({
  adapters: list(isAdapter),
  microphones: list(isMicrophone),
  process_loopback: isBoolean,
  capture_supported: isBoolean,
  screen: nullable(object({ width: isNumber, height: isNumber })),
  default_clips_folder: isString,
  fps_choices: list(isNumber),
  version: isString,
});
export type System = Infer<typeof isSystem>;

export const isFontsResponse = object({ fonts: list(isString) });
export type FontsResponse = Infer<typeof isFontsResponse>;

export const isPickResponse = object({ path: nullable(isString), paths: list(isString) });
export type PickResponse = Infer<typeof isPickResponse>;

export const isFfmpegStatus = object({ found: isBoolean, version: isString, path: isString });
export type FfmpegStatus = Infer<typeof isFfmpegStatus>;

export const isFfmpegResponse = object({ ffmpeg: isFfmpegStatus, job: nullable(isNumber) });
export type FfmpegResponse = Infer<typeof isFfmpegResponse>;

export const isVoiceStatus = object({
  ready: isBoolean,
  download_bytes: isNumber,
  phrases: list(isString),
  commands: list(isString),
});
export type VoiceStatus = Infer<typeof isVoiceStatus>;

export const isVoiceResponse = object({ voice: isVoiceStatus, job: nullable(isNumber) });
export type VoiceResponse = Infer<typeof isVoiceResponse>;

export const isJobStartResponse = object({ job: isNumber });
export type JobStartResponse = Infer<typeof isJobStartResponse>;

export const isCandidatesResponse = object({ candidates: nullable(list(isCandidate)) });
export type CandidatesResponse = Infer<typeof isCandidatesResponse>;

export const isJobKind = oneOf("proxy", "export", "download", "scan", "import", "voice", "whisper", "subtitles");
export type JobKind = Infer<typeof isJobKind>;

export const isJobState = oneOf("running", "done", "failed", "cancelled");
export type JobState = Infer<typeof isJobState>;

export const isJob = object({
  id: isNumber,
  kind: isJobKind,
  fraction: isNumber,
  state: isJobState,
  result: nullable(isString),
  error: nullable(isString),
  source: optional(isString),
  output: optional(isString),
  cpu_retry: optional(isBoolean),
  details: optional(isString),
});
export type Job = Infer<typeof isJob>;

export const isJobResponse = object({ job: isJob });
export type JobResponse = Infer<typeof isJobResponse>;

export const isJobsResponse = object({ jobs: list(isJob) });
export type JobsResponse = Infer<typeof isJobsResponse>;

export const isClipSource = oneOf("backtrack", "imported", "export");
export type ClipSource = Infer<typeof isClipSource>;

export const isMediaFacts = object({
  duration: isNumber,
  width: isNumber,
  height: isNumber,
  fps: isNumber,
  codec: isString,
  audio_tracks: isNumber,
});
export type MediaFacts = Infer<typeof isMediaFacts>;

export const isClip = object({
  id: isNumber,
  path: isString,
  game: isString,
  title: isString,
  created: isNumber,
  size: isNumber,
  facts: isMediaFacts,
  favorite: isBoolean,
  source: isClipSource,
  parent_id: nullable(isNumber),
  missing: isBoolean,
  tags: list(isString),
  has_thumbnail: isBoolean,
});
export type Clip = Infer<typeof isClip>;

export const isClipsResponse = object({ clips: list(isClip), more: isBoolean });
export type ClipsResponse = Infer<typeof isClipsResponse>;

export const isClipResponse = object({ clip: isClip });
export type ClipResponse = Infer<typeof isClipResponse>;

export const isGameCount = object({ game: isString, clips: isNumber });
export type GameCount = Infer<typeof isGameCount>;

export const isGamesResponse = object({ games: list(isGameCount) });
export type GamesResponse = Infer<typeof isGamesResponse>;

export const isDeleteManyResponse = object({
  deleted: list(isNumber),
  failed: list(object({ id: isNumber, error: isString })),
});
export type DeleteManyResponse = Infer<typeof isDeleteManyResponse>;

export const isNoticeResponse = object({ notice: nullable(isString) });
export type NoticeResponse = Infer<typeof isNoticeResponse>;

export const isLayout = oneOf("shadowplay", "medal", "xbox_game_bar", "amd_relive", "obs", "outplayed", "steel_series", "steam", "backtrack", "other");
export type Layout = Infer<typeof isLayout>;

export const isSkip = either(
  object({ kind: oneOf("duplicate"), of: isString }),
  object({ kind: oneOf("track"), of: isString }),
  object({ kind: oneOf("in_clips_folder") }),
  object({ kind: oneOf("empty") })
);
export type Skip = Infer<typeof isSkip>;

export const isSourceProblem = object({ path: isString, error: isString });
export type SourceProblem = Infer<typeof isSourceProblem>;

export const isPlanEntry = object({
  source: isString,
  size: isNumber,
  layout: isLayout,
  detected_game: nullable(isString),
  game: nullable(isString),
  created: isNumber,
  destination: nullable(isString),
  skip: nullable(isSkip),
  will_convert: isBoolean,
});
export type PlanEntry = Infer<typeof isPlanEntry>;

export const isImportSource = object({
  id: isString,
  name: isString,
  paths: list(isString),
  clip_count: isNumber,
  total_bytes: isNumber,
  needs_conversion: isNumber,
});
export type ImportSource = Infer<typeof isImportSource>;

export const isImportSourcesResponse = object({
  sources: list(isImportSource),
  ffmpeg_ready: isBoolean,
});
export type ImportSourcesResponse = Infer<typeof isImportSourcesResponse>;

export const isImportPlan = object({
  entries: list(isPlanEntry),
  problems: list(isSourceProblem),
  files: isNumber,
  bytes: isNumber,
});
export type ImportPlan = Infer<typeof isImportPlan>;

export const isImportPlanResponse = object({ plan: isImportPlan, clips_dir: isString });
export type ImportPlanResponse = Infer<typeof isImportPlanResponse>;

export const isImportRunResponse = object({ job: isNumber, already_running: optional(isBoolean) });
export type ImportRunResponse = Infer<typeof isImportRunResponse>;

export const isImportOutcome = oneOf("moved", "copied", "skipped", "failed", "cancelled");
export type ImportOutcome = Infer<typeof isImportOutcome>;

export const isImportResult = object({
  source: isString,
  destination: nullable(isString),
  game: nullable(isString),
  outcome: isImportOutcome,
  skip: nullable(isSkip),
  error: nullable(isString),
  note: nullable(isString),
});
export type ImportResult = Infer<typeof isImportResult>;

export const isImportReport = object({
  results: list(isImportResult),
  problems: list(isSourceProblem),
  moved: isNumber,
  copied: isNumber,
  skipped: isNumber,
  failed: isNumber,
  cancelled: isNumber,
  bytes: isNumber,
});
export type ImportReport = Infer<typeof isImportReport>;

export const isAudioStreamInfo = object({
  index: isNumber,
  codec: isString,
  channels: isNumber,
  sample_rate: isNumber,
  title: isString,
});
export type AudioStreamInfo = Infer<typeof isAudioStreamInfo>;

export const isMediaInfo = object({
  path: isString,
  container: isString,
  size: isNumber,
  duration: isNumber,
  width: isNumber,
  height: isNumber,
  fps: isNumber,
  video_codec: isString,
  pixel_format: isString,
  audio: list(isAudioStreamInfo),
});
export type MediaInfo = Infer<typeof isMediaInfo>;

export const isPlayback = oneOf("direct", "remux", "proxy");
export type Playback = Infer<typeof isPlayback>;

export const isOpenResponse = object({
  path: isString,
  info: nullable(isMediaInfo),
  probe_error: nullable(isString),
  playback: isPlayback,
  project: isUnknown,
  clip: nullable(isClip),
  url: nullable(isString),
  job: nullable(isNumber),
});
export type OpenResponse = Infer<typeof isOpenResponse>;

export const isPeaksResponse = object({ peaks: list(isNumber) });
export type PeaksResponse = Infer<typeof isPeaksResponse>;

export const isExportEncoder = object({
  name: isString,
  codec: oneOf("h264", "hevc", "av1"),
  hardware: isBoolean,
  label: isString,
});
export type ExportEncoder = Infer<typeof isExportEncoder>;

export const isExportOptionsResponse = object({
  fast_trim: isBoolean,
  default_output: isString,
  output: isString,
  encoders: list(isExportEncoder),
  ffmpeg: isFfmpegStatus,
});
export type ExportOptionsResponse = Infer<typeof isExportOptionsResponse>;

export const isExportResponse = isJobStartResponse;
export type ExportResponse = JobStartResponse;

export const isFastTrimResponse = object({ path: isString });
export type FastTrimResponse = Infer<typeof isFastTrimResponse>;

export const isClipSavedEvent = object({
  type: oneOf("clip_saved"),
  path: isString,
  game: nullable(isString),
  seconds: isNumber,
});
export type ClipSavedEvent = Infer<typeof isClipSavedEvent>;

export const isClipFailedEvent = object({ type: oneOf("clip_failed"), error: isString });
export type ClipFailedEvent = Infer<typeof isClipFailedEvent>;

export const isWindowMinimizedEvent = object({ type: oneOf("window_minimized"), game: isString, restore_in: nullable(isNumber) });
export const isWindowRestoredEvent = object({ type: oneOf("window_restored"), game: isString });

export const isLibraryChangedEvent = object({ type: oneOf("library_changed") });
export type LibraryChangedEvent = Infer<typeof isLibraryChangedEvent>;

export const isSettingsChangedEvent = object({ type: oneOf("settings_changed") });
export type SettingsChangedEvent = Infer<typeof isSettingsChangedEvent>;

export const isOpenEvent = object({
  type: oneOf("open"),
  page: oneOf("library", "editor", "settings"),
  path: nullable(isString),
});
export type OpenEvent = Infer<typeof isOpenEvent>;

export const isCandidatesEvent = object({ type: oneOf("candidates"), candidates: list(isCandidate) });
export type CandidatesEvent = Infer<typeof isCandidatesEvent>;

export const isExportProgressEvent = object({ type: oneOf("export_progress"), job: isNumber, fraction: isNumber });
export type ExportProgressEvent = Infer<typeof isExportProgressEvent>;

export const isExportDoneEvent = object({ type: oneOf("export_done"), job: isNumber, path: isString });
export type ExportDoneEvent = Infer<typeof isExportDoneEvent>;

export const isExportFailedEvent = object({
  type: oneOf("export_failed"),
  job: isNumber,
  error: isString,
  cpu_retry: optional(isBoolean),
  details: optional(isString),
});
export type ExportFailedEvent = Infer<typeof isExportFailedEvent>;

export const isVoiceHeardEvent = object({ type: oneOf("voice_heard"), text: isString, saved: isBoolean });
export type VoiceHeardEvent = Infer<typeof isVoiceHeardEvent>;

export const isJobProgressEvent = object({
  type: oneOf("job_progress"),
  job: isNumber,
  kind: isJobKind,
  fraction: isNumber,
});
export type JobProgressEvent = Infer<typeof isJobProgressEvent>;

export const isJobDoneEvent = object({ type: oneOf("job_done"), job: isNumber, kind: isJobKind, result: isString });
export type JobDoneEvent = Infer<typeof isJobDoneEvent>;

export const isJobFailedEvent = object({
  type: oneOf("job_failed"),
  job: isNumber,
  kind: isJobKind,
  error: isString,
  cancelled: isBoolean,
});
export type JobFailedEvent = Infer<typeof isJobFailedEvent>;

export const isImportProgressEvent = object({
  type: oneOf("import_progress"),
  job: isNumber,
  files_done: isNumber,
  files_total: isNumber,
  bytes_done: isNumber,
  bytes_total: isNumber,
  current: nullable(isString),
});
export type ImportProgressEvent = Infer<typeof isImportProgressEvent>;

export const EVENTS = {
  status: isStatusEvent,
  clip_saved: isClipSavedEvent,
  clip_failed: isClipFailedEvent,
  window_minimized: isWindowMinimizedEvent,
  window_restored: isWindowRestoredEvent,
  library_changed: isLibraryChangedEvent,
  settings_changed: isSettingsChangedEvent,
  open: isOpenEvent,
  candidates: isCandidatesEvent,
  export_progress: isExportProgressEvent,
  export_done: isExportDoneEvent,
  export_failed: isExportFailedEvent,
  voice_heard: isVoiceHeardEvent,
  job_progress: isJobProgressEvent,
  job_done: isJobDoneEvent,
  job_failed: isJobFailedEvent,
  import_progress: isImportProgressEvent,
} as const;

export type Events = { [Key in keyof typeof EVENTS]: Infer<(typeof EVENTS)[Key]> };
