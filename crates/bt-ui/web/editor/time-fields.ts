import { elem, fmtTime, iconButton, parseTime, toast } from "../dom.ts";

export function timeInput(label: string, value: number, apply: (value: number) => void): HTMLInputElement {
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
    if (event.key === "Escape") input.value = fmtTime(value);
    if (event.key === "Enter" || event.key === "Escape") input.blur();
  });
  return input;
}

export function timeField(label: "Start" | "End", input: HTMLInputElement, title: string, atPlayhead: () => void): HTMLDivElement {
  return elem(
    "div",
    { class: "prop" },
    elem("label", null, label),
    elem("div", { class: "row" }, input, iconButton(label === "Start" ? "markIn" : "markOut", title, { onclick: atPlayhead }))
  );
}
