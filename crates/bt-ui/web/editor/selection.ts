import { clamp, toast } from "../dom.ts";
import type { Editor } from "./context.ts";
import type { EditorHost } from "./host.ts";
import { EPS, MIN_SEGMENT, keptSpans, type Span } from "./model.ts";

type Selected = Pick<Editor, "project" | "selection">;

export function minimumTrim(trim: Span, frame: number): number {
  return Math.min(trim.end - trim.start, Math.max(0.1, 3 * frame));
}

export function markedSpan(ed: Selected): Span | null {
  const { selection, project } = ed;
  if (!project || !selection) return null;
  if (selection.kind === "range" || (selection.kind === "segment" && project.splits.length > 0)) {
    const start = Math.max(selection.start, project.trim.start);
    const end = Math.min(selection.end, project.trim.end);
    if (end > start + EPS) return { start, end };
  }
  return null;
}

export function selectedSpan(ed: Selected): Span | null {
  const { project, selection } = ed;
  if (!project || !selection) return null;
  const span =
    selection.kind === "audio"
      ? project.audio_ranges[selection.index]
      : selection.kind === "text"
        ? project.texts.find((layer) => layer.id === selection.id)
        : markedSpan(ed);
  if (!span) return null;
  const start = Math.max(span.start, project.trim.start);
  const end = Math.min(span.end, project.trim.end);
  return end > start + EPS ? { start, end } : null;
}

export function markSelection(ed: EditorHost, edge: "start" | "end"): void {
  const { trim } = ed.project;
  const now = clamp(ed.time(), trim.start, trim.end);
  const old = markedSpan(ed) ?? trim;
  const start = edge === "start" ? now : old.start;
  const end = edge === "end" ? now : old.end;
  if (end - start < ed.frame() - EPS) {
    toast("Select at least one frame.");
    return;
  }
  ed.select({ kind: "range", start, end });
}

export function keepSelection(ed: EditorHost): void {
  const trim = markedSpan(ed);
  if (!trim) return;
  const spans = keptSpans({ ...ed.project, trim });
  if (!spans.some((span) => span.end - span.start >= MIN_SEGMENT)) {
    toast("Select a part of the clip that includes video.");
    return;
  }
  ed.pause();
  ed.edit(
    (project) => {
      project.trim = trim;
    },
    null,
    { panel: false }
  );
  ed.select(null);
  ed.seek(spans[0]?.start ?? trim.start);
}

export function jumpEdit(ed: EditorHost, direction: 1 | -1): void {
  const project = ed.project;
  const at = ed.time();
  let nearest = direction === 1 ? ed.duration : 0;
  const consider = (time: number) => {
    if (direction === 1 && time > at + EPS && time < nearest) nearest = time;
    if (direction === -1 && time < at - EPS && time > nearest) nearest = time;
  };
  for (const part of [project.trim, ...project.cuts, ...project.audio_ranges, ...project.texts]) {
    consider(part.start);
    consider(part.end);
  }
  for (const split of project.splits) consider(split);
  for (const marker of project.markers) consider(marker.t);
  for (const key of project.zoom) consider(key.t);
  ed.pause();
  ed.seek(nearest);
}
