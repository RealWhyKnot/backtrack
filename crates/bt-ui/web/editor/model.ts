import type { Device, Quality } from "../dom.ts";
import { isBoolean, isNumber, isRecord, isString, oneOf, tuple, type Infer } from "../shape.ts";
import type { MediaInfo, Settings } from "../shapes.ts";

export type Rect = { x: number; y: number; w: number; h: number };

export type Marker = { t: number; label: string };
export type Span = { start: number; end: number };

export type Size = { w: number; h: number };

export type Ratio = [number, number];

export const isRotation = oneOf(0, 90, 180, 270);
export const isEase = oneOf("smooth", "linear", "hold");
export type Ease = Infer<typeof isEase>;

const isAlign = oneOf("left", "center", "right");
export type Align = Infer<typeof isAlign>;

const isCodec = oneOf("h264", "hevc", "av1");
export type Codec = Infer<typeof isCodec>;

export const isFormat = oneOf("mp4", "webm", "gif", "mp3", "wav");
export type Format = Infer<typeof isFormat>;

const isQuality = oneOf("low", "medium", "high", "ultra");
const isDevice = oneOf("auto", "gpu", "cpu");
const isRatio = tuple(isNumber, isNumber);

export type ZoomKey = { t: number; rect: Rect; ease: Ease };

export type TextLayer = {
  id: string;
  text: string;
  font: string;
  size: number;
  color: string;
  bold: boolean;
  outline: number;
  outline_color: string;
  shadow: boolean;
  align: Align;
  x: number;
  y: number;
  start: number;
  end: number;
  fade_in: number;
  fade_out: number;
  subtitle: boolean;
};

export type AudioEdit = { index: number; volume: number; mute: boolean };

export type Output = {
  format: Format;
  height: number | null;
  aspect: Ratio | null;
  fps: number | null;
  codec: Codec;
  quality: Quality;
  target_mb: number | null;
  device: Device;
  path: string | null;
};

export type Project = {
  version: number;
  source: string;
  trim: Span;
  cuts: Span[];
  crop: Rect | null;
  zoom: ZoomKey[];
  texts: TextLayer[];
  audio: AudioEdit[];
  separate_audio: boolean;
  fade_in: number;
  fade_out: number;
  output: Output;
  splits: number[];
  markers: Marker[];
  speed: number;
  rotation: Infer<typeof isRotation>;
  flip_x: boolean;
  flip_y: boolean;
};

export const FULL: Rect = Object.freeze({ x: 0, y: 0, w: 1, h: 1 });
export const EPS = 1e-6;

export function evenSize(value: number): number {
  return Math.max(2, Math.round(value / 2) * 2);
}

export function hasMix(info: MediaInfo | null): boolean {
  return !!info && info.audio.length > 1 && /mix/i.test(info.audio[0]?.title ?? "");
}

export function defaultAudio(info: MediaInfo | null): AudioEdit[] {
  const tracks = info ? info.audio : [];
  const isMixFirst = hasMix(info);
  return tracks.map((time, index) => ({ index: time.index, volume: 1, mute: isMixFirst && index > 0 }));
}

export function newProject(path: string, info: MediaInfo | null, duration: number, settings: Settings | null): Project {
  const editor = settings ? settings.editor : null;
  return {
    version: 1,
    source: path,
    trim: { start: 0, end: duration },
    cuts: [],
    crop: null,
    zoom: [],
    texts: [],
    audio: defaultAudio(info),
    separate_audio: false,
    fade_in: editor ? editor.fade_in_s : 0,
    fade_out: editor ? editor.fade_out_s : 0,
    output: {
      format: "mp4",
      height: null,
      aspect: null,
      fps: null,
      codec: "h264",
      quality: "high",
      target_mb: null,
      device: editor ? editor.export_device : "auto",
      path: null,
    },
    splits: [],
    markers: [],
    speed: 1,
    rotation: 0,
    flip_x: false,
    flip_y: false,
  };
}

function field<Value>(source: Record<string, unknown>, key: string, isValid: (value: unknown) => value is Value, fallback: Value): Value {
  const value = source[key];
  return isValid(value) ? value : fallback;
}

function asList(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

function isNullableNumber(value: unknown): value is number | null {
  return value === null || isNumber(value);
}

function isNullableString(value: unknown): value is string | null {
  return value === null || isString(value);
}

function isNullableRatio(value: unknown): value is Ratio | null {
  return value === null || isRatio(value);
}

function readOutput(saved: unknown, base: Output): Output {
  if (!isRecord(saved)) return base;
  return {
    format: field(saved, "format", isFormat, base.format),
    height: field(saved, "height", isNullableNumber, base.height),
    aspect: field(saved, "aspect", isNullableRatio, base.aspect),
    fps: field(saved, "fps", isNullableNumber, base.fps),
    codec: field(saved, "codec", isCodec, base.codec),
    quality: field(saved, "quality", isQuality, base.quality),
    target_mb: field(saved, "target_mb", isNullableNumber, base.target_mb),
    device: field(saved, "device", isDevice, base.device),
    path: field(saved, "path", isNullableString, base.path),
  };
}

function readSpans(saved: unknown): Span[] {
  const spans: Span[] = [];
  for (const item of asList(saved)) {
    if (isRecord(item)) {
      const start = item["start"];
      const end = item["end"];
      if (isNumber(start) && isNumber(end) && end > start) spans.push({ start, end });
    }
  }
  return spans;
}

function readRect(value: unknown): Rect | null {
  if (!isRecord(value)) return null;
  const num = (key: string): number => {
    const val = value[key];
    return isNumber(val) ? val : 0;
  };
  return fixRect({ x: num("x"), y: num("y"), w: num("w"), h: num("h") });
}

function readZoom(saved: unknown): ZoomKey[] {
  const keys: ZoomKey[] = [];
  for (const item of asList(saved)) {
    if (!isRecord(item)) continue;
    const time = item["t"];
    const rect = readRect(item["rect"]);
    if (isNumber(time) && rect) keys.push({ t: time, rect, ease: field(item, "ease", isEase, "smooth") });
  }
  return keys.sort((first, key) => first.t - key.t);
}

function readTexts(saved: unknown): TextLayer[] {
  const base = defaultText();
  return asList(saved).map((item, index) => {
    const time = isRecord(item) ? item : {};
    return {
      id: field(time, "id", isString, "") || `text-${index + 1}`,
      text: field(time, "text", isString, base.text),
      font: field(time, "font", isString, base.font),
      size: field(time, "size", isNumber, base.size),
      color: field(time, "color", isString, base.color),
      bold: field(time, "bold", isBoolean, base.bold),
      outline: field(time, "outline", isNumber, base.outline),
      outline_color: field(time, "outline_color", isString, base.outline_color),
      shadow: field(time, "shadow", isBoolean, base.shadow),
      align: field(time, "align", isAlign, base.align),
      x: field(time, "x", isNumber, base.x),
      y: field(time, "y", isNumber, base.y),
      start: field(time, "start", isNumber, base.start),
      end: field(time, "end", isNumber, base.end),
      fade_in: field(time, "fade_in", isNumber, base.fade_in),
      fade_out: field(time, "fade_out", isNumber, base.fade_out),
      subtitle: field(time, "subtitle", isBoolean, base.subtitle),
    };
  });
}

function readAudio(saved: unknown, base: AudioEdit[]): AudioEdit[] {
  const known = new Map<number, Record<string, unknown>>();
  for (const item of asList(saved)) {
    if (isRecord(item)) {
      const index = item["index"];
      if (isNumber(index)) known.set(index, item);
    }
  }
  return base.map((track) => {
    const key = known.get(track.index);
    if (!key) return track;
    return { index: track.index, volume: field(key, "volume", isNumber, track.volume), mute: field(key, "mute", isBoolean, track.mute) };
  });
}

export const MAX_MARKERS = 500;
export const MARKER_LENGTH = 80;

function readMarkers(saved: unknown, duration: number): Marker[] {
  const markers = new Map<number, Marker>();
  for (const item of asList(saved)) {
    if (!isRecord(item)) continue;
    const time = item["t"];
    if (!isNumber(time) || !Number.isFinite(time) || time < 0 || time > duration) continue;
    const label = field(item, "label", isString, "").trim().slice(0, MARKER_LENGTH);
    markers.set(time, { t: time, label });
    if (markers.size === MAX_MARKERS) break;
  }
  return [...markers.values()].sort((left, right) => left.t - right.t);
}

export function isSpeed(value: unknown): value is number {
  return isNumber(value) && value >= 0.25 && value <= 4;
}

export function normalize(saved: unknown, path: string, info: MediaInfo | null, duration: number, settings: Settings | null): Project {
  const base = newProject(path, info, duration, settings);
  if (!isRecord(saved)) return base;
  const trimSaved = saved["trim"];
  const trimFields = isRecord(trimSaved) ? trimSaved : {};
  let trim: Span = {
    start: clampNum(trimFields["start"], 0, duration, 0),
    end: clampNum(trimFields["end"], 0, duration, duration),
  };
  if (trim.end - trim.start < 0.05) trim = { start: 0, end: duration };
  const audio = readAudio(saved["audio"], base.audio);
  const isSeparate = audio[0]?.mute === true && (audio.slice(1).some((track) => !track.mute) || saved["separate_audio"] === true);
  return {
    version: field(saved, "version", isNumber, base.version),
    source: path,
    trim,
    cuts: mergeSpans(readSpans(saved["cuts"])),
    crop: readRect(saved["crop"]),
    zoom: readZoom(saved["zoom"]),
    texts: readTexts(saved["texts"]),
    audio,
    separate_audio: hasMix(info) && isSeparate,
    fade_in: field(saved, "fade_in", isNumber, base.fade_in),
    fade_out: field(saved, "fade_out", isNumber, base.fade_out),
    output: readOutput(saved["output"], base.output),
    speed: field(saved, "speed", isSpeed, base.speed),
    rotation: field(saved, "rotation", isRotation, base.rotation),
    flip_x: field(saved, "flip_x", isBoolean, base.flip_x),
    flip_y: field(saved, "flip_y", isBoolean, base.flip_y),
    markers: readMarkers(saved["markers"], duration),
    splits: asList(saved["splits"])
      .filter((time) => isNumber(time) && Number.isFinite(time) && time > 0 && time < duration)
      .filter(isNumber)
      .sort((first, second) => first - second),
  };
}

function clampNum(value: unknown, lo: number, hi: number, fallback: number): number {
  return isNumber(value) && Number.isFinite(value) ? Math.min(hi, Math.max(lo, value)) : fallback;
}

function fixRect(box: Rect): Rect {
  const width = Math.min(1, Math.max(0.02, box.w || 1));
  const height = Math.min(1, Math.max(0.02, box.h || 1));
  return { x: Math.min(1 - width, Math.max(0, box.x || 0)), y: Math.min(1 - height, Math.max(0, box.y || 0)), w: width, h: height };
}

export function defaultText(): TextLayer {
  return {
    id: "",
    text: "",
    font: "Segoe UI",
    size: 0.08,
    color: "#ffffff",
    bold: true,
    outline: 0.08,
    outline_color: "#000000",
    shadow: true,
    align: "center",
    x: 0.5,
    y: 0.85,
    start: 0,
    end: 0,
    fade_in: 0.2,
    fade_out: 0.2,
    subtitle: false,
  };
}

export function mergeSpans(spans: readonly Span[]): Span[] {
  const sorted = spans.map((seg) => ({ start: seg.start, end: seg.end })).sort((first, box) => first.start - box.start);
  const out: Span[] = [];
  for (const start of sorted) {
    const last = out[out.length - 1];
    if (last && start.start <= last.end + EPS) last.end = Math.max(last.end, start.end);
    else out.push(start);
  }
  return out;
}

export function keptSpans(project: Project): Span[] {
  const { start, end } = project.trim;
  const out: Span[] = [];
  let cursor = start;
  for (const cut of project.cuts) {
    if (cut.end <= start || cut.start >= end) continue;
    if (cut.start > cursor) out.push({ start: cursor, end: Math.min(cut.start, end) });
    cursor = Math.max(cursor, cut.end);
  }
  if (cursor < end) out.push({ start: cursor, end });
  return out.filter((seg) => seg.end - seg.start > EPS);
}

export function outputDuration(project: Project): number {
  return toOutputTime(project, project.trim.end);
}

export function toOutputTime(project: Project, time: number): number {
  const end = Math.min(project.trim.end, time);
  let cursor = project.trim.start;
  let kept = 0;
  for (const cut of project.cuts) {
    if (cut.start >= end) break;
    kept += Math.max(0, cut.start - cursor);
    cursor = Math.max(cursor, cut.end);
  }
  return (kept + Math.max(0, end - cursor)) / project.speed;
}

export function inCut(project: Project, time: number): Span | null {
  return project.cuts.find((cut) => time >= cut.start - EPS && time < cut.end - EPS) ?? null;
}

export function segments(project: Project, duration: number): Span[] {
  const marks = [0, ...project.splits.filter((time) => time > 0 && time < duration), duration];
  const out: Span[] = [];
  for (let index = 0; index < marks.length - 1; index++) out.push({ start: marks[index] ?? 0, end: marks[index + 1] ?? duration });
  return out;
}

function firstPositive(values: readonly (number | undefined)[], fallback: number): number {
  return values.find((value): value is number => value !== undefined && value > 0) ?? fallback;
}

export function sourceSize(info: MediaInfo | null, video: HTMLVideoElement | null): Size {
  const width = firstPositive([info?.width, video?.videoWidth], 1920);
  const height = firstPositive([info?.height, video?.videoHeight], 1080);
  return { w: width, h: height };
}

export function cropRect(project: Project): Rect {
  return project.crop ?? FULL;
}

export function clearOutputAspect(project: Project): void {
  const output = project.output;
  if (output.aspect?.[0] === 9 && output.aspect[1] === 16 && output.height === 1920) output.height = null;
  output.aspect = null;
}

export function outputSize(project: Project, src: Size): Size {
  const crop = project.crop;
  const cw = crop ? Math.min(evenSize(crop.w * src.w), Math.max(2, src.w - (src.w % 2))) : src.w;
  const ch = crop ? Math.min(evenSize(crop.h * src.h), Math.max(2, src.h - (src.h % 2))) : src.h;
  const height = evenSize(project.output.height ?? ch);
  const [wide, high] = project.output.aspect ?? [cw, ch];
  return { w: evenSize(height * (wide / high)), h: height };
}

export function presetCrop(ratio: Ratio | null, src: Size, around: Rect | null): Rect | null {
  if (!ratio) return null;
  const srcAspect = src.w / src.h;
  const want = ratio[0] / ratio[1];
  let width = 1;
  let height = 1;
  if (want < srcAspect) width = want / srcAspect;
  else height = srcAspect / want;
  const cx = around ? around.x + around.w / 2 : 0.5;
  const cy = around ? around.y + around.h / 2 : 0.5;
  return {
    x: Math.min(1 - width, Math.max(0, cx - width / 2)),
    y: Math.min(1 - height, Math.max(0, cy - height / 2)),
    w: width,
    h: height,
  };
}

const KNOWN_RATIOS: readonly Ratio[] = [
  [16, 9],
  [9, 16],
  [1, 1],
  [4, 5],
];

export function cropRatioOf(project: Project, src: Size): Ratio | "free" | null {
  if (!project.crop) return null;
  const ratio = (project.crop.w * src.w) / (project.crop.h * src.h);
  for (const [first, box] of KNOWN_RATIOS) {
    if (Math.abs(ratio - first / box) < 0.01) return [first, box];
  }
  return "free";
}

export function ease(kind: Ease, url: number): number {
  if (kind === "hold") return 0;
  if (kind === "linear") return url;
  return url * url * (3 - 2 * url);
}

function afterZoomTime(project: Project, time: number): number {
  let low = 0;
  let high = project.zoom.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    const key = project.zoom[middle];
    if (key && toOutputTime(project, key.t) < time + EPS) low = middle + 1;
    else high = middle;
  }
  return low;
}

export function zoomAt(project: Project, time: number): Rect {
  const keys = project.zoom;
  if (keys.length < 2) return keys[0]?.rect ?? FULL;
  const position = toOutputTime(project, time);
  const index = afterZoomTime(project, position);
  const before = keys[index - 1];
  const next = keys[index];
  if (!next) return before?.rect ?? FULL;
  const end = toOutputTime(project, next.t);
  const after = keys[afterZoomTime(project, end) - 1] ?? next;
  if (!before) return after.rect;
  const start = toOutputTime(project, before.t);
  const fraction = ease(before.ease, Math.max(0, (position - start) / (end - start)));
  const mix = (from: number, to: number) => from + (to - from) * fraction;
  return {
    x: mix(before.rect.x, after.rect.x),
    y: mix(before.rect.y, after.rect.y),
    w: mix(before.rect.w, after.rect.w),
    h: mix(before.rect.h, after.rect.h),
  };
}

export function viewRect(project: Project, time: number): Rect {
  const crop = cropRect(project);
  const box = zoomAt(project, time);
  return { x: crop.x + box.x * crop.w, y: crop.y + box.y * crop.h, w: box.w * crop.w, h: box.h * crop.h };
}

export function textAlpha(project: Project, layer: TextLayer, time: number): number {
  if (!layer.text || time < layer.start || time >= layer.end) return 0;
  if (!layer.fade_in && !layer.fade_out) return 1;
  const start = toOutputTime(project, layer.start);
  const end = toOutputTime(project, layer.end);
  const half = (end - start) / 2;
  if (half <= 0) return 0;
  const now = toOutputTime(project, time);
  const fadeIn = layer.fade_in > 0 ? (now - start) / Math.min(half, layer.fade_in) : 1;
  const fadeOut = layer.fade_out > 0 ? (end - now) / Math.min(half, layer.fade_out) : 1;
  return Math.max(0, Math.min(1, fadeIn, fadeOut));
}

export function fadeAlpha(project: Project, time: number): number {
  const total = outputDuration(project);
  const opt = toOutputTime(project, time);
  let first = 1;
  if (project.fade_in > 0) first = Math.min(first, opt / project.fade_in);
  if (project.fade_out > 0) first = Math.min(first, (total - opt) / project.fade_out);
  return Math.max(0, Math.min(1, first));
}

export function toSaved(project: Project): Project {
  const copy = structuredClone(project);
  copy.texts = copy.texts.filter((layer) => layer.text.trim());
  return copy;
}

export class History {
  undoStack: string[] = [];
  redoStack: string[] = [];
  limit: number;
  lastKey: string | null = null;
  lastAt = 0;

  constructor(limit = 200) {
    this.limit = limit;
  }

  isGrouping(key: string | null): boolean {
    return Boolean(key && key === this.lastKey && performance.now() - this.lastAt < 1200);
  }

  touch(key: string | null): void {
    if (key && key === this.lastKey) this.lastAt = performance.now();
  }

  record(snapshot: string, key: string | null): void {
    const now = performance.now();
    if (key && key === this.lastKey && now - this.lastAt < 1200) {
      this.lastAt = now;
      return;
    }
    this.undoStack.push(snapshot);
    if (this.undoStack.length > this.limit) this.undoStack.shift();
    this.redoStack.length = 0;
    this.lastKey = key;
    this.lastAt = now;
  }

  undo(current: string): string | null {
    if (!this.undoStack.length) return null;
    this.redoStack.push(current);
    this.lastKey = null;
    return this.undoStack.pop() ?? null;
  }

  redo(current: string): string | null {
    if (!this.redoStack.length) return null;
    this.undoStack.push(current);
    this.lastKey = null;
    return this.redoStack.pop() ?? null;
  }

  get canUndo(): boolean {
    return this.undoStack.length > 0;
  }

  get canRedo(): boolean {
    return this.redoStack.length > 0;
  }
}
