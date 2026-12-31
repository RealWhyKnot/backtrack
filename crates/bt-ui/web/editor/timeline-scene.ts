import type { Filmstrip } from "./filmstrip.ts";
import type { Editor } from "./context.ts";
import type { Project } from "./model.ts";
import { EPS } from "./model.ts";

export const SNAP_PX = 7;
export const HANDLE_PX = 7;

export type TextLayer = Project["texts"][number];

export type View = { start: number; end: number };

export type Scene = {
  ed: Editor;
  canvas: HTMLCanvasElement;
  dpr: number;
  view: View;
  peaks: readonly number[] | null;
  colors: ReturnType<typeof timelineColors>;
  filmstrip: Filmstrip;
  xAt: (time: number) => number;
  timeAt: (px: number) => number;
};

export type Lanes = { ruler: number; main: [number, number]; zoom: [number, number]; text: [number, number] };

export type TextRow = { layer: TextLayer; row: number };

export function audioMode(scene: Scene): boolean {
  return scene.ed.tab === "audio" && !!scene.ed.info && !!scene.ed.project?.audio.length;
}

export function lanesFor(scene: Scene): Lanes {
  const height = scene.canvas.height;
  const dpr = scene.dpr;
  const ruler = Math.round(20 * dpr);
  const textH = Math.round(30 * dpr);
  const zoomH = Math.round(16 * dpr);
  const gap = Math.round(4 * dpr);
  const mainTop = ruler + gap;
  const mainBottom = audioMode(scene) ? height - gap : height - textH - zoomH - gap * 3;
  const zoomTop = mainBottom + gap;
  const textTop = zoomTop + zoomH + gap;
  return { ruler, main: [mainTop, mainBottom], zoom: [zoomTop, zoomTop + zoomH], text: [textTop, textTop + textH - gap] };
}

export function textRowsOf(project: Project): TextRow[] {
  const out: TextRow[] = [];
  const ends = [-Infinity, -Infinity];
  const sorted = [...project.texts].sort((first, layer) => first.start - layer.start);
  for (const layer of sorted) {
    let row = ends.findIndex((end) => layer.start >= end - EPS);
    if (row < 0) row = (ends[0] ?? 0) <= (ends[1] ?? 0) ? 0 : 1;
    ends[row] = layer.end;
    out.push({ layer, row });
  }
  return out;
}

export function timelineColors() {
  const style = getComputedStyle(document.documentElement);
  const token = (name: string): string => style.getPropertyValue(`--${name}`).trim();
  return {
    bg: token("timeline"),
    ruler: token("raise"),
    tick: token("line-2"),
    label: token("dim"),
    lane: token("panel"),
    laneLine: token("line"),
    seg: token("accent-bg"),
    segLine: token("accent-line"),
    segSel: token("accent"),
    wave: token("accent-strong"),
    out: token("timeline-shade"),
    cut: token("timeline-cut"),
    cutLine: token("bad-line"),
    cutSel: token("bad-text"),
    cutLabel: token("danger-text"),
    trim: token("warn"),
    grip: token("trim-grip"),
    split: token("text"),
    key: token("zoom-key"),
    keySel: token("warn"),
    keyLine: token("zoom-line"),
    text: token("text-track"),
    textLine: token("good"),
    textSel: token("text-selected"),
    textLabel: token("text-label"),
    head: token("accent"),
    headEdge: token("ice"),
    mono: token("font-mono"),
    body: token("font-body"),
  };
}
