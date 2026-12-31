type ClockActions = { tick: () => boolean; draw: (at: number) => void; frameLength: () => number };

export class PlaybackClock {
  private readonly video: HTMLVideoElement;
  private readonly actions: ClockActions;
  private readonly hasFrames: boolean;
  private animation: number | null = null;
  private frame: number | null = null;
  private lastFrame: number | null = null;
  private lastTick = Number.NEGATIVE_INFINITY;
  private isRunning = false;

  constructor(video: HTMLVideoElement, actions: ClockActions) {
    this.video = video;
    this.actions = actions;
    this.hasFrames = typeof video.requestVideoFrameCallback === "function" && typeof video.cancelVideoFrameCallback === "function";
  }

  start(): void {
    if (!this.isRunning) this.lastTick = Number.NEGATIVE_INFINITY;
    this.isRunning = true;
    this.schedule();
  }

  stop(): void {
    this.isRunning = false;
    if (this.frame !== null) this.video.cancelVideoFrameCallback(this.frame);
    if (this.animation !== null) cancelAnimationFrame(this.animation);
    this.frame = null;
    this.animation = null;
    this.lastFrame = null;
  }

  private schedule(): void {
    if (!this.isRunning || this.video.paused || this.video.ended) return;
    this.animation ??= requestAnimationFrame(this.advance);
    if (this.hasFrames && this.frame === null) this.frame = this.video.requestVideoFrameCallback(this.present);
  }

  private ready(): boolean {
    const video = this.video;
    return this.isRunning && !video.paused && !video.ended && !video.seeking && video.readyState >= 2;
  }

  private readonly advance = (): void => {
    this.animation = null;
    if (this.ready()) {
      const video = this.video;
      const now = video.currentTime;
      if (!this.hasFrames) {
        const quality = typeof video.getVideoPlaybackQuality === "function" ? video.getVideoPlaybackQuality() : null;
        const count = quality ? quality.totalVideoFrames - quality.droppedVideoFrames : 0;
        this.paint(count || Math.floor(now / this.actions.frameLength()), now);
      }
      if (Math.abs(now - this.lastTick) >= video.playbackRate / 60) {
        this.lastTick = now;
        this.actions.tick();
      }
    }
    this.schedule();
  };

  private readonly present: VideoFrameRequestCallback = (_now, metadata) => {
    this.frame = null;
    if (this.ready()) this.paint(metadata.presentedFrames, metadata.mediaTime);
    this.schedule();
  };

  private paint(frame: number, at: number): void {
    if (frame === this.lastFrame) return;
    this.lastFrame = frame;
    this.lastTick = this.video.currentTime;
    if (this.actions.tick()) this.actions.draw(at);
  }
}
