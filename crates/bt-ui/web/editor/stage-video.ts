import { displaySize, drawSource, sourceRect } from "./orientation.ts";
import type { Editor } from "./context.ts";
import { cropLock, drawRectOverlay } from "./crop.ts";
import { EPS, fadeAlpha, inCut, textAlpha, type Project, type Rect } from "./model.ts";
import { drawTextSelection, drawTexts } from "./text.ts";
import { keyAt } from "./zoom.ts";

export type StageDrawInput = {
  root: HTMLDivElement;
  clip: HTMLDivElement;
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
  overlayKey: string;
};

export type StageDrawResult = {
  hasCanvasContent: boolean;
  overlayKey: string;
};

function setPropIfChanged(el: HTMLElement, name: string, value: string): void {
  if (el.style.getPropertyValue(name) !== value) el.style.setProperty(name, value);
}

export function syncVideoBox(clip: HTMLDivElement, box: Rect, dpr: number): void {
  setPropIfChanged(clip, "--video-x", `${box.x / dpr}px`);
  setPropIfChanged(clip, "--video-y", `${box.y / dpr}px`);
  setPropIfChanged(clip, "--video-w", `${box.w / dpr}px`);
  setPropIfChanged(clip, "--video-h", `${box.h / dpr}px`);
}

function videoTransform(project: Project, region: Rect, box: Rect, dpr: number): { transform: string; isClipped: boolean } {
  const source = sourceRect(project, region);
  const isClipped = Math.abs(source.x) >= 1e-6 || Math.abs(source.y) >= 1e-6 || Math.abs(source.w - 1) >= 1e-6 || Math.abs(source.h - 1) >= 1e-6;
  const isIdentity = project.rotation === 0 && !project.flip_x && !project.flip_y && !isClipped;
  if (isIdentity) return { transform: "none", isClipped: false };
  const clipW = box.w / dpr;
  const clipH = box.h / dpr;
  if (clipW <= 0 || clipH <= 0 || source.w <= 0 || source.h <= 0) return { transform: "none", isClipped: false };
  const size = displaySize(project, { w: clipW, h: clipH });
  const fullW = size.w / source.w;
  const fullH = size.h / source.h;
  const scaleX = fullW / clipW;
  const scaleY = fullH / clipH;
  const tx = (0.5 - (source.x + source.w / 2)) * fullW;
  const ty = (0.5 - (source.y + source.h / 2)) * fullH;
  const parts: string[] = [];
  if (project.flip_x || project.flip_y) parts.push(`scale(${project.flip_x ? -1 : 1}, ${project.flip_y ? -1 : 1})`);
  if (project.rotation !== 0) parts.push(`rotate(${project.rotation}deg)`);
  if (Math.abs(tx) > 1e-4 || Math.abs(ty) > 1e-4) parts.push(`translate(${tx.toFixed(4)}px, ${ty.toFixed(4)}px)`);
  if (Math.abs(scaleX - 1) > 1e-6 || Math.abs(scaleY - 1) > 1e-6) parts.push(`scale(${scaleX.toFixed(6)}, ${scaleY.toFixed(6)})`);
  return { transform: parts.length ? parts.join(" ") : "none", isClipped };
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

function rectKey(rect: Rect): string {
  return `${rect.x.toFixed(5)},${rect.y.toFixed(5)},${rect.w.toFixed(5)},${rect.h.toFixed(5)}`;
}

function directOverlayKey(
  project: Project,
  ed: Editor,
  mode: StageDrawInput["mode"],
  time: number,
  box: Rect,
  dpr: number,
  zoomRect: Rect,
  fade: number,
  isCut: boolean
): { key: string; hasText: boolean; isZoomKeyed: boolean } {
  const base = `${mode}|${box.x},${box.y},${box.w},${box.h}|${dpr}|${isCut ? 1 : 0}`;
  if (mode === "crop") {
    if (!project.crop && !isCut) return { key: "", hasText: false, isZoomKeyed: false };
    const lock = cropLock(project, ed.src, ed.isCropFree) ? 1 : 0;
    const cropPart = project.crop ? `${rectKey(project.crop)}|${lock}` : "";
    return { key: `${base}|${cropPart}`, hasText: false, isZoomKeyed: false };
  }
  if (mode === "zoom") {
    const isZoomKeyed = Boolean(keyAt(project, time, ed.frame() / 2));
    return { key: `${base}|${rectKey(zoomRect)}|${isZoomKeyed ? 1 : 0}`, hasText: false, isZoomKeyed };
  }
  let textPart = "";
  let hasText = false;
  for (const layer of project.texts) {
    const alpha = textAlpha(project, layer, time);
    if (alpha <= 0 || !layer.text) continue;
    hasText = true;
    textPart += `|${layer.id}:${alpha.toFixed(3)}:${layer.x.toFixed(4)},${layer.y.toFixed(4)}:${layer.size.toFixed(4)}:${layer.font}:${layer.bold ? 1 : 0}:${layer.align}:${layer.color}:${layer.outline}:${layer.outline_color}:${layer.shadow ? 1 : 0}:${layer.text}`;
  }
  let selPart = "";
  const picked = ed.selection;
  if (mode === "text" && picked?.kind === "text") {
    const sel = project.texts.find((layer) => layer.id === picked.id);
    if (sel?.text) {
      const inRange = time >= sel.start && time < sel.end ? 1 : 0;
      selPart = `|sel:${sel.id}:${inRange}:${sel.x.toFixed(4)},${sel.y.toFixed(4)}:${sel.size.toFixed(4)}:${sel.font}:${sel.bold ? 1 : 0}:${sel.align}:${sel.outline}:${sel.text}`;
    }
  }
  if (!hasText && !selPart && fade >= 1 && !isCut) return { key: "", hasText: false, isZoomKeyed: false };
  return { key: `${base}|${fade.toFixed(4)}${textPart}${selPart}`, hasText, isZoomKeyed: false };
}

export function drawStage(input: StageDrawInput): StageDrawResult {
  const { root, clip, video: media, canvas, ctx, box: rect, dpr, mode, t: time, ed, region, zoomRect, hasCanvasContent, overlayKey } = input;
  const { width: boxW, height: boxH } = canvas;
  const project = ed.project;
  if (!project) {
    root.classList.remove("direct-video");
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = "#050608";
    ctx.fillRect(0, 0, boxW, boxH);
    return { hasCanvasContent: true, overlayKey: "" };
  }
  const hasFrame = media.readyState >= 2 && media.videoWidth > 0;
  const isDirect = document.documentElement.dataset["engine"] === "pageframe" && hasFrame;
  const isCut = time < project.trim.start - EPS || time > project.trim.end + EPS || Boolean(inCut(project, time));
  if (isDirect) {
    root.classList.add("direct-video");
    syncVideoBox(clip, rect, dpr);
    const { transform, isClipped } = videoTransform(project, region, rect, dpr);
    setPropIfChanged(media, "--video-transform", transform);
    const nextClipped = isClipped ? "true" : "false";
    if (clip.dataset["clipped"] !== nextClipped) clip.dataset["clipped"] = nextClipped;
    const fade = mode === "output" || mode === "text" ? fadeAlpha(project, time) : 1;
    const { key, hasText, isZoomKeyed } = directOverlayKey(project, ed, mode, time, rect, dpr, zoomRect, fade, isCut);
    if (!key) {
      if (hasCanvasContent) {
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.clearRect(0, 0, boxW, boxH);
      }
      return { hasCanvasContent: false, overlayKey: "" };
    }
    if (hasCanvasContent && key === overlayKey) {
      return { hasCanvasContent: true, overlayKey: key };
    }
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, boxW, boxH);
    if (mode === "output" || mode === "text") {
      drawTextAndFade(ctx, project, time, rect, fade, hasText);
      if (mode === "text") drawTextSelection(ctx, project, time, rect, dpr, ed.selection);
    } else if (mode === "crop") {
      if (project.crop) drawRectOverlay(ctx, rect, project.crop, { dpr, thirds: true, cornersOnly: !!cropLock(project, ed.src, ed.isCropFree) });
    } else {
      const label = `${Math.round(100 / zoomRect.w)} %${isZoomKeyed ? "" : " · drag to add a point here"}`;
      drawRectOverlay(ctx, rect, zoomRect, { dpr, cornersOnly: true, color: isZoomKeyed ? "#ffd166" : "#ffffff", label });
    }
    if (isCut) drawCutBanner(ctx, rect, dpr);
    return { hasCanvasContent: true, overlayKey: key };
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
  return { hasCanvasContent: true, overlayKey: "" };
}
