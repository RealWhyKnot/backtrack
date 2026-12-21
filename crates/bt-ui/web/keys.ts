import { elem, iconButton } from "./dom.ts";

const NAMED = new Set(["PrintScreen", "ScrollLock", "Pause", "Insert", "Delete", "Home", "End", "PageUp", "PageDown", "Space"]);

const LONE_OK = new Set(["PrintScreen", "ScrollLock", "Pause"]);
const MODIFIER_CODES = new Set(["ControlLeft", "ControlRight", "AltLeft", "AltRight", "ShiftLeft", "ShiftRight", "MetaLeft", "MetaRight", "OSLeft", "OSRight"]);

const RESERVED: readonly (readonly [string, string])[] = [
  ["Win+L", "Windows uses Win+L to lock the PC. Pick another shortcut."],
  ["Alt+F4", "Windows uses Alt+F4 to close windows. Pick another shortcut."],
  ["Ctrl+Alt+Delete", "Windows keeps Ctrl+Alt+Delete for itself. Pick another shortcut."],
];

export function reservedBy(value: string): string | null {
  const hit = RESERVED.find(([keys]) => sameKeys(keys, value));
  return hit ? hit[1] : null;
}

export function keyName(code: string, keyCode = 0): string | null {
  if (keyCode >= 65 && keyCode <= 90) return String.fromCharCode(keyCode);
  if (/^F([1-9]|1\d|2[0-4])$/.test(code)) return code;
  const letter = /^Key([A-Z])$/.exec(code)?.[1];
  if (letter !== undefined) return keyCode ? null : letter;
  const digit = /^Digit(\d)$/.exec(code)?.[1];
  if (digit !== undefined) return digit;
  const numpad = /^Numpad(\d)$/.exec(code)?.[1];
  if (numpad !== undefined) return "Num" + numpad;
  return NAMED.has(code) ? code : null;
}

export function sameKeys(first: string | null | undefined, box: string | null | undefined): boolean {
  const norm = (value: string | null | undefined): string =>
    (value ?? "")
      .split("+")
      .map((path) => path.trim().toLowerCase())
      .filter(Boolean)
      .sort()
      .join("+");
  return norm(first) !== "" && norm(first) === norm(box);
}

export type Captured = { kind: "pending" } | { kind: "error"; error: string } | { kind: "value"; value: string };

function legacyKeyCode(event: KeyboardEvent): number {
  const code: unknown = Reflect.get(event, "keyCode");
  return typeof code === "number" ? code : 0;
}

export function fromEvent(event: KeyboardEvent): Captured {
  if (MODIFIER_CODES.has(event.code)) return { kind: "pending" };
  const key = keyName(event.code, legacyKeyCode(event));
  if (!key) return { kind: "error", error: "Backtrack can't use that key. Try a letter, number or function key." };
  const parts: string[] = [];
  if (event.ctrlKey) parts.push("Ctrl");
  if (event.altKey) parts.push("Alt");
  if (event.shiftKey) parts.push("Shift");
  if (event.metaKey) parts.push("Win");
  parts.push(key);
  const isLone = /^F\d+$/.test(key) || LONE_OK.has(key);
  if (!(event.ctrlKey || event.altKey || event.metaKey || isLone)) {
    return { kind: "error", error: "Add Ctrl, Alt or Win, or use a function key, so typing doesn't set it off." };
  }
  const value = parts.join("+");
  const reserved = reservedBy(value);
  if (reserved) return { kind: "error", error: reserved };
  return { kind: "value", value };
}

export type KeyCaptureOptions = { label?: string; id?: string };

export type KeyCapture = HTMLDivElement & { input: HTMLInputElement; set: (value: string | null | undefined) => void };

export function keyCapture(value: string | null | undefined, onChange: (value: string) => void, opts: KeyCaptureOptions = {}): KeyCapture {
  let current = value ?? "";
  let isListening = false;
  const input = elem("input", {
    type: "text",
    class: "keycap",
    readonly: true,
    value: current,
    placeholder: "Not set",
    "aria-label": opts.label ?? "Shortcut",
    id: opts.id,
  });
  const note = elem("span", { class: "help", "aria-live": "polite" });
  function show(): void {
    input.value = isListening ? "Press the keys" : current;
    input.classList.toggle("listening", isListening);
  }
  function stop(): void {
    isListening = false;
    show();
  }
  input.addEventListener("click", () => {
    isListening = true;
    note.textContent = "";
    show();
  });
  input.addEventListener("keydown", (event) => {
    if (event.key === "Tab" && !event.ctrlKey && !event.altKey) {
      stop();
      return;
    }
    if (!isListening) {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        isListening = true;
        show();
      }
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (event.key === "Escape" && !event.ctrlKey && !event.altKey && !event.shiftKey) {
      stop();
      return;
    }
    const res = fromEvent(event);
    if (res.kind === "pending") return;
    if (res.kind === "error") {
      note.textContent = res.error;
      return;
    }
    note.textContent = "";
    current = res.value;
    stop();
    onChange(current);
  });
  input.addEventListener("blur", stop);
  const clearButton = iconButton("close", "Clear shortcut", {
    cls: "quiet",
    onclick: () => {
      current = "";
      note.textContent = "";
      stop();
      onChange("");
    },
  });
  const wrap = elem("div", { class: "stack" }, elem("div", { class: "row" }, input, clearButton), note);
  return Object.assign(wrap, {
    input,
    set: (value: string | null | undefined) => {
      current = value ?? "";
      show();
    },
  });
}
