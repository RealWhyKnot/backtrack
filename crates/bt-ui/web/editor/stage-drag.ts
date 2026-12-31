import type { Editor } from "./context.ts";
import { cropLock, cursorFor, dragRect, hitRect, type Handle } from "./crop.ts";
import { MAX_ZOOM, type Project, type Rect } from "./model.ts";
import { textHit } from "./text.ts";
import { keyAt, sortKeys } from "./zoom.ts";

export type StageMode = "output" | "crop" | "zoom" | "text";

export type Pointer = { px: number; py: number; x: number; y: number };

type Lock = ReturnType<typeof cropLock>;

export type DragState =
  | { kind: "crop"; handle: Handle; start: Rect; from: Pointer; lock: Lock; hasMoved: boolean }
  | { kind: "zoom"; handle: Handle; start: Rect; from: Pointer; t: number; isKeyed: boolean; keyT: number; hasMoved: boolean }
  | { kind: "text"; id: string; start: { x: number; y: number }; from: Pointer; hasMoved: boolean };

function handleCursor(handle: Handle | null): string {
  return handle ? cursorFor(handle) : "default";
}

export type StageDragContext = {
  ed: Editor;
  ctx: CanvasRenderingContext2D;
  box: Rect;
  dpr: number;
  mode: StageMode;
  time: number;
  zoomRect: (project: Project, time: number) => Rect;
};

export function startStageDrag(stage: StageDragContext, project: Project, pt: Pointer): DragState | null {
  const tolX = (10 * stage.dpr) / stage.box.w;
  const tolY = (10 * stage.dpr) / stage.box.h;
  if (stage.mode === "crop" && project.crop) {
    const handle = hitRect(project.crop, pt.x, pt.y, tolX, tolY);
    if (handle)
      return { kind: "crop", handle, start: { ...project.crop }, from: pt, lock: cropLock(project, stage.ed.src, stage.ed.isCropFree), hasMoved: false };
    return null;
  }
  if (stage.mode === "zoom") {
    const rect = stage.zoomRect(project, stage.time);
    const handle = hitRect(rect, pt.x, pt.y, tolX, tolY);
    if (handle) return { kind: "zoom", handle, start: { ...rect }, from: pt, t: stage.time, isKeyed: false, keyT: stage.time, hasMoved: false };
    return null;
  }
  if (stage.mode === "text") {
    const layer = textHit(stage.ctx, project, stage.time, stage.box.w, stage.box.h, pt.px - stage.box.x, pt.py - stage.box.y);
    if (layer) {
      stage.ed.select({ kind: "text", id: layer.id });
      return { kind: "text", id: layer.id, start: { x: layer.x, y: layer.y }, from: pt, hasMoved: false };
    }
    if (stage.ed.selection?.kind === "text") stage.ed.select(null);
  }
  return null;
}

export function moveStageDrag(ed: Editor, drag: DragState, pt: Pointer, dpr: number, isAltKey: boolean): void {
  const dx = pt.x - drag.from.x;
  const dy = pt.y - drag.from.y;
  if (!drag.hasMoved && Math.hypot((pt.px - drag.from.px) / dpr, (pt.py - drag.from.py) / dpr) < 2) return;
  drag.hasMoved = true;
  if (drag.kind === "crop") {
    const box = dragRect(drag.start, drag.handle, dx, dy, drag.lock);
    ed.edit(
      (project) => {
        project.crop = box;
      },
      "crop-drag",
      { panel: "sync", timeline: false }
    );
    return;
  }
  if (drag.kind === "zoom") {
    const box = dragRect(drag.start, drag.handle, dx, dy, 1, 1 / MAX_ZOOM);
    const tol = ed.frame() / 2;
    const isNewKey = !drag.isKeyed;
    ed.edit(
      (project) => {
        let key = keyAt(project, drag.t, tol);
        if (!key) {
          key = { t: drag.t, rect: box, ease: "smooth" };
          project.zoom.push(key);
          sortKeys(project.zoom);
        }
        key.rect = box;
        drag.keyT = key.t;
      },
      "zoom-drag",
      { panel: false, timeline: isNewKey }
    );
    if (!drag.isKeyed) {
      drag.isKeyed = true;
      ed.select({ kind: "zoom", t: drag.keyT });
    }
    return;
  }
  const nx = Math.max(0, Math.min(1, drag.start.x + dx));
  const ny = Math.max(0, Math.min(1, drag.start.y + dy));
  const snap = (value: number): number => (Math.abs(value - 0.5) < 0.012 && !isAltKey ? 0.5 : value);
  ed.edit(
    (project) => {
      const layer = project.texts.find((layer) => layer.id === drag.id);
      if (layer) {
        layer.x = snap(nx);
        layer.y = snap(ny);
      }
    },
    `text-drag-${drag.id}`,
    { panel: false, timeline: false }
  );
}

export function stageHoverCursor(stage: StageDragContext, project: Project, pt: Pointer): string {
  const tolX = (10 * stage.dpr) / stage.box.w;
  const tolY = (10 * stage.dpr) / stage.box.h;
  if (stage.mode === "crop" && project.crop) return handleCursor(hitRect(project.crop, pt.x, pt.y, tolX, tolY));
  if (stage.mode === "zoom") return handleCursor(hitRect(stage.zoomRect(project, stage.time), pt.x, pt.y, tolX, tolY));
  if (stage.mode === "text")
    return textHit(stage.ctx, project, stage.time, stage.box.w, stage.box.h, pt.px - stage.box.x, pt.py - stage.box.y) ? "move" : "default";
  if (stage.mode === "output") return "pointer";
  return "default";
}
