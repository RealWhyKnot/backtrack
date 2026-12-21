import { clear, elem, fmtBytes, fmtDuration } from "../dom.ts";
import type { ExportOptionsResponse, MediaInfo } from "../shapes.ts";
import { exportFps, exportSize, isAudioFormat, videoCodec } from "./export-format.ts";
import { CODECS, estimateBytes } from "./export-presets.ts";
import { outputDuration, type Project, type Size } from "./model.ts";

const NO_SOUND = "This clip has no sound to save. Turn a track back on or pick a video format.";
const TOO_SMALL = "That's very small for this length. Expect a blurry video, or trim it shorter.";

function hasSound(pr: Project, info: MediaInfo): boolean {
  const streams = info.audio.length;
  if (!streams) return false;
  return !pr.audio.length || pr.audio.some((track) => !track.mute && track.volume > 0 && track.index < streams);
}

export function fillSummary(summary: HTMLElement, pr: Project, info: MediaInfo | null, src: Size, isFast: boolean): { isSilent: boolean } {
  const out = pr.output;
  const isAudio = isAudioFormat(out.format);
  const target = videoCodec(out) ? out.target_mb : null;
  const size = exportSize(pr, src);
  const seconds = outputDuration(pr);
  const bytes = estimateBytes(pr, info, size, seconds);
  const fps = exportFps(out, info?.fps ?? null);
  clear(summary).append(
    ...(isAudio
      ? [elem("b", { class: "num" }, fmtDuration(seconds))]
      : [elem("b", { class: "num" }, `${size.w} × ${size.h}`), fps ? ` · ${fps} fps` : "", ` · ${fmtDuration(seconds)}`]),
    isFast ? "" : target ? ` · up to ${target} MB` : bytes === null ? "" : ` · about ${fmtBytes(bytes)}`
  );
  if (target && (target * 8 * 1024 * 1024) / Math.max(1, seconds) / 1000 < 500) {
    summary.append(elem("div", { class: "error-text size-warn" }, TOO_SMALL));
  }
  const isSilent = isAudio && info !== null && !hasSound(pr, info);
  if (isSilent) summary.append(elem("div", { class: "error-text size-warn" }, NO_SOUND));
  return { isSilent };
}

export function encoderNote(
  opts: ExportOptionsResponse | null,
  output: Project["output"],
  hasOptionsFailed: boolean
): { note: string; isCodecMissing: boolean } {
  const codec = videoCodec(output);
  const forCodec = opts ? opts.encoders.filter((enc) => enc.codec === codec) : [];
  const isCodecMissing = opts !== null && codec !== null && !forCodec.length;
  if (isCodecMissing) return { note: "Your ffmpeg can't make this format. Pick another one.", isCodecMissing };
  if (codec && opts && output.device === "gpu" && !forCodec.some((enc) => enc.hardware))
    return { note: "Your graphics card can't make this format, so the processor will do it.", isCodecMissing };
  if (codec && !opts && !hasOptionsFailed) return { note: "Checking which formats your ffmpeg can make.", isCodecMissing };
  return { note: "", isCodecMissing };
}

export function codecNoteOf(output: Project["output"]): string {
  return CODECS.find((clip) => clip.value === videoCodec(output))?.note ?? "";
}

export function fastHelpText(canFast: boolean, hasOptions: boolean, isFast: boolean): string {
  if (!canFast) return hasOptions ? "Only works on MP4 files where you've just trimmed the start and end." : "";
  const base = "Copies the video as it is, so it's done in seconds. The start moves to the nearest keyframe.";
  return isFast ? `${base} Turn this off to change the format, quality or size.` : base;
}
