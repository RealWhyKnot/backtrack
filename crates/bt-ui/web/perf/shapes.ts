import { isBoolean, isNumber, isString, list, nullable, object, oneOf, optional, type Infer } from "../shape.ts";
import { isDebugMode, isStatus, isStorage } from "../shapes.ts";

export const isProcessStats = object({
  pid: isNumber,
  processes: isNumber,
  working_set: isNumber,
  private_working_set: isNumber,
  peak_working_set: isNumber,
  private_bytes: isNumber,
  page_faults: isNumber,
  cpu_ms: isNumber,
  threads: isNumber,
  handles: isNumber,
  read_bytes: isNumber,
  write_bytes: isNumber,
});
export type ProcessStats = Infer<typeof isProcessStats>;

export const isPerfProfile = object({ efficiency: isBoolean, memory_priority: isNumber });
export type PerfProfile = Infer<typeof isPerfProfile>;

export const isAdapterMemory = object({
  luid: isString,
  name: isString,
  integrated: isBoolean,
  local_usage: isNumber,
  local_budget: isNumber,
  nonlocal_usage: isNumber,
  nonlocal_budget: isNumber,
});
export type AdapterMemory = Infer<typeof isAdapterMemory>;

export const isBufferPerf = object({
  store: isString,
  seconds: isNumber,
  keep_seconds: isNumber,
  bytes_used: isNumber,
  bytes_reserved: isNumber,
  pushed_bytes: isNumber,
  packets: isNumber,
  dropped_for_space: isNumber,
  writes_pending: isNumber,
  keyframes_ms: list(isNumber),
});
export type BufferPerf = Infer<typeof isBufferPerf>;

export const isEncoderPerf = object({
  name: isString,
  hardware: isBoolean,
  codec: nullable(isString),
  width: isNumber,
  height: isNumber,
  fps: isNumber,
  bitrate: isNumber,
  frames: isNumber,
  repeated: isNumber,
  dropped: isNumber,
  keyframe_interval_ms: isNumber,
});
export type EncoderPerf = Infer<typeof isEncoderPerf>;

export const isLinger = object({ started_ms: isNumber, until_ms: isNumber });
export type Linger = Infer<typeof isLinger>;

export const isPerfEventKind = oneOf(
  "recording_profile",
  "idle_profile",
  "trim",
  "session_start",
  "session_stop",
  "buffer_open",
  "buffer_release",
  "linger_start",
  "paused",
  "resumed",
  "saved",
  "save_failed"
);
export type PerfEventKind = Infer<typeof isPerfEventKind>;

export const isPerfEvent = object({
  at_ms: isNumber,
  kind: isString,
  detail: optional(isString),
  before: optional(isNumber),
  after: optional(isNumber),
});
export type PerfEvent = Infer<typeof isPerfEvent>;

export const isRecorderPerf = object({
  at_ms: isNumber,
  process: isProcessStats,
  profile: nullable(isPerfProfile),
  adapters: list(isAdapterMemory),
  buffer: nullable(isBufferPerf),
  encoder: nullable(isEncoderPerf),
  linger: nullable(isLinger),
  events: list(isPerfEvent),
  trims: isNumber,
  profile_switches: isNumber,
  sessions: isNumber,
});
export type RecorderPerf = Infer<typeof isRecorderPerf>;

export const isPerfResponse = object({
  at_ms: isNumber,
  debug: isDebugMode,
  running: isBoolean,
  status: nullable(isStatus),
  recorder: nullable(isRecorderPerf),
  window: object({ process: isProcessStats }),
  config: object({
    buffer_seconds: isNumber,
    keep_after_game_s: isNumber,
    storage: isStorage,
    fps: isNumber,
  }),
});
export type PerfResponse = Infer<typeof isPerfResponse>;
