import { drawSource, hasTransform } from "./orientation.ts";
import type { Editor } from "./context.ts";
import { cropLock, drawRectOverlay } from "./crop.ts";
import { EPS, fadeAlpha, inCut, textAlpha, type Project, type Rect } from "./model.ts";
import { drawTextSelection, drawTexts } from "./text.ts";
import { keyAt } from "./zoom.ts";

export type StageDrawInput = {
  root: HTMLDivElement;
  video: HTMLVideoElement;
  canvas: HTMLCanvasElement;
  ctx: CanvasRenderingContext2D;
  box: Rect;
  dpr: number;
  mode: "output" | "crop" | "zoom" | "text";
  t: number;
  ed: Editor;
  region: Rect;
  zoomRect: Rect;
  hasCanvasContent: boolean;
};

export function syncVideoBox(video: HTMLVideoElement, box: Rect, dpr: number): void {
  const entries: readonly (readonly [string, string])[] = [
    ["--video-x", `${box.x / dpr}px`],
    ["--video-y", `${box.y / dpr}px`],
    ["--video-w", `${box.w / dpr}px`],
    ["--video-h", `${box.h / dpr}px`],
  ];
  for (const [name, value] of entries) {
    if (video.style.getPropertyValue(name) !== value) video.style.setProperty(name, value);
  }
}

function drawTextAndFade(ctx: CanvasRenderingContext2D, project: Project, time: number, box: Rect, fade: number, hasText: boolean): void {
  if (!hasText && fade >= 1) return;
  ctx.save();
  ctx.beginPath();
  ctx.rect(box.x, box.y, box.w, box.h);
  ctx.clip();
  ctx.translate(box.x, box.y);
  if (hasText) drawTexts(ctx, project, time, box.w, box.h);
  if (fade < 1) {
    ctx.fillStyle = `rgba(0, 0, 0, ${1 - fade})`;
    ctx.fillRect(0, 0, box.w, box.h);
  }
  ctx.restore();
}

function drawCutBanner(ctx: CanvasRenderingContext2D, box: Rect, dpr: number): void {
  ctx.fillStyle = "rgba(5, 6, 8, 0.55)";
  ctx.fillRect(box.x, box.y, box.w, box.h);
  ctx.fillStyle = "#cfd5df";
  ctx.font = `${13 * dpr}px "Segoe UI", sans-serif`;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText("Cut from the clip", box.x + box.w / 2, box.y + box.h / 2);
}

export function drawStage(input: StageDrawInput): boolean {
  const { root, video: media, canvas, ctx, box: rect, dpr, mode, t: time, ed, region, zoomRect, hasCanvasContent } = input;
  const { width: boxW, height: boxH } = canvas;
  const project = ed.project;
  if (!project) {
    root.classList.remove("direct-video");
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = "#050608";
    ctx.fillRect(0, 0, boxW, boxH);
    return true;
  }
  const hasFrame = media.readyState >= 2 && media.videoWidth > 0;
  const isDirect =
    document.documentElement.dataset["engine"] === "pageframe" &&
    mode === "output" &&
    !hasTransform(project) &&
    !project.crop &&
    project.zoom.length === 0 &&
    hasFrame;
  const isCut = time < project.trim.start - EPS || time > project.trim.end + EPS || Boolean(inCut(project, time));
  if (isDirect) {
    root.classList.add("direct-video");
    syncVideoBox(media, rect, dpr);
    const fade = fadeAlpha(project, time);
    const hasText = project.texts.some((layer) => textAlpha(project, layer, time) > 0);
    if (!hasText && fade >= 1 && !isCut) {
      if (hasCanvasContent) {
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.clearRect(0, 0, boxW, boxH);
      }
      return false;
    }
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, boxW, boxH);
    drawTextAndFade(ctx, project, time, rect, fade, hasText);
    if (isCut) drawCutBanner(ctx, rect, dpr);
    return true;
  }
  root.classList.remove("direct-video");
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.fillStyle = "#050608";
  if (hasFrame) {
    const [top, bottom, left, right] = [Math.max(0, rect.y), Math.min(boxH, rect.y + rect.h), Math.max(0, rect.x), Math.min(boxW, rect.x + rect.w)];
    if (top > 0) ctx.fillRect(0, 0, boxW, top);
    if (bottom < boxH) ctx.fillRect(0, bottom, boxW, boxH - bottom);
    if (left > 0 && bottom > top) ctx.fillRect(0, top, left, bottom - top);
    if (right < boxW && bottom > top) ctx.fillRect(right, top, boxW - right, bottom - top);
  } else ctx.fillRect(0, 0, boxW, boxH);
  ctx.fillStyle = "#000";
  ctx.fillRect(rect.x, rect.y, rect.w, rect.h);
  if (hasFrame) {
    ctx.imageSmoothingQuality = "high";
    drawSource(ctx, media, project, region, rect);
  }
  if (mode === "output" || mode === "text") {
    const fade = fadeAlpha(project, time);
    const hasText = project.texts.some((layer) => textAlpha(project, layer, time) > 0);
    drawTextAndFade(ctx, project, time, rect, fade, hasText);
    if (mode === "text") drawTextSelection(ctx, project, time, rect, dpr, ed.selection);
  } else if (mode === "crop") {
    if (project.crop) drawRectOverlay(ctx, rect, project.crop, { dpr, thirds: true, cornersOnly: !!cropLock(project, ed.src, ed.isCropFree) });
  } else {
    const key = keyAt(project, time, ed.frame() / 2);
    const label = `${Math.round(100 / zoomRect.w)} %${key ? "" : " · drag to add a point here"}`;
    drawRectOverlay(ctx, rect, zoomRect, { dpr, cornersOnly: true, color: key ? "#ffd166" : "#ffffff", label });
  }
  if (isCut) drawCutBanner(ctx, rect, dpr);
  return true;
}
