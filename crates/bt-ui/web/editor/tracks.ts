import { elem } from "../dom.ts";
import { trackLevel } from "./audio-ranges.ts";
import type { Project } from "./model.ts";

export type TrackSource = { index: number; url: string };

type Lane = { index: number; audio: HTMLAudioElement; gain: GainNode | null; level: number | null; isReady: boolean; isFailed: boolean };

const DRIFT = 0.12;

function warnUnlessAborted(err: unknown): void {
  if (!(err instanceof DOMException && err.name === "AbortError")) console.warn("A sound track could not start playing", err);
}

export class TrackAudio {
  readonly root: HTMLDivElement;
  lanes: Lane[] = [];
  ctx: AudioContext | null = null;
  isWireFailed = false;

  private readonly onChange: () => void;

  constructor(onChange: () => void) {
    this.onChange = onChange;
    this.root = elem("div", { class: "track-audio", hidden: true });
  }

  load(sources: readonly TrackSource[]): void {
    this.destroy();
    this.lanes = sources.map(({ index, url }) => {
      const audio = elem("audio", { preload: "auto", "data-track": String(index) });
      const lane: Lane = { index, audio, gain: null, level: null, isReady: false, isFailed: false };
      audio.addEventListener("canplay", () => {
        if (lane.isReady || !this.lanes.includes(lane)) return;
        lane.isReady = true;
        if (this.isReady) this.onChange();
      });
      audio.addEventListener("error", () => {
        if (!this.lanes.includes(lane)) return;
        lane.isFailed = true;
        this.onChange();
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
      const isOff = Math.abs(audio.currentTime - time) > (audio.paused || !isPlaying ? 0.002 : DRIFT);
      if (!isPlaying) {
        if (!audio.paused) audio.pause();
        if (isOff && !audio.seeking) audio.currentTime = time;
        continue;
      }
      if (isOff && !audio.seeking) audio.currentTime = time;
      if (audio.paused) void audio.play().catch(warnUnlessAborted);
    }
  }

  setGains(project: Project, time: number, solo: number | null, fade: number): void {
    for (const [index, lane] of this.lanes.entries()) {
      const track = project.audio[index];
      const gain = track?.index === lane.index ? trackLevel(project, track, time, solo) * fade : 0;
      if (lane.level === gain) continue;
      lane.level = gain;
      const text = gain.toFixed(2);
      if (lane.audio.dataset["gain"] !== text) lane.audio.dataset["gain"] = text;
      if (lane.gain) {
        if (lane.audio.volume !== 1) lane.audio.volume = 1;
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
        this.ctx = ctx;
        for (const lane of this.lanes) {
          const gain = ctx.createGain();
          gain.gain.value = 0;
          ctx.createMediaElementSource(lane.audio).connect(gain).connect(ctx.destination);
          lane.gain = gain;
          lane.level = null;
        }
      } catch (err) {
        this.isWireFailed = true;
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
