import { markerControls } from "./markers.ts";
import { removeSelected } from "./remove-selected.ts";
import { elem, clear, button, icon, iconButton, seg, toast, fmtTime, parseTime, clamp } from "../dom.ts";
import type { EditorHost } from "./host.ts";
import { isSpeed, outputDuration, EPS } from "./model.ts";

function timeInput(label: string, value: number, apply: (value: number) => void): HTMLInputElement {
  const input = elem("input", { type: "text", value: fmtTime(value), "aria-label": label, inputmode: "decimal", spellcheck: "false" });
  input.addEventListener("change", () => {
    const val = parseTime(input.value);
    if (!Number.isFinite(val)) {
      input.value = fmtTime(value);
      toast("Type a time like 1:05.50.");
      return;
    }
    apply(val);
  });
  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") input.blur();
  });
  return input;
}

const SPEEDS = [0.25, 0.5, 1, 1.5, 2, 4].map((value) => ({ value, label: `${value}×` }));

function speedControl(ed: EditorHost): HTMLElement {
  const apply = (speed: number) =>
    ed.edit((project) => {
      project.speed = speed;
    });
  const field = elem("input", {
    type: "number",
    inputmode: "decimal",
    min: "0.25",
    max: "4",
    step: "0.01",
    value: String(ed.project.speed),
    "aria-label": "Custom speed",
    title: "Speed from 0.25× to 4×",
  });
  field.addEventListener("change", () => {
    const value = Number(field.value);
    if (isSpeed(value)) apply(value);
    else {
      field.value = String(ed.project.speed);
      toast("Choose a speed from 0.25× to 4×.");
    }
  });
  field.addEventListener("keydown", (event) => {
    if (event.key === "Escape") field.value = String(ed.project.speed);
    if (event.key === "Enter" || event.key === "Escape") field.blur();
  });
  const options = seg(SPEEDS, ed.project.speed, apply, { "aria-label": "Clip speed" });
  for (const control of options.querySelectorAll("button")) control.setAttribute("aria-label", control.textContent);
  return elem(
    "section",
    { class: "speed-tools" },
    elem("div", { class: "tool-heading" }, icon("speed"), elem("h3", null, "Clip speed"), elem("div", { class: "spacer" }), field, "×"),
    options
  );
}

function selectedPart(ed: EditorHost): HTMLElement | null {
  const selected = ed.selection;
  if (selected?.kind === "segment" && ed.project.splits.length) {
    return button("Cut out selection", { cls: "cut-selection", title: "Cut out selection (Delete)", onclick: () => removeSelected(ed) }, "scissors");
  }
  if (selected?.kind === "split") {
    return button("Remove split", { cls: "cut-selection", onclick: () => removeSelected(ed) }, "close");
  }
  return null;
}

export function trimPanel(ed: EditorHost): { root: HTMLDivElement; render: () => void; sync: () => void } {
  const root = elem("div", { class: "side-body trim-tools" });
  let lengthEl: HTMLElement | null = null;
  let startInput: HTMLInputElement | null = null;
  let endInput: HTMLInputElement | null = null;

  function sync(): void {
    const project = ed.project;
    if (lengthEl) lengthEl.textContent = fmtTime(outputDuration(project), 2);
    if (startInput && document.activeElement !== startInput) startInput.value = fmtTime(project.trim.start);
    if (endInput && document.activeElement !== endInput) endInput.value = fmtTime(project.trim.end);
  }

  function render(): void {
    clear(root);
    const project = ed.project;
    const min = Math.max(0.1, ed.frame() * 3);
    lengthEl = elem("b", { class: "num" }, fmtTime(outputDuration(project), 2));
    startInput = timeInput("Start", project.trim.start, (value) =>
      ed.edit((pr) => {
        pr.trim.start = clamp(value, 0, pr.trim.end - min);
      })
    );
    endInput = timeInput("End", project.trim.end, (value) =>
      ed.edit((pr) => {
        pr.trim.end = clamp(value, pr.trim.start + min, ed.duration);
      })
    );
    root.append(
      elem(
        "div",
        { class: "tool-heading" },
        icon("clock"),
        elem("h3", null, "Range"),
        elem("div", { class: "spacer" }),
        elem(
          "span",
          { class: "out-summary" },
          "Clip length ",
          lengthEl,
          project.cuts.length
            ? elem("span", { class: "cut-count" }, project.cuts.length === 1 ? "1 part cut out" : `${project.cuts.length} parts cut out`)
            : null
        )
      ),
      elem(
        "div",
        { class: "pair" },
        elem(
          "div",
          { class: "prop" },
          elem("label", null, "Start"),
          elem(
            "div",
            { class: "row" },
            startInput,
            iconButton("markIn", "Set the start at the playhead (I)", {
              onclick: () =>
                ed.edit((pr) => {
                  pr.trim.start = clamp(ed.time(), 0, pr.trim.end - min);
                }),
            })
          )
        ),
        elem(
          "div",
          { class: "prop" },
          elem("label", null, "End"),
          elem(
            "div",
            { class: "row" },
            endInput,
            iconButton("markOut", "Set the end at the playhead (O)", {
              onclick: () =>
                ed.edit((pr) => {
                  pr.trim.end = clamp(ed.time(), pr.trim.start + min, ed.duration);
                }),
            })
          )
        )
      )
    );
    const selection = selectedPart(ed);
    if (selection) root.append(selection);
    root.append(speedControl(ed), markerControls(ed));
    if (project.cuts.length) {
      const list = elem("div", { class: "list", role: "listbox", "aria-label": "Cut parts" });
      project.cuts.forEach((cut, index) => {
        const isOn = ed.selection?.kind === "cut" && ed.selection.index === index;
        const pickCut = (): void => {
          ed.select({ kind: "cut", index: index });
          ed.seek(cut.start);
        };
        list.append(
          elem(
            "div",
            {
              class: "item",
              role: "option",
              tabindex: "0",
              "aria-selected": String(isOn),
              onclick: pickCut,
              onkeydown: (event) => {
                if (event.target === event.currentTarget && event.key === "Enter") pickCut();
              },
            },
            elem("span", { class: "name" }, `Cut ${fmtTime(cut.start, 2)} to ${fmtTime(cut.end, 2)}`),
            button("Put back", {
              cls: "small",
              onclick: (event) => {
                event.stopPropagation();
                ed.edit((pr) => {
                  pr.cuts.splice(index, 1);
                });
                ed.select(null);
              },
            })
          )
        );
      });
      root.append(elem("div", { class: "prop" }, elem("div", { class: "label" }, "Cut out"), list));
    }
    if (project.splits.length) {
      root.append(
        elem(
          "div",
          null,
          button("Remove splits", {
            cls: "small quiet",
            onclick: () => {
              ed.edit((pr) => {
                pr.splits = [];
              });
              ed.select(null);
            },
          })
        )
      );
    }
    const canReset = project.trim.start > EPS || project.trim.end < ed.duration - EPS || project.cuts.length > 0;
    if (canReset) {
      root.append(
        elem(
          "div",
          null,
          button("Use the whole video", {
            cls: "small",
            onclick: () =>
              ed.edit((pr) => {
                pr.trim = { start: 0, end: ed.duration };
                pr.cuts = [];
              }),
          })
        )
      );
    }
  }

  return { root, render, sync };
}
