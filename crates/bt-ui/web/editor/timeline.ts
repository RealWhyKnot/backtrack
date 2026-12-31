import { elem, fmtTime, clamp } from "../dom.ts";
import type { Editor } from "./context.ts";
import { EPS } from "./model.ts";
import { Filmstrip } from "./filmstrip.ts";
import { AudioLanes } from "./audio-lanes.ts";
import { minimumTrim, selectedSpan } from "./selection.ts";
import { drawBackdrop, drawBase } from "./timeline-draw.ts";
import { hitAt, snapTime } from "./timeline-hit.ts";
import type { Hit, SnapSkip, TextEdge, TimelinePoint, TrimSide } from "./timeline-hit.ts";
import { HANDLE_PX, timelineColors } from "./timeline-scene.ts";
import type { Scene, View } from "./timeline-scene.ts";

type DragKind =
  | { kind: "range"; from: number }
  | { kind: "trim"; which: TrimSide; self: number }
  | { kind: "zoom"; t: number; self: number; from: number }
  | { kind: "text"; id: string; edge: TextEdge; from: number; start: { s: number; e: number } }
  | { kind: "seek" };

type DragState = DragKind & { hasMoved: boolean; x: number };

function canvasContext(canvas: HTMLCanvasElement): CanvasRenderingContext2D {
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("The timeline canvas has no 2d context");
  return ctx;
}

export class Timeline implements Scene {
  readonly ed: Editor;
  readonly colors = timelineColors();
  readonly filmstrip = new Filmstrip(() => this.refresh());
  readonly root: HTMLDivElement;
  readonly canvas: HTMLCanvasElement;
  readonly ctx: CanvasRenderingContext2D;
  readonly backdrop: HTMLCanvasElement;
  readonly playhead: HTMLDivElement;
  readonly resize: ResizeObserver;
  view: View = { start: 0, end: 1 };
  readonly isSelecting: () => boolean;
  private readonly audio = new AudioLanes(this, () => this.refresh());
  dpr = window.devicePixelRatio || 1;
  drag: DragState | null = null;
  isDirty = true;
  pending = 0;
  private cursor = "";
  private headPx = Number.NaN;
  private backdropKey = "";
  private ariaAt = 0;
  private ariaMax = "";
  private ariaNow = "";
  private ariaText = "";

  constructor(ed: Editor, isSelecting: () => boolean) {
    this.ed = ed;
    this.isSelecting = isSelecting;
    this.canvas = elem("canvas", { class: "timeline", tabindex: "0", "data-focus-home": "", role: "slider", "aria-label": "Timeline", "aria-valuemin": "0" });
    this.ctx = canvasContext(this.canvas);
    this.backdrop = document.createElement("canvas");
    this.playhead = elem("div", { class: "timeline-head", "aria-hidden": "true" }, elem("span", { class: "timeline-head-cap" }));
    this.root = elem("div", { class: "timeline-wrap" }, this.canvas, this.audio.root, this.playhead);
    this.resize = new ResizeObserver(() => {
      this.layout();
    });
    this.resize.observe(this.canvas);
    this.canvas.addEventListener("pointerdown", (event) => {
      this.pointerDown(event);
    });
    this.canvas.addEventListener("pointermove", (event) => {
      this.pointerMove(event);
    });
    this.canvas.addEventListener("pointerup", (event) => {
      this.pointerUp(event);
    });
    this.canvas.addEventListener("pointercancel", (event) => {
      this.pointerUp(event);
    });
    this.root.addEventListener(
      "wheel",
      (event) => {
        this.wheel(event);
      },
      { passive: false }
    );
  }

  destroy(): void {
    this.audio.destroy();
    this.filmstrip.destroy();
    this.resize.disconnect();
    cancelAnimationFrame(this.pending);
  }

  get peaks(): readonly number[] | null {
    const first = this.ed.info?.audio[0];
    return first ? (this.audio.peaks(first.index) ?? null) : null;
  }

  fit(): void {
    this.view = { start: 0, end: Math.max(0.1, this.ed.duration) };
    this.refresh();
  }

  zoomSelection(): void {
    const span = selectedSpan(this.ed);
    if (!span) return;
    const width = Math.min(this.ed.duration, Math.max((span.end - span.start) * 1.25, this.ed.frame() * 8));
    const start = clamp((span.start + span.end - width) / 2, 0, this.ed.duration - width);
    this.ed.pause();
    if (this.ed.time() < span.start || this.ed.time() > span.end) this.ed.seek(span.start);
    this.view = { start, end: start + width };
    this.refresh();
  }

  zoomBy(factor: number, around?: number): void {
    const dur = this.ed.duration;
    const span = this.view.end - this.view.start;
    const minSpan = Math.min(dur, Math.max(0.05, 4 * this.ed.frame()));
    const next = clamp(span / factor, minSpan, dur);
    const at = around ?? this.ed.time();
    const file = span > 0 ? (at - this.view.start) / span : 0.5;
    let start = at - file * next;
    start = clamp(start, 0, Math.max(0, dur - next));
    this.view = { start, end: start + next };
    this.refresh();
  }

  follow(time: number): void {
    const span = this.view.end - this.view.start;
    if (span >= this.ed.duration - EPS) return;
    if (time > this.view.end - span * 0.02 || time < this.view.start) {
      const start = clamp(time - span * 0.1, 0, this.ed.duration - span);
      this.view = { start, end: start + span };
      this.isDirty = true;
    }
  }

  layout(): void {
    this.audio.sync(this.root);
    const rect = this.canvas.getBoundingClientRect();
    this.dpr = window.devicePixelRatio || 1;
    const width = Math.max(1, Math.round(rect.width * this.dpr));
    const height = Math.max(1, Math.round(rect.height * this.dpr));
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
      this.backdrop.width = width;
      this.backdrop.height = height;
      this.backdropKey = "";
    }
    this.headPx = Number.NaN;
    this.refresh();
  }

  xAt(time: number): number {
    const width = this.canvas.width;
    return ((time - this.view.start) / (this.view.end - this.view.start)) * width;
  }

  timeAt(px: number): number {
    const width = this.canvas.width;
    return this.view.start + (px / width) * (this.view.end - this.view.start);
  }

  refresh(): void {
    this.isDirty = true;
    this.schedule();
  }

  schedule(): void {
    if (this.pending) return;
    this.pending = requestAnimationFrame(() => {
      this.pending = 0;
      this.draw();
    });
  }

  drawNow(isPlaying = false): void {
    if (this.pending) {
      cancelAnimationFrame(this.pending);
      this.pending = 0;
    }
    this.draw(isPlaying);
  }

  draw(isPlaying = false): void {
    const project = this.ed.project;
    if (!project) return;
    if (this.isDirty) {
      this.audio.sync(this.root);
      const key = `${this.canvas.width}x${this.canvas.height}|${this.dpr}|${this.view.start.toFixed(6)}..${this.view.end.toFixed(6)}|${this.ed.duration.toFixed(4)}|${this.audio.version}|${this.filmstrip.version}`;
      if (this.backdropKey !== key) {
        this.backdropKey = key;
        drawBackdrop(this, this.backdrop, project);
      }
      drawBase(this, this.canvas, this.backdrop, project);
      this.audio.draw();
      this.isDirty = false;
    }
    const now = this.ed.time();
    const px = Math.round(this.xAt(now));
    if (px !== this.headPx) {
      this.headPx = px;
      this.playhead.style.setProperty("--head-x", `${px / this.dpr}px`);
    }
    const perfNow = performance.now();
    if (isPlaying && perfNow - this.ariaAt < 250) return;
    this.ariaAt = perfNow;
    const ariaMax = String(Math.round(this.ed.duration * 100) / 100);
    const ariaNow = String(Math.round(now * 100) / 100);
    const ariaText = fmtTime(now);
    if (this.ariaMax !== ariaMax) {
      this.ariaMax = ariaMax;
      this.canvas.setAttribute("aria-valuemax", ariaMax);
    }
    if (this.ariaNow !== ariaNow) {
      this.ariaNow = ariaNow;
      this.canvas.setAttribute("aria-valuenow", ariaNow);
    }
    if (this.ariaText !== ariaText) {
      this.ariaText = ariaText;
      this.canvas.setAttribute("aria-valuetext", ariaText);
    }
  }

  local(event: MouseEvent): TimelinePoint {
    const rect = this.canvas.getBoundingClientRect();
    const px = (event.clientX - rect.left) * this.dpr;
    const py = (event.clientY - rect.top) * this.dpr;
    return { px, py, t: this.timeAt(px) };
  }

  near(px: number, time: number): boolean {
    return Math.abs(this.xAt(time) - px) <= HANDLE_PX * this.dpr;
  }

  snap(time: number, event: { altKey: boolean } | undefined, skip: SnapSkip = {}): number {
    return snapTime(this, time, event, skip);
  }

  startDrag(hit: Hit | null, pt: TimelinePoint, event: PointerEvent): DragKind | null {
    const project = this.ed.project;
    if (!project) return null;
    if (event.shiftKey || this.isSelecting()) {
      this.ed.pause();
      return { kind: "range", from: this.snap(clamp(pt.t, 0, this.ed.duration), event) };
    }
    if (hit?.kind === "trim") {
      this.ed.pause();
      return { kind: "trim", which: hit.which, self: project.trim[hit.which] };
    }
    if (hit?.kind === "marker") {
      this.ed.pause();
      this.ed.seek(hit.t);
      this.ed.select(hit);
      return { kind: "seek" };
    }
    if (hit?.kind === "zoom") {
      this.ed.select({ kind: "zoom", t: hit.t });
      this.ed.seek(hit.t);
      return { kind: "zoom", t: hit.t, self: hit.t, from: pt.t };
    }
    if (hit?.kind === "text") {
      const layer = project.texts.find((layer) => layer.id === hit.id);
      this.ed.select({ kind: "text", id: hit.id });
      if (!layer) return null;
      return { kind: "text", id: hit.id, edge: hit.edge, from: pt.t, start: { s: layer.start, e: layer.end } };
    }
    if (hit) {
      this.ed.select(hit);
      this.ed.seek(this.snap(pt.t, event, { playhead: true }));
      return { kind: "seek" };
    }
    const kind = this.ed.selection?.kind;
    if (kind === "segment" || kind === "cut" || kind === "split" || kind === "marker" || kind === "range" || kind === "audio") this.ed.select(null);
    this.ed.seek(this.snap(clamp(pt.t, 0, this.ed.duration), event, { playhead: true }));
    return { kind: "seek" };
  }

  pointerDown(event: PointerEvent): void {
    if (event.button !== 0 || !this.ed.project) return;
    this.canvas.focus({ preventScroll: true });
    const pt = this.local(event);
    const hit = hitAt(this, pt);
    const started = this.startDrag(hit, pt, event);
    if (!started) throw new Error("The timeline drag could not start");
    this.drag = { ...started, hasMoved: false, x: pt.px };
    this.canvas.setPointerCapture(event.pointerId);
    event.preventDefault();
  }

  pointerMove(event: PointerEvent): void {
    const project = this.ed.project;
    if (!project) return;
    const pt = this.local(event);
    const drag = this.drag;
    if (!drag) {
      const hit = hitAt(this, pt);
      const marker = hit?.kind === "marker" ? project.markers.find((mark) => mark.t === hit.t) : null;
      const hint = marker ? `${marker.label || "Marker"} · ${fmtTime(marker.t)}` : "";
      if (this.canvas.title !== hint) this.canvas.title = hint;
      let cursor = "default";
      if (event.shiftKey || this.isSelecting()) cursor = "crosshair";
      else if (hit && (hit.kind === "trim" || (hit.kind === "text" && hit.edge !== "move"))) cursor = "ew-resize";
      else if (hit && (hit.kind === "zoom" || hit.kind === "text")) cursor = "grab";
      else if (hit) cursor = "pointer";
      if (this.cursor !== cursor) {
        this.cursor = cursor;
        this.canvas.style.setProperty("--cursor", cursor);
      }
      return;
    }
    if (!drag.hasMoved && Math.abs(pt.px - drag.x) < 3 * this.dpr) return;
    drag.hasMoved = true;
    const dur = this.ed.duration;
    if (drag.kind === "range") {
      const at = this.snap(clamp(pt.t, 0, dur), event);
      this.ed.select({ kind: "range", start: Math.min(at, drag.from), end: Math.max(at, drag.from) }, { quiet: true });
    } else if (drag.kind === "seek") {
      this.ed.seekLive(this.snap(clamp(pt.t, 0, dur), event, { playhead: true }));
    } else if (drag.kind === "trim") {
      const minLen = minimumTrim(project.trim, this.ed.frame());
      let time = this.snap(clamp(pt.t, 0, dur), event, { trim: drag.which, quiet: true });
      if (drag.which === "start") time = Math.min(time, project.trim.end - minLen);
      else time = Math.max(time, project.trim.start + minLen);
      const at = clamp(time, 0, dur);
      this.ed.edit(
        (pr) => {
          pr.trim[drag.which] = at;
        },
        `trim-${drag.which}`,
        { panel: "sync" }
      );
      this.ed.seekLive(at);
    } else if (drag.kind === "zoom") {
      const time = this.snap(clamp(pt.t, 0, dur), event, { zoomT: drag.t });
      if (project.zoom.some((key) => Math.abs(key.t - time) < EPS && Math.abs(key.t - drag.t) > EPS)) return;
      const old = drag.t;
      this.ed.edit(
        (pr) => {
          const key = pr.zoom.find((key) => Math.abs(key.t - old) < EPS);
          if (key) key.t = time;
          pr.zoom.sort((first, key) => first.t - key.t);
        },
        "zoom-move",
        { panel: false }
      );
      drag.t = time;
      drag.self = time;
      this.ed.select({ kind: "zoom", t: time }, { quiet: true });
      this.ed.seekLive(time);
    } else {
      const delta = pt.t - drag.from;
      this.ed.edit(
        (pr) => {
          const layer = pr.texts.find((layer) => layer.id === drag.id);
          if (!layer) return;
          const minimum = Math.min(0.1, drag.start.e - drag.start.s);
          if (drag.edge === "move") {
            const len = drag.start.e - drag.start.s;
            let start = clamp(drag.start.s + delta, 0, dur - len);
            const snapped = this.snap(start, event, { textId: drag.id });
            const snappedEnd = this.snap(start + len, event, { textId: drag.id });
            if (snapped !== start) start = snapped;
            else if (snappedEnd !== start + len) start = snappedEnd - len;
            layer.start = clamp(start, 0, dur - len);
            layer.end = layer.start + len;
          } else if (drag.edge === "start") {
            layer.start = clamp(this.snap(drag.start.s + delta, event, { textId: drag.id }), 0, layer.end - minimum);
          } else {
            layer.end = clamp(this.snap(drag.start.e + delta, event, { textId: drag.id }), layer.start + minimum, dur);
          }
        },
        `text-time-${drag.id}`,
        { panel: false }
      );
    }
  }

  pointerUp(event: PointerEvent): void {
    if (!this.drag) return;
    const drag = this.drag;
    this.drag = null;
    if (this.canvas.hasPointerCapture(event.pointerId)) this.canvas.releasePointerCapture(event.pointerId);
    if (drag.kind === "range") {
      const selected = this.ed.selection;
      if (event.type === "pointercancel" || !drag.hasMoved || selected?.kind !== "range" || selected.end - selected.start < this.ed.frame() - EPS) {
        this.ed.select(null);
        if (event.type !== "pointercancel") this.ed.seek(drag.from);
      } else {
        this.ed.select(selected);
        this.ed.seek(selected.start);
      }
      return;
    }
    if (drag.hasMoved && drag.kind !== "seek") this.ed.settle();
    if (!drag.hasMoved && drag.kind === "text") {
      const layer = this.ed.project?.texts.find((layer) => layer.id === drag.id);
      if (layer) this.ed.seek(layer.start);
    }
  }

  wheel(event: WheelEvent): void {
    if (!this.ed.project) return;
    event.preventDefault();
    const pt = this.local(event);
    if (event.ctrlKey || event.metaKey) {
      this.zoomBy(event.deltaY < 0 ? 1.25 : 0.8, pt.t);
      return;
    }
    const span = this.view.end - this.view.start;
    const delta = (Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY) / 600;
    const start = clamp(this.view.start + delta * span, 0, Math.max(0, this.ed.duration - span));
    this.view = { start, end: start + span };
    this.refresh();
  }
}
