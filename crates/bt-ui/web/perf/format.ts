import { fmtBytes, pad2 } from "../dom.ts";
import type { AdapterMemory, PerfEvent, PerfEventKind, PerfResponse } from "./shapes.ts";

export const MB = 1048576;

export const FONT = "12px 'Cascadia Mono', Consolas, monospace";

export const PHASE_TEXT = {
  recording: "Recording",
  paused: "Paused",
  linger: "Keeping buffer",
  holding: "Holding buffer",
  idle: "Idle",
  off: "Recorder off",
  waiting: "Waiting\u2026",
} as const;

export type Phase = keyof typeof PHASE_TEXT;

const PLAIN_EVENT_TEXT = {
  recording_profile: "Switched to recording priority",
  idle_profile: "Switched to idle priority",
  session_stop: "Stopped recording",
  buffer_release: "Released replay buffer",
  linger_start: "Game closed, keeping buffer",
  paused: "Paused",
  resumed: "Resumed",
  save_failed: "Couldn't save clip",
} as const satisfies Partial<Record<PerfEventKind, string>>;

const PLAIN_EVENT_MAP: ReadonlyMap<string, string> = new Map(Object.entries(PLAIN_EVENT_TEXT));

export function num(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) ? value : 0;
}

export function eventMessage(err: PerfEvent): string {
  switch (err.kind) {
    case "session_start":
      return err.detail ? `Started recording ${err.detail}` : "Started recording";
    case "saved":
      return err.detail ? `Saved clip (${err.detail})` : "Saved clip";
    case "buffer_open":
      if (err.detail === "memory") return "Opened buffer in memory";
      if (err.detail === "disk") return "Opened buffer on disk";
      return "Opened buffer";
    case "trim":
      return err.before !== undefined && err.after !== undefined
        ? `Freed memory (${fmtBytes(num(err.before))} to ${fmtBytes(num(err.after))})`
        : "Freed memory";
    default: {
      const label = PLAIN_EVENT_MAP.get(err.kind);
      if (label) return label;
      return err.detail ? `${err.kind} (${err.detail})` : err.kind;
    }
  }
}

export function phaseOf(body: PerfResponse): Phase {
  if (!body.running) return "off";
  if (body.status?.state === "paused") return "paused";
  const res = body.recorder;
  if (!res) return "waiting";
  const lastMark = res.events.findLast((err) => err.kind === "paused" || err.kind === "resumed");
  if (lastMark?.kind === "paused") return "paused";
  if (res.encoder) return "recording";
  if (res.linger && res.linger.until_ms > body.at_ms) return "linger";
  if (res.buffer) return "holding";
  return "idle";
}

export function captureFormat(width: number, height: number, fps: number): string {
  const size = width > 0 && height > 0 ? `${width} × ${height}` : "";
  const speed = fps > 0 ? `${fps} FPS` : "";
  return size && speed ? `${size} at ${speed}` : size || speed;
}

export function videoFormat(width: number, height: number, fps: number): string {
  const size = width > 0 && height > 0 ? `${width} × ${height}` : "";
  const speed = fps > 0 ? `${fps} FPS` : "";
  return size && speed ? `${size}, ${speed}` : size || speed;
}

export function primaryAdapter(adapters: readonly AdapterMemory[]): AdapterMemory | null {
  let best: AdapterMemory | null = null;
  let bestUsage = -1;
  for (const first of adapters) {
    const usage = num(first.local_usage);
    if (!best || usage > bestUsage || (usage === bestUsage && !first.integrated && best.integrated)) {
      best = first;
      bestUsage = usage;
    }
  }
  return best;
}

export function niceCeil(value: number): number {
  if (!(value > 0)) return 64 * MB;
  const exp = Math.pow(2, Math.ceil(Math.log2(value / MB)));
  const steps = [1, 1.25, 1.5, 2].map((start) => (exp / 2) * start * MB);
  return steps.find((start) => start >= value) ?? exp * MB;
}

export function clock(ms: number): string {
  const delta = new Date(ms);
  if (!Number.isFinite(delta.getTime())) return "--:--:--";
  return `${pad2(delta.getHours())}:${pad2(delta.getMinutes())}:${pad2(delta.getSeconds())}`;
}

export function rate(bytesPerSecond: number): string {
  return `${fmtBytes(bytesPerSecond)}/s`;
}

const AXIS_UNITS = ["KB", "MB", "GB", "TB"] as const;

export function axisBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 KB";
  let value = bytes / 1024;
  let index = 0;
  while (value >= 1000 && index < AXIS_UNITS.length - 1) {
    value /= 1024;
    index++;
  }
  if (value >= 10 || index === 0) return `${Math.round(value)} ${AXIS_UNITS[index] ?? ""}`;
  const rounded = Math.round(value * 10) / 10;
  return `${Number.isInteger(rounded) ? rounded : rounded.toFixed(1)} ${AXIS_UNITS[index] ?? ""}`;
}

export function alpha(color: string, first: number): string {
  const hex = /^#([0-9a-f]{6})$/i.exec(color)?.[1];
  if (hex === undefined) return color;
  const count = parseInt(hex, 16);
  return `rgba(${(count >> 16) & 255}, ${(count >> 8) & 255}, ${count & 255}, ${first})`;
}

export function fitText(ctx: CanvasRenderingContext2D, text: string, width: number): string {
  if (width <= 0) return "";
  if (ctx.measureText(text).width <= width) return text;
  let lo = 0;
  let hi = text.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (ctx.measureText(text.slice(0, mid) + "...").width <= width) lo = mid;
    else hi = mid - 1;
  }
  return lo > 0 ? text.slice(0, lo) + "..." : "";
}
