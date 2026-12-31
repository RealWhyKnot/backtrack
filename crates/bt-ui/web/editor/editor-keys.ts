import { ownsKey } from "../dom.ts";
import type { Editor } from "./context.ts";
import type { BarActions, TransportActions, TransportParts } from "./editor-chrome.ts";
import type { EditorHost } from "./host.ts";
import { addMarker, jumpMarker } from "./markers.ts";
import type { Player } from "./player.ts";
import { removeSelected } from "./remove-selected.ts";
import { jumpEdit, markSelection } from "./selection.ts";
import { showShortcuts } from "./shortcuts.ts";
import type { Timeline } from "./timeline.ts";

type KeyboardActions = BarActions &
  Pick<TransportActions, "step" | "markIn" | "markOut" | "split"> &
  Pick<TransportParts, "loopButton" | "expandButton" | "rangeButton" | "timeEl">;

export function editorKeys(ed: Editor, host: EditorHost, player: Player, timeline: Timeline, actions: KeyboardActions): (event: KeyboardEvent) => void {
  const { undo, redo, startExport, markIn, markOut, split, step, loopButton, expandButton, timeEl } = actions;
  return function onKey(event: KeyboardEvent): void {
    const project = ed.project;
    if (!project || document.querySelector("dialog[open]")) return;
    if (ownsKey(event.target, event.key)) return;
    const key = event.key;
    const isCtrl = event.ctrlKey || event.metaKey;
    let isHandled = true;
    if (isCtrl && key.toLowerCase() === "z" && !event.shiftKey) undo();
    else if (isCtrl && (key.toLowerCase() === "y" || (key.toLowerCase() === "z" && event.shiftKey))) redo();
    else if (isCtrl && key.toLowerCase() === "e") startExport();
    else if (isCtrl && key.toLowerCase() === "g") timeEl.click();
    else if (isCtrl) isHandled = false;
    else if (event.altKey && (key === "ArrowLeft" || key === "ArrowRight")) jumpEdit(host, key === "ArrowLeft" ? -1 : 1);
    else if (event.shiftKey && key === " ") player.playSelection();
    else if (event.shiftKey && (key.toLowerCase() === "i" || key.toLowerCase() === "o")) markSelection(host, key.toLowerCase() === "i" ? "start" : "end");
    else if (key.toLowerCase() === "z") {
      if (event.shiftKey) timeline.fit();
      else timeline.zoomSelection();
    } else if (key === " " || key === "k" || key === "K") {
      if (key === " ") ed.togglePlay();
      else player.pause();
    } else if (key === "l" || key === "L") player.forward();
    else if (key === "j" || key === "J") player.reverse();
    else if (key === "ArrowLeft") {
      if (event.shiftKey) {
        player.pause();
        player.seek(Math.max(0, player.time - 1));
      } else step(-1);
    } else if (key === "ArrowRight") {
      if (event.shiftKey) {
        player.pause();
        player.seek(Math.min(ed.duration, player.time + 1));
      } else step(1);
    } else if (key === "Home") player.seek(project.trim.start);
    else if (key === "End") player.seek(project.trim.end);
    else if (key === "i" || key === "I") markIn();
    else if (key === "o" || key === "O") markOut();
    else if (key === "s" || key === "S") split();
    else if (key === "m" || key === "M") {
      if (!event.repeat) addMarker(host);
    } else if (key === "r" || key === "R") {
      if (!event.repeat) loopButton.click();
    } else if (key === "f" || key === "F") {
      if (!event.repeat) expandButton.click();
    } else if (key === "[" || key === "]") jumpMarker(host, key === "[" ? -1 : 1);
    else if (key === "Delete" || key === "Backspace") isHandled = removeSelected(ed);
    else if (key === "+" || key === "=") timeline.zoomBy(1.5);
    else if (key === "-" || key === "_") timeline.zoomBy(0.66);
    else if (key === "?") showShortcuts();
    else if (key === "Escape" && expandButton.getAttribute("aria-pressed") === "true") expandButton.click();
    else if (key === "Escape" && (ed.selection || timeline.isSelecting())) {
      if (timeline.isSelecting()) actions.rangeButton.click();
      ed.select(null);
    } else isHandled = false;
    if (isHandled) {
      event.preventDefault();
      event.stopPropagation();
    }
  };
}
