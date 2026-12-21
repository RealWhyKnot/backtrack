import { clamp } from "../dom.ts";
import type { Linger } from "./shapes.ts";
import { FONT, alpha, fitText, num } from "./format.ts";
import type { Colors } from "./palette.ts";
import type { PerfState } from "./state.ts";
import type { Surface } from "./surface.ts";

type Frame = { L: number; R: number; T: number; B: number; pw: number; bh: number; pps: number };

function roundRectPath(ctx: CanvasRenderingContext2D, posX: number, posY: number, width: number, height: number, ratio: number): void {
  const rr = Math.min(ratio, width / 2, height / 2);
  ctx.beginPath();
  ctx.moveTo(posX + rr, posY);
  ctx.arcTo(posX + width, posY, posX + width, posY + height, rr);
  ctx.arcTo(posX + width, posY + height, posX, posY + height, rr);
  ctx.arcTo(posX, posY + height, posX, posY, rr);
  ctx.arcTo(posX, posY, posX + width, posY, rr);
  ctx.closePath();
}

function drawFrameBase(ctx: CanvasRenderingContext2D, colors: Colors, factor: Frame): void {
  const { c: palette } = colors;
  roundRectPath(ctx, factor.L, factor.T, factor.pw, factor.bh, 4);
  ctx.fillStyle = palette.stage;
  ctx.fill();
  ctx.strokeStyle = palette.line;
  ctx.lineWidth = 1;
  ctx.stroke();
}

function drawColumns(ctx: CanvasRenderingContext2D, colors: Colors, state: PerfState, factor: Frame, xOf: (at: number) => number, maxRate: number): void {
  const { c: palette } = colors;
  const { columns, keyframes } = state;
  const innerTop = factor.T + 8;
  const innerBottom = factor.B - 4;
  const innerH = Math.max(4, innerBottom - innerTop);

  ctx.save();
  roundRectPath(ctx, factor.L + 1, factor.T + 1, factor.pw - 2, factor.bh - 2, 3);
  ctx.clip();

  for (let index = 0; index < columns.length; index++) {
    const col = columns[index];
    if (!col) continue;
    const right = xOf(col.at);
    const width = Math.max(2, (col.dur / 1000) * factor.pps - 1);
    const left = right - width;
    if (right < factor.L || left > factor.R) continue;
    const hgt = clamp((col.rate / maxRate) * innerH, 2, innerH);
    const isNewest = index === columns.length - 1;
    ctx.fillStyle = alpha(palette.accent, isNewest ? 0.9 : col.isEstimate ? 0.35 : 0.65);
    ctx.fillRect(left, innerBottom - hgt, width, hgt);
  }

  for (const key of keyframes) {
    const kx = xOf(key.at);
    if (kx < factor.L + 1 || kx > factor.R - 5) continue;
    ctx.fillStyle = alpha(palette.text, 0.7);
    ctx.fillRect(Math.round(kx) - 1, factor.T + 2, 2, 4);
  }

  ctx.restore();
}

function drawLingerOverlay(ctx: CanvasRenderingContext2D, colors: Colors, linger: Linger, factor: Frame, nowMs: number): void {
  const { c: palette } = colors;
  const total = Math.max(1, num(linger.until_ms) - num(linger.started_ms));
  const left = clamp(num(linger.until_ms) - nowMs, 0, total);
  if (left === 0) return;

  const stripW = Math.max(0, (factor.pw - 4) * (left / total));
  ctx.fillStyle = palette.warn;
  ctx.fillRect(factor.L + 2, factor.B - 4, stripW, 2);

  const label = fitText(ctx, `Keeping buffer (${Math.ceil(left / 1000)} s)`, factor.pw - 24);
  const labelW = ctx.measureText(label).width;
  const pillW = labelW + 14;
  const pillH = 20;
  const cx = (factor.L + factor.R) / 2;
  const cy = (factor.T + factor.B) / 2;
  roundRectPath(ctx, cx - pillW / 2, cy - pillH / 2, pillW, pillH, 4);
  ctx.fillStyle = alpha(palette.stage, 0.9);
  ctx.fill();
  ctx.fillStyle = palette.warn;
  ctx.textAlign = "center";
  ctx.fillText(label, cx, cy);
}

export function drawTape(start: Surface, colors: Colors, state: PerfState, nowMs: number): void {
  const ctx = start.begin();
  if (!ctx) return;
  const { c: palette } = colors;
  const latest = state.latest;
  const res = latest?.recorder ?? null;
  const box = res?.buffer ?? null;
  const configured = num(latest?.config.buffer_seconds) || 120;
  const keep = Math.max(1, box ? num(box.keep_seconds) || configured : configured);

  const left = 10;
  const right = start.w - 10;
  const top = 6;
  const bottom = start.h - 18;
  const pw = right - left;
  const bh = bottom - top;
  ctx.font = FONT;
  ctx.textBaseline = "middle";
  if (pw < 30 || bh < 20) return;

  const usableW = Math.max(10, pw - 8);
  const pps = usableW / keep;
  const frame: Frame = { L: left, R: right, T: top, B: bottom, pw, bh, pps };

  drawFrameBase(ctx, colors, frame);

  const xOf = (at: number): number => right - 5 - ((state.tapeClock - at) / 1000) * pps;
  const maxRate = Math.max(1, ...state.columns.map((col) => col.rate));
  if (box) drawColumns(ctx, colors, state, frame, xOf, maxRate);

  const phase = box ? state.tapePhase : "off";
  const headColor = phase === "recording" ? palette.rec : phase === "linger" || phase === "holding" ? palette.warn : palette.faint;
  ctx.fillStyle = headColor;
  ctx.fillRect(right - 4, top + 2, 3, bh - 4);

  ctx.fillStyle = palette.faint;
  const labelY = bottom + 10;
  ctx.textAlign = "left";
  ctx.fillText(`-${Math.round(keep)} s`, left, labelY);
  ctx.textAlign = "right";
  ctx.fillText("Now", right, labelY);

  if (!box) {
    ctx.textAlign = "center";
    ctx.fillStyle = palette.dim;
    ctx.fillText(fitText(ctx, "No replay buffer", pw - 20), (left + right) / 2, (top + bottom) / 2);
    return;
  }

  if (phase === "linger" && res?.linger) {
    drawLingerOverlay(ctx, colors, res.linger, frame, nowMs);
  } else if (phase === "paused") {
    const label = "Paused";
    const pillW = ctx.measureText(label).width + 12;
    const pillH = 18;
    const px = right - 10 - pillW;
    const py = (top + bottom) / 2 - pillH / 2;
    roundRectPath(ctx, px, py, pillW, pillH, 4);
    ctx.fillStyle = alpha(palette.stage, 0.9);
    ctx.fill();
    ctx.textAlign = "right";
    ctx.fillStyle = palette.dim;
    ctx.fillText(label, right - 16, (top + bottom) / 2);
  }
}
