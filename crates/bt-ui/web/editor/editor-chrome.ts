import { elem, button, iconButton, icon, fileName, fmtTime, modal } from "../dom.ts";
import { openFileDialog, go } from "../app.ts";
import { warn } from "./errors.ts";
import type { Editor } from "./context.ts";
import { showShortcuts } from "./shortcuts.ts";
import { selectedSpan } from "./selection.ts";

export type BarParts = {
  bar: HTMLDivElement;
  titleEl: HTMLDivElement;
  infoEl: HTMLDivElement;
  ffButton: HTMLButtonElement;
  undoButton: HTMLButtonElement;
  redoButton: HTMLButtonElement;
  exportButton: HTMLButtonElement;
};

export type BarActions = { undo: () => void; redo: () => void; startExport: () => void };

export function buildBar(path: string, actions: BarActions): BarParts {
  const titleEl = elem("div", { class: "ed-title" }, fileName(path));
  const infoEl = elem("div", { class: "ed-info" }, "");
  const undoButton = iconButton("undo", "Undo (Ctrl+Z)", { disabled: true, onclick: () => actions.undo() });
  const redoButton = iconButton("redo", "Redo (Ctrl+Y)", { disabled: true, onclick: () => actions.redo() });
  const ffButton = button("Set up ffmpeg", { cls: "quiet", hidden: true, onclick: () => go("settings", { section: "editor" }) }, "warn");
  const exportButton = button("Export", { cls: "primary", disabled: true, onclick: () => actions.startExport() }, "export");
  const bar = elem(
    "div",
    { class: "ed-bar" },
    iconButton("open", "Open another video", {
      cls: "quiet",
      title: "Open another video (Ctrl+O)",
      onclick: () => void openFileDialog().catch(warn),
    }),
    titleEl,
    infoEl,
    ffButton,
    elem(
      "div",
      { class: "ed-bar-actions", role: "group", "aria-label": "File and edit" },
      undoButton,
      redoButton,
      iconButton("keyboard", "Keyboard shortcuts", { onclick: () => showShortcuts() }),
      exportButton
    )
  );
  return { bar, titleEl, infoEl, ffButton, undoButton, redoButton, exportButton };
}

export type TransportParts = {
  updateSelection: () => void;
  rangeButton: HTMLButtonElement;
  transport: HTMLDivElement;
  playButton: HTMLButtonElement;
  timeEl: HTMLButtonElement;
  expandButton: HTMLButtonElement;
  rateEl: HTMLSpanElement;
  loopButton: HTMLButtonElement;
  lengthEl: HTMLSpanElement;
};

export type TransportActions = {
  playSelection: () => void;
  zoomSelection: () => void;
  togglePlay: () => void;
  step: (count: number) => void;
  markIn: () => void;
  markOut: () => void;
  split: () => void;
  addMarker: () => void;
  setExpanded: (isExpanded: boolean) => void;
  zoomBy: (factor: number) => void;
  fit: () => void;
};

export function buildTransport(ed: Editor, actions: TransportActions): TransportParts {
  const playButton = iconButton("play", "Play (Space)", { cls: "transport-play", onclick: () => actions.togglePlay() });
  const timeEl = elem("button", {
    type: "button",
    class: "time time-display",
    "aria-label": "Go to time (Ctrl+G)",
    title: "Go to time (Ctrl+G)",
    onclick: () => goToTime(ed),
  });
  const expandButton = iconButton("focus", "Expand preview (F)", {
    cls: "expand-button",
    "aria-pressed": "false",
    onclick: () => {
      const isExpanded = expandButton.getAttribute("aria-pressed") !== "true";
      expandButton.setAttribute("aria-pressed", String(isExpanded));
      expandButton.title = isExpanded ? "Restore workspace (Esc)" : "Expand preview (F)";
      expandButton.replaceChildren(icon(isExpanded ? "restore" : "focus"));
      actions.setExpanded(isExpanded);
    },
  });
  const rateEl = elem("span", { class: "dim num rate" });
  const loopButton = iconButton("loop", "Loop playback (R)", {
    "aria-pressed": String(ed.isLooping),
    onclick: () => {
      ed.isLooping = !ed.isLooping;
      loopButton.setAttribute("aria-pressed", String(ed.isLooping));
    },
  });
  const snapButton = iconButton("magnet", "Snap to marks", {
    "aria-pressed": "true",
    onclick: () => {
      ed.snapOn = !ed.snapOn;
      snapButton.setAttribute("aria-pressed", String(ed.snapOn));
    },
  });
  const lengthEl = elem("span", { class: "time" });
  const rangeButton = button(
    "Select",
    {
      cls: "select-range small",
      title: "Select a range on the timeline (Shift+drag)",
      "aria-pressed": "false",
      onclick: () => {
        const isOn = rangeButton.getAttribute("aria-pressed") !== "true";
        rangeButton.setAttribute("aria-pressed", String(isOn));
      },
    },
    "fit"
  );
  const selection = elem(
    "div",
    { class: "selection-tools", hidden: true },
    iconButton("play", "Play selection (Shift+Space)", { onclick: actions.playSelection }),
    iconButton("zoomIn", "Zoom to selection (Z)", { onclick: actions.zoomSelection })
  );
  const updateSelection = () => {
    selection.hidden = !selectedSpan(ed);
  };
  const transport = elem(
    "div",
    { class: "transport" },
    elem(
      "div",
      { class: "transport-group", role: "group", "aria-label": "Playback" },
      iconButton("stepBack", "Back one frame (Left)", { cls: "small", onclick: () => actions.step(-1) }),
      playButton,
      iconButton("stepForward", "Forward one frame (Right)", { cls: "small", onclick: () => actions.step(1) }),
      loopButton,
      timeEl,
      rateEl
    ),
    elem("span", { class: "sep" }),
    elem(
      "div",
      { class: "transport-group", role: "group", "aria-label": "Editing" },
      button("Start", { cls: "small", title: "Set the start at the playhead (I)", onclick: () => actions.markIn() }, "markIn"),
      button("End", { cls: "small", title: "Set the end at the playhead (O)", onclick: () => actions.markOut() }, "markOut"),
      button("Split", { cls: "small", title: "Split at the playhead (S)", onclick: () => actions.split() }, "split"),
      rangeButton,
      iconButton("marker", "Add marker (M)", { cls: "mark-button", onclick: () => actions.addMarker() })
    ),
    selection,
    elem("span", { class: "sep" }),
    lengthEl,
    elem("div", { class: "spacer" }),
    elem(
      "div",
      { class: "timeline-tools", role: "group", "aria-label": "Timeline" },
      snapButton,
      iconButton("zoomOut", "Zoom out (-)", { cls: "small", onclick: () => actions.zoomBy(0.66) }),
      iconButton("zoomIn", "Zoom in (+)", { cls: "small", onclick: () => actions.zoomBy(1.5) }),
      iconButton("fit", "Show the whole video", { cls: "small", onclick: () => actions.fit() })
    ),
    expandButton
  );
  return { transport, playButton, timeEl, rateEl, lengthEl, loopButton, expandButton, rangeButton, updateSelection };
}

function goToTime(ed: Editor): void {
  if (!ed.project) return;
  ed.pause();
  const input = elem("input", {
    type: "text",
    class: "num",
    value: fmtTime(ed.time()),
    "aria-label": "Source time",
    "aria-describedby": "time-limit",
    inputmode: "decimal",
  });
  const limit = elem("p", { id: "time-limit", class: "note-text" }, `Source time from 0:00.00 to ${fmtTime(ed.duration)}`);
  const jump = (): void => {
    const time = ed.parseTime(input.value);
    if (!Number.isFinite(time) || time < 0 || time > ed.duration + 0.005) {
      input.setAttribute("aria-invalid", "true");
      limit.className = "error-text";
      input.focus();
      return;
    }
    ed.seek(Math.min(time, ed.duration));
    dialog.close();
  };
  const dialog = modal({
    title: "Go to time",
    wide: 320,
    body: [input, limit],
    foot: [elem("div", { class: "spacer" }), button("Cancel", { onclick: () => dialog.close() }), button("Go", { cls: "primary", onclick: jump })],
  });
  input.addEventListener("keydown", (event) => {
    if (event.key !== "Enter") return;
    event.preventDefault();
    jump();
  });
  input.select();
}
