import { elem, clear, button, icon, select, slider, fmtTime, clamp, toast, type Choice } from "../dom.ts";
import { markedSpan } from "./selection.ts";
import { timeInput } from "./time-fields.ts";
import type { EditorHost } from "./host.ts";
import { zoomAt, keptSpans, isEase, FULL, EPS, MAX_ZOOM, type Ease, type Project, type Rect, type ZoomKey } from "./model.ts";

export const EASES = [
  { value: "smooth", label: "Smooth" },
  { value: "linear", label: "Steady" },
  { value: "hold", label: "Jump" },
] as const satisfies readonly Choice<Ease>[];

export function keyAt(project: Project, time: number, tol: number): ZoomKey | null {
  return project.zoom.find((key) => Math.abs(key.t - time) <= tol) ?? null;
}

export function sortKeys(keys: ZoomKey[]): ZoomKey[] {
  keys.sort((first, key) => first.t - key.t);
  return keys;
}

export function scaledRect(rect: Rect, level: number): Rect {
  const size = clamp(1 / level, 1 / MAX_ZOOM, 1);
  const cx = rect.x + rect.w / 2;
  const cy = rect.y + rect.h / 2;
  return {
    x: clamp(cx - size / 2, 0, 1 - size),
    y: clamp(cy - size / 2, 0, 1 - size),
    w: size,
    h: size,
  };
}

type Stop = readonly [position: number, level: number, pan?: number];

const MOVES: { name: string; stops: Stop[] }[] = [
  {
    name: "Push in",
    stops: [
      [0, 1],
      [1, 1.5],
    ],
  },
  {
    name: "Pull back",
    stops: [
      [0, 1.5],
      [1, 1],
    ],
  },
  {
    name: "Punch in",
    stops: [
      [0, 1],
      [0.3, 2],
      [0.7, 2],
      [1, 1],
    ],
  },
  {
    name: "Pan left",
    stops: [
      [0, 1.5, 1],
      [1, 1.5, 0],
    ],
  },
  {
    name: "Pan right",
    stops: [
      [0, 1.5, 0],
      [1, 1.5, 1],
    ],
  },
  {
    name: "Sweep",
    stops: [
      [0, 1.5, 0],
      [0.5, 1.5, 1],
      [1, 1.5, 0],
    ],
  },
];

function moveDiagram(stops: readonly Stop[]): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const diagram = document.createElementNS(ns, "svg");
  diagram.setAttribute("viewBox", "0 0 80 40");
  diagram.setAttribute("aria-hidden", "true");
  const line = document.createElementNS(ns, "path");
  diagram.append(line);
  let curve = "";
  let last = 0;
  let left = 0;
  stops.forEach(([position, level, pan], index) => {
    const posX = 6 + position * 68;
    const posY = 34 - (pan ?? level - 1) * 28;
    const third = (posX - left) / 3;
    curve += index ? ` C${left + third} ${last} ${posX - third} ${posY} ${posX} ${posY}` : `M${posX} ${posY}`;
    left = posX;
    last = posY;
    const point = document.createElementNS(ns, "circle");
    point.setAttribute("cx", String(posX));
    point.setAttribute("cy", String(posY));
    point.setAttribute("r", "3");
    diagram.append(point);
  });
  line.setAttribute("d", curve);
  return diagram;
}

function movePicker(ed: EditorHost): HTMLElement | null {
  const trim = markedSpan(ed) ?? ed.project.trim;
  const kept = keptSpans({ ...ed.project, trim });
  const duration = kept.reduce((sum, span) => sum + span.end - span.start, 0);
  if (duration < ed.frame() * 2) return null;
  function at(fraction: number): number {
    let remaining = fraction * duration;
    for (const span of kept) {
      if (remaining < span.end - span.start) return span.start + remaining;
      remaining -= span.end - span.start;
    }
    return kept.at(-1)?.end ?? ed.project.trim.end;
  }

  const buttons = elem("div", { class: "move-presets" });
  for (const { name, stops } of MOVES) {
    const apply = () => {
      if (ed.project.zoom.length) return;
      const keys: ZoomKey[] = stops.map(([position, level, pan]) => {
        const rect = scaledRect(FULL, level);
        if (pan !== undefined) rect.x = (1 - rect.w) * pan;
        return { t: at(position), ease: "smooth", rect };
      });
      ed.pause();
      ed.edit(
        (project) => {
          project.zoom = keys;
        },
        null,
        { panel: false }
      );
      ed.seek(at(0));
      ed.select({ kind: "zoom", t: at(0) });
    };
    buttons.append(
      elem("button", { type: "button", "aria-label": name, disabled: duration < ed.frame() * stops.length, onclick: apply }, moveDiagram(stops), name)
    );
  }
  return elem("section", { class: "preset-section" }, elem("div", { class: "tool-heading" }, icon("diamond"), elem("h3", null, "Camera moves")), buttons);
}

export function zoomPanel(ed: EditorHost): { root: HTMLDivElement; render: () => void; addAtPlayhead: () => void; selected: () => ZoomKey | null } {
  const root = elem("div", { class: "side-body" });

  function addAtPlayhead(): void {
    const time = ed.time();
    const tol = ed.frame() / 2;
    const existing = keyAt(ed.project, time, tol);
    if (existing) {
      ed.select({ kind: "zoom", t: existing.t });
      return;
    }
    const rect = ed.project.zoom.length ? { ...zoomAt(ed.project, time) } : { x: 0.25, y: 0.25, w: 0.5, h: 0.5 };
    ed.edit((project) => {
      project.zoom.push({ t: time, rect, ease: "smooth" });
      sortKeys(project.zoom);
    });
    ed.select({ kind: "zoom", t: time });
  }

  function selected(): ZoomKey | null {
    const start = ed.selection;
    if (start?.kind !== "zoom") return null;
    return ed.project.zoom.find((key) => Math.abs(key.t - start.t) < EPS) ?? null;
  }

  function change(key: ZoomKey, fn: (key: ZoomKey) => void, coalesce?: string, isLive = false): void {
    const t0 = key.t;
    ed.edit(
      (project) => {
        const key = project.zoom.find((key) => Math.abs(key.t - t0) < EPS);
        if (key) fn(key);
        sortKeys(project.zoom);
      },
      coalesce,
      isLive ? { panel: false, timeline: false } : {}
    );
  }

  function render(): void {
    clear(root);
    const project = ed.project;
    const sel = selected();
    root.append(
      elem(
        "div",
        { class: "panel-add" },
        button("Add zoom point", { cls: "primary small", title: "Add a point at the playhead", onclick: addAtPlayhead }, "plus"),
        project.zoom.length > 1
          ? button("Reverse move", {
              cls: "small",
              title: "Reverse the framing at the existing points",
              onclick: () => {
                ed.edit((pr) => {
                  const keys = pr.zoom;
                  pr.zoom = keys.map((key, index) => ({
                    t: key.t,
                    rect: keys.at(-1 - index)?.rect ?? key.rect,
                    ease: keys[keys.length - 2 - index]?.ease ?? key.ease,
                  }));
                });
              },
            })
          : null
      )
    );
    if (!project.zoom.length) {
      const picker = movePicker(ed);
      if (picker) root.append(picker);
    }
    const list = elem("div", { class: "list", role: "listbox", "aria-label": "Zoom points" });
    let selWhen: HTMLSpanElement | null = null;
    project.zoom.forEach((key, index) => {
      const isOn = sel !== null && Math.abs(sel.t - key.t) < EPS;
      const whenEl = elem("span", { class: "when" }, `${Math.round(100 / key.rect.w)} % · ${fmtTime(key.t, 2)}`);
      if (isOn) selWhen = whenEl;
      list.append(
        elem(
          "div",
          {
            class: "item",
            role: "option",
            tabindex: "0",
            "aria-selected": String(isOn),
            onclick: () => {
              ed.select({ kind: "zoom", t: key.t });
              ed.seek(key.t);
            },
            onkeydown: (event) => {
              if (event.key === "Enter") {
                ed.select({ kind: "zoom", t: key.t });
                ed.seek(key.t);
              }
            },
          },
          elem("span", { class: "name" }, `Point ${index + 1}`),
          whenEl
        )
      );
    });
    root.append(list);
    if (!sel) return;
    const level = Math.round(100 / sel.rect.w);
    const zoomSlider = slider("Zoom", level, {
      min: 100,
      max: MAX_ZOOM * 100,
      step: 5,
      fmt: (value) => `${value} %`,
      onInput: (value) => {
        change(
          sel,
          (key) => {
            key.rect = scaledRect(key.rect, value / 100);
          },
          `zoom-level-${sel.t}`,
          true
        );
        if (selWhen) selWhen.textContent = `${value} % · ${fmtTime(sel.t, 2)}`;
      },
    });
    const easeSelect = select(
      EASES,
      sel.ease,
      (value) =>
        change(sel, (key) => {
          if (isEase(value)) key.ease = value;
        }),
      { "aria-label": "Move to the next point" }
    );
    const isLast = project.zoom[project.zoom.length - 1] === sel;
    const place = (time: number, mode: "move" | "copy") => {
      const at = clamp(time, 0, ed.duration);
      if (keyAt(ed.project, at, ed.frame() / 2)) {
        toast("There's already a point here.");
        render();
        return;
      }
      ed.edit(
        (pr) => {
          if (mode === "copy") pr.zoom.push({ ...sel, t: at, rect: { ...sel.rect } });
          else sel.t = at;
          sortKeys(pr.zoom);
        },
        null,
        { panel: false }
      );
      ed.seek(at);
      ed.select({ kind: "zoom", t: at });
    };
    root.append(
      elem(
        "div",
        { class: "stack panel-detail" },
        zoomSlider,
        elem(
          "label",
          { class: "zoom-time" },
          "Point time",
          timeInput("Point time", sel.t, (time) => place(time, "move"))
        ),
        isLast ? null : elem("div", { class: "prop" }, elem("label", null, "Move to the next point"), easeSelect),
        elem(
          "div",
          { class: "zoom-actions" },
          button("Move here", {
            cls: "small",
            title: "Move this point to the playhead",
            onclick: () => place(ed.time(), "move"),
          }),
          button("Copy point here", { cls: "small", title: "Copy this framing to the playhead", onclick: () => place(ed.time(), "copy") }),
          button("Full frame", {
            cls: "small",
            onclick: () =>
              change(sel, (key) => {
                key.rect = { x: 0, y: 0, w: 1, h: 1 };
              }),
          }),
          button(
            "Delete point",
            {
              cls: "small danger",
              onclick: () => {
                ed.edit((pr) => {
                  pr.zoom = pr.zoom.filter((key) => Math.abs(key.t - sel.t) >= EPS);
                });
                ed.select(null);
              },
            },
            "trash"
          )
        )
      )
    );
  }

  return { root, render, addAtPlayhead, selected };
}
