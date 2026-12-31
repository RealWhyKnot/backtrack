import { elem, button, modal } from "../dom.ts";

const SHORTCUTS = [
  ["Ctrl + O", "Open a video"],
  ["Space", "Play or pause"],
  ["Shift + Space", "Play the selection"],
  ["K", "Pause"],
  ["F / Esc", "Expand or restore the preview"],
  ["Ctrl + G", "Go to a source time"],
  ["R", "Loop the edited clip"],
  ["M", "Add a marker"],
  ["[ / ]", "Previous or next marker"],
  ["L", "Play, press again to go faster"],
  ["J", "Play backwards, press again to go faster"],
  ["Left / Right", "One frame back or forward"],
  ["Shift + Left / Right", "One second back or forward"],
  ["Alt + Left / Right", "Previous or next edit"],
  ["Shift + drag", "Select video or fade an audio track"],
  ["Drag up / down", "Adjust an audio range’s volume"],
  ["Shift + I / O", "Mark the start or end of a selection"],
  ["Home / End", "Go to the start or end of the clip"],
  ["I / O", "Set the start or end at the playhead"],
  ["S", "Split at the playhead"],
  ["Delete", "Remove the selected part, point or text"],
  ["Ctrl + Z / Ctrl + Y", "Undo or redo"],
  ["+ / -", "Zoom the timeline in or out"],
  ["Z / Shift + Z", "Zoom to selection or show the whole clip"],
  ["Ctrl + E", "Export"],
] as const;

export function showShortcuts(): void {
  const dlg = modal({
    title: "Keyboard shortcuts",
    body: elem(
      "table",
      { class: "help-table" },
      elem(
        "tbody",
        null,
        SHORTCUTS.map(([key, what]) =>
          elem(
            "tr",
            null,
            elem(
              "td",
              null,
              key.split(" ").map((part) => (["or", "/", "+"].includes(part) ? ` ${part} ` : elem("kbd", null, part)))
            ),
            elem("td", null, what)
          )
        )
      )
    ),
    foot: [
      elem("p", { class: "note-text" }, "Hold Alt while dragging to turn off snapping."),
      elem("div", { class: "spacer" }),
      button("Close", {
        cls: "primary",
        onclick: () => {
          dlg.close();
        },
      }),
    ],
  });
}
