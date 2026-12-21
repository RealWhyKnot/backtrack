import { bitrate, elem } from "../dom.ts";
import type { MediaInfo } from "../shapes.ts";
import { audioBytes, videoCodec } from "./export-format.ts";
import type { Project, Size } from "./model.ts";

export const PRESETS = [
  { value: "source", label: "Same as source" },
  { value: "1080p", label: "1080p" },
  { value: "720p", label: "720p" },
  { value: "vertical", label: "Vertical 9:16" },
  { value: "discord", label: "Discord 10 MB" },
] as const;

export type Preset = (typeof PRESETS)[number]["value"];

export const CODECS = [
  { value: "h264", label: "H.264", note: "Plays everywhere" },
  { value: "hevc", label: "HEVC", note: "Smaller files" },
  { value: "av1", label: "AV1", note: "Smallest, newer players only" },
] as const;

export function presetOf(output: Project["output"]): Preset {
  if (output.target_mb) return "discord";
  if (output.aspect?.[0] === 9 && output.aspect[1] === 16) return "vertical";
  if (output.height === 1080) return "1080p";
  if (output.height === 720) return "720p";
  return "source";
}

export function estimateBytes(project: Project, info: MediaInfo | null, size: Size, seconds: number): number | null {
  const sound = audioBytes(project.output, seconds);
  if (sound !== null) return sound;
  const codec = videoCodec(project.output);
  if (codec === null) return null;
  if (project.output.target_mb) return project.output.target_mb * 1024 * 1024;
  const rate = bitrate(project.output.quality, size.w, size.h, project.output.fps ?? info?.fps ?? 60, codec !== "h264");
  const audio = project.audio.filter((track) => !track.mute).length ? 160000 : 0;
  return ((rate + audio) / 8) * seconds;
}

export function row(label: string, control: HTMLElement): HTMLDivElement {
  return elem("div", { class: "prop" }, elem("div", { class: "label" }, label), control);
}

export function footerOf(dlg: HTMLDialogElement): HTMLElement {
  const footer = dlg.querySelector(".dlg-foot");
  if (!(footer instanceof HTMLElement)) throw new Error("The export dialog has no footer");
  return footer;
}
