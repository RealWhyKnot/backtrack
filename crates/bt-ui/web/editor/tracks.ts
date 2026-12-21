import { elem } from "../dom.ts";

export type TrackSource = { index: number; url: string };
export type TrackGain = { index: number; gain: number };

type Lane = { index: number; audio: HTMLAudioElement; gain: GainNode | null; isReady: boolean; isFailed: boolean };

const DRIFT = 0.12;

function warnUnlessAborted(err: unknown): void {
  if (!(err instanceof DOMException && err.name === "AbortError")) console.warn("A sound track could not start playing", err);
}

export class TrackAudio {
  readonly root: HTMLDivElement;
  lanes: Lane[] = [];
  ctx: AudioContext | null = null;
  isWireFailed = false;

  constructor() {
    this.root = elem("div", { class: "track-audio", hidden: true });
  }

  load(sources: readonly TrackSource[]): void {
    this.destroy();
    this.lanes = sources.map(({ index, url }) => {
      const audio = elem("audio", { preload: "auto", "data-track": String(index) });
      const lane: Lane = { index, audio, gain: null, isReady: false, isFailed: false };
      audio.addEventListener("canplay", () => {
        lane.isReady = true;
      });
      audio.addEventListener("error", () => {
        lane.isFailed = true;
        console.warn(`Sound track ${index} could not be loaded`);
      });
      audio.src = url;
      this.root.append(audio);
      return lane;
    });
  }

  get isReady(): boolean {
    return this.lanes.length > 0 && this.lanes.every((layer) => layer.isReady && !layer.isFailed);
  }

  follow(time: number, rate: number, isPlaying: boolean): void {
    if (!this.isReady) {
      for (const { audio } of this.lanes) if (!audio.paused) audio.pause();
      return;
    }
    for (const { audio } of this.lanes) {
      if (audio.playbackRate !== rate) audio.playbackRate = rate;
      const isOff = Math.abs(audio.currentTime - time) > DRIFT;
      if (!isPlaying) {
        if (!audio.paused) audio.pause();
        if (isOff && !audio.seeking) audio.currentTime = time;
        continue;
      }
      if (isOff && !audio.seeking) audio.currentTime = time;
      if (audio.paused) void audio.play().catch(warnUnlessAborted);
    }
  }

  setGains(gains: readonly TrackGain[]): void {
    this.wire();
    for (const lane of this.lanes) {
      const gain = gains.find((game) => game.index === lane.index)?.gain ?? 0;
      const text = gain.toFixed(2);
      if (lane.audio.dataset["gain"] !== text) lane.audio.dataset["gain"] = text;
      if (lane.gain) {
        if (lane.gain.gain.value !== gain) lane.gain.gain.value = gain;
      } else {
        lane.audio.volume = Math.max(0, Math.min(1, gain));
      }
    }
  }

  wire(): void {
    if (!this.ctx && !this.isWireFailed && this.lanes.length) {
      try {
        const ctx = new AudioContext();
        for (const lane of this.lanes) {
          const gain = ctx.createGain();
          ctx.createMediaElementSource(lane.audio).connect(gain).connect(ctx.destination);
          lane.gain = gain;
        }
        this.ctx = ctx;
      } catch (err) {
        this.isWireFailed = true;
        for (const lane of this.lanes) lane.gain = null;
        console.warn("Sound tracks play without volume boost", err);
      }
    }
    if (this.ctx?.state === "suspended") void this.ctx.resume().catch(warnUnlessAborted);
  }

  destroy(): void {
    for (const { audio } of this.lanes) {
      audio.pause();
      audio.removeAttribute("src");
      audio.load();
      audio.remove();
    }
    this.lanes = [];
    this.isWireFailed = false;
    const ctx = this.ctx;
    this.ctx = null;
    if (ctx) void ctx.close().catch(warnUnlessAborted);
  }
}
