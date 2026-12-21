import { clamp, clear, fmtBytes, elem } from "../dom.ts";
import type { AdapterMemory, PerfResponse } from "./shapes.ts";
import { PHASE_TEXT, clock, eventMessage, num, primaryAdapter, rate, videoFormat, type Phase } from "./format.ts";
import { type Colors, kindColor } from "./palette.ts";
import type { PerfState, Sample } from "./state.ts";
import type { DetailKey, GpuRow, View } from "./view.ts";

const INACTIVE_WRITE_NOTES = {
  paused: "Paused",
  idle: "Idle",
  linger: "Keeping buffer",
  holding: "Holding buffer",
  off: "",
  waiting: "Waiting\u2026",
  recording: "",
} as const satisfies Record<Phase, string>;

export function showNotice(view: View, text: string): void {
  view.notice.textContent = text;
  view.notice.hidden = !text;
}

export function showStale(view: View, text: string): void {
  view.scroller.dataset["stale"] = "true";
  view.phasePill.dataset["phase"] = "stale";
  view.phasePill.textContent = "No data";
  showNotice(view, text);
}

function fmtPct(value: number): string {
  return `${value.toFixed(value < 10 ? 1 : 0)}%`;
}

function setTone(el: HTMLElement, tone: string | null): void {
  if (tone) el.dataset["tone"] = tone;
  else delete el.dataset["tone"];
}

function updateSummary(view: View, body: PerfResponse, cur: Sample): void {
  const { stats } = view;
  const res = body.recorder;
  const phase = cur.phase;

  if (cur.has && cur.cpu !== null) {
    stats.cpu.value.textContent = fmtPct(cur.cpu);
    stats.cpu.note.textContent = "of one core";
  } else if (cur.has) {
    stats.cpu.value.textContent = "-";
    stats.cpu.note.textContent = "Measuring\u2026";
  } else {
    stats.cpu.value.textContent = "-";
    stats.cpu.note.textContent = "of one core";
  }

  stats.memory.value.textContent = cur.has ? fmtBytes(cur.ws) : fmtBytes(cur.winWs);
  stats.memory.note.textContent = cur.has ? `Peak ${fmtBytes(cur.peak)}` : "This window";

  const primary = res ? primaryAdapter(res.adapters) : null;
  if (cur.has && primary) {
    const usage = num(primary.local_usage);
    const budget = num(primary.local_budget);
    stats.vram.value.textContent = fmtBytes(usage);
    if (budget > 0) {
      const pct = Math.round((usage / budget) * 100);
      stats.vram.note.textContent = `${pct}% of ${fmtBytes(budget)}`;
      setTone(stats.vram.value, usage > budget ? "bad" : usage > budget * 0.8 ? "warn" : null);
    } else {
      stats.vram.note.textContent = "No budget reported";
      setTone(stats.vram.value, null);
    }
  } else {
    stats.vram.value.textContent = "-";
    setTone(stats.vram.value, null);
    stats.vram.note.textContent = phase === "off" ? "" : !res ? "Waiting\u2026" : "No adapters reported";
  }

  if (cur.has && cur.writes !== null) {
    stats.writes.value.textContent = rate(cur.writes);
    if (phase === "recording") {
      const dropped = Math.round(num(res?.encoder?.dropped ?? body.status?.dropped_frames));
      stats.writes.note.textContent = dropped === 1 ? "1 dropped frame" : `${dropped} dropped frames`;
      setTone(stats.writes.note, dropped > 0 ? "warn" : null);
    } else {
      stats.writes.note.textContent = INACTIVE_WRITE_NOTES[phase];
      setTone(stats.writes.note, null);
    }
  } else if (cur.has) {
    stats.writes.value.textContent = "-";
    stats.writes.note.textContent = "Measuring\u2026";
    setTone(stats.writes.note, null);
  } else {
    stats.writes.value.textContent = "-";
    stats.writes.note.textContent = INACTIVE_WRITE_NOTES[phase];
    setTone(stats.writes.note, null);
  }
}

function captureValue(value: number | undefined, fallback: number | undefined): number {
  return (value === 0 ? undefined : value) ?? fallback ?? 0;
}

function updateBuffer(view: View, body: PerfResponse, cur: Sample): void {
  const res = body.recorder;
  const box = res?.buffer ?? null;
  const keep = box ? num(box.keep_seconds) || num(body.config.buffer_seconds) : num(body.config.buffer_seconds);

  view.bufStore.textContent = box ? (box.store === "memory" ? "In memory" : "On disk") : "Inactive";
  view.buffered.textContent = box ? `${Math.round(num(box.seconds))} / ${Math.round(keep)} s` : "-";
  view.bufSize.textContent = box ? `${fmtBytes(num(box.bytes_used))} / ${fmtBytes(num(box.bytes_reserved))}` : "-";

  const encoder = cur.phase === "recording" ? res?.encoder : null;
  const status = cur.phase === "recording" && body.status?.state === "recording" ? body.status : null;
  const encName = (encoder?.name === "" ? undefined : encoder?.name) ?? status?.encoder ?? "";
  view.encoder.textContent = encName || "-";
  if (encName) {
    view.encoder.title = encName;
    delete view.encoder.dataset["empty"];
  } else {
    view.encoder.removeAttribute("title");
    view.encoder.dataset["empty"] = "true";
  }

  const fmt = videoFormat(captureValue(encoder?.width, status?.width), captureValue(encoder?.height, status?.height), captureValue(encoder?.fps, status?.fps));
  view.format.textContent = fmt || "-";

  const droppedSpace = box ? Math.round(num(box.dropped_for_space)) : 0;
  if (droppedSpace > 0) {
    view.bufWarn.textContent = droppedSpace === 1 ? "1 packet dropped for space" : `${droppedSpace} packets dropped for space`;
    view.bufWarn.hidden = false;
  } else {
    view.bufWarn.textContent = "";
    view.bufWarn.hidden = true;
  }

  const tapeSummary = box ? `${view.buffered.textContent}, ${view.bufSize.textContent}, ${view.bufStore.textContent}` : "No replay buffer";
  view.tape.canvas.setAttribute("aria-label", `Replay buffer: ${tapeSummary}`);
}

function createGpuRow(key: string): GpuRow {
  const name = elem("span", { class: "perf-gpu-name" });
  const usage = elem("span", { class: "perf-gpu-usage num" });
  const fill = elem("div", { class: "perf-meter-fill", dataset: { tone: "ok" } });
  const pct = elem("span");
  const shared = elem("span", { class: "num" });
  const root = elem(
    "div",
    { class: "perf-gpu", dataset: { luid: key } },
    elem("div", { class: "perf-gpu-head" }, name, usage),
    elem("div", { class: "perf-meter" }, fill),
    elem("div", { class: "perf-gpu-meta" }, pct, shared)
  );
  return { root, name, usage, fill, pct, shared };
}

function applyGpuRow(row: GpuRow, first: AdapterMemory): void {
  const fullName = (first.name || "Graphics adapter") + (first.integrated ? " (integrated)" : "");
  row.name.textContent = fullName;
  row.name.title = fullName;

  const usage = num(first.local_usage);
  const budget = num(first.local_budget);
  row.usage.textContent = budget > 0 ? `${fmtBytes(usage)} / ${fmtBytes(budget)}` : fmtBytes(usage);

  const pct = budget > 0 ? clamp((usage / budget) * 100, 0, 100) : 0;
  row.fill.style.setProperty("--pct", pct.toFixed(2) + "%");
  row.fill.dataset["tone"] = budget > 0 && usage > budget ? "bad" : budget > 0 && usage > budget * 0.8 ? "warn" : "ok";
  if (usage > 0) row.fill.dataset["used"] = "true";
  else delete row.fill.dataset["used"];

  row.pct.textContent = budget > 0 ? `${Math.round((usage / budget) * 100)}% of budget` : "No budget reported";
  row.shared.textContent = `Shared ${fmtBytes(num(first.nonlocal_usage))}`;
}

function updateVram(view: View, body: PerfResponse, phase: Phase): void {
  const list = body.recorder?.adapters ?? [];
  if (!list.length) {
    view.gpuRows.clear();
    clear(view.vramHost);
    const text = phase === "off" ? "-" : body.recorder ? "No adapters reported" : "Waiting for GPU data\u2026";
    view.vramHost.append(elem("p", { class: "perf-empty" }, text));
    return;
  }

  const keys = list.map((first, index) => first.luid || String(index));
  const needsRebuild = view.gpuRows.size !== keys.length || keys.some((key) => !view.gpuRows.has(key));
  if (needsRebuild) {
    view.gpuRows.clear();
    clear(view.vramHost);
    for (const [index, first] of list.entries()) {
      const key = first.luid || String(index);
      const row = createGpuRow(key);
      applyGpuRow(row, first);
      view.gpuRows.set(key, row);
      view.vramHost.append(row.root);
    }
    return;
  }

  for (const [index, first] of list.entries()) {
    const key = first.luid || String(index);
    const row = view.gpuRows.get(key);
    if (row) applyGpuRow(row, first);
  }
}

function updateLog(view: View, state: PerfState, colors: Colors, body: PerfResponse): void {
  const events = body.recorder?.events ?? [];
  const count = events.length;
  view.eventCount.textContent = count === 1 ? "1 event" : `${count} events`;
  view.eventCount.hidden = count === 0;

  const key = `${count}:${events.at(-1)?.at_ms ?? 0}`;
  if (key === state.lastEventsKey) return;
  state.lastEventsKey = key;
  clear(view.log);
  for (const err of events.toReversed()) {
    view.log.append(
      elem(
        "li",
        { dataset: { kind: err.kind } },
        elem("span", { class: "perf-dot", style: { "--dot-color": kindColor(colors, err.kind) } }),
        elem("span", { class: "perf-log-text" }, eventMessage(err)),
        elem("span", { class: "num dim perf-log-time" }, clock(num(err.at_ms)))
      )
    );
  }
  if (!count) view.log.append(elem("li", { class: "dim perf-log-empty" }, "No activity yet"));
}

function updateDetails(view: View, body: PerfResponse, cur: Sample, size: number, took: number): void {
  const res = body.recorder;
  const profile = res?.profile ?? null;
  const gop = res?.encoder ? num(res.encoder.keyframe_interval_ms) : 0;
  const dropped = res?.encoder?.dropped ?? (body.status?.state === "recording" ? body.status.dropped_frames : undefined);

  view.detailsHint.textContent = profile ? (profile.efficiency ? "Idle priority" : "Recording priority") : cur.phase === "off" ? "" : "Waiting\u2026";

  const setDetail = (key: DetailKey, text: string): void => {
    const el = view.details.get(key);
    if (el) el.textContent = text;
  };
  setDetail("working-set", cur.has ? fmtBytes(cur.ws) : "-");
  setDetail("private-bytes", cur.has ? fmtBytes(cur.priv) : "-");
  setDetail("peak-memory", cur.has ? fmtBytes(cur.peak) : "-");
  setDetail("window-memory", fmtBytes(cur.winWs));
  setDetail("threads", cur.has ? String(Math.round(cur.threads)) : "-");
  setDetail("handles", cur.has ? String(Math.round(cur.handles)) : "-");
  setDetail("faults", cur.has && cur.faults !== null ? `${Math.round(cur.faults)} / s` : "-");
  setDetail("priority", profile ? (profile.efficiency ? "Idle" : "Recording") : "-");
  setDetail("efficiency", profile ? (profile.efficiency ? "On" : "Off") : "-");
  setDetail("mem-priority", profile ? String(Math.round(num(profile.memory_priority))) : "-");
  setDetail("keyframe", gop > 0 ? `${(gop / 1000).toFixed(gop % 1000 ? 1 : 0)} s` : "-");
  setDetail("sessions", res ? String(Math.round(num(res.sessions))) : "-");
  setDetail("trims", res ? String(Math.round(num(res.trims))) : "-");
  setDetail("switches", res ? String(Math.round(num(res.profile_switches))) : "-");
  setDetail("dropped", dropped !== undefined ? String(Math.round(num(dropped))) : "-");
  setDetail("poll", `${fmtBytes(size)} in ${Math.max(1, Math.round(took))} ms`);
}

export function updateText(view: View, state: PerfState, colors: Colors, body: PerfResponse, cur: Sample, size: number, took: number): void {
  const phase = cur.phase;
  delete view.scroller.dataset["stale"];
  view.phasePill.textContent = PHASE_TEXT[phase];
  view.phasePill.dataset["phase"] = phase;

  if (phase === "off") showNotice(view, "Recorder is off. Start Backtrack to record.");
  else if (phase === "waiting") showNotice(view, "Waiting for recorder data\u2026");
  else showNotice(view, "");

  updateSummary(view, body, cur);
  view.memLive.textContent = cur.has ? fmtBytes(cur.ws) : "-";
  view.memPrivate.textContent = cur.has ? fmtBytes(cur.priv) : "-";
  updateBuffer(view, body, cur);
  updateVram(view, body, phase);
  updateLog(view, state, colors, body);
  updateDetails(view, body, cur, size, took);
}
