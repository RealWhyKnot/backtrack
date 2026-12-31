import type { MediaInfo } from "../shapes.ts";
import type { AudioEdit, Project } from "./model.ts";
import { isBoolean, isNumber, isRecord } from "../shape.ts";

export function hasMix(info: MediaInfo | null): boolean {
  return !!info && info.audio.length > 1 && /mix/i.test(info.audio[0]?.title ?? "");
}

function inactive(index: number, isSeparate: boolean): boolean {
  return isSeparate ? index === 0 : index > 0;
}

export function defaultAudio(info: MediaInfo | null, isSeparate = false): AudioEdit[] {
  const tracks = info ? info.audio : [];
  const isMixFirst = hasMix(info);
  return tracks.map((stream, index) => ({ index: stream.index, volume: 1, mute: isMixFirst && inactive(index, isSeparate) }));
}

export function readMix(saved: Record<string, unknown>, info: MediaInfo | null): Pick<Project, "audio" | "separate_audio"> {
  const known = new Map<number, Record<string, unknown>>();
  const list = saved["audio"];
  if (Array.isArray(list)) {
    for (const item of list) {
      if (!isRecord(item)) continue;
      const index = item["index"];
      if (isNumber(index) && Number.isSafeInteger(index) && index >= 0 && index <= 0xffffffff) known.set(index, item);
    }
  }
  const separate = saved["separate_audio"];
  const audio: AudioEdit[] = info ? defaultAudio(info, separate === true) : [...known.keys()].map((index) => ({ index, volume: 1, mute: false }));
  for (const track of audio) {
    const entry = known.get(track.index);
    if (!entry) continue;
    const volume = entry["volume"];
    if (isNumber(volume) && Number.isFinite(volume)) track.volume = Math.min(4, Math.max(0, volume));
    if (isBoolean(entry["mute"])) track.mute = entry["mute"];
    if (track.mute && entry["keep_muted"] === true) track.keep_muted = true;
  }
  if (!info) return { audio, separate_audio: separate === true };
  if (!hasMix(info)) return { audio, separate_audio: false };
  const wasSeparate = audio[0]?.mute === true && audio.slice(1).some((track) => !track.mute);
  const isSeparate = isBoolean(separate) ? separate : wasSeparate;
  for (const [index, track] of audio.entries()) {
    if (inactive(index, isSeparate)) track.mute = true;
    else delete track.keep_muted;
  }
  return { audio, separate_audio: isSeparate };
}

export function visibleAudio(project: Project, info: MediaInfo | null): AudioEdit[] {
  if (!info) return [];
  if (!hasMix(info)) return project.audio;
  return project.separate_audio ? project.audio.slice(1) : project.audio.slice(0, 1);
}

export function trackName(info: MediaInfo | null, edit: AudioEdit, index: number): string {
  const direct = info?.audio[index];
  const stream = direct?.index === edit.index ? direct : info?.audio.find((item) => item.index === edit.index);
  const title = stream?.title.trim();
  if (title) return title;
  return `Track ${index + 1}`;
}

export function setMixMode(project: Project, isSeparate: boolean): void {
  if (project.separate_audio === isSeparate) return;
  project.separate_audio = isSeparate;
  for (const [index, track] of project.audio.entries()) {
    if (inactive(index, isSeparate)) {
      if (track.mute) track.keep_muted = true;
      track.mute = true;
    } else {
      track.mute = track.keep_muted === true;
      delete track.keep_muted;
    }
  }
}
