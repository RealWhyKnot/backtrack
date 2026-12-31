import { clamp, toast } from "../dom.ts";
import { isNumber, object, optional, type Infer } from "../shape.ts";
import type { EditorHost } from "./host.ts";
import type { AudioEdit, Project, Span } from "./model.ts";
import { markedSpan } from "./selection.ts";

const fields = { track: isNumber, start: isNumber, end: isNumber, volume: isNumber };
const isSavedRange = object({ ...fields, fade_down: optional(isNumber), fade_up: optional(isNumber) });
export const isAudioRange = object({ ...fields, fade_down: isNumber, fade_up: isNumber });
export type AudioRange = Infer<typeof isAudioRange>;
export const MAX_AUDIO_RANGES = 500;
export const MIN_AUDIO_SPAN = 0.01;

type Position = Pick<AudioRange, "track" | "start">;

function compare(left: Position, right: Position): number {
  return left.track - right.track || left.start - right.start;
}

export function readAudioRanges(value: unknown, tracks: readonly AudioEdit[], duration: number): AudioRange[] {
  if (!Array.isArray(value)) return [];
  const known = new Set(tracks.map((track) => track.index));
  const valid = value
    .filter(isSavedRange)
    .filter(
      (range) =>
        known.has(range.track) &&
        Number.isFinite(range.start) &&
        Number.isFinite(range.end) &&
        range.start < duration &&
        range.end > 0 &&
        range.end > range.start &&
        range.volume >= 0 &&
        range.volume <= 1
    );
  const ranges: AudioRange[] = [];
  for (const range of valid.sort(compare)) {
    const last = ranges.at(-1);
    const start = Math.max(last?.track === range.track ? last.end : 0, range.start);
    const end = Math.min(range.end, duration);
    if (end <= start) continue;
    const fade = (value: number | undefined, limit: number) => (value !== undefined && Number.isFinite(value) ? clamp(value, 0, limit) : 0);
    const down = fade(range.fade_down, end - start);
    const up = fade(range.fade_up, end - start - down);
    ranges.push({ track: range.track, start, end, volume: range.volume, fade_down: down, fade_up: up });
  }
  return ranges;
}

export function rangeAt(ranges: readonly AudioRange[], track: number, time: number): number {
  let lo = 0;
  let hi = ranges.length;
  while (lo < hi) {
    const mid = Math.floor((lo + hi) / 2);
    const range = ranges[mid];
    if (range && (range.track < track || (range.track === track && range.end <= time))) lo = mid + 1;
    else hi = mid;
  }
  const range = ranges[lo];
  return range?.track === track && range.start <= time ? lo : -1;
}

export function trackLevel(project: Project, track: AudioEdit, time: number, solo: number | null): number {
  if (track.mute || (solo !== null && solo !== track.index)) return 0;
  const range = project.audio_ranges[rangeAt(project.audio_ranges, track.index, time)];
  if (!range) return track.volume;
  const down = range.fade_down > 0 ? (time - range.start) / range.fade_down : 1;
  const up = range.fade_up > 0 ? (range.end - time) / range.fade_up : 1;
  return track.volume * (1 - (1 - range.volume) * Math.min(1, down, up));
}

export function resizeRange(range: AudioRange, start: number, end: number): AudioRange {
  const ratio = (end - start) / (range.end - range.start);
  return { ...range, start, end, fade_down: range.fade_down * ratio, fade_up: range.fade_up * ratio };
}

export function rangeLimits(project: Project, index: number, duration: number): Span {
  const ranges = project.audio_ranges;
  const track = ranges[index]?.track;
  const left = ranges[index - 1];
  const right = ranges[index + 1];
  return { start: left && left.track === track ? left.end : 0, end: right && right.track === track ? right.start : duration };
}

function addRange(ed: EditorHost, edit: AudioRange): void {
  const ranges = [...ed.project.audio_ranges];
  const overlap = ranges.findIndex((range) => range.track === edit.track && range.end > edit.start && range.start < edit.end);
  if (overlap >= 0) {
    toast("This overlaps another range on the same track.");
    return;
  }
  if (ranges.length >= MAX_AUDIO_RANGES) {
    toast(`A clip can have up to ${MAX_AUDIO_RANGES} audio ranges.`);
    return;
  }
  ranges.push(edit);
  ranges.sort(compare);
  ed.edit(
    (project) => {
      project.audio_ranges = ranges;
    },
    null,
    { panel: false }
  );
  ed.select({ kind: "audio", index: ranges.indexOf(edit) });
}

export function copyRange(ed: EditorHost, range: AudioRange, track = range.track): void {
  ed.pause();
  if (track !== range.track) {
    addRange(ed, { ...range, track });
    return;
  }
  const start = ed.time();
  const end = start + (range.end - range.start);
  if (start < ed.project.trim.start || end > ed.project.trim.end + 1e-6) {
    toast("Move the playhead so the whole range fits.");
    return;
  }
  addRange(ed, resizeRange(range, start, Math.min(end, ed.project.trim.end)));
}

export function muteRange(ed: EditorHost, track: number, span: Span, fade: "out" | "in" | "flat" = "flat"): void {
  const start = clamp(span.start, 0, ed.duration);
  const end = clamp(span.end, 0, ed.duration);
  if (end - start < MIN_AUDIO_SPAN - 1e-6) {
    toast("Select at least 0.01 seconds.");
    return;
  }
  addRange(ed, { track, start, end, volume: 0, fade_down: fade === "out" ? end - start : 0, fade_up: fade === "in" ? end - start : 0 });
}

export function muteAtPlayhead(ed: EditorHost, track: number): void {
  ed.pause();
  const { trim, audio_ranges: ranges } = ed.project;
  const selected = markedSpan(ed);
  if (selected) {
    muteRange(ed, track, selected);
    return;
  }
  const at = clamp(ed.time(), trim.start, Math.max(trim.start, trim.end - MIN_AUDIO_SPAN));
  const index = rangeAt(ranges, track, at);
  if (index >= 0) {
    ed.select({ kind: "audio", index });
    ed.edit((project) => {
      const range = project.audio_ranges[index];
      if (range) {
        range.volume = 0;
        range.fade_down = 0;
        range.fade_up = 0;
      }
    });
    return;
  }
  const next = ranges.find((range) => range.track === track && range.start > at);
  const start = at;
  const end = Math.min(trim.end, start + 1, next?.start ?? trim.end);
  muteRange(ed, track, { start, end });
}
