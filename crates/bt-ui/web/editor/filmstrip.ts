import { clamp } from "../dom.ts";
import type { Scene, View } from "./timeline-scene.ts";

const WIDTH = 160;
const HEIGHT = 90;
const CACHE_SIZE = 72;

export class Filmstrip {
  private readonly cache = new Map<number, HTMLCanvasElement>();
  private readonly redraw: () => void;
  private url = "";
  private duration = 0;
  private spacing = 0;
  private samples: number[] = [];
  private delay = 0;
  private flushTimer = 0;
  private timeout = 0;
  private decoder: HTMLVideoElement | null = null;
  private cursor = 0;
  private target = 0;
  version = 0;

  constructor(redraw: () => void) {
    this.redraw = redraw;
  }

  private scheduleRedraw(isImmediate = false): void {
    this.version++;
    if (isImmediate) {
      if (this.flushTimer) {
        clearTimeout(this.flushTimer);
        this.flushTimer = 0;
      }
      this.redraw();
      return;
    }
    if (this.flushTimer) return;
    this.flushTimer = window.setTimeout(() => {
      this.flushTimer = 0;
      this.redraw();
    }, 150);
  }

  load(url: string, duration: number): void {
    this.destroy();
    this.url = url;
    this.duration = duration;
    this.scheduleRedraw(true);
  }

  destroy(): void {
    this.url = "";
    clearTimeout(this.delay);
    clearTimeout(this.flushTimer);
    this.flushTimer = 0;
    this.release();
    this.samples = [];
    this.cache.clear();
    this.version++;
  }

  private release(): void {
    clearTimeout(this.timeout);
    const video = this.decoder;
    if (!video) return;
    this.decoder = null;
    video.removeEventListener("loadedmetadata", this.next);
    video.removeEventListener("seeked", this.capture);
    video.removeEventListener("error", this.failed);
    video.removeAttribute("src");
    video.load();
  }

  private readonly failed = (): void => {
    this.release();
    this.url = "";
  };

  private readonly start = (): void => {
    if (!this.url || this.samples.every((time) => this.cache.has(time))) return;
    const video = document.createElement("video");
    this.decoder = video;
    this.cursor = 0;
    video.muted = true;
    video.preload = "auto";
    video.width = WIDTH;
    video.height = HEIGHT;
    video.addEventListener("loadedmetadata", this.next);
    video.addEventListener("seeked", this.capture);
    video.addEventListener("error", this.failed);
    this.timeout = window.setTimeout(this.failed, 20000);
    video.src = this.url;
  };

  private readonly next = (): void => {
    const video = this.decoder;
    if (!video) return;
    while (this.cursor < this.samples.length) {
      const time = this.samples[this.cursor++];
      if (time === undefined || this.cache.has(time) || time >= video.duration) continue;
      this.target = time;
      video.currentTime = time;
      return;
    }
    this.release();
  };

  private readonly capture = (): void => {
    const video = this.decoder;
    if (!video || video.seeking) return;
    if (!video.videoWidth || !video.videoHeight) {
      this.failed();
      return;
    }
    const still = document.createElement("canvas");
    still.width = WIDTH;
    still.height = HEIGHT;
    const ctx = still.getContext("2d");
    if (!ctx) {
      this.failed();
      return;
    }
    const scale = Math.max(WIDTH / video.videoWidth, HEIGHT / video.videoHeight);
    const width = video.videoWidth * scale;
    const height = video.videoHeight * scale;
    try {
      ctx.drawImage(video, (WIDTH - width) / 2, (HEIGHT - height) / 2, width, height);
    } catch (error) {
      this.failed();
      if (!(error instanceof DOMException && error.name === "InvalidStateError")) throw error;
      return;
    }
    if (this.cache.size >= CACHE_SIZE) {
      for (const time of this.cache.keys()) {
        if (this.samples.includes(time)) continue;
        this.cache.delete(time);
        break;
      }
    }
    this.cache.set(this.target, still);
    const hasMore = this.samples.slice(this.cursor).some((time) => !this.cache.has(time) && time < video.duration);
    this.scheduleRedraw(!hasMore);
    this.next();
  };

  private sample(view: View, width: number): void {
    if (!this.url || width < 2 || this.duration <= 0) return;
    const span = view.end - view.start;
    if (span <= 0) return;
    const level = Math.max(0, Math.round(Math.log2(this.duration / span)));
    const count = clamp(Math.round(width / 92), 8, 24) * 2 ** level;
    const spacing = this.duration / count;
    const start = Math.floor(view.start / spacing);
    const end = Math.min(count, Math.ceil(view.end / spacing));
    if (spacing === this.spacing && this.samples.length === end - start && this.samples[0] === (start + 0.5) * spacing) return;
    this.spacing = spacing;
    this.samples = Array.from({ length: end - start }, (_sample, index) => (start + index + 0.5) * spacing);
    if (this.samples.every((time) => this.cache.has(time))) return;
    clearTimeout(this.delay);
    if (this.decoder) {
      this.cursor = 0;
      if (!this.decoder.seeking && this.decoder.readyState >= 1) this.next();
      return;
    }
    this.delay = window.setTimeout(this.start, 150);
  }

  draw(ctx: CanvasRenderingContext2D, scene: Scene, top: number, bottom: number): boolean {
    this.sample(scene.view, scene.canvas.width / scene.dpr);
    let hasFrames = false;
    for (const time of this.samples) {
      const image = this.cache.get(time);
      if (!image) continue;
      const left = Math.round(scene.xAt(time - this.spacing / 2));
      const right = Math.round(scene.xAt(time + this.spacing / 2));
      const width = right - left - 1;
      const height = bottom - top;
      if (width <= 0 || height <= 0) continue;
      const scale = Math.max(width / WIDTH, height / HEIGHT);
      const sw = width / scale;
      const sh = height / scale;
      ctx.drawImage(image, (WIDTH - sw) / 2, (HEIGHT - sh) / 2, sw, sh, left, top, width, height);
      hasFrames = true;
    }
    return hasFrames;
  }
}
