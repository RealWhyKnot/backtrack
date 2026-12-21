import { elem } from "../dom.ts";
import { createSurface, type Surface } from "./surface.ts";

const SVG_NS = "http://www.w3.org/2000/svg";
const DETAILS_STORAGE_KEY = "bt.perf.details";

export type StatKey = "cpu" | "memory" | "vram" | "writes";

export type StatCard = {
  value: HTMLDivElement;
  note: HTMLDivElement;
};

export type DetailKey =
  | "working-set"
  | "private-bytes"
  | "peak-memory"
  | "window-memory"
  | "threads"
  | "handles"
  | "faults"
  | "priority"
  | "efficiency"
  | "mem-priority"
  | "keyframe"
  | "sessions"
  | "trims"
  | "switches"
  | "dropped"
  | "poll";

const DETAIL_SPECS: readonly (readonly [DetailKey, string])[] = [
  ["working-set", "Recorder memory"],
  ["private-bytes", "Committed memory"],
  ["peak-memory", "Peak memory"],
  ["window-memory", "Window memory"],
  ["threads", "Threads"],
  ["handles", "Handles"],
  ["faults", "Page faults"],
  ["priority", "Priority"],
  ["efficiency", "Efficiency mode"],
  ["mem-priority", "Memory priority"],
  ["keyframe", "Keyframe interval"],
  ["sessions", "Recordings"],
  ["trims", "Memory trims"],
  ["switches", "Priority switches"],
  ["dropped", "Dropped frames"],
  ["poll", "Last sample"],
];

export type GpuRow = {
  root: HTMLDivElement;
  name: HTMLSpanElement;
  usage: HTMLSpanElement;
  fill: HTMLDivElement;
  pct: HTMLSpanElement;
  shared: HTMLSpanElement;
};

export type View = {
  scroller: HTMLDivElement;
  phasePill: HTMLSpanElement;
  notice: HTMLDivElement;
  stats: Record<StatKey, StatCard>;
  memLive: HTMLSpanElement;
  memPrivate: HTMLSpanElement;
  bufStore: HTMLSpanElement;
  buffered: HTMLSpanElement;
  bufSize: HTMLSpanElement;
  encoder: HTMLSpanElement;
  format: HTMLSpanElement;
  bufWarn: HTMLParagraphElement;
  vramHost: HTMLDivElement;
  gpuRows: Map<string, GpuRow>;
  eventCount: HTMLSpanElement;
  log: HTMLOListElement;
  detailsHint: HTMLSpanElement;
  details: ReadonlyMap<DetailKey, HTMLSpanElement>;
  water: Surface;
  tape: Surface;
  surfaces: Map<Element, Surface>;
};

function chevronIcon(): SVGSVGElement {
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", "perf-details-chevron");
  const path = document.createElementNS(SVG_NS, "path");
  path.setAttribute("d", "M6 4l4 4-4 4");
  svg.append(path);
  return svg;
}

function readDetailsOpen(): boolean {
  try {
    return localStorage.getItem(DETAILS_STORAGE_KEY) === "open";
  } catch (_err: unknown) {
    return false;
  }
}

function writeDetailsOpen(isOpen: boolean): void {
  try {
    localStorage.setItem(DETAILS_STORAGE_KEY, isOpen ? "open" : "closed");
  } catch (err: unknown) {
    console.warn("perf details preference", err);
  }
}

function statCard(key: StatKey, label: string, defaultNote: string): { el: HTMLDivElement; card: StatCard } {
  const value = elem("div", { class: "perf-stat-value num" }, "-");
  const note = elem("div", { class: "perf-stat-note" }, defaultNote);
  const el = elem("div", { class: "perf-stat", dataset: { key } }, elem("div", { class: "perf-stat-label" }, label), value, note);
  return { el, card: { value, note } };
}

function bufField(key: string, label: string): { el: HTMLDivElement; val: HTMLSpanElement } {
  const val = elem("span", { class: "perf-buf-value num", dataset: { key } }, "-");
  const el = elem("div", { class: "perf-buf-item" }, elem("span", { class: "perf-buf-label" }, label), val);
  return { el, val };
}

export function buildView(root: HTMLElement): View {
  const phasePill = elem("span", { class: "perf-phase", role: "status", dataset: { phase: "waiting" } }, "Waiting\u2026");
  const notice = elem("div", { class: "perf-notice", role: "status", hidden: true });

  const cpu = statCard("cpu", "CPU", "of one core");
  const memory = statCard("memory", "Memory", "Waiting\u2026");
  const vram = statCard("vram", "Video memory", "Waiting\u2026");
  const writes = statCard("writes", "Disk writes", "Waiting\u2026");
  const summary = elem("div", { class: "perf-summary" }, cpu.el, memory.el, vram.el, writes.el);

  const memLive = elem("span", { class: "num", dataset: { key: "mem-live" } }, "-");
  const memPrivate = elem("span", { class: "num", dataset: { key: "mem-private" } }, "-");
  const waterWrap = elem("div", { class: "perf-canvas perf-water" });
  const memoryPanel = elem(
    "section",
    { class: "perf-panel perf-memory-panel" },
    elem(
      "div",
      { class: "perf-panel-head" },
      elem("h2", null, "Memory"),
      elem(
        "div",
        { class: "perf-legend" },
        elem(
          "span",
          { class: "perf-legend-item" },
          elem("span", { class: "perf-swatch-line", dataset: { series: "live" } }),
          elem("span", null, "In use"),
          memLive
        ),
        elem(
          "span",
          { class: "perf-legend-item" },
          elem("span", { class: "perf-swatch-line", dataset: { series: "private" } }),
          elem("span", null, "Committed"),
          memPrivate
        )
      )
    ),
    waterWrap
  );

  const bufStore = elem("span", { class: "perf-tag", dataset: { key: "buf-store" } }, "Inactive");
  const tapeWrap = elem("div", { class: "perf-canvas perf-tape" });
  const bufferedField = bufField("buffered", "Buffered");
  const bufSizeField = bufField("buf-size", "Size");
  const encoderVal = elem("span", { class: "perf-buf-value", dataset: { key: "encoder", empty: "true" } }, "-");
  const encoderField = elem("div", { class: "perf-buf-item" }, elem("span", { class: "perf-buf-label" }, "Encoder"), encoderVal);
  const formatField = bufField("format", "Video");
  const bufWarn = elem("p", { class: "perf-buf-warn", dataset: { key: "buf-warn" }, hidden: true });
  const bufferPanel = elem(
    "section",
    { class: "perf-panel perf-buffer-panel" },
    elem("div", { class: "perf-panel-head" }, elem("h2", null, "Replay buffer"), bufStore),
    tapeWrap,
    elem("div", { class: "perf-buf-grid" }, bufferedField.el, bufSizeField.el, encoderField, formatField.el),
    bufWarn
  );

  const vramHost = elem("div", { class: "perf-vram" }, elem("p", { class: "perf-empty" }, "Waiting for GPU data\u2026"));
  const vramPanel = elem(
    "section",
    { class: "perf-panel perf-vram-panel" },
    elem("div", { class: "perf-panel-head" }, elem("h2", null, "Video memory")),
    vramHost
  );

  const eventCount = elem("span", { class: "perf-tag num", dataset: { key: "event-count" }, hidden: true });
  const log = elem("ol", { class: "perf-log" }, elem("li", { class: "dim perf-log-empty" }, "No activity yet"));
  const eventsPanel = elem(
    "section",
    { class: "perf-panel perf-events-panel" },
    elem("div", { class: "perf-panel-head" }, elem("h2", null, "Recent activity"), eventCount),
    log
  );

  const isExpanded = readDetailsOpen();
  const detailsHint = elem("span", { class: "perf-details-hint", dataset: { key: "details-hint" } });
  const detailsBody = elem("div", { id: "perf-details-body", class: "perf-details-body", hidden: !isExpanded });
  const detailsGrid = elem("div", { class: "perf-details-grid" });
  const detailsMap = new Map<DetailKey, HTMLSpanElement>();
  for (const [key, label] of DETAIL_SPECS) {
    const val = elem("span", { class: "perf-kv-value num" }, "-");
    detailsGrid.append(elem("div", { class: "perf-kv", dataset: { key } }, elem("span", { class: "perf-kv-label" }, label), val));
    detailsMap.set(key, val);
  }
  detailsBody.append(detailsGrid);

  const detailsToggle = elem(
    "button",
    {
      type: "button",
      class: "perf-details-toggle",
      "aria-expanded": isExpanded ? "true" : "false",
      "aria-controls": "perf-details-body",
      onclick: () => {
        const isNext = detailsToggle.getAttribute("aria-expanded") !== "true";
        detailsToggle.setAttribute("aria-expanded", isNext ? "true" : "false");
        detailsBody.hidden = !isNext;
        writeDetailsOpen(isNext);
      },
    },
    elem("span", { class: "perf-details-title" }, chevronIcon(), elem("span", null, "Process details")),
    detailsHint
  );
  const detailsPanel = elem("section", { class: "perf-panel perf-details-panel" }, detailsToggle, detailsBody);

  const scroller = elem(
    "div",
    { class: "perf" },
    elem(
      "div",
      { class: "perf-col" },
      elem("header", { class: "perf-head" }, elem("h1", { class: "section-title" }, "Performance"), phasePill),
      notice,
      summary,
      elem("div", { class: "perf-grid" }, memoryPanel, bufferPanel, vramPanel, eventsPanel),
      detailsPanel
    )
  );
  root.append(scroller);

  const water = createSurface(waterWrap, "Memory chart");
  const tape = createSurface(tapeWrap, "Replay buffer");
  const surfaces = new Map<Element, Surface>([
    [waterWrap, water],
    [tapeWrap, tape],
  ]);

  return {
    scroller,
    phasePill,
    notice,
    stats: {
      cpu: cpu.card,
      memory: memory.card,
      vram: vram.card,
      writes: writes.card,
    },
    memLive,
    memPrivate,
    bufStore,
    buffered: bufferedField.val,
    bufSize: bufSizeField.val,
    encoder: encoderVal,
    format: formatField.val,
    bufWarn,
    vramHost,
    gpuRows: new Map(),
    eventCount,
    log,
    detailsHint,
    details: detailsMap,
    water,
    tape,
    surfaces,
  };
}
