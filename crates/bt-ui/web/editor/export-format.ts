import type { Quality } from "../dom.ts";
import { outputSize, type Codec, type Format, type Output, type Project, type Size } from "./model.ts";

export const FORMATS = [
  { value: "mp4", label: "MP4" },
  { value: "webm", label: "WebM" },
  { value: "gif", label: "GIF" },
  { value: "mp3", label: "MP3" },
  { value: "wav", label: "WAV" },
] as const satisfies readonly { value: Format; label: string }[];

const EXTENSIONS = {
  mp4: ["mp4", "m4v", "mov"],
  webm: ["webm"],
  gif: ["gif"],
  mp3: ["mp3"],
  wav: ["wav"],
} as const satisfies Record<Format, readonly string[]>;

const GIF_LIMITS = {
  low: { fps: 10, height: 360 },
  medium: { fps: 15, height: 480 },
  high: { fps: 20, height: 540 },
  ultra: { fps: 25, height: 720 },
} as const satisfies Record<Quality, { fps: number; height: number }>;

const MP3_KBPS = { low: 115, medium: 165, high: 190, ultra: 245 } as const satisfies Record<Quality, number>;
const WAV_BYTES_PER_SECOND = 48000 * 2 * 2;

export function isAudioFormat(format: Format): boolean {
  return format === "mp3" || format === "wav";
}

export function videoCodec(output: Output): Codec | null {
  if (output.format === "mp4") return output.codec;
  if (output.format === "webm") return "av1";
  return null;
}

export function formatNote(output: Output): string {
  switch (output.format) {
    case "webm":
      return "AV1 video with Opus sound, made for web pages.";
    case "gif": {
      const limit = GIF_LIMITS[output.quality];
      return `No sound. Kept to ${limit.fps} fps and ${limit.height}p so it stays small.`;
    }
    case "mp3":
      return "Just the sound, at a size that's easy to share.";
    case "wav":
      return "Just the sound, uncompressed.";
    case "mp4":
      return "";
  }
}

function extensionOf(path: string): string {
  const name = path.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

export function formatOfPath(path: string): Format | null {
  return FORMATS.find((format) => fitsFormat(path, format.value))?.value ?? null;
}

export function fitsFormat(path: string, format: Format): boolean {
  const allowed: readonly string[] = EXTENSIONS[format];
  return allowed.includes(extensionOf(path));
}

export function wrongExtension(format: Format): string {
  const dotted = EXTENSIONS[format].map((ext) => `.${ext}`);
  const last = dotted.pop() ?? "";
  return `End the file name with ${dotted.length ? `${dotted.join(", ")} or ${last}` : last}.`;
}

export function withExtension(path: string, format: Format): string {
  if (!path || fitsFormat(path, format)) return path;
  const ext = extensionOf(path);
  const base = ext ? path.slice(0, -(ext.length + 1)) : path;
  return `${base}.${EXTENSIONS[format][0]}`;
}

export function exportSize(project: Project, src: Size): Size {
  const size = outputSize(project, src);
  if (project.output.format !== "gif") return size;
  const cap = GIF_LIMITS[project.output.quality].height;
  return size.h <= cap ? size : outputSize({ ...project, output: { ...project.output, height: cap } }, src);
}

export function exportFps(output: Output, sourceFps: number | null): number | null {
  const fps = output.fps ?? (sourceFps ? Math.round(sourceFps) : null);
  if (output.format !== "gif") return fps;
  const cap = GIF_LIMITS[output.quality].fps;
  return fps === null ? cap : Math.min(fps, cap);
}

export function audioBytes(output: Output, seconds: number): number | null {
  if (output.format === "mp3") return ((MP3_KBPS[output.quality] * 1000) / 8) * seconds;
  if (output.format === "wav") return WAV_BYTES_PER_SECOND * seconds;
  return null;
}
