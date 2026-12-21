import type { PageHandle } from "./page.ts";
import { ShapeError, expect } from "./shape.ts";
import { isPerfResponse } from "./perf/shapes.ts";
import { drawTape } from "./perf/draw-tape.ts";
import { drawWater } from "./perf/draw-water.ts";
import { readColors } from "./perf/palette.ts";
import { createState, ingest } from "./perf/state.ts";
import { buildView } from "./perf/view.ts";
import { showNotice, showStale, updateText } from "./perf/view-update.ts";

const POLL_MS = 1000;
const LINGER_TICK_MS = 250;
const POLL_TIMEOUT_MS = 10_000;

export function mount(root: HTMLElement): Promise<PageHandle> {
  const colors = readColors();
  const view = buildView(root);
  const state = createState();
  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");

  let isAlive = true;
  let timer = 0;
  let lingerTimer = 0;
  let isInflight = false;

  const resize = new ResizeObserver((entries) => {
    if (!isAlive) return;
    for (const entry of entries) {
      view.surfaces.get(entry.target)?.resize(entry.contentRect.width, entry.contentRect.height);
    }
    drawCharts();
  });
  for (const wrap of view.surfaces.keys()) resize.observe(wrap);

  function isActive(): boolean {
    return isAlive;
  }

  function isHidden(): boolean {
    return document.hidden;
  }

  function drawCharts(): void {
    const nowMs = Date.now();
    drawWater(view.water, colors, state, nowMs);
    drawTape(view.tape, colors, state, nowMs);
  }

  function scheduleLinger(): void {
    clearTimeout(lingerTimer);
    lingerTimer = 0;
    if (!isActive() || isHidden() || reducedMotion.matches) return;
    if (state.tapePhase === "linger") {
      lingerTimer = window.setTimeout(() => {
        lingerTimer = 0;
        if (!isActive() || isHidden()) return;
        drawTape(view.tape, colors, state, Date.now());
        scheduleLinger();
      }, LINGER_TICK_MS);
    }
  }

  function stopAll(): void {
    clearTimeout(timer);
    timer = 0;
    clearTimeout(lingerTimer);
    lingerTimer = 0;
  }

  async function poll(): Promise<void> {
    timer = 0;
    if (!isActive() || isHidden() || isInflight) return;
    isInflight = true;
    const started = performance.now();
    try {
      const response = await fetch("/api/perf", {
        headers: { Accept: "application/json" },
        credentials: "same-origin",
        signal: AbortSignal.timeout(POLL_TIMEOUT_MS),
      });
      const text = await response.text();
      if (!isActive()) return;
      if (response.status === 404) {
        showNotice(view, "Debug mode is off. Turn it on in Settings to see this page.");
        isAlive = false;
        stopAll();
        return;
      }
      if (!response.ok) throw new Error(String(response.status));
      const body = expect(JSON.parse(text), isPerfResponse, "/api/perf");
      const cur = ingest(state, body);
      root.dataset["samples"] = String(state.samples);
      updateText(view, state, colors, body, cur, text.length, performance.now() - started);
      drawCharts();
      scheduleLinger();
    } catch (err: unknown) {
      if (!isActive()) return;
      state.isStale = true;
      showStale(
        view,
        err instanceof ShapeError || err instanceof SyntaxError
          ? "Backtrack sent data this page can't read. Trying again."
          : "Backtrack isn't answering. Trying again."
      );
      drawCharts();
    } finally {
      isInflight = false;
    }
    if (isActive() && !isHidden() && !timer) timer = window.setTimeout(runPoll, POLL_MS);
  }

  function runPoll(): void {
    void poll().catch((err: unknown) => {
      console.warn("perf poll failed", err);
    });
  }

  function onVisibility(): void {
    if (document.hidden) {
      stopAll();
    } else if (isAlive) {
      drawCharts();
      scheduleLinger();
      if (!timer) runPoll();
    }
  }

  document.addEventListener("visibilitychange", onVisibility);
  drawCharts();
  runPoll();

  return Promise.resolve({
    cleanup() {
      isAlive = false;
      stopAll();
      resize.disconnect();
      document.removeEventListener("visibilitychange", onVisibility);
    },
  });
}
