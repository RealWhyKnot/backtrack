import { clamp } from "../dom.ts";
import { segments, EPS } from "./model.ts";
import { HANDLE_PX, SNAP_PX, lanesFor, textRowsOf } from "./timeline-scene.ts";
import type { Scene } from "./timeline-scene.ts";

export type TrimSide = "start" | "end";

export type TextEdge = "start" | "end" | "move";

export type Hit =
  | { kind: "trim"; which: TrimSide }
  | { kind: "split"; t: number }
  | { kind: "marker"; t: number }
  | { kind: "cut"; index: number }
  | { kind: "segment"; start: number; end: number }
  | { kind: "zoom"; t: number }
  | { kind: "text"; id: string; edge: TextEdge };

export type TimelinePoint = { px: number; py: number; t: number };

export type SnapSkip = { trim?: TrimSide; zoomT?: number; textId?: string; audioIndex?: number; playhead?: boolean; quiet?: boolean };

export function hitAt(scene: Scene, pt: TimelinePoint): Hit | null {
  const project = scene.ed.project;
  if (!project) throw new Error("The editor has no project yet");
  const dpr = lanesFor(scene);
  const { px, py } = pt;
  const scale = scene.dpr;
  if (py <= dpr.ruler) {
    let nearest = 10 * scale;
    let hit: Hit | null = null;
    for (const marker of project.markers) {
      const distance = Math.abs(scene.xAt(marker.t) - px);
      if (distance <= nearest) {
        hit = { kind: "marker", t: marker.t };
        nearest = distance;
      }
    }
    if (hit) return hit;
  }
  if (py >= dpr.main[0] - 4 * scale && py <= dpr.main[1] + 4 * scale) {
    const sx = scene.xAt(project.trim.start);
    const ex = scene.xAt(project.trim.end);
    if (px >= sx - 2 * scale && px <= sx + HANDLE_PX * scale + 2 * scale) return { kind: "trim", which: "start" };
    if (px >= ex - HANDLE_PX * scale - 2 * scale && px <= ex + 2 * scale) return { kind: "trim", which: "end" };
    for (const start of project.splits) if (Math.abs(scene.xAt(start) - px) <= 4 * scale) return { kind: "split", t: start };
    const time = pt.t;
    const ci = project.cuts.findIndex((cut) => time >= cut.start && time < cut.end);
    if (ci >= 0) return { kind: "cut", index: ci };
    const seg = segments(project, scene.ed.duration).find((seg) => time >= seg.start && time < seg.end);
    if (seg) return { kind: "segment", start: seg.start, end: seg.end };
  }
  if (py >= dpr.zoom[0] - 2 * scale && py <= dpr.zoom[1] + 2 * scale) {
    const key = [...project.zoom].reverse().find((key) => Math.abs(scene.xAt(key.t) - px) <= 8 * scale);
    if (key) return { kind: "zoom", t: key.t };
  }
  if (py >= dpr.text[0] && py <= dpr.text[1]) {
    const rowH = (dpr.text[1] - dpr.text[0]) / 2;
    const row = py < dpr.text[0] + rowH ? 0 : 1;
    for (const res of textRowsOf(project).reverse()) {
      if (res.row !== row) continue;
      const x0 = scene.xAt(res.layer.start);
      const x1 = scene.xAt(res.layer.end);
      if (px < x0 - 4 * scale || px > x1 + 4 * scale) continue;
      if (Math.abs(px - x0) <= 6 * scale) return { kind: "text", id: res.layer.id, edge: "start" };
      if (Math.abs(px - x1) <= 6 * scale) return { kind: "text", id: res.layer.id, edge: "end" };
      return { kind: "text", id: res.layer.id, edge: "move" };
    }
  }
  return null;
}

function snapTargets(scene: Scene, skip: SnapSkip): number[] {
  const project = scene.ed.project;
  if (!project) throw new Error("The editor has no project yet");
  const out = [0, scene.ed.duration, ...project.splits];
  for (const marker of project.markers) out.push(marker.t);
  if (skip.trim !== "start") out.push(project.trim.start);
  if (skip.trim !== "end") out.push(project.trim.end);
  for (const key of project.zoom) if (skip.zoomT === undefined || Math.abs(key.t - skip.zoomT) > EPS) out.push(key.t);
  for (const cut of project.cuts) out.push(cut.start, cut.end);
  for (const layer of project.texts) if (layer.id !== skip.textId) out.push(layer.start, layer.end);
  for (const [index, range] of project.audio_ranges.entries()) if (index !== skip.audioIndex) out.push(range.start, range.end);
  if (!skip.playhead) out.push(scene.ed.time());
  return out;
}

function quietSpot(scene: Scene, peaks: readonly number[], time: number, tol: number): number | null {
  const count = peaks.length;
  if (!count) return null;
  const dur = scene.ed.duration;
  const win = tol * 1.5;
  const i0 = clamp(Math.floor(((time - win) / dur) * count), 0, count - 1);
  const i1 = clamp(Math.ceil(((time + win) / dur) * count), 0, count - 1);
  let low = Infinity;
  let at = -1;
  for (let index = i0; index <= i1; index++) {
    const value = peaks[index] ?? 0;
    if (value < low) {
      low = value;
      at = index;
    }
  }
  if (at >= 0 && low < 0.06) {
    const here = peaks[clamp(Math.round((time / dur) * count), 0, count - 1)] ?? 0;
    if (here > low + 0.08) return ((at + 0.5) / count) * dur;
  }
  return null;
}

export function snapTime(scene: Scene, time: number, event: { altKey: boolean } | undefined, skip: SnapSkip = {}): number {
  if (!scene.ed.snapOn || event?.altKey) return time;
  const tol = (SNAP_PX * scene.dpr * (scene.view.end - scene.view.start)) / scene.canvas.width;
  let best = time;
  let bestD = tol;
  for (const target of snapTargets(scene, skip)) {
    const dd = Math.abs(target - time);
    if (dd < bestD) {
      bestD = dd;
      best = target;
    }
  }
  const isQuiet = !!skip.quiet;
  if (best === time && isQuiet && scene.peaks && scene.ed.snapQuiet) {
    const spot = quietSpot(scene, scene.peaks, time, tol);
    if (spot !== null) best = spot;
  }
  return best;
}
