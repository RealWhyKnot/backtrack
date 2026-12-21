import { pick } from "../api.ts";
import { elem, clear, iconButton, button, seg, toast, type Child, type Choice, type IconName } from "../dom.ts";
import type { Settings, SettingsResponse, System } from "../shapes.ts";

export type Section = Exclude<keyof Settings, "version">;

export type Ref<Value> = {
  path: string;
  read(settings: Settings): Value;
  write(settings: Settings, value: Value): void;
};

export function ref<Shape extends Section, Key extends keyof Settings[Shape] & string>(section: Shape, key: Key): Ref<Settings[Shape][Key]> {
  return {
    path: `${section}.${key}`,
    read: (settings) => settings[section][key],
    write: (settings, cfg) => {
      settings[section][key] = cfg;
    },
  };
}

export function getAt(obj: unknown, path: string): unknown {
  let at: unknown = obj;
  for (const key of path.split(".")) {
    if (typeof at !== "object" || at === null) return undefined;
    at = Reflect.get(at, key);
  }
  return at;
}

export function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function background(task: Promise<unknown>): void {
  void task.catch((err: unknown) => {
    console.warn(err);
  });
}

export type Update = <Value>(target: Ref<Value>, value: Value) => void;

export type Msg = HTMLDivElement & { control: HTMLElement | null };

export type SectionInfo = { id: string; title: string; icon: IconName };

export type Help = string | (() => string) | null | undefined;

export type WithInput = HTMLElement & { input: HTMLInputElement };

export const rowPaths = new WeakMap<Element, readonly string[]>();

function inputOf(el: HTMLElement): HTMLInputElement | null {
  return "input" in el && el.input instanceof HTMLInputElement ? el.input : null;
}

function controlOf(target: HTMLElement): HTMLElement | null {
  if (target instanceof HTMLInputElement || target instanceof HTMLSelectElement || target instanceof HTMLTextAreaElement) return target;
  return inputOf(target);
}

function message(control: HTMLElement | null): Msg {
  return Object.assign(elem("div", { class: "msg", role: "alert" }), { control });
}

function idOf(path: string): string {
  return "f-" + path.replace(/\./g, "-");
}

const CHIPS_SHOWN = 20;

export type PartList = {
  search: HTMLInputElement;
  pick<Value>(items: readonly Value[], words: (item: Value) => string): { shown: Value[]; extra: number; none: boolean };
  more(extra: number): HTMLButtonElement;
};

export function partList(limit: number, redraw: () => void): PartList {
  let isOpen = false;
  let query = "";
  const search = elem("input", {
    type: "search",
    class: "list-search",
    placeholder: "Search programs",
    "aria-label": "Search programs",
    maxlength: "200",
    spellcheck: "false",
    hidden: true,
  });
  search.addEventListener("input", () => {
    query = search.value.trim().toLowerCase();
    redraw();
  });
  return {
    search,
    pick(items, words) {
      search.hidden = items.length <= limit && !query;
      const hits = query ? items.filter((posX) => words(posX).toLowerCase().includes(query)) : items;
      const extra = isOpen || query || hits.length - limit <= 1 ? 0 : hits.length - limit;
      return { shown: extra ? hits.slice(0, limit) : [...hits], extra, none: !!query && !hits.length };
    },
    more(extra) {
      return button(`Show ${extra} more`, {
        cls: "small quiet",
        onclick: () => {
          isOpen = true;
          redraw();
        },
      });
    },
  };
}

export type FieldOpts = { input?: HTMLElement; helpText?: () => string; group?: boolean; extraPaths?: string[]; when?: (() => boolean) | undefined };
export type RowOpts = { below?: HTMLElement; paths?: string[]; when?: (() => boolean) | undefined };
export type CheckOpts = { read?: () => boolean; disabled?: () => boolean; when?: () => boolean };
export type NumberOpts = { min: number; max: number; step?: number; unit?: string; help?: Help; scale?: number; when?: () => boolean };

export type FormInit = {
  s: Settings;
  update: Update;
  messages: Map<string, Msg>;
  refreshers: (() => void)[];
  sections: readonly SectionInfo[];
};

export function settingsForm({ s: settings, update, messages, refreshers, sections }: FormInit) {
  const sectionEls = new Map<string, HTMLElement>();

  function showMessage(field: string, text: string): void {
    const el = messages.get(field);
    if (!el) return;
    el.textContent = text;
    if (el.control) {
      if (text) el.control.setAttribute("aria-invalid", "true");
      else el.control.removeAttribute("aria-invalid");
    }
  }

  function row(labelEl: HTMLElement, control: Node | null, helpEl: HTMLElement | null, msg: Msg | null, opts: RowOpts = {}): HTMLDivElement {
    const text = elem("div", { class: "text" }, labelEl, helpEl, msg);
    const el = elem(
      "div",
      { class: "field" },
      text,
      control ? elem("div", { class: "control" }, control) : null,
      opts.below ? elem("div", { class: "below" }, opts.below) : null
    );
    rowPaths.set(el, opts.paths ?? []);
    const { when } = opts;
    if (when)
      refreshers.push(() => {
        el.hidden = !when();
      });
    return el;
  }

  function helpOf(help: Help, helpText?: () => string): HTMLDivElement | null {
    if (!help && !helpText) return null;
    const el = elem("div", { class: "help" }, typeof help === "function" ? help() : help);
    if (typeof help === "function")
      refreshers.push(() => {
        el.textContent = help();
      });
    if (helpText)
      refreshers.push(() => {
        el.textContent = helpText();
      });
    return el;
  }

  function field(label: string, path: string, control: HTMLElement, help?: Help, opts: FieldOpts = {}): HTMLDivElement {
    const id = idOf(path);
    const target = opts.input ?? control;
    const msg = message(controlOf(target));
    messages.set(path, msg);
    if (opts.extraPaths)
      for (const path of opts.extraPaths) {
        messages.set(path, msg);
      }
    const labelEl = opts.group ? elem("div", { class: "label", id: id + "-label" }, label) : elem("label", { for: id }, label);
    if (!opts.group && msg.control) msg.control.id = id;
    if (opts.group) control.setAttribute("aria-labelledby", id + "-label");
    return row(labelEl, control, helpOf(help, opts.helpText), msg, { when: opts.when, paths: [path].concat(opts.extraPaths ?? []) });
  }

  function checkField(label: string, target: Ref<boolean | null>, help?: Help, opts: CheckOpts = {}): HTMLDivElement {
    const id = idOf(target.path);
    const read = (): boolean => (opts.read ? opts.read() : !!target.read(settings));
    const input = elem("input", { type: "checkbox", class: "switch", role: "switch", id, checked: read() });
    input.addEventListener("change", () => {
      update(target, input.checked);
    });
    refreshers.push(() => {
      input.checked = read();
    });
    const { disabled } = opts;
    if (disabled)
      refreshers.push(() => {
        input.disabled = disabled();
      });
    const msg = message(input);
    messages.set(target.path, msg);
    const toggle = elem("span", { class: "switch-track" }, input, elem("span", { class: "switch-thumb", "aria-hidden": "true" }));
    return row(elem("label", { for: id }, label), toggle, helpOf(help), msg, { when: opts.when, paths: [target.path] });
  }

  function segField<Value>(label: string, target: Ref<Value>, options: readonly Choice<Value>[], help?: Help, opts: FieldOpts = {}): HTMLDivElement {
    const control = seg(options, target.read(settings), (value) => {
      update(target, value);
    });
    refreshers.push(() => {
      control.set(target.read(settings));
    });
    return field(label, target.path, control, help, { ...opts, group: true });
  }

  function numberField(label: string, target: Ref<number>, { min, max, step = 1, unit, help, scale = 1, when }: NumberOpts): HTMLDivElement {
    const input = elem("input", { type: "number", min: min / scale, max: max / scale, step, value: target.read(settings) / scale, inputmode: "decimal" });
    input.addEventListener("input", () => {
      const value = input.valueAsNumber;
      if (Number.isFinite(value)) update(target, step < 1 ? Math.round(value * scale * 100) / 100 : Math.round(value * scale));
    });
    refreshers.push(() => {
      if (document.activeElement !== input) input.value = String(Math.round((target.read(settings) / scale) * 100) / 100);
    });
    return field(unit ? `${label} (${unit})` : label, target.path, input, help, { when, input });
  }

  function pathRow(target: Ref<string>, kind: string, placeholder: string): WithInput {
    const input = elem("input", { type: "text", class: "path", value: target.read(settings), placeholder, spellcheck: "false", maxlength: "32767" });
    input.addEventListener("input", () => {
      update(target, input.value);
    });
    refreshers.push(() => {
      if (document.activeElement !== input) input.value = target.read(settings);
    });
    const browse = button("Browse", {
      onclick: () => {
        pick(kind, target.read(settings) || null)
          .then((point) => {
            if (point) update(target, point);
          })
          .catch((err: unknown) => {
            toast(errorText(err), { bad: true });
          });
      },
    });
    return Object.assign(elem("div", { class: "row" }, input, browse), { input });
  }

  function belowField(label: string, path: string, below: HTMLElement, help?: Help, control: HTMLElement | null = null): HTMLDivElement {
    const id = idOf(path);
    const input = inputOf(below);
    const msg = message(input);
    messages.set(path, msg);
    let labelEl: HTMLElement;
    if (input) {
      input.id = id;
      labelEl = elem("label", { for: id }, label);
    } else {
      labelEl = elem("div", { class: "label", id: id + "-label" }, label);
      below.setAttribute("role", "group");
      below.setAttribute("aria-labelledby", id + "-label");
    }
    return row(labelEl, control, helpOf(help), msg, { below, paths: [path] });
  }

  function listEditor(target: Ref<string[]>, emptyText: string): HTMLDivElement {
    const wrap = elem("div", { class: "chips" });
    const draw = (): void => {
      clear(wrap);
      const list = target.read(settings);
      if (!list.length) wrap.append(elem("span", { class: "dim" }, emptyText));
      const { shown, extra, none } = part.pick(
        list.map((name, index): [string, number] => [name, index]),
        ([name]) => name
      );
      if (none) wrap.append(elem("span", { class: "dim" }, "Nothing matches"));
      for (const [name, index] of shown)
        wrap.append(
          elem(
            "span",
            { class: "chip", title: name },
            elem("span", null, name),
            iconButton("close", `Remove ${name}`, {
              onclick: () => {
                const next = list.slice();
                next.splice(index, 1);
                update(target, next);
              },
            })
          )
        );
      if (extra) wrap.append(part.more(extra));
    };
    const part = partList(CHIPS_SHOWN, draw);
    refreshers.push(draw);
    draw();
    return elem("div", { class: "stack" }, part.search, wrap);
  }

  function group(title: string | null, ...rows: Child[]): HTMLDivElement {
    return elem("div", { class: "set-group" }, title ? elem("h3", null, title) : null, elem("div", { class: "set-card" }, rows));
  }

  function section(id: string, intro: string | null, ...groups: Child[]): void {
    const info = sections.find((posX) => posX.id === id);
    if (!info) throw new Error(`settings section ${id} is not in the list`);
    sectionEls.set(
      id,
      elem(
        "section",
        { class: "set-section", id: "set-" + id, dataset: { id }, "aria-labelledby": "set-" + id + "-h" },
        elem("div", { class: "set-head" }, elem("h2", { class: "section-title", id: "set-" + id + "-h" }, info.title), intro ? elem("p", null, intro) : null),
        groups
      )
    );
  }

  return { sectionEls, showMessage, row, helpOf, field, checkField, segField, numberField, pathRow, belowField, listEditor, group, section };
}

export type Form = ReturnType<typeof settingsForm>;

export type Kit = Form & {
  s: Settings;
  info: System;
  saved: SettingsResponse;
  update: Update;
  messages: Map<string, Msg>;
  refreshers: (() => void)[];
  offs: (() => void)[];
  alive: () => boolean;
};
