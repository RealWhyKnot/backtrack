import { ICONS } from "./icons.ts";
const SVG = "http://www.w3.org/2000/svg";

export type Child = Node | string | number | boolean | null | undefined | readonly Child[];

type Handlers = { [Key in keyof HTMLElementEventMap as `on${Key}`]?: ((event: HTMLElementEventMap[Key]) => void) | null };

export type Attrs = Handlers & {
  class?: string | null;
  style?: Readonly<Record<`--${string}`, string>> | null;
  dataset?: Record<string, string> | null;
  ref?: (el: HTMLElement) => void;
  [key: string]: unknown;
};

const PROPS = new Set(["value", "checked", "selected", "disabled", "hidden"]);

export function elem<Key extends keyof HTMLElementTagNameMap>(tag: Key, attrs?: Attrs | null, ...children: Child[]): HTMLElementTagNameMap[Key] {
  const el = document.createElement(tag);
  if (attrs) setAttrs(el, attrs);
  append(el, children);
  return el;
}

function isListener(value: unknown): value is EventListener {
  return typeof value === "function";
}

function isRef(value: unknown): value is (el: HTMLElement) => void {
  return typeof value === "function";
}

function text(key: string, value: unknown): string {
  if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") return String(value);
  throw new TypeError(`attribute ${key} needs a string or a number`);
}

function setAttrs(el: HTMLElement, attrs: Attrs): void {
  for (const [key, value] of Object.entries(attrs)) {
    if (value === undefined || value === null || value === false) continue;
    if (key === "class") el.className = text(key, value);
    else if (key === "style" && typeof value === "object") for (const [name, video] of Object.entries(value)) el.style.setProperty(name, text(name, video));
    else if (key === "dataset" && typeof value === "object") Object.assign(el.dataset, value);
    else if (key.startsWith("on") && isListener(value)) el.addEventListener(key.slice(2), value);
    else if (PROPS.has(key)) Reflect.set(el, key, value);
    else if (key === "ref" && isRef(value)) value(el);
    else el.setAttribute(key, value === true ? "" : text(key, value));
  }
}

export function append<Elem extends Element>(el: Elem, children: readonly Child[]): Elem {
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    if (child instanceof Node) el.append(child);
    else if (typeof child === "object") append(el, child);
    else el.append(String(child));
  }
  return el;
}

export function clear<Elem extends Element>(el: Elem): Elem {
  while (el.firstChild) el.firstChild.remove();
  return el;
}

export type IconName = keyof typeof ICONS;

export function icon(name: IconName, cls = "i"): SVGSVGElement {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", cls);
  const path = document.createElementNS(SVG, "path");
  path.setAttribute("d", ICONS[name]);
  if (name === "play" || name === "pause") {
    svg.setAttribute("class", cls + " solid");
    path.setAttribute("fill", "currentColor");
    path.setAttribute("stroke", "none");
  }
  svg.append(path);
  return svg;
}

export type ButtonAttrs = Attrs & { cls?: string };

export function button(label: string | null, attrs: ButtonAttrs = {}, iconName: IconName | null = null): HTMLButtonElement {
  const { cls, ...rest } = attrs;
  const children: Child[] = [];
  if (iconName) children.push(icon(iconName));
  if (label) children.push(elem("span", null, label));
  return elem("button", { type: "button", class: cls ?? "", ...rest }, children);
}

export function iconButton(iconName: IconName, label: string, attrs: ButtonAttrs = {}): HTMLButtonElement {
  const { cls, ...rest } = attrs;
  return elem("button", { type: "button", class: "icon " + (cls ?? ""), title: label, "aria-label": label, ...rest }, icon(iconName));
}

export type Choice<Value> = { value: Value; label: string; disabled?: boolean; title?: string };

export type Seg<Value> = HTMLDivElement & { set: (value: Value) => void };

export function seg<Value>(options: readonly Choice<Value>[], value: Value, onPick: (value: Value) => void, attrs: Attrs = {}): Seg<Value> {
  const wrap = elem("div", { class: "seg", role: "radiogroup", ...attrs });
  const buttons = options.map((opt) =>
    elem(
      "button",
      {
        type: "button",
        role: "radio",
        "aria-checked": opt.value === value ? "true" : "false",
        disabled: opt.disabled,
        title: opt.title,
        onclick: () => {
          set(opt.value);
          onPick(opt.value);
        },
      },
      opt.label
    )
  );
  function set(value: Value): void {
    buttons.forEach((btn, index) => {
      const isOn = options[index]?.value === value;
      btn.setAttribute("aria-checked", isOn ? "true" : "false");
    });
  }
  wrap.addEventListener("keydown", (event) => {
    const isBack = event.key === "ArrowLeft" || event.key === "ArrowUp";
    if (!isBack && event.key !== "ArrowRight" && event.key !== "ArrowDown") return;
    const live = buttons.filter((btn) => !btn.disabled);
    const focused = document.activeElement;
    const at = live.findIndex((btn) => btn === focused);
    if (at < 0) return;
    event.preventDefault();
    const next = live[(at + (isBack ? live.length - 1 : 1)) % live.length];
    if (!next) return;
    next.focus();
    next.click();
  });
  wrap.append(...buttons);
  return Object.assign(wrap, { set });
}

export function select<Value extends string | number>(
  options: readonly Choice<Value>[],
  value: Value,
  onChange: (value: string) => void,
  attrs: Attrs = {}
): HTMLSelectElement {
  const el = elem(
    "select",
    attrs,
    options.map((opt) => elem("option", { value: String(opt.value), disabled: opt.disabled }, opt.label))
  );
  el.value = String(value);
  el.addEventListener("change", () => {
    onChange(el.value);
  });
  return el;
}

export type SliderOptions = {
  min: number;
  max: number;
  step: number;
  fmt: (value: number) => string;
  onInput: (value: number) => void;
  name?: string;
};

export type Slider = HTMLDivElement & { input: HTMLInputElement };

export function slider(label: string, value: number, { min, max, step, fmt, onInput, name }: SliderOptions): Slider {
  const out = elem("span", { class: "num" }, fmt(value));
  const input = elem("input", {
    type: "range",
    min: String(min),
    max: String(max),
    step: String(step),
    value: String(value),
    "aria-label": name ?? label,
    "aria-valuetext": fmt(value),
  });
  input.addEventListener("input", () => {
    const value = Number(input.value);
    out.textContent = fmt(value);
    input.setAttribute("aria-valuetext", fmt(value));
    onInput(value);
  });
  const el = elem("div", { class: "prop" }, elem("label", null, elem("span", null, label), out), input);
  return Object.assign(el, { input });
}

export type Check = HTMLLabelElement & { input: HTMLInputElement };

export function check(label: string, isChecked: boolean, onChange: (isChecked: boolean) => void, attrs: Attrs = {}): Check {
  const input = elem("input", { type: "checkbox", checked: isChecked, ...attrs });
  input.addEventListener("change", () => {
    onChange(input.checked);
  });
  const wrap = elem("label", { class: "check" }, input, elem("span", null, label));
  return Object.assign(wrap, { input });
}

export function pad2(count: number): string {
  return String(count).padStart(2, "0");
}

export function fmtDuration(seconds: number): string {
  const safe = !Number.isFinite(seconds) || seconds < 0 ? 0 : seconds;
  const start = Math.round(safe);
  const hours = Math.floor(start / 3600);
  const mins = Math.floor((start % 3600) / 60);
  const secs = start % 60;
  return hours ? `${hours}:${pad2(mins)}:${pad2(secs)}` : `${mins}:${pad2(secs)}`;
}

export function fmtTime(seconds: number, decimals = 2): string {
  const safe = !Number.isFinite(seconds) || seconds < 0 ? 0 : seconds;
  const scale = 10 ** decimals;
  const total = Math.round(safe * scale);
  const clock = fmtDuration(Math.floor(total / scale));
  return decimals ? `${clock}.${String(total % scale).padStart(decimals, "0")}` : clock;
}

export function parseTime(text: string): number {
  const parts = text
    .trim()
    .split(":")
    .map((part) => part.trim());
  if (parts.length > 3) return NaN;
  let seconds = 0;
  for (const [index, part] of parts.entries()) {
    const pattern = index === parts.length - 1 ? /^\d+(\.\d+)?$/ : /^\d+$/;
    if (!pattern.test(part)) return NaN;
    const value = Number(part);
    if (index > 0 && value >= 60) return NaN;
    seconds = seconds * 60 + value;
  }
  return seconds;
}

export function fmtShortLength(seconds: number): string {
  const start = Math.round(seconds);
  if (start < 60) return `${start} s`;
  const match = Math.floor(start / 60);
  const rest = start % 60;
  return rest ? `${match} min ${rest} s` : `${match} min`;
}

const UNITS = ["KB", "MB", "GB", "TB"] as const;

export function fmtBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 KB";
  let value = bytes / 1024;
  let index = 0;
  while (value >= 1000 && index < UNITS.length - 1) {
    value /= 1024;
    index++;
  }
  return `${value >= 100 || index === 0 ? Math.round(value) : value.toFixed(1)} ${UNITS[index] ?? ""}`;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] as const;
const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"] as const;

export function dayKey(unix: number): string {
  const delta = new Date(unix * 1000);
  return `${delta.getFullYear()}-${delta.getMonth()}-${delta.getDate()}`;
}

export function fmtDay(unix: number, now = Date.now()): string {
  const delta = new Date(unix * 1000);
  const today = new Date(now);
  today.setHours(0, 0, 0, 0);
  const that = new Date(delta);
  that.setHours(0, 0, 0, 0);
  const diff = Math.round((today.getTime() - that.getTime()) / 86400000);
  if (diff === 0) return "Today";
  if (diff === 1) return "Yesterday";
  if (diff > 1 && diff < 7) return DAYS[delta.getDay()] ?? "";
  const year = delta.getFullYear() === today.getFullYear() ? "" : ` ${delta.getFullYear()}`;
  return `${MONTHS[delta.getMonth()] ?? ""} ${delta.getDate()}${year}`;
}

export function fmtClock(unix: number): string {
  const delta = new Date(unix * 1000);
  return `${pad2(delta.getHours())}:${pad2(delta.getMinutes())}`;
}

export function fileName(path: string | null | undefined): string {
  return (path ?? "").split(/[\\/]/).pop() ?? "";
}

export function samePath(first: string | null | undefined, box: string | null | undefined): boolean {
  const norm = (path: string): string => path.replace(/\//g, "\\").toLowerCase();
  return !!first && !!box && norm(first) === norm(box);
}

export function stem(path: string | null | undefined): string {
  const name = fileName(path);
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(0, dot) : name;
}

export function codecName(codec: string | null | undefined): string {
  const ch = (codec ?? "").toLowerCase();
  if (ch === "h264" || ch === "avc" || ch === "avc1") return "H.264";
  if (ch === "hevc" || ch === "h265" || ch === "hvc1") return "HEVC";
  if (ch === "av1" || ch === "av01") return "AV1";
  if (ch === "vp9") return "VP9";
  if (ch === "vp8") return "VP8";
  return ch ? ch.toUpperCase() : "";
}

export function clamp(value: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, value));
}

export type Quality = "low" | "medium" | "high" | "ultra";

export const QUALITY = [
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
  { value: "ultra", label: "Ultra" },
] as const satisfies readonly Choice<Quality>[];

export type Device = "auto" | "gpu" | "cpu";

export const DEVICES = [
  { value: "auto", label: "Automatic" },
  { value: "gpu", label: "Graphics card" },
  { value: "cpu", label: "Processor" },
] as const satisfies readonly Choice<Device>[];

const BPP = { low: 0.05, medium: 0.08, high: 0.12, ultra: 0.18 } as const satisfies Record<Quality, number>;

export function bitrate(quality: Quality, width: number, height: number, fps: number, isEfficient: boolean): number {
  const factor = clamp(fps, 24, 240);
  let rate = width * height * factor * BPP[quality] * Math.sqrt(60 / factor);
  if (isEfficient) rate *= 0.7;
  return clamp(rate, 2e6, 150e6);
}

export type Debounced<First extends unknown[]> = ((...args: First) => void) & { cancel: () => void; flush: (...args: First) => void };

export function debounce<First extends unknown[]>(fn: (...args: First) => void, ms: number): Debounced<First> {
  let timer = 0;
  const run = (...args: First): void => {
    clearTimeout(timer);
    timer = window.setTimeout(() => {
      fn(...args);
    }, ms);
  };
  return Object.assign(run, {
    cancel: () => {
      clearTimeout(timer);
    },
    flush: (...args: First) => {
      clearTimeout(timer);
      fn(...args);
    },
  });
}

export function byId<Elem extends HTMLElement>(id: string, kind: new () => Elem): Elem {
  const el = document.getElementById(id);
  if (!(el instanceof kind)) throw new Error(`#${id} is missing from the page`);
  return el;
}

export type ToastOptions = {
  bad?: boolean;
  timeout?: number;
  action?: string;
  onAction?: () => void;
};

export function toast(message: string, opts: ToastOptions = {}): () => void {
  const host = byId("toasts", HTMLElement);
  const life = opts.timeout ?? (opts.bad ? 9000 : 5000);
  const el = elem(
    "div",
    { class: "toast" + (opts.bad ? " bad" : ""), role: opts.bad ? "alert" : "status", dataset: life ? null : { sticky: "" } },
    elem("span", null, message)
  );
  const { action, onAction } = opts;
  if (action && onAction) {
    el.append(
      button(action, {
        cls: "small",
        onclick: () => {
          onAction();
          dismiss();
        },
      })
    );
  }
  el.append(
    elem(
      "button",
      {
        type: "button",
        class: "icon small quiet",
        "aria-label": "Dismiss",
        title: "Dismiss",
        onclick: () => {
          dismiss();
        },
      },
      icon("close")
    )
  );
  host.append(el);
  while (host.children.length > 4) {
    const old = [...host.children].find((elemNode) => elemNode !== el && elemNode instanceof HTMLElement && !("sticky" in elemNode.dataset));
    if (!old) break;
    old.remove();
  }
  const timer = life ? setTimeout(dismiss, life) : 0;
  function dismiss(): void {
    clearTimeout(timer);
    el.remove();
  }
  return dismiss;
}

export type ModalOptions = {
  title: string;
  body: Child;
  foot: Child;
  onClose?: (returnValue: string) => void;
  wide?: number;
  label?: string;
};

export function modal({ title, body, foot, onClose, wide, label }: ModalOptions): HTMLDialogElement {
  const dlg = elem("dialog", { "aria-label": label ?? title });
  if (wide) dlg.style.setProperty("--dialog-width", `${wide}px`);
  const wrap = elem(
    "div",
    { class: "body" },
    elem("div", { class: "dlg-head" }, elem("h2", null, title)),
    elem("div", { class: "dlg-body" }, body),
    elem("div", { class: "dlg-foot" }, foot)
  );
  dlg.append(wrap);
  document.body.append(dlg);
  const opener = document.activeElement;
  dlg.addEventListener("close", () => {
    dlg.remove();
    if (onClose) onClose(dlg.returnValue);
    restoreFocus(opener);
  });
  dlg.showModal();
  return dlg;
}

function restoreFocus(opener: Element | null): void {
  const isLost = (): boolean => !document.activeElement || document.activeElement === document.body;
  if (!isLost()) return;
  if (opener instanceof HTMLElement && opener !== document.body && opener.isConnected) opener.focus();
  if (!isLost()) return;
  const view = document.getElementById("view");
  const spot = view?.querySelector("[data-focus-home]");
  if (spot instanceof HTMLElement) spot.focus({ preventScroll: true });
}

export type ConfirmOptions = {
  title: string;
  text?: string | null;
  ok?: string;
  danger?: boolean;
  cancel?: string;
};

export function confirmBox({ title, text, ok = "OK", danger = false, cancel = "Cancel" }: ConfirmOptions): Promise<boolean> {
  return new Promise((resolve) => {
    let isYes = false;
    const okButton = button(ok, {
      cls: danger ? "danger" : "primary",
      onclick: () => {
        isYes = true;
        dlg.close();
      },
    });
    const cancelButton = button(cancel, {
      onclick: () => {
        dlg.close();
      },
    });
    const dlg = modal({
      title,
      body: text ? elem("p", null, text) : null,
      foot: [elem("div", { class: "spacer" }), cancelButton, okButton],
      onClose: () => {
        resolve(isYes);
      },
    });
    (danger ? cancelButton : okButton).focus();
  });
}

const PRESS_ROLES = ["button", "checkbox", "radio", "tab", "switch", "menuitem", "menuitemcheckbox", "menuitemradio", "option", "link", "listitem"];
const ARROW_ROLES = ["tab", "radio", "menuitem", "menuitemcheckbox", "menuitemradio"];
const ARROW_KEYS = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"];
const PRESS_TAGS = ["BUTTON", "INPUT", "SELECT", "TEXTAREA", "SUMMARY"];
const PLAIN_INPUTS = ["checkbox", "radio", "range", "button", "color"];

export function ownsKey(target: EventTarget | null, key: string): boolean {
  if (!(target instanceof Element)) return false;
  if (inEditable(target)) return true;
  const tag = target.tagName;
  const role = target.getAttribute("role") ?? "";
  if (key === " " || key === "Enter") {
    if (PRESS_TAGS.includes(tag)) return true;
    if (tag === "A" && target.hasAttribute("href")) return true;
    return PRESS_ROLES.includes(role);
  }
  if (ARROW_KEYS.includes(key)) {
    if (tag === "SELECT" || (target instanceof HTMLInputElement && ["range", "radio"].includes(target.type))) return true;
    return ARROW_ROLES.includes(role);
  }
  return false;
}

export function inEditable(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  if (target instanceof HTMLElement && target.isContentEditable) return true;
  const tag = target.tagName;
  if (tag === "TEXTAREA" || tag === "SELECT") return true;
  if (!(target instanceof HTMLInputElement)) return false;
  return !PLAIN_INPUTS.includes(target.type);
}
