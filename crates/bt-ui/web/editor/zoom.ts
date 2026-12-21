import { elem, append, clear, button, icon, iconButton, select, slider, fmtTime, clamp, type Choice } from "../dom.ts";
import type { EditorHost } from "./host.ts";
import { zoomAt, keptSpans, isEase, FULL, EPS, type Ease, type Project, type Rect, type ZoomKey } from "./model.ts";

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
  const size = clamp(1 / level, 0.05, 1);
  const cx = rect.x + rect.w / 2;
  const cy = rect.y + rect.h / 2;
  return {
    x: clamp(cx - size / 2, 0, 1 - size),
    y: clamp(cy - size / 2, 0, 1 - size),
    w: size,
    h: size,
  };
}

type Stop = readonly [position: number, level: number];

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
  stops.forEach(([position, level], index) => {
    const posX = 6 + position * 68;
    const posY = 34 - (level - 1) * 28;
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
  const kept = keptSpans(ed.project);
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
      const keys: ZoomKey[] = stops.map(([position, level]) => ({ t: at(position), ease: "smooth", rect: scaledRect(FULL, level) }));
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
  return elem(
    "section",
    { class: "preset-section" },
    elem("div", { class: "tool-heading" }, icon("diamond"), elem("h3", null, "Camera moves")),
    buttons,
    elem("p", { class: "help" }, "Adjust points on the timeline.")
  );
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
    append(root, [
      elem(
        "div",
        { class: "panel-add" },
        button("Add zoom point", { cls: "primary small", onclick: addAtPlayhead }, "plus"),
        elem("span", { class: "help" }, "At the playhead")
      ),
      project.zoom.length ? elem("p", { class: "help" }, "Drag the box on the video to frame each point.") : null,
    ]);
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
      max: 500,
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
    root.append(
      elem(
        "div",
        { class: "stack panel-detail" },
        zoomSlider,
        isLast ? null : elem("div", { class: "prop" }, elem("label", null, "Move to the next point"), easeSelect),
        elem(
          "div",
          { class: "zoom-actions" },
          button("Move here", {
            cls: "small",
            title: "Move this point to the playhead",
            onclick: () => {
              const time = ed.time();
              if (keyAt(ed.project, time, ed.frame() / 2)) return;
              change(sel, (key) => {
                key.t = time;
              });
              ed.select({ kind: "zoom", t: time });
            },
          }),
          button("Full frame", {
            cls: "small",
            onclick: () =>
              change(sel, (key) => {
                key.rect = { x: 0, y: 0, w: 1, h: 1 };
              }),
          }),
          iconButton("trash", "Delete point", {
            cls: "small danger",
            onclick: () => {
              ed.edit((pr) => {
                pr.zoom = pr.zoom.filter((key) => Math.abs(key.t - sel.t) >= EPS);
              });
              ed.select(null);
            },
          })
        )
      )
    );
  }

  return { root, render, addAtPlayhead, selected };
}
