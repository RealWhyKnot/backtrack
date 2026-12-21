import { clamp, elem, fmtTime } from "../dom.ts";

export class ClipSkimmer {
  private target: HTMLElement | null = null;
  private video: HTMLVideoElement | null = null;
  private delay = 0;
  private timeout = 0;
  private position = 0;
  private readonly time = elem("span", { class: "skim-time", "aria-hidden": "true" });
  private readonly progress = elem("span", { class: "skim-progress", "aria-hidden": "true" });

  move(thumb: HTMLElement, event: PointerEvent, id: number): void {
    if (event.pointerType === "touch" || event.buttons) return;
    const rect = thumb.getBoundingClientRect();
    if (!rect.width) return;
    this.position = clamp((event.clientX - rect.left) / rect.width, 0, 1);
    if (this.target === thumb) {
      if (this.video) this.seek(this.video);
      return;
    }
    this.stop();
    this.target = thumb;
    this.delay = window.setTimeout(() => this.load(thumb, id), 240);
  }

  private load(thumb: HTMLElement, id: number): void {
    if (this.target !== thumb || !thumb.isConnected) return;
    const video = elem("video", { playsinline: true, preload: "auto", width: 320, height: 180, "aria-hidden": "true" });
    this.video = video;
    video.muted = true;
    video.onloadedmetadata = () => this.seek(video);
    video.onloadeddata = video.onseeked = () => {
      if (video !== this.video || video.seeking || video.readyState < 2) return;
      if (this.seek(video)) return;
      clearTimeout(this.timeout);
      video.dataset["ready"] = "true";
      this.time.textContent = fmtTime(video.currentTime, 1);
      this.progress.style.setProperty("--position", String(video.currentTime / video.duration));
    };
    video.onerror = () => this.stop();
    thumb.append(video, this.time, this.progress);
    this.timeout = window.setTimeout(() => this.stop(), 8000);
    video.src = `/media/clip/${id}`;
  }

  private seek(video: HTMLVideoElement): boolean {
    if (!Number.isFinite(video.duration) || video.duration <= 0 || video.seeking) return false;
    const target = this.position * Math.max(0, video.duration - 0.04);
    if (Math.abs(target - video.currentTime) < 0.025) return false;
    video.currentTime = target;
    return true;
  }

  stop(container?: Element): void {
    if (container && !container.contains(this.target)) return;
    this.target = null;
    clearTimeout(this.delay);
    clearTimeout(this.timeout);
    const video = this.video;
    if (!video) return;
    this.video = null;
    video.onloadedmetadata = video.onloadeddata = video.onseeked = video.onerror = null;
    video.removeAttribute("src");
    video.load();
    video.remove();
    this.time.remove();
    this.progress.remove();
  }
}
