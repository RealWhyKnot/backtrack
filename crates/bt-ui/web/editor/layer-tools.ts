import { button, clamp, elem, toast } from "../dom.ts";
import type { EditorHost } from "./host.ts";
import { type Project, type Span, type TextLayer } from "./model.ts";
import { markedSpan } from "./selection.ts";

export function nextLayerId(project: Project, prefix: "sub" | "text"): string {
  const names = new Set(project.texts.map((layer) => layer.id));
  let count = names.size + 1;
  while (names.has(`${prefix}-${count}`)) count++;
  return `${prefix}-${count}`;
}

export function newLayerSpan(ed: EditorHost, seconds: number): Span {
  const selected = markedSpan(ed);
  if (selected) return selected;
  const { trim } = ed.project;
  const start = Math.max(trim.start, Math.min(ed.time(), trim.end - seconds));
  return { start, end: Math.min(start + seconds, trim.end) };
}

export function layerActions(ed: EditorHost, layer: TextLayer, canAdd: boolean): HTMLElement {
  const place = (mode: "copy" | "split") => {
    const project = ed.project;
    const id = nextLayerId(project, "text");
    const time = ed.time();
    const isSplit = mode === "split";
    if (isSplit && (time <= layer.start + ed.frame() / 2 || time >= layer.end - ed.frame() / 2)) {
      toast("Move the playhead inside this title.");
      return;
    }
    const length = layer.end - layer.start;
    const at = Math.abs(time - layer.start) < ed.frame() / 2 ? layer.end : time;
    const start = isSplit ? time : clamp(at, project.trim.start, Math.max(project.trim.start, project.trim.end - length));
    const end = isSplit ? layer.end : Math.min(start + length, project.trim.end);
    const next = { ...layer, id, start, end };
    if (isSplit) next.fade_in = 0;
    else if (start < layer.end && end > layer.start) next.y = clamp(layer.y + (layer.y > 0.5 ? -1 : 1) * layer.size * 1.4, 0, 1);
    ed.pause();
    ed.edit(
      (pr) => {
        if (isSplit) {
          layer.end = time;
          layer.fade_out = 0;
        }
        pr.texts.splice(pr.texts.indexOf(layer) + 1, 0, next);
      },
      null,
      { panel: false }
    );
    ed.select({ kind: "text", id });
    ed.seek(start);
  };
  return elem(
    "div",
    { class: "layer-actions" },
    !layer.subtitle
      ? button("Duplicate text", { cls: "small", title: "Copy this title to the playhead", disabled: !canAdd, onclick: () => place("copy") })
      : null,
    !layer.subtitle ? button("Split text", { cls: "small", title: "Split the title at the playhead", disabled: !canAdd, onclick: () => place("split") }) : null,
    button(
      "Delete text",
      {
        cls: "small danger",
        onclick: () => {
          ed.edit(
            (pr) => {
              pr.texts = pr.texts.filter((item) => item.id !== layer.id);
            },
            null,
            { panel: false }
          );
          ed.select(null);
        },
      },
      "trash"
    )
  );
}
