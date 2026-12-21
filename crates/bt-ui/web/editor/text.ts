import { api } from "../api.ts";
import { elem, clear, button, icon, iconButton, seg, check, slider, fmtTime, clamp, type Slider } from "../dom.ts";
import { isFontsResponse } from "../shapes.ts";
import type { EditorHost, Selection } from "./host.ts";
import { defaultText, textAlpha, type Align, type Project, type Rect, type Size, type TextLayer } from "./model.ts";

export type TextContext = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D;

export type Overlay = { layer_id: string; png: string };

const FALLBACK = '"Segoe UI", Arial, sans-serif';
const LINE = 1.2;
export const TEXT_MAX = 1000;
export const LAYERS_MAX = 50;

const ownTexts = (project: Project): TextLayer[] => project.texts.filter((layer) => !layer.subtitle);

export function limitText(text: string): string {
  if (text.length <= TEXT_MAX) return text;
  const low = text.charCodeAt(TEXT_MAX);
  return text.slice(0, low >= 0xdc00 && low <= 0xdfff ? TEXT_MAX - 1 : TEXT_MAX);
}

export function fontString(layer: TextLayer, frameH: number): { css: string; px: number } {
  const px = Math.max(1, layer.size * frameH);
  const family = (layer.font || "Segoe UI").replace(/["\\]/g, "");
  return { css: `${layer.bold ? 700 : 400} ${px}px "${family}", ${FALLBACK}`, px };
}

const WRAP_H = 1000;
const WRAP_KEEP = 200;
const wrapped = new Map<string, string[]>();

function wrapLine(ctx: TextContext, line: string, max: number, out: string[]): void {
  const fits = (text: string): boolean => ctx.measureText(text).width <= max;
  if (fits(line)) {
    out.push(line);
    return;
  }
  let cur = "";
  for (const word of line.split(/(?<=\s)/)) {
    if (fits(cur + word.trimEnd())) {
      cur += word;
      continue;
    }
    if (cur) out.push(cur.trimEnd());
    cur = "";
    if (fits(word.trimEnd())) {
      cur = word;
      continue;
    }
    for (const ch of word) {
      if (cur && !fits(cur + ch)) {
        out.push(cur);
        cur = "";
      }
      cur += ch;
    }
  }
  out.push(cur.trimEnd());
}

function textLines(ctx: TextContext, layer: TextLayer, frameW: number, frameH: number): string[] {
  const RW = (frameW / frameH) * WRAP_H;
  const { css, px } = fontString(layer, WRAP_H);
  const pad = px * Math.max(0, layer.outline) + px * 0.1;
  const ax = layer.x * RW;
  const room = layer.align === "left" ? RW - ax - pad : layer.align === "right" ? ax - pad : 2 * (Math.min(ax, RW - ax) - pad);
  const max = Math.max(room, RW * 0.25);
  const text = layer.text;
  const key = `${css}|${max}|${text}`;
  let lines = wrapped.get(key);
  if (!lines) {
    lines = [];
    ctx.save();
    ctx.font = css;
    for (const line of text.split("\n")) wrapLine(ctx, line, max, lines);
    ctx.restore();
    if (wrapped.size >= WRAP_KEEP) wrapped.clear();
    wrapped.set(key, lines);
  }
  return lines;
}

export function measureText(ctx: TextContext, layer: TextLayer, frameW: number, frameH: number): Rect {
  const { css, px } = fontString(layer, frameH);
  const lines = textLines(ctx, layer, frameW, frameH);
  ctx.save();
  ctx.font = css;
  const widths = lines.map((label) => ctx.measureText(label).width);
  ctx.restore();
  const width = Math.max(0, ...widths);
  const height = lines.length * px * LINE;
  const ax = layer.x * frameW;
  const left = layer.align === "left" ? ax : layer.align === "right" ? ax - width : ax - width / 2;
  const top = layer.y * frameH - height / 2;
  const pad = px * layer.outline + px * 0.1;
  return { x: left - pad, y: top - pad, w: width + pad * 2, h: height + pad * 2 };
}

type TextBitmap = {
  canvas: HTMLCanvasElement;
  offsetX: number;
  offsetY: number;
};

const TEXT_CACHE_KEEP = 24;
const textBitmaps = new Map<string, TextBitmap>();

function drawLinesRaw(ctx: TextContext, layer: TextLayer, lines: readonly string[], css: string, px: number, posX: number, top: number): void {
  const lineH = px * LINE;
  ctx.font = css;
  ctx.textAlign = layer.align === "left" ? "left" : layer.align === "right" ? "right" : "center";
  ctx.textBaseline = "middle";
  ctx.lineJoin = "round";
  ctx.miterLimit = 2;
  const outline = Math.max(0, layer.outline) * px;
  lines.forEach((line, index) => {
    const posY = top + lineH * (index + 0.5);
    if (layer.shadow) {
      ctx.save();
      ctx.shadowColor = "rgba(0, 0, 0, 0.6)";
      ctx.shadowBlur = px * 0.12;
      ctx.shadowOffsetX = 0;
      ctx.shadowOffsetY = px * 0.05;
      if (outline > 0) {
        ctx.strokeStyle = layer.outline_color;
        ctx.lineWidth = outline * 2;
        ctx.strokeText(line, posX, posY);
      } else {
        ctx.fillStyle = layer.color;
        ctx.fillText(line, posX, posY);
      }
      ctx.restore();
    }
    if (outline > 0) {
      ctx.strokeStyle = layer.outline_color;
      ctx.lineWidth = outline * 2;
      ctx.strokeText(line, posX, posY);
    }
    ctx.fillStyle = layer.color;
    ctx.fillText(line, posX, posY);
  });
}

function cachedTextBitmap(measureCtx: TextContext, layer: TextLayer, lines: readonly string[], css: string, px: number): TextBitmap | null {
  if (typeof document === "undefined") return null;
  const key = `${css}|${layer.align}|${layer.color}|${layer.outline}|${layer.outline_color}|${layer.shadow ? 1 : 0}|${lines.join("\n")}`;
  const hit = textBitmaps.get(key);
  if (hit) {
    textBitmaps.delete(key);
    textBitmaps.set(key, hit);
    return hit;
  }
  measureCtx.save();
  measureCtx.font = css;
  let maxW = 0;
  for (const line of lines) maxW = Math.max(maxW, measureCtx.measureText(line).width);
  measureCtx.restore();
  const lineH = px * LINE;
  const textH = lines.length * lineH;
  const outline = Math.max(0, layer.outline) * px;
  const blurPad = layer.shadow ? Math.ceil(px * 0.12 * 2 + px * 0.06) : 0;
  const padX = Math.ceil(outline + px * 0.25 + blurPad);
  const padY = Math.ceil(outline + px * 0.25 + blurPad);
  const width = Math.ceil(maxW) + padX * 2;
  const height = Math.ceil(textH) + padY * 2;
  if (width <= 0 || height <= 0 || width > 4096 || height > 4096) return null;
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  const anchorX = layer.align === "left" ? padX : layer.align === "right" ? width - padX : width / 2;
  drawLinesRaw(ctx, layer, lines, css, px, anchorX, padY);
  const entry: TextBitmap = { canvas, offsetX: -anchorX, offsetY: -(padY + textH / 2) };
  if (textBitmaps.size >= TEXT_CACHE_KEEP) {
    const oldest = textBitmaps.keys().next().value;
    if (oldest !== undefined) textBitmaps.delete(oldest);
  }
  textBitmaps.set(key, entry);
  return entry;
}

export function drawText(ctx: TextContext, layer: TextLayer, frameW: number, frameH: number, alpha = 1): void {
  if (!layer.text || alpha <= 0) return;
  const { css, px } = fontString(layer, frameH);
  const lines = textLines(ctx, layer, frameW, frameH);
  const posX = layer.x * frameW;
  const posY = layer.y * frameH;
  const bitmap = cachedTextBitmap(ctx, layer, lines, css, px);
  if (bitmap) {
    ctx.save();
    ctx.globalAlpha = alpha;
    ctx.drawImage(bitmap.canvas, Math.round(posX + bitmap.offsetX), Math.round(posY + bitmap.offsetY));
    ctx.restore();
    return;
  }
  const top = posY - (lines.length * px * LINE) / 2;
  ctx.save();
  ctx.globalAlpha = alpha;
  drawLinesRaw(ctx, layer, lines, css, px, posX, top);
  ctx.restore();
}

export function drawTextSelection(ctx: TextContext, project: Project, time: number, box: Rect, dpr: number, selected: Selection | null): void {
  if (selected?.kind !== "text") return;
  const layer = project.texts.find((text) => text.id === selected.id);
  if (!layer?.text) return;
  const bounds = measureText(ctx, layer, box.w, box.h);
  ctx.save();
  ctx.strokeStyle = time >= layer.start && time < layer.end ? "#4d9fff" : "rgba(77, 159, 255, 0.45)";
  ctx.setLineDash([5 * dpr, 4 * dpr]);
  ctx.lineWidth = 1.5 * dpr;
  ctx.strokeRect(box.x + bounds.x, box.y + bounds.y, bounds.w, bounds.h);
  ctx.restore();
}

export function drawTexts(ctx: TextContext, project: Project, time: number, frameW: number, frameH: number): void {
  for (const layer of project.texts) drawText(ctx, layer, frameW, frameH, textAlpha(project, layer, time));
}

export async function renderOverlays(project: Project, size: Size): Promise<Overlay[]> {
  const out: Overlay[] = [];
  for (const layer of project.texts) {
    if (!layer.text.trim() || layer.end <= layer.start) continue;
    const canvas = new OffscreenCanvas(size.w, size.h);
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("The overlay canvas has no 2D context.");
    drawText(ctx, layer, size.w, size.h, 1);
    const blob = await canvas.convertToBlob({ type: "image/png" });
    out.push({ layer_id: layer.id, png: await blobToBase64(blob) });
  }
  return out;
}

function blobToBase64(blob: Blob): Promise<string> {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(typeof reader.result === "string" ? reader.result : "");
    reader.onerror = () => reject(reader.error ?? new Error("Reading the overlay failed."));
    reader.readAsDataURL(blob);
  });
}

let fontList: string[] | null = null;

export async function fonts(): Promise<string[]> {
  if (!fontList) {
    try {
      fontList = (await api.get("/api/fonts", isFontsResponse)).fonts;
    } catch {
      fontList = ["Segoe UI", "Arial", "Verdana", "Tahoma", "Georgia", "Impact", "Consolas"];
    }
  }
  return fontList;
}

function layerName(text: string): string {
  const first = text.split("\n")[0];
  if (first) return first;
  return "Empty";
}

type TitleStyle = Pick<TextLayer, "text" | "align" | "x" | "y" | "size" | "outline"> & Partial<Pick<TextLayer, "color" | "font" | "bold">>;

const TITLES: { name: string; style: TitleStyle }[] = [
  { name: "Title", style: { text: "Title", align: "center", x: 0.5, y: 0.5, size: 0.125, outline: 0.02 } },
  { name: "Impact", style: { text: "HIGHLIGHT", font: "Impact", bold: false, color: "#f5b041", align: "center", x: 0.5, y: 0.5, size: 0.14, outline: 0.08 } },
  { name: "Lower third", style: { text: "Player name", color: "#84d8fa", align: "left", x: 0.06, y: 0.82, size: 0.06, outline: 0.04 } },
  { name: "Score", style: { text: "0 - 0", font: "Consolas", align: "right", x: 0.94, y: 0.1, size: 0.07, outline: 0.05 } },
];

function titlePicker(add: (style: TitleStyle) => void): HTMLElement {
  const styles = elem("div", { class: "text-presets" });
  for (const { name, style } of TITLES) {
    const preview = elem("canvas", { width: 320, height: 144, "aria-hidden": "true" });
    const ctx = preview.getContext("2d");
    if (ctx) {
      const layer = { ...defaultText(), ...style, size: Math.max(style.size * 2, 0.21), y: clamp(style.y, 0.22, 0.78) };
      drawText(ctx, layer, preview.width, preview.height);
    }
    styles.append(elem("button", { type: "button", "aria-label": name, onclick: () => add(style) }, preview, name));
  }
  return elem("section", { class: "preset-section" }, elem("div", { class: "tool-heading" }, icon("text"), elem("h3", null, "Title styles")), styles);
}

export function textPanel(ed: EditorHost): { root: HTMLDivElement; render: () => void; add: () => void } {
  const root = elem("div", { class: "side-body" });
  const names = new Map<string, HTMLSpanElement>();
  let picker: HTMLElement | null = null;

  function add(style?: TitleStyle): void {
    const time = ed.time();
    const project = ed.project;
    if (ownTexts(project).length >= LAYERS_MAX) return;
    let count = project.texts.length + 1;
    while (project.texts.some((layer) => layer.id === `text-${count}`)) count++;
    const start = Math.max(project.trim.start, Math.min(time, project.trim.end - 3));
    const end = Math.min(project.trim.end, start + 3);
    const layer = { ...defaultText(), id: `text-${count}`, text: "Your text", ...style, start, end, fade_in: 0 };
    ed.pause();
    if (time < start || time >= end) ed.seek(start);
    ed.edit((pr) => pr.texts.push(layer), null, { panel: false });
    ed.select({ kind: "text", id: layer.id });
    const area = root.querySelector("textarea");
    if (area?.isConnected) {
      area.focus();
      area.select();
    }
  }

  function render(): void {
    clear(root);
    const project = ed.project;
    const layers = ownTexts(project);
    const picked = ed.selection;
    const sel = picked?.kind === "text" ? (project.texts.find((layer) => layer.id === picked.id) ?? null) : null;
    root.append(
      elem(
        "div",
        { class: "panel-add" },
        button("Add text", { cls: "primary small", onclick: () => add(), disabled: layers.length >= LAYERS_MAX }, "plus"),
        elem("span", { class: "help" }, layers.length >= LAYERS_MAX ? `You can have up to ${LAYERS_MAX} text layers` : "Drag titles on the video")
      )
    );
    const list = elem("div", { class: "list", role: "listbox", "aria-label": "Text layers" });
    names.clear();
    for (const layer of layers) {
      const name = elem("span", { class: "name", title: layerName(layer.text) }, layerName(layer.text));
      names.set(layer.id, name);
      list.append(
        elem(
          "div",
          {
            class: "item",
            role: "option",
            tabindex: "0",
            "aria-selected": String(sel?.id === layer.id),
            onclick: () => {
              ed.select({ kind: "text", id: layer.id });
              ed.seek(layer.start);
            },
            onkeydown: (event) => {
              if (event.key === "Enter") {
                ed.select({ kind: "text", id: layer.id });
                ed.seek(layer.start);
              }
            },
          },
          name,
          elem("span", { class: "when" }, `${fmtTime(layer.start, 1)} to ${fmtTime(layer.end, 1)}`)
        )
      );
    }
    if (layers.length) root.append(list);
    if (sel) root.append(layerEditor(sel));
    if (layers.length < LAYERS_MAX) {
      picker ??= titlePicker(add);
      root.append(picker);
    }
  }

  function layerEditor(layer: TextLayer): HTMLDivElement {
    const id = layer.id;
    const change = (fn: (layer: TextLayer) => void, key?: string, isTimeline = false): void =>
      ed.edit(
        (project) => {
          const layer = project.texts.find((layer) => layer.id === id);
          if (layer) fn(layer);
        },
        key ? `text-${id}-${key}` : null,
        { panel: false, timeline: isTimeline }
      );

    const area = elem("textarea", { rows: "2", "aria-label": "Text", value: layer.text, spellcheck: "true", maxlength: String(TEXT_MAX) });
    area.value = layer.text;
    area.addEventListener("input", () => {
      if (area.value.length > TEXT_MAX) area.value = limitText(area.value);
      change(
        (layer) => {
          layer.text = area.value;
        },
        "text",
        true
      );
      const name = names.get(id);
      if (name) {
        name.textContent = layerName(area.value);
        name.title = layerName(area.value);
      }
    });

    const fontSelect = elem("select", { "aria-label": "Font" }, elem("option", { value: layer.font }, layer.font));
    void fonts()
      .then((list) => {
        clear(fontSelect);
        const choices = list.includes(layer.font) ? list : [layer.font, ...list];
        for (const factor of choices)
          fontSelect.append(elem("option", { value: factor, class: "font-option", style: { "--option-font": `"${factor}"` } }, factor));
      })
      .catch((err: unknown) => {
        console.warn("Loading the font list failed.", err);
      });
    fontSelect.addEventListener("change", () =>
      change((layer) => {
        layer.font = fontSelect.value;
      })
    );

    const prop = (
      label: string,
      value: number,
      min: number,
      max: number,
      step: number,
      fmt: (value: number) => string,
      apply: (layer: TextLayer, value: number) => void,
      key: string
    ): Slider => slider(label, value, { min, max, step, fmt, onInput: (value) => change((layer) => apply(layer, value), key) });

    const color = elem("input", { type: "color", value: layer.color, "aria-label": "Text color" });
    color.addEventListener("input", () =>
      change((layer) => {
        layer.color = color.value;
      }, "color")
    );
    const outlineColor = elem("input", { type: "color", value: layer.outline_color, "aria-label": "Outline color" });
    outlineColor.addEventListener("input", () =>
      change((layer) => {
        layer.outline_color = outlineColor.value;
      }, "ocolor")
    );

    const timeField = (label: string, which: "start" | "end"): HTMLDivElement => {
      const input = elem("input", { type: "text", value: fmtTime(layer[which]), "aria-label": label, inputmode: "decimal" });
      input.addEventListener("change", () => {
        const value = ed.parseTime(input.value);
        if (!Number.isFinite(value)) {
          input.value = fmtTime(layer[which]);
          return;
        }
        change(
          (layer) => {
            if (which === "start") layer.start = clamp(value, 0, layer.end - 0.1);
            else layer.end = clamp(value, layer.start + 0.1, ed.duration);
          },
          undefined,
          true
        );
      });
      const here = iconButton(which === "start" ? "markIn" : "markOut", `Set ${label.toLowerCase()} to the playhead`, {
        cls: "small",
        onclick: () => {
          const time = ed.time();
          change(
            (layer) => {
              if (which === "start") layer.start = clamp(time, 0, layer.end - 0.1);
              else layer.end = clamp(time, layer.start + 0.1, ed.duration);
            },
            undefined,
            true
          );
        },
      });
      return elem("div", { class: "prop" }, elem("label", null, label), elem("div", { class: "row" }, input, here));
    };

    return elem(
      "div",
      { class: "stack panel-detail" },
      elem("div", { class: "prop" }, elem("label", null, "Text"), area),
      elem("div", { class: "prop" }, elem("label", null, "Font"), elem("div", { class: "row" }, fontSelect, color)),
      prop(
        "Size",
        Math.round(layer.size * 1000) / 10,
        2,
        30,
        0.5,
        (value) => `${value} %`,
        (layer, value) => {
          layer.size = value / 100;
        },
        "size"
      ),
      elem(
        "div",
        { class: "text-styles" },
        check("Bold", layer.bold, (isBold) =>
          change((layer) => {
            layer.bold = isBold;
          })
        ),
        check("Shadow", layer.shadow, (isShadow) =>
          change((layer) => {
            layer.shadow = isShadow;
          })
        )
      ),
      elem(
        "div",
        { class: "prop" },
        elem("div", { class: "label" }, "Align"),
        seg<Align>(
          [
            { value: "left", label: "Left" },
            { value: "center", label: "Center" },
            { value: "right", label: "Right" },
          ],
          layer.align,
          (value) =>
            change((layer) => {
              layer.align = value;
            })
        )
      ),
      elem(
        "div",
        { class: "pair" },
        prop(
          "Outline",
          Math.round(layer.outline * 100),
          0,
          30,
          1,
          (value) => `${value} %`,
          (layer, value) => {
            layer.outline = value / 100;
          },
          "outline"
        ),
        elem("div", { class: "prop" }, elem("label", null, "Outline color"), outlineColor)
      ),
      elem("div", { class: "pair" }, timeField("Start", "start"), timeField("End", "end")),
      elem(
        "div",
        { class: "pair" },
        prop(
          "Fade in",
          layer.fade_in,
          0,
          2,
          0.1,
          (value) => `${value.toFixed(1)} s`,
          (layer, value) => {
            layer.fade_in = value;
          },
          "fin"
        ),
        prop(
          "Fade out",
          layer.fade_out,
          0,
          2,
          0.1,
          (value) => `${value.toFixed(1)} s`,
          (layer, value) => {
            layer.fade_out = value;
          },
          "fout"
        )
      ),
      elem(
        "div",
        null,
        button(
          "Delete text",
          {
            cls: "small danger",
            onclick: () => {
              ed.edit((project) => {
                project.texts = project.texts.filter((layer) => layer.id !== id);
              });
              ed.select(null);
            },
          },
          "trash"
        )
      )
    );
  }

  return { root, render, add };
}

export function textHit(ctx: TextContext, project: Project, time: number, frameW: number, frameH: number, px: number, py: number): TextLayer | null {
  for (let index = project.texts.length - 1; index >= 0; index--) {
    const layer = project.texts[index];
    if (!layer) continue;
    if (textAlpha(project, layer, time) <= 0) continue;
    const box = measureText(ctx, layer, frameW, frameH);
    if (px >= box.x && px <= box.x + box.w && py >= box.y && py <= box.y + box.h) return layer;
  }
  return null;
}
