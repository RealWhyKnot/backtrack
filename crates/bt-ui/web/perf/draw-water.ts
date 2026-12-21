import { clamp } from "../dom.ts";
import { FONT, MB, alpha, axisBytes, niceCeil, num } from "./format.ts";
import { type Colors, kindColor } from "./palette.ts";
import type { PerfState, Sample } from "./state.ts";
import type { Surface } from "./surface.ts";

type Point = readonly [number, number];

type Plot = { L: number; R: number; T: number; B: number; pw: number; ph: number; from: number; renderT: number; windowS: number };

function pickWindowSeconds(hist: readonly Sample[]): number {
  const first = hist[0];
  const last = hist.at(-1);
  if (!first || !last) return 30;
  const spanS = (last.t - first.t) / 1000;
  if (spanS <= 30) return 30;
  if (spanS <= 60) return 60;
  return 120;
}

function windowLabels(windowS: number): readonly [string, string, string] {
  if (windowS <= 30) return ["-30 s", "-15 s", "Now"];
  if (windowS <= 60) return ["-1 min", "-30 s", "Now"];
  return ["-2 min", "-1 min", "Now"];
}

function drawGrid(ctx: CanvasRenderingContext2D, colors: Colors, plot: Plot, yMax: number, posY: (value: number) => number, hasLabels: boolean): void {
  const { c: palette } = colors;
  const { L: left, R: right, B: bottom, ph } = plot;
  ctx.lineWidth = 1;
  ctx.strokeStyle = alpha(palette.line, 0.8);
  ctx.fillStyle = palette.faint;
  ctx.textAlign = "left";
  const steps = 4;
  for (let index = 1; index <= steps; index++) {
    const value = (yMax * index) / steps;
    const gy = Math.round(posY(value)) + 0.5;
    ctx.beginPath();
    ctx.moveTo(left, gy);
    ctx.lineTo(right, gy);
    ctx.stroke();
    if (hasLabels && (ph > 60 || index === steps)) ctx.fillText(axisBytes(value), left + 2, gy - 7);
  }
  const by = Math.round(bottom) + 0.5;
  ctx.beginPath();
  ctx.moveTo(left, by);
  ctx.lineTo(right, by);
  ctx.stroke();
}

function drawAxes(ctx: CanvasRenderingContext2D, colors: Colors, plot: Plot, yMax: number, posY: (value: number) => number): void {
  const { c: palette } = colors;
  const { L: left, R: right, B: bottom, windowS } = plot;
  drawGrid(ctx, colors, plot, yMax, posY, true);
  const [leftLabel, midLabel, rightLabel] = windowLabels(windowS);
  const labelY = bottom + 12;
  ctx.fillStyle = palette.faint;
  ctx.textAlign = "left";
  ctx.fillText(leftLabel, left, labelY);
  ctx.textAlign = "center";
  ctx.fillText(midLabel, (left + right) / 2, labelY);
  ctx.textAlign = "right";
  ctx.fillText(rightLabel, right, labelY);
}

function traceLine(ctx: CanvasRenderingContext2D, points: readonly Point[]): void {
  for (const [index, [px, py]] of points.entries()) {
    if (index) ctx.lineTo(px, py);
    else ctx.moveTo(px, py);
  }
}

function drawSeries(
  ctx: CanvasRenderingContext2D,
  colors: Colors,
  plot: Plot,
  visible: readonly Sample[],
  posX: (time: number) => number,
  posY: (value: number) => number
): void {
  const { c: palette } = colors;
  const { L: left, R: right, T: top, B: bottom, pw, ph } = plot;
  const pts: Point[] = visible.map((point): Point => [clamp(posX(point.t), left, right), posY(point.ws)]);
  const privPts: Point[] = visible.map((point): Point => [clamp(posX(point.t), left, right), posY(point.priv)]);
  const lastWs = pts.at(-1);
  if (!lastWs) return;

  ctx.save();
  ctx.beginPath();
  ctx.rect(left, top - 4, pw + 2, ph + 5);
  ctx.clip();

  if (pts.length >= 2) {
    const first = pts[0];
    if (first) {
      const grad = ctx.createLinearGradient(0, top, 0, bottom);
      grad.addColorStop(0, alpha(palette.accent, 0.28));
      grad.addColorStop(1, alpha(palette.accent, 0.02));
      ctx.beginPath();
      ctx.moveTo(first[0], bottom);
      for (const [px, py] of pts) ctx.lineTo(px, py);
      ctx.lineTo(lastWs[0], bottom);
      ctx.closePath();
      ctx.fillStyle = grad;
      ctx.fill();
    }

    ctx.beginPath();
    traceLine(ctx, pts);
    ctx.strokeStyle = palette.accent;
    ctx.lineWidth = 1.75;
    ctx.stroke();

    ctx.beginPath();
    traceLine(ctx, privPts);
    ctx.setLineDash([4, 4]);
    ctx.strokeStyle = palette.dim;
    ctx.lineWidth = 1.25;
    ctx.stroke();
    ctx.setLineDash([]);
  } else {
    const lastPriv = privPts.at(-1);
    if (lastPriv) {
      ctx.fillStyle = palette.dim;
      ctx.beginPath();
      ctx.arc(lastPriv[0], lastPriv[1], 2.5, 0, Math.PI * 2);
      ctx.fill();
    }
  }
  ctx.restore();

  ctx.fillStyle = palette.accent;
  ctx.beginPath();
  ctx.arc(lastWs[0], lastWs[1], 3.5, 0, Math.PI * 2);
  ctx.fill();
}

function drawEvents(
  ctx: CanvasRenderingContext2D,
  colors: Colors,
  state: PerfState,
  plot: Plot,
  firstSampleTime: number,
  posX: (time: number) => number
): void {
  const { L: left, R: right, B: bottom, from, renderT } = plot;
  const minT = Math.max(from, firstSampleTime);
  const events = state.latest?.recorder?.events ?? [];
  for (const event of events) {
    const time = num(event.at_ms);
    if (time < minT || time > renderT) continue;
    const ex = clamp(Math.round(posX(time)), left, right - 2);
    ctx.fillStyle = kindColor(colors, event.kind);
    ctx.fillRect(ex, bottom - 6, 2, 6);
  }
}

export function drawWater(surface: Surface, colors: Colors, state: PerfState, nowMs: number): void {
  const ctx = surface.begin();
  if (!ctx) return;
  const { c: palette } = colors;
  const left = 10;
  const right = surface.w - 10;
  const topEdge = 18;
  const bottom = surface.h - 20;
  const pw = right - left;
  const ph = bottom - topEdge;
  ctx.font = FONT;
  ctx.textBaseline = "middle";
  if (pw < 20 || ph < 20) return;

  const latestSample = state.hist.at(-1);
  const windowS = pickWindowSeconds(state.hist);
  const renderT = latestSample ? latestSample.t : nowMs;
  const from = renderT - windowS * 1000;
  const plot: Plot = { L: left, R: right, T: topEdge, B: bottom, pw, ph, from, renderT, windowS };
  const posX = (time: number): number => right - ((renderT - time) / (windowS * 1000)) * pw;

  const visible = state.hist.filter((point, index) => {
    const nextT = state.hist[index + 1]?.t;
    return point.t >= from || (nextT !== undefined && nextT >= from);
  });

  if (visible.length === 0) {
    if (!state.isStale && state.latest && !state.latest.running) {
      const yMax = 64 * MB;
      const posY = (value: number): number => bottom - clamp(value / yMax, 0, 1.04) * ph;
      drawGrid(ctx, colors, plot, yMax, posY, false);
      return;
    }
    ctx.textAlign = "center";
    ctx.fillStyle = palette.dim;
    ctx.fillText(state.isStale ? "Backtrack isn't answering" : "Waiting for samples", (left + right) / 2, surface.h / 2);
    return;
  }

  let peak = 0;
  for (const point of visible) peak = Math.max(peak, point.ws, point.priv);
  const yMax = niceCeil(peak * 1.12);
  const coordY = (value: number): number => bottom - clamp(value / yMax, 0, 1.04) * ph;

  drawAxes(ctx, colors, plot, yMax, coordY);
  drawSeries(ctx, colors, plot, visible, posX, coordY);
  drawEvents(ctx, colors, state, plot, visible[0]?.t ?? from, posX);
}
