import { elem, type Child } from "../dom.ts";
import type { Editor } from "./context.ts";
import { viewRect, cropRect, inCut, keptSpans, fadeAlpha, FULL, EPS, zoomAt, type Project, type Rect } from "./model.ts";
import { moveStageDrag, stageHoverCursor, startStageDrag, type DragState, type Pointer, type StageDragContext, type StageMode } from "./stage-drag.ts";
import { TrackAudio } from "./tracks.ts";
import { drawStage, syncVideoBox } from "./stage-video.ts";

const PAD = 12;

export type PlayerMode = StageMode;

type NoteContent = Child | readonly Child[];

function canvasContext(canvas: HTMLCanvasElement): CanvasRenderingContext2D {
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("The preview canvas has no 2d context");
  return ctx;
}

function isNoteChild(child: unknown): child is Node | string {
  if (typeof child === "string") return child !== "";
  return child instanceof Node;
}

function projectOf(ed: Editor): Project {
  if (!ed.project) throw new Error("The editor has no project yet");
  return ed.project;
}

export class Player {
  readonly ed: Editor;
  readonly clip: HTMLDivElement;
  readonly video: HTMLVideoElement;
  readonly canvas: HTMLCanvasElement;
  readonly ctx: CanvasRenderingContext2D;
  readonly note: HTMLDivElement;
  readonly toolLabel: HTMLDivElement;
  readonly root: HTMLDivElement;
  readonly resize: ResizeObserver;
  readonly tracks = new TrackAudio();
  mode: PlayerMode = "output";
  box = { x: 0, y: 0, w: 0, h: 0 };
  dpr = window.devicePixelRatio || 1;
  pending = 0;
  private frameRequest: { kind: "video" | "animation"; id: number } | null = null;
  private lastFrame: number | null = null;
  private isDestroyed = false;
  private isWaiting = false;
  private hasCanvasContent = true;
  private overlayKey = "";
  private cursor = "";
  private queuedSeek: number | null = null;
  private lastVolumeKey = "";
  reverseTimer = 0;
  reverseRate = 1;
  drag: DragState | null = null;
  isReady = false;

  constructor(ed: Editor) {
    this.ed = ed;
    this.video = elem("video", { preload: "auto", width: 1280, height: 720, playsinline: true, disablepictureinpicture: true, "aria-hidden": "true" });
    this.clip = elem("div", { class: "stage-clip", "aria-hidden": "true" }, this.video);
    this.canvas = elem("canvas", { "aria-label": "Video preview", role: "img" });
    this.ctx = canvasContext(this.canvas);
    this.note = elem("div", { class: "stage-note", hidden: true });
    this.toolLabel = elem("div", { class: "stage-tool", hidden: true });
    this.root = elem("div", { class: "stage" }, this.clip, this.canvas, this.note, this.tracks.root);
    this.resize = new ResizeObserver(() => this.layout());
    this.resize.observe(this.root);
    this.bind();
  }

  bind(): void {
    const video = this.video;
    video.addEventListener("loadedmetadata", () => {
      if (this.isDestroyed) return;
      this.isReady = true;
      this.ed.onMetadata(video);
      this.layout();
    });
    video.addEventListener("loadeddata", () => this.invalidate());
    video.addEventListener("seeking", () => {
      if (!this.isDestroyed) this.followTracks();
    });
    video.addEventListener("seeked", () => {
      if (this.isDestroyed) return;
      if (this.queuedSeek !== null) {
        const next = this.queuedSeek;
        this.queuedSeek = null;
        if (Math.abs(next - video.currentTime) > 0.001) {
          video.currentTime = next;
          this.invalidate();
          return;
        }
      }
      this.invalidate();
      this.ed.onTime(video.currentTime);
      this.followTracks();
    });
    video.addEventListener("play", () => {
      if (!this.isDestroyed && !video.paused) this.ed.onPlayState(true);
    });
    video.addEventListener("playing", () => {
      if (this.isDestroyed || video.paused) return;
      this.isWaiting = false;
      this.followTracks();
      this.scheduleFrame();
    });
    video.addEventListener("waiting", () => {
      if (this.isDestroyed) return;
      this.isWaiting = true;
      this.stopFrames();
      this.followTracks();
    });
    video.addEventListener("pause", () => {
      if (this.isDestroyed || !video.paused) return;
      this.stopFrames();
      this.followTracks();
      this.ed.onPlayState(this.reverseTimer !== 0);
      this.ed.onTime(video.currentTime);
    });
    video.addEventListener("ended", () => {
      if (!this.isDestroyed && this.ed.isLooping && video.ended && this.ed.project) this.play();
    });
    video.addEventListener("error", () => {
      if (this.isDestroyed || !video.error) return;
      this.isReady = false;
      this.isWaiting = true;
      this.queuedSeek = null;
      this.stopFrames();
      this.stopReverse();
      this.followTracks();
      this.ed.onPlayState(false);
      this.ed.onVideoError();
    });
    const canvas = this.canvas;
    canvas.addEventListener("pointerdown", (event) => this.pointerDown(event));
    canvas.addEventListener("pointermove", (event) => this.pointerMove(event));
    canvas.addEventListener("pointerup", (event) => this.pointerUp(event));
    canvas.addEventListener("pointercancel", (event) => this.pointerUp(event));
    canvas.addEventListener("dblclick", (event) => {
      if (this.mode === "output") this.ed.togglePlay();
      event.preventDefault();
    });
  }

  load(url: string): void {
    this.isReady = false;
    this.isWaiting = false;
    this.queuedSeek = null;
    this.lastVolumeKey = "";
    this.stopReverse();
    this.stopFrames();
    this.lastFrame = null;
    this.root.classList.remove("direct-video");
    this.hasCanvasContent = true;
    this.overlayKey = "";
    this.video.src = url;
    this.invalidate();
  }

  followTracks(): void {
    const video = this.video;
    this.tracks.follow(video.currentTime, video.playbackRate, !video.paused && !video.seeking && !this.isWaiting);
  }

  destroy(): void {
    this.isDestroyed = true;
    this.stopFrames();
    this.stopReverse();
    this.tracks.destroy();
    this.resize.disconnect();
    this.video.pause();
    this.video.removeAttribute("src");
    this.video.load();
    cancelAnimationFrame(this.pending);
  }

  showNote(children: NoteContent): void {
    this.note.replaceChildren(...[children].flat().filter(isNoteChild));
    this.note.hidden = false;
  }

  hideNote(): void {
    this.note.hidden = true;
  }

  get time(): number {
    return this.queuedSeek ?? (this.video.currentTime || 0);
  }

  setMode(mode: PlayerMode): void {
    if (this.mode === mode) return;
    this.mode = mode;
    const label = mode === "crop" ? "Crop: the whole video is shown" : mode === "zoom" ? "Zoom: the cropped video is shown" : "";
    this.toolLabel.textContent = label;
    this.toolLabel.hidden = !label;
    this.layout();
    this.invalidate();
  }

  region(project: Project, time: number): Rect {
    if (this.mode === "crop") return FULL;
    if (this.mode === "zoom") return cropRect(project);
    return viewRect(project, time);
  }

  aspect(): number {
    const src = this.ed.src;
    const box = this.mode === "crop" || !this.ed.project ? FULL : cropRect(this.ed.project);
    return (box.w * src.w) / (box.h * src.h);
  }

  layout(): void {
    const rect = this.root.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const hasScaleChanged = this.dpr !== dpr;
    this.dpr = dpr;
    const canvasW = Math.max(1, Math.round(rect.width * this.dpr));
    const canvasH = Math.max(1, Math.round(rect.height * this.dpr));
    const hasSizeChanged = this.canvas.width !== canvasW || this.canvas.height !== canvasH;
    if (this.canvas.width !== canvasW) this.canvas.width = canvasW;
    if (this.canvas.height !== canvasH) this.canvas.height = canvasH;
    if (hasSizeChanged) {
      this.hasCanvasContent = false;
      this.overlayKey = "";
    }
    const width = `${rect.width}px`;
    const height = `${rect.height}px`;
    if (this.canvas.style.getPropertyValue("--canvas-width") !== width) this.canvas.style.setProperty("--canvas-width", width);
    if (this.canvas.style.getPropertyValue("--canvas-height") !== height) this.canvas.style.setProperty("--canvas-height", height);
    const pad = PAD * this.dpr;
    const availW = Math.max(1, canvasW - pad * 2);
    const availH = Math.max(1, canvasH - pad * 2);
    const aspect = this.aspect();
    let spanW = availW;
    let hh = spanW / aspect;
    if (hh > availH) {
      hh = availH;
      spanW = hh * aspect;
    }
    const box = { x: Math.round((canvasW - spanW) / 2), y: Math.round((canvasH - hh) / 2), w: Math.round(spanW), h: Math.round(hh) };
    const previous = this.box;
    const hasBoxChanged = previous.x !== box.x || previous.y !== box.y || previous.w !== box.w || previous.h !== box.h;
    this.box = box;
    syncVideoBox(this.clip, this.box, this.dpr);
    const frame = [this.box.x, this.box.y, this.box.w, this.box.h].map((count) => Math.round((count / this.dpr) * 10) / 10).join(",");
    if (this.canvas.dataset["frame"] !== frame) this.canvas.dataset["frame"] = frame;
    if (hasSizeChanged || hasScaleChanged || hasBoxChanged) this.invalidate();
  }

  frameBoxCss(): { x: number; y: number; w: number; h: number } {
    const rect = this.canvas.getBoundingClientRect();
    return { x: rect.left + this.box.x / this.dpr, y: rect.top + this.box.y / this.dpr, w: this.box.w / this.dpr, h: this.box.h / this.dpr };
  }

  invalidate(): void {
    if (this.pending || this.isDestroyed) return;
    this.pending = requestAnimationFrame(() => {
      this.pending = 0;
      if (!this.isDestroyed) this.draw();
    });
  }

  private stopFrames(): void {
    const request = this.frameRequest;
    this.frameRequest = null;
    if (request?.kind === "video") this.video.cancelVideoFrameCallback(request.id);
    else if (request) cancelAnimationFrame(request.id);
  }

  private scheduleFrame(): void {
    const video = this.video;
    if (this.frameRequest || this.isDestroyed || this.isWaiting || video.paused || video.ended) return;
    if (typeof video.requestVideoFrameCallback === "function" && typeof video.cancelVideoFrameCallback === "function") {
      this.frameRequest = {
        kind: "video",
        id: video.requestVideoFrameCallback((_now, frame) => this.presentFrame(frame.presentedFrames, frame.mediaTime)),
      };
    } else {
      this.frameRequest = {
        kind: "animation",
        id: requestAnimationFrame(() => {
          const quality = typeof video.getVideoPlaybackQuality === "function" ? video.getVideoPlaybackQuality() : null;
          const frames = quality ? quality.totalVideoFrames - quality.droppedVideoFrames : 0;
          this.presentFrame(frames || Math.floor(video.currentTime / this.ed.frame()), this.time);
        }),
      };
    }
  }

  private presentFrame(frame: number, mediaTime: number): void {
    const video = this.video;
    this.frameRequest = null;
    if (this.isDestroyed || this.isWaiting || video.paused || video.ended) return;
    if (!video.seeking && video.readyState >= 2 && frame !== this.lastFrame) {
      this.lastFrame = frame;
      if (this.tick()) {
        cancelAnimationFrame(this.pending);
        this.pending = 0;
        this.draw(mediaTime);
      }
    }
    this.scheduleFrame();
  }

  tick(): boolean {
    const video = this.video;
    const project = projectOf(this.ed);
    const time = video.currentTime;
    const cut = inCut(project, time);
    if ((cut?.end ?? time) >= project.trim.end - EPS) {
      const first = this.ed.isLooping ? keptSpans(project)[0] : null;
      if (first) video.currentTime = first.start;
      else {
        this.pause();
        if (time !== project.trim.end) video.currentTime = project.trim.end;
      }
      return false;
    }
    if (cut) {
      video.currentTime = cut.end;
      return false;
    }
    this.applyVolume(time);
    this.followTracks();
    this.ed.onTime(time, true);
    return true;
  }

  applyVolume(time: number): void {
    const project = projectOf(this.ed);
    const video = this.video;
    const fade = fadeAlpha(project, time);
    if (this.tracks.isReady) {
      let key = `t:${fade.toFixed(4)}`;
      for (const track of project.audio) key += `|${track.index}:${track.mute ? 0 : track.volume}`;
      if (key === this.lastVolumeKey) return;
      this.lastVolumeKey = key;
      video.muted = true;
      this.tracks.setGains(project.audio.map((track) => ({ index: track.index, gain: track.mute ? 0 : track.volume * fade })));
      return;
    }
    const first = project.audio[0];
    const base = first ? (first.mute ? 0 : first.volume) : 1;
    const nextVol = Math.max(0, Math.min(1, base * fade));
    const key = `v:${nextVol.toFixed(4)}`;
    if (key === this.lastVolumeKey && !video.muted) return;
    this.lastVolumeKey = key;
    video.muted = false;
    video.volume = nextVol;
  }

  syncSpeed(): void {
    const speed = this.ed.project?.speed ?? 1;
    if (this.video.playbackRate !== speed) {
      this.video.playbackRate = speed;
      this.followTracks();
    }
    this.ed.onRate(speed);
  }

  play(): void {
    const queued = this.queuedSeek;
    this.queuedSeek = null;
    this.stopReverse();
    const video = this.video;
    if (!this.isReady || video.error) return;
    const project = projectOf(this.ed);
    const first = keptSpans(project)[0];
    if (!first) return;
    const now = queued ?? video.currentTime;
    const at = inCut(project, now)?.end ?? now;
    const next = at >= project.trim.end - 0.05 || at < first.start - EPS ? first.start : at;
    if (video.currentTime !== next) video.currentTime = next;
    this.syncSpeed();
    this.applyVolume(video.currentTime);
    void video.play().catch((err: unknown) => {
      if (!this.isDestroyed && !video.error && !(err instanceof DOMException && err.name === "AbortError")) {
        const reason = err instanceof Error ? err.message : String(err);
        const url = (video.currentSrc || video.src).split(/[?#]/, 1)[0];
        console.error("The preview could not start playing", this.ed.project?.source, url, video.readyState, video.networkState, reason);
      }
    });
  }

  pause(): void {
    const queued = this.queuedSeek;
    this.queuedSeek = null;
    this.stopReverse();
    this.video.pause();
    if (queued !== null && Math.abs(queued - this.video.currentTime) > 0.001) {
      this.video.currentTime = queued;
      this.ed.onTime(queued);
    }
    this.syncSpeed();
  }

  forward(): void {
    if (this.reverseTimer) this.stopReverse();
    if (!this.isReady || this.video.error) return;
    if (this.video.paused) {
      this.play();
      return;
    }
    this.video.playbackRate = Math.min(4, this.video.playbackRate * 2);
    this.followTracks();
    this.ed.onRate(this.video.playbackRate);
  }

  reverse(): void {
    const video = this.video;
    if (!this.isReady || video.error) return;
    if (!video.paused) video.pause();
    if (this.reverseTimer) {
      this.reverseRate = Math.min(4, this.reverseRate * 2);
      this.ed.onRate(-this.reverseRate);
      return;
    }
    this.reverseRate = 1;
    this.ed.onRate(-1);
    let last = performance.now();
    this.reverseTimer = window.setInterval(() => {
      if (video.seeking) return;
      const now = performance.now();
      const dt = (now - last) / 1000;
      last = now;
      const project = projectOf(this.ed);
      let time = video.currentTime - dt * this.reverseRate;
      const cut = project.cuts.find((cut) => time > cut.start && time < cut.end);
      if (cut) time = cut.start - 0.001;
      if (time <= project.trim.start) {
        time = project.trim.start;
        this.stopReverse();
      }
      video.currentTime = time;
    }, 90);
    this.ed.onPlayState(true);
  }

  stopReverse(): void {
    if (!this.reverseTimer) return;
    clearInterval(this.reverseTimer);
    this.reverseTimer = 0;
    if (!this.isDestroyed) {
      this.ed.onPlayState(!this.video.paused && !this.video.error);
      this.syncSpeed();
    }
  }

  seek(time: number): void {
    this.queuedSeek = null;
    const dur = this.ed.duration;
    this.video.currentTime = Math.max(0, Math.min(dur, time));
    this.ed.onTime(this.video.currentTime);
  }

  seekLive(time: number): void {
    const dur = this.ed.duration;
    const target = Math.max(0, Math.min(dur, time));
    if (this.video.seeking) {
      this.queuedSeek = target;
      this.ed.onTime(target);
      return;
    }
    this.queuedSeek = null;
    if (Math.abs(target - this.video.currentTime) > 0.0005) {
      this.video.currentTime = target;
    }
    this.ed.onTime(target);
  }

  draw(time = this.time): void {
    const isPageframe = document.documentElement.dataset["engine"] === "pageframe";
    if (this.video.seeking && !isPageframe) return;
    const project = this.ed.project;
    const result = drawStage({
      root: this.root,
      clip: this.clip,
      video: this.video,
      canvas: this.canvas,
      ctx: this.ctx,
      box: this.box,
      dpr: this.dpr,
      mode: this.mode,
      t: time,
      ed: this.ed,
      region: project ? this.region(project, time) : FULL,
      zoomRect: project ? this.zoomRect(project, time) : FULL,
      hasCanvasContent: this.hasCanvasContent,
      overlayKey: this.overlayKey,
    });
    this.hasCanvasContent = result.hasCanvasContent;
    this.overlayKey = result.overlayKey;
  }

  zoomRect(project: Project, time: number): Rect {
    const sel = this.ed.selection;
    if (sel?.kind === "zoom") {
      const key = project.zoom.find((key) => Math.abs(key.t - sel.t) < EPS);
      if (key && Math.abs(key.t - time) <= this.ed.frame() / 2) return key.rect;
    }
    return zoomAt(project, time);
  }

  local(event: PointerEvent): Pointer {
    const rect = this.canvas.getBoundingClientRect();
    const px = (event.clientX - rect.left) * this.dpr;
    const py = (event.clientY - rect.top) * this.dpr;
    const box = this.box;
    return { px, py, x: (px - box.x) / box.w, y: (py - box.y) / box.h };
  }

  private dragContext(): StageDragContext {
    return {
      ed: this.ed,
      ctx: this.ctx,
      box: this.box,
      dpr: this.dpr,
      mode: this.mode,
      time: this.time,
      zoomRect: (project, time) => this.zoomRect(project, time),
    };
  }

  pointerDown(event: PointerEvent): void {
    const project = this.ed.project;
    if (event.button !== 0 || !project) return;
    if (this.mode === "output") {
      this.ed.togglePlay();
      return;
    }
    this.drag = startStageDrag(this.dragContext(), project, this.local(event));
    if (this.drag) {
      this.canvas.setPointerCapture(event.pointerId);
      event.preventDefault();
    }
  }

  pointerMove(event: PointerEvent): void {
    const pt = this.local(event);
    if (!this.drag) {
      this.hover(pt);
      return;
    }
    moveStageDrag(this.ed, this.drag, pt, this.dpr, event.altKey);
  }

  pointerUp(event: PointerEvent): void {
    if (!this.drag) return;
    const drag = this.drag;
    this.drag = null;
    if (this.canvas.hasPointerCapture(event.pointerId)) this.canvas.releasePointerCapture(event.pointerId);
    if (drag.hasMoved) this.ed.settle();
  }

  hover(pt: Pointer): void {
    const project = this.ed.project;
    if (!project) return;
    const cursor = stageHoverCursor(this.dragContext(), project, pt);
    if (this.cursor !== cursor) {
      this.cursor = cursor;
      this.canvas.style.setProperty("--cursor", cursor);
    }
  }
}
