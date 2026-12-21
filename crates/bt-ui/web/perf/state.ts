import { clamp } from "../dom.ts";
import type { BufferPerf, PerfResponse } from "./shapes.ts";
import { num, phaseOf, type Phase } from "./format.ts";

const KEEP_SAMPLES = 200;

export type Sample = {
  t: number;
  phase: Phase;
  has: boolean;
  ws: number;
  priv: number;
  peak: number;
  cpuMs: number;
  faultCount: number;
  writeBytes: number;
  threads: number;
  handles: number;
  pushed: number | null;
  winWs: number;
  cpu: number | null;
  faults: number | null;
  writes: number | null;
  rate: number;
  dt: number;
};

export type Column = { at: number; dur: number; rate: number; isEstimate: boolean };

export type Keyframe = { at: number };

export type PerfState = {
  hist: Sample[];
  columns: Column[];
  keyframes: Keyframe[];
  seenKeyframes: Set<number>;
  latest: PerfResponse | null;
  lastEventsKey: string;
  samples: number;
  tapeClock: number;
  tapePhase: Phase;
  isStale: boolean;
};

export function createState(): PerfState {
  return {
    hist: [],
    columns: [],
    keyframes: [],
    seenKeyframes: new Set(),
    latest: null,
    lastEventsKey: "",
    samples: 0,
    tapeClock: 0,
    tapePhase: "off",
    isStale: false,
  };
}

function sampleOf(body: PerfResponse): Sample {
  const res = body.recorder;
  const project = res?.process;
  const buffer = res?.buffer;
  return {
    t: num(res ? res.at_ms : body.at_ms),
    phase: phaseOf(body),
    has: res !== null,
    ws: num(project?.working_set),
    priv: num(project?.private_bytes),
    peak: num(project?.peak_working_set),
    cpuMs: num(project?.cpu_ms),
    faultCount: num(project?.page_faults),
    writeBytes: num(project?.write_bytes),
    threads: num(project?.threads),
    handles: num(project?.handles),
    pushed: buffer ? num(buffer.pushed_bytes) : null,
    winWs: num(body.window.process.working_set),
    cpu: null,
    faults: null,
    writes: null,
    rate: 0,
    dt: 1,
  };
}

function derive(cur: Sample, prev: Sample | undefined): void {
  if (!prev || !cur.has) return;
  const dt = (cur.t - prev.t) / 1000;
  if (dt > 0.2 && dt < 30) {
    cur.cpu = clamp(((cur.cpuMs - prev.cpuMs) / (dt * 1000)) * 100, 0, 6400);
    cur.faults = Math.max(0, (cur.faultCount - prev.faultCount) / dt);
    cur.writes = Math.max(0, (cur.writeBytes - prev.writeBytes) / dt);
    cur.rate = cur.pushed !== null && prev.pushed !== null ? Math.max(0, (cur.pushed - prev.pushed) / dt) : 0;
    cur.dt = dt;
  } else if (dt <= 0.2) {
    cur.cpu = prev.cpu;
    cur.faults = prev.faults;
    cur.writes = prev.writes;
    if (dt === 0) cur.rate = prev.rate;
  }
}

function backfill(state: PerfState, buffer: BufferPerf): void {
  const secs = clamp(num(buffer.seconds), 0, num(buffer.keep_seconds) || 3600);
  const bytes = num(buffer.bytes_used);
  if (secs < 1 || bytes <= 0) return;
  const rate = bytes / secs;
  for (let at = state.tapeClock - secs * 1000 + 1000; at <= state.tapeClock + 1; at += 1000) {
    state.columns.push({ at, dur: 1000, rate, isEstimate: true });
  }
}

export function ingest(state: PerfState, body: PerfResponse): Sample {
  state.latest = body;
  state.samples++;
  state.isStale = false;
  const cur = sampleOf(body);
  const prev = state.hist.at(-1);
  const res = body.recorder;
  derive(cur, prev);
  const hasBuffer = res !== null && res.buffer !== null;
  if (!hasBuffer) {
    state.columns = [];
    state.keyframes = [];
    state.seenKeyframes.clear();
    state.tapeClock = 0;
  }
  if (!res) state.hist = [];
  if (res && (!prev || cur.t > prev.t)) {
    state.hist.push(cur);
    while (state.hist.length > KEEP_SAMPLES) state.hist.shift();
    if (res.buffer) {
      if (prev && cur.phase === "recording") {
        state.tapeClock += clamp(cur.t - prev.t, 0, 30_000);
      }
      if (!state.columns.length) backfill(state, res.buffer);
      if (cur.rate > 0) state.columns.push({ at: state.tapeClock, dur: clamp(cur.dt, 0.2, 3) * 1000, rate: cur.rate, isEstimate: false });
      const keepMs = (num(res.buffer.keep_seconds) || num(body.config.buffer_seconds) || 120) * 1000;
      const cutoff = state.tapeClock - keepMs - 5000;
      while (state.columns[0] && state.columns[0].at < cutoff) state.columns.shift();
      const marks = res.buffer.keyframes_ms;
      for (const key of marks) {
        if (state.seenKeyframes.has(key)) continue;
        state.seenKeyframes.add(key);
        state.keyframes.push({ at: state.tapeClock - Math.max(0, cur.t - key) });
      }
      while (state.keyframes[0] && state.keyframes[0].at < cutoff) state.keyframes.shift();
      if (state.seenKeyframes.size > 512) {
        const keep = new Set(marks);
        for (const key of state.seenKeyframes) if (!keep.has(key)) state.seenKeyframes.delete(key);
      }
    }
  }
  state.tapePhase = hasBuffer ? cur.phase : "off";
  return cur;
}
