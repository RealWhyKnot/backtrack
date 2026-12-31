import { fmtTime, clamp } from "../dom.ts";
import type { Selection } from "./host.ts";
import { segments, EPS } from "./model.ts";
import type { Project } from "./model.ts";
import { audioMode, HANDLE_PX, lanesFor, textRowsOf } from "./timeline-scene.ts";
import type { Lanes, Scene } from "./timeline-scene.ts";

const STEPS = [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600];
const LAST_STEP = 600;

type Pane = {
  ctx: CanvasRenderingContext2D;
  scene: Scene;
  p: Project;
  sel: Selection | null;
  lanes: Lanes;
  width: number;
  height: number;
  d: number;
};

export function roundRect(ctx: CanvasRenderingContext2D, posX: number, posY: number, width: number, hh: number, ratio: number): void {
  const rr = Math.min(ratio, width / 2, hh / 2);
  ctx.beginPath();
  ctx.moveTo(posX + rr, posY);
  ctx.arcTo(posX + width, posY, posX + width, posY + hh, rr);
  ctx.arcTo(posX + width, posY + hh, posX, posY + hh, rr);
  ctx.arcTo(posX, posY + hh, posX, posY, rr);
  ctx.arcTo(posX, posY, posX + width, posY, rr);
  ctx.closePath();
}

function drawRuler({ ctx, scene, lanes, width, height, d: delta }: Pane): void {
  ctx.fillStyle = scene.colors.bg;
  ctx.fillRect(0, 0, width, height);
  ctx.fillStyle = scene.colors.ruler;
  ctx.fillRect(0, 0, width, lanes.ruler);
  const { view } = scene;
  const span = view.end - view.start;
  const pps = width / span;
  const step = STEPS.find((start) => start * pps >= 80 * delta) ?? LAST_STEP;
  const minor = step / 5;
  ctx.strokeStyle = scene.colors.tick;
  ctx.lineWidth = 1;
  ctx.beginPath();
  for (let time = Math.floor(view.start / minor) * minor; time <= view.end + minor; time += minor) {
    const posX = Math.round(scene.xAt(time)) + 0.5;
    const isMajor = Math.abs(time / step - Math.round(time / step)) < 1e-6;
    ctx.moveTo(posX, isMajor ? lanes.ruler - 9 * delta : lanes.ruler - 4 * delta);
    ctx.lineTo(posX, lanes.ruler);
  }
  ctx.stroke();
  ctx.fillStyle = scene.colors.label;
  ctx.font = `${11 * delta}px ${scene.colors.mono}`;
  ctx.textBaseline = "middle";
  ctx.textAlign = "left";
  for (let time = Math.ceil(view.start / step) * step; time <= view.end; time += step) {
    const posX = scene.xAt(time);
    const label = fmtTime(time, step < 0.1 ? 2 : step < 1 ? 1 : 0);
    const start = Math.max(12 * delta, posX + 8 * delta);
    if (start + ctx.measureText(label).width < width) ctx.fillText(label, start, 8 * delta);
  }
}

function drawSegmentBorders({ ctx, scene, p: project, sel, lanes, width, d: delta }: Pane): void {
  const [mt, mb] = lanes.main;
  const mh = mb - mt;
  const ratio = 4 * delta;
  for (const seg of segments(project, scene.ed.duration)) {
    const x0 = scene.xAt(seg.start);
    const x1 = scene.xAt(seg.end);
    if (x1 < 0 || x0 > width) continue;
    roundRect(ctx, x0 + delta, mt, Math.max(1, x1 - x0 - 2 * delta), mh, ratio);
    const isSelected = sel?.kind === "segment" && Math.abs(sel.start - seg.start) < EPS && Math.abs(sel.end - seg.end) < EPS;
    ctx.strokeStyle = isSelected ? scene.colors.segSel : scene.colors.segLine;
    ctx.lineWidth = isSelected ? 2 * delta : delta;
    ctx.stroke();
  }
}

function drawSelection({ ctx, scene, sel, lanes, width, d: scale }: Pane): void {
  if (sel?.kind !== "range") return;
  const left = scene.xAt(sel.start);
  const right = scene.xAt(sel.end);
  const [top, bottom] = lanes.main;
  if (right < 0 || left > width) return;
  ctx.fillStyle = scene.colors.segSel;
  ctx.globalAlpha = 0.22;
  ctx.fillRect(left, top, right - left, bottom - top);
  ctx.globalAlpha = 1;
  ctx.strokeStyle = scene.colors.segSel;
  ctx.lineWidth = 2 * scale;
  ctx.strokeRect(left, top, right - left, bottom - top);
  const label = fmtTime(sel.end - sel.start);
  ctx.font = `600 ${12 * scale}px ${scene.colors.mono}`;
  const tagWidth = ctx.measureText(label).width + 12 * scale;
  const center = (Math.max(0, left) + Math.min(right, width)) / 2;
  if (Math.min(right, width) - Math.max(0, left) < tagWidth + 4 * scale) return;
  ctx.fillStyle = scene.colors.seg;
  ctx.fillRect(center - tagWidth / 2, top + 4 * scale, tagWidth, 20 * scale);
  ctx.fillStyle = scene.colors.headEdge;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(label, center, top + 14 * scale);
}

function drawWave({ ctx, scene, lanes, d: delta }: Pane): void {
  const peaks = audioMode(scene) ? null : scene.peaks;
  const [top, mb] = lanes.main;
  const bottom = Math.round(top + (mb - top) * (peaks?.length ? 0.6 : 1)) - 2 * delta;
  const hasFrames = scene.filmstrip.draw(ctx, scene, top + 2 * delta, bottom);
  if (!peaks?.length) return;
  drawPeaks(ctx, scene, peaks, hasFrames ? bottom : top, mb);
}

export function drawPeaks(ctx: CanvasRenderingContext2D, scene: Scene, peaks: readonly number[], mt: number, mb: number): void {
  const delta = scene.dpr;
  const width = scene.canvas.width;
  const mh = mb - mt;
  const count = peaks.length;
  const dur = scene.ed.duration;
  const mid = mt + mh / 2;
  const amp = mh / 2 - 2 * delta;
  const barW = Math.max(1, Math.round(delta * 1.5));
  ctx.fillStyle = scene.colors.wave;
  ctx.beginPath();
  for (let posX = 0; posX < width; posX += barW + 1) {
    const t0 = scene.timeAt(posX);
    const t1 = scene.timeAt(posX + barW);
    if (t1 < 0 || t0 > dur) continue;
    const i0 = clamp(Math.floor((t0 / dur) * count), 0, count - 1);
    const i1 = clamp(Math.ceil((t1 / dur) * count), i0 + 1, count);
    let value = 0;
    for (let index = i0; index < i1; index++) value = Math.max(value, peaks[index] ?? 0);
    const hh = Math.max(delta, value * amp);
    ctx.rect(posX, mid - hh, barW, hh * 2);
  }
  ctx.fill();
}

function drawOutside({ ctx, scene, p: project, lanes, width, height }: Pane): void {
  const shade = (t0: number, t1: number): void => {
    const x0 = Math.max(0, scene.xAt(t0));
    const x1 = Math.min(width, scene.xAt(t1));
    if (x1 > x0) ctx.fillRect(x0, lanes.ruler, x1 - x0, height - lanes.ruler);
  };
  ctx.fillStyle = scene.colors.out;
  shade(0, project.trim.start);
  shade(project.trim.end, scene.ed.duration);
}

function drawCuts({ ctx, scene, p: project, sel, lanes, width, d: delta }: Pane): void {
  const [mt, mb] = lanes.main;
  const mh = mb - mt;
  project.cuts.forEach((cut, index) => {
    const x0 = scene.xAt(cut.start);
    const x1 = scene.xAt(cut.end);
    if (x1 < 0 || x0 > width) return;
    ctx.save();
    ctx.beginPath();
    ctx.rect(x0, mt, x1 - x0, mh);
    ctx.clip();
    ctx.fillStyle = scene.colors.cut;
    ctx.fillRect(x0, mt, x1 - x0, mh);
    ctx.strokeStyle = scene.colors.cutLine;
    ctx.lineWidth = delta;
    ctx.beginPath();
    for (let posX = Math.max(0, x0) - mh; posX < Math.min(width, x1); posX += 8 * delta) {
      ctx.moveTo(posX, mb);
      ctx.lineTo(posX + mh, mt);
    }
    ctx.stroke();
    const isSelected = sel?.kind === "cut" && sel.index === index;
    ctx.strokeStyle = isSelected ? scene.colors.cutSel : scene.colors.cutLine;
    ctx.lineWidth = isSelected ? 2 * delta : delta;
    ctx.strokeRect(x0 + delta / 2, mt + delta / 2, x1 - x0 - delta, mh - delta);
    if (x1 - x0 > 40 * delta) {
      ctx.fillStyle = scene.colors.cutLabel;
      ctx.font = `${11 * delta}px ${scene.colors.body}`;
      ctx.textAlign = "center";
      ctx.fillText("Cut", (x0 + x1) / 2, mt + 10 * delta);
    }
    ctx.restore();
  });
}

function drawSplits({ ctx, scene, p: project, sel, lanes, width, d: delta }: Pane): void {
  const [mt, mb] = lanes.main;
  for (const start of project.splits) {
    const posX = Math.round(scene.xAt(start)) + 0.5;
    if (posX < 0 || posX > width) continue;
    const isSelected = sel?.kind === "split" && Math.abs(sel.t - start) < EPS;
    ctx.strokeStyle = isSelected ? scene.colors.segSel : scene.colors.split;
    ctx.lineWidth = (isSelected ? 2 : 1.5) * delta;
    ctx.beginPath();
    ctx.moveTo(posX, mt - 2 * delta);
    ctx.lineTo(posX, mb + 2 * delta);
    ctx.stroke();
  }
}

function drawMarkers({ ctx, scene, p: project, sel, lanes, width, d: delta }: Pane): void {
  const edge = lanes.ruler - delta;
  for (const marker of project.markers) {
    const pos = Math.round(scene.xAt(marker.t));
    if (pos < 0 || pos > width) continue;
    const isSelected = sel?.kind === "marker" && sel.t === marker.t;
    const size = (isSelected ? 8 : 6) * delta;
    const center = clamp(pos, size + delta, width - size - delta);
    ctx.lineWidth = (isSelected ? 2 : 1) * delta;
    ctx.strokeStyle = scene.colors.trim;
    ctx.beginPath();
    ctx.moveTo(pos, edge);
    ctx.lineTo(pos, lanes.main[1]);
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(center - size, 2 * delta);
    ctx.lineTo(center + size, 2 * delta);
    ctx.lineTo(center + size, edge - 5 * delta);
    ctx.lineTo(pos, edge);
    ctx.lineTo(center - size, edge - 5 * delta);
    ctx.closePath();
    ctx.fillStyle = scene.colors.trim;
    ctx.fill();
    ctx.strokeStyle = isSelected ? scene.colors.split : scene.colors.bg;
    ctx.stroke();
  }
}

function drawTrimHandles({ ctx, scene, p: project, lanes, d: delta }: Pane): void {
  const [mt, mb] = lanes.main;
  const mh = mb - mt;
  const handles = [
    { t: project.trim.start, side: 1 },
    { t: project.trim.end, side: -1 },
  ];
  for (const { t: time, side } of handles) {
    const posX = scene.xAt(time);
    ctx.fillStyle = scene.colors.trim;
    const width = HANDLE_PX * delta;
    const x0 = side > 0 ? posX : posX - width;
    roundRect(ctx, x0, mt - 2 * delta, width, mh + 4 * delta, 2 * delta);
    ctx.fill();
    ctx.strokeStyle = scene.colors.grip;
    ctx.lineWidth = delta;
    ctx.beginPath();
    const cx = x0 + width / 2;
    ctx.moveTo(cx, mt + mh / 2 - 6 * delta);
    ctx.lineTo(cx, mt + mh / 2 + 6 * delta);
    ctx.stroke();
  }
}

function drawZoomLane({ ctx, scene, p: project, sel, lanes, d: delta }: Pane): void {
  const [zt, zb] = lanes.zoom;
  const zm = (zt + zb) / 2;
  const first = project.zoom[0];
  const last = project.zoom[project.zoom.length - 1];
  if (first && last && project.zoom.length > 1) {
    ctx.strokeStyle = scene.colors.keyLine;
    ctx.lineWidth = 2 * delta;
    ctx.beginPath();
    ctx.moveTo(scene.xAt(first.t), zm);
    ctx.lineTo(scene.xAt(last.t), zm);
    ctx.stroke();
  }
  for (const key of project.zoom) {
    const posX = scene.xAt(key.t);
    const isSelected = sel?.kind === "zoom" && Math.abs(sel.t - key.t) < EPS;
    const start = (isSelected ? 7 : 6) * delta;
    ctx.fillStyle = isSelected ? scene.colors.keySel : scene.colors.key;
    ctx.beginPath();
    ctx.moveTo(posX, zm - start);
    ctx.lineTo(posX + start, zm);
    ctx.lineTo(posX, zm + start);
    ctx.lineTo(posX - start, zm);
    ctx.closePath();
    ctx.fill();
  }
  if (!project.zoom.length) {
    ctx.fillStyle = scene.colors.label;
    ctx.font = `${11 * delta}px ${scene.colors.body}`;
    ctx.textAlign = "left";
    ctx.fillText("Zoom", 6 * delta, zm);
  }
}

function drawTextLane({ ctx, scene, p: project, sel, lanes, width, d: delta }: Pane): void {
  const [tt, tb] = lanes.text;
  const rowH = (tb - tt) / 2;
  for (const { layer, row } of textRowsOf(project)) {
    const x0 = scene.xAt(layer.start);
    const x1 = scene.xAt(layer.end);
    if (x1 < 0 || x0 > width) continue;
    const posY = tt + row * rowH;
    const isSelected = sel?.kind === "text" && sel.id === layer.id;
    ctx.fillStyle = scene.colors.text;
    roundRect(ctx, x0, posY + delta, Math.max(2 * delta, x1 - x0), rowH - 2 * delta, 3 * delta);
    ctx.fill();
    ctx.strokeStyle = isSelected ? scene.colors.textSel : scene.colors.textLine;
    ctx.lineWidth = isSelected ? 2 * delta : delta;
    ctx.stroke();
    ctx.save();
    ctx.clip();
    ctx.fillStyle = scene.colors.textLabel;
    ctx.font = `${11 * delta}px ${scene.colors.body}`;
    ctx.textAlign = "left";
    ctx.textBaseline = "middle";
    ctx.fillText(firstLine(layer.text), x0 + 5 * delta, posY + rowH / 2);
    ctx.restore();
  }
  if (!project.texts.length) {
    ctx.fillStyle = scene.colors.label;
    ctx.font = `${11 * delta}px ${scene.colors.body}`;
    ctx.textAlign = "left";
    ctx.textBaseline = "middle";
    ctx.fillText("Text / subtitles", 8 * delta, tt + rowH / 2);
  }
}

export function drawBackdrop(scene: Scene, backdrop: HTMLCanvasElement, project: Project): void {
  const ctx = backdrop.getContext("2d");
  if (!ctx) throw new Error("The timeline backdrop has no 2d context");
  const pane: Pane = {
    ctx,
    scene,
    p: project,
    sel: null,
    lanes: lanesFor(scene),
    width: backdrop.width,
    height: backdrop.height,
    d: scene.dpr,
  };
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  drawRuler(pane);
  for (const [top, bottom] of [pane.lanes.zoom, pane.lanes.text]) {
    ctx.fillStyle = scene.colors.lane;
    ctx.fillRect(0, top, pane.width, bottom - top);
    ctx.fillStyle = scene.colors.laneLine;
    ctx.fillRect(0, top, pane.width, pane.d);
  }
  const [mt, mb] = pane.lanes.main;
  ctx.fillStyle = scene.colors.seg;
  ctx.fillRect(0, mt, pane.width, mb - mt);
  drawWave(pane);
}

export function drawBase(scene: Scene, base: HTMLCanvasElement, backdrop: HTMLCanvasElement, project: Project): void {
  const ctx = base.getContext("2d");
  if (!ctx) throw new Error("The timeline canvas has no 2d context");
  const pane: Pane = {
    ctx,
    scene,
    p: project,
    sel: scene.ed.selection,
    lanes: lanesFor(scene),
    width: base.width,
    height: base.height,
    d: scene.dpr,
  };
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.drawImage(backdrop, 0, 0);
  drawSegmentBorders(pane);
  drawOutside(pane);
  drawCuts(pane);
  drawSelection(pane);
  drawSplits(pane);
  drawTrimHandles(pane);
  drawMarkers(pane);
  if (!audioMode(scene)) {
    drawZoomLane(pane);
    drawTextLane(pane);
  }
}

function firstLine(text: string): string {
  const line = text.split("\n")[0];
  return line === undefined || line === "" ? " " : line;
}
