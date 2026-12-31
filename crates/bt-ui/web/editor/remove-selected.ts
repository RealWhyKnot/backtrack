import { toast } from "../dom.ts";
import type { Editor } from "./context.ts";
import { outputDuration, mergeSpans, EPS } from "./model.ts";

export function removeSelected(ed: Pick<Editor, "selection" | "project" | "edit" | "select" | "time" | "seek">): boolean {
  const sel = ed.selection;
  const project = ed.project;
  if (!sel || !project) return false;
  if (sel.kind === "segment" || sel.kind === "range") {
    const start = Math.max(sel.start, project.trim.start);
    const end = Math.min(sel.end, project.trim.end);
    if (end - start <= EPS) return true;
    const keptAfter = outputDuration({ ...project, speed: 1, cuts: mergeSpans([...project.cuts, { start, end }]) });
    if (keptAfter < 0.1) {
      toast("That would remove the whole clip.");
      return true;
    }
    ed.edit((pr) => {
      if (start <= pr.trim.start + EPS) pr.trim.start = end;
      else if (end >= pr.trim.end - EPS) pr.trim.end = start;
      else pr.cuts = mergeSpans([...pr.cuts, { start, end }]);
      pr.cuts = pr.cuts.filter((cut) => cut.end > pr.trim.start && cut.start < pr.trim.end);
    });
    ed.select(null);
    const now = ed.time();
    if (now >= start && now < end) ed.seek(Math.min(end, ed.project?.trim.end ?? end));
    return true;
  }
  if (sel.kind === "audio") {
    ed.edit((pr) => {
      pr.audio_ranges.splice(sel.index, 1);
    });
  } else if (sel.kind === "cut") {
    ed.edit((pr) => {
      pr.cuts.splice(sel.index, 1);
    });
  } else if (sel.kind === "split") {
    ed.edit((pr) => {
      pr.splits = pr.splits.filter((start) => Math.abs(start - sel.t) > EPS);
    });
  } else if (sel.kind === "marker") {
    ed.edit((pr) => {
      pr.markers = pr.markers.filter((marker) => marker.t !== sel.t);
    });
  } else if (sel.kind === "zoom") {
    ed.edit((pr) => {
      pr.zoom = pr.zoom.filter((key) => Math.abs(key.t - sel.t) > EPS);
    });
  } else {
    ed.edit((pr) => {
      pr.texts = pr.texts.filter((layer) => layer.id !== sel.id);
    });
  }
  ed.select(null);
  return true;
}
