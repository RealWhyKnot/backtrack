import type { PerfEventKind } from "./shapes.ts";
import type { Phase } from "./format.ts";

export type Palette = {
  stage: string;
  panel: string;
  raise: string;
  line: string;
  line2: string;
  text: string;
  dim: string;
  faint: string;
  accent: string;
  good: string;
  warn: string;
  bad: string;
  rec: string;
};

export type Colors = {
  c: Palette;
  kind: ReadonlyMap<string, string>;
  phase: Record<Phase, string>;
};

export function readColors(): Colors {
  const css = getComputedStyle(document.documentElement);
  const pick = (name: string, fallback: string): string => css.getPropertyValue(name).trim() || fallback;
  const palette: Palette = {
    stage: pick("--stage", "#050608"),
    panel: pick("--panel", "#11141b"),
    raise: pick("--raise", "#171b24"),
    line: pick("--line", "#292f3b"),
    line2: pick("--line-2", "#3e4858"),
    text: pick("--text", "#edf2f7"),
    dim: pick("--dim", "#a0adbe"),
    faint: pick("--faint", "#8290a2"),
    accent: pick("--accent", "#38bdf8"),
    good: pick("--good", "#52b983"),
    warn: pick("--warn", "#f5b041"),
    bad: pick("--bad", "#e25b5b"),
    rec: pick("--rec", "#ff4d5e"),
  };
  return {
    c: palette,
    kind: new Map(
      Object.entries({
        recording_profile: palette.rec,
        idle_profile: palette.dim,
        trim: palette.good,
        session_start: palette.rec,
        session_stop: palette.dim,
        buffer_open: palette.accent,
        buffer_release: palette.warn,
        linger_start: palette.warn,
        paused: palette.dim,
        resumed: palette.accent,
        saved: palette.good,
        save_failed: palette.bad,
      } satisfies Record<PerfEventKind, string>)
    ),
    phase: {
      recording: palette.rec,
      paused: palette.dim,
      linger: palette.warn,
      holding: palette.warn,
      idle: palette.faint,
      off: palette.faint,
      waiting: palette.faint,
    },
  };
}

export function kindColor(colors: Colors, kind: string): string {
  return colors.kind.get(kind) ?? colors.c.dim;
}
