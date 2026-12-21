import { button, elem, fmtTime, icon, iconButton, toast } from "../dom.ts";
import type { EditorHost } from "./host.ts";
import { EPS, MARKER_LENGTH, MAX_MARKERS, type Marker } from "./model.ts";

export function addMarker(ed: EditorHost): void {
  const markers = ed.project.markers;
  const time = Math.min(ed.duration, Math.round(ed.time() / ed.frame()) * ed.frame());
  const found = markers.find((marker) => Math.abs(marker.t - time) < ed.frame() / 2);
  if (!found) {
    if (markers.length >= MAX_MARKERS) {
      toast(`A clip can have up to ${MAX_MARKERS} markers.`);
      return;
    }
    ed.edit(
      (project) => {
        project.markers.push({ t: time, label: "" });
        project.markers.sort((left, right) => left.t - right.t);
      },
      null,
      { panel: false }
    );
  }
  ed.select({ kind: "marker", t: found?.t ?? time });
}

function goTo(ed: EditorHost, marker: Marker): void {
  ed.pause();
  ed.seek(marker.t);
  ed.select({ kind: "marker", t: marker.t });
}

export function jumpMarker(ed: EditorHost, direction: 1 | -1): void {
  const markers = ed.project.markers;
  const time = ed.time();
  const next =
    direction === 1 ? (markers.find((marker) => marker.t > time + EPS) ?? markers[0]) : (markers.findLast((marker) => marker.t < time - EPS) ?? markers.at(-1));
  if (next) goTo(ed, next);
}

function markerRow(ed: EditorHost, marker: Marker, index: number): HTMLElement {
  const at = fmtTime(marker.t);
  const isCurrent = ed.selection?.kind === "marker" && ed.selection.t === marker.t;
  const input = elem("input", {
    type: "text",
    value: marker.label,
    placeholder: `Marker ${index + 1}`,
    maxlength: MARKER_LENGTH,
    "aria-label": `Marker name at ${at}`,
  });
  function rename(): void {
    ed.edit(
      (project) => {
        const entry = project.markers.find((point) => point.t === marker.t);
        if (entry) entry.label = input.value.slice(0, MARKER_LENGTH);
      },
      `marker-${marker.t}`,
      { panel: false }
    );
  }
  input.addEventListener("input", rename);
  input.addEventListener("change", rename);
  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") input.blur();
  });
  return elem(
    "div",
    { class: "marker-row", role: "listitem", "data-selected": String(isCurrent) },
    button(at, { cls: "quiet num", "aria-label": `Go to marker at ${at}`, onclick: () => goTo(ed, marker) }, "marker"),
    input,
    iconButton("close", `Delete marker at ${at}`, {
      cls: "quiet",
      onclick: () => {
        if (isCurrent) ed.select(null, { quiet: true });
        ed.edit((project) => {
          project.markers = project.markers.filter((entry) => entry.t !== marker.t);
        });
      },
    })
  );
}

export function markerControls(ed: EditorHost): HTMLElement {
  const markers = ed.project.markers;
  const heading = elem(
    "div",
    { class: "tool-heading" },
    icon("marker"),
    elem("h3", null, "Markers"),
    elem("span", { class: "num dim" }, markers.length || null),
    elem("div", { class: "spacer" }),
    markers.length
      ? [
          iconButton("back", "Previous marker", { cls: "quiet", onclick: () => jumpMarker(ed, -1) }),
          iconButton("forward", "Next marker", { cls: "quiet", onclick: () => jumpMarker(ed, 1) }),
          iconButton("plus", "Add marker (M)", { onclick: () => addMarker(ed) }),
        ]
      : elem("button", { type: "button", class: "add-marker", onclick: () => addMarker(ed) }, icon("plus"), "Add marker", elem("kbd", null, "M"))
  );
  return elem(
    "section",
    { class: "marker-tools" },
    heading,
    markers.length
      ? elem(
          "div",
          { class: "marker-list", role: "list", "aria-label": "Markers" },
          markers.map((marker, index) => markerRow(ed, marker, index))
        )
      : null
  );
}
