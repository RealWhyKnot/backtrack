import { transformPicture, hasTransform, type Transform } from "./orientation.ts";
import { elem, append, clear, button, iconButton, icon, seg, clamp, toast } from "../dom.ts";
import type { EditorHost } from "./host.ts";
import { clearOutputAspect, presetCrop, cropRatioOf, outputSize, CROP_RATIOS, FULL, type Project, type Ratio, type Rect, type Size } from "./model.ts";

export type Handle = "nw" | "ne" | "sw" | "se" | "n" | "s" | "w" | "e" | "move";

export type OverlayOptions = { dpr?: number; color?: string; thirds?: boolean; cornersOnly?: boolean; label?: string };

export type PresetValue = "none" | "free" | `${number}:${number}`;

export type Preset = { value: PresetValue; label: string; ratio: Ratio | null };

export const PRESETS: readonly Preset[] = [
  { value: "none", label: "None", ratio: null },
  { value: "free", label: "Free", ratio: null },
  ...CROP_RATIOS.map((ratio): Preset => {
    const value: PresetValue = `${ratio[0]}:${ratio[1]}`;
    return { value, label: value, ratio };
  }),
];

export function hitRect(box: Rect, posX: number, posY: number, tolX: number, tolY: number): Handle | null {
  const isLeft = Math.abs(posX - box.x) <= tolX;
  const isRight = Math.abs(posX - (box.x + box.w)) <= tolX;
  const isTop = Math.abs(posY - box.y) <= tolY;
  const isBottom = Math.abs(posY - (box.y + box.h)) <= tolY;
  const isInsideX = posX >= box.x - tolX && posX <= box.x + box.w + tolX;
  const isInsideY = posY >= box.y - tolY && posY <= box.y + box.h + tolY;
  if (isTop && isLeft) return "nw";
  if (isTop && isRight) return "ne";
  if (isBottom && isLeft) return "sw";
  if (isBottom && isRight) return "se";
  if (isInsideX && isTop) return "n";
  if (isInsideX && isBottom) return "s";
  if (isInsideY && isLeft) return "w";
  if (isInsideY && isRight) return "e";
  if (posX > box.x && posX < box.x + box.w && posY > box.y && posY < box.y + box.h) return "move";
  return null;
}

export function cursorFor(handle: Handle): string {
  const cursors = {
    nw: "nwse-resize",
    se: "nwse-resize",
    ne: "nesw-resize",
    sw: "nesw-resize",
    n: "ns-resize",
    s: "ns-resize",
    e: "ew-resize",
    w: "ew-resize",
    move: "move",
  } as const satisfies Record<Handle, string>;
  return cursors[handle];
}

export function dragRect(start: Rect, handle: Handle, dx: number, dy: number, lock: number | null, minimum = 0.05): Rect {
  const res = { ...start };
  if (handle === "move") {
    res.x = Math.min(1 - res.w, Math.max(0, start.x + dx));
    res.y = Math.min(1 - res.h, Math.max(0, start.y + dy));
    return res;
  }
  let left = start.x;
  let top = start.y;
  let right = start.x + start.w;
  let bottom = start.y + start.h;
  if (handle.includes("w")) left = Math.min(right - minimum, Math.max(0, left + dx));
  if (handle.includes("e")) right = Math.max(left + minimum, Math.min(1, right + dx));
  if (handle.includes("n")) top = Math.min(bottom - minimum, Math.max(0, top + dy));
  if (handle.includes("s")) bottom = Math.max(top + minimum, Math.min(1, bottom + dy));
  if (lock) {
    const anchorX = handle.includes("w") ? right : handle.includes("e") ? left : (start.x + start.x + start.w) / 2;
    const anchorY = handle.includes("n") ? bottom : handle.includes("s") ? top : (start.y + start.y + start.h) / 2;
    let width = right - left;
    let hgt = bottom - top;
    if (handle === "n" || handle === "s") width = hgt * lock;
    else if (handle === "e" || handle === "w") hgt = width / lock;
    else if (width / hgt > lock) hgt = width / lock;
    else width = hgt * lock;
    const maxW = handle.includes("w") ? anchorX : handle.includes("e") ? 1 - anchorX : 2 * Math.min(anchorX, 1 - anchorX);
    const maxH = handle.includes("n") ? anchorY : handle.includes("s") ? 1 - anchorY : 2 * Math.min(anchorY, 1 - anchorY);
    const scale = Math.min(1, maxW / width, maxH / hgt);
    width *= scale;
    hgt *= scale;
    if (width < minimum || hgt < minimum) {
      const grow = Math.max(minimum / width, minimum / hgt);
      width *= grow;
      hgt *= grow;
    }
    left = handle.includes("w") ? anchorX - width : handle.includes("e") ? anchorX : anchorX - width / 2;
    top = handle.includes("n") ? anchorY - hgt : handle.includes("s") ? anchorY : anchorY - hgt / 2;
    left = Math.min(1 - width, Math.max(0, left));
    top = Math.min(1 - hgt, Math.max(0, top));
    return { x: left, y: top, w: width, h: hgt };
  }
  return { x: left, y: top, w: right - left, h: bottom - top };
}

export function drawRectOverlay(ctx: CanvasRenderingContext2D, box: Rect, rect: Rect, opts: OverlayOptions = {}): void {
  const posX = Math.round(box.x + rect.x * box.w);
  const posY = Math.round(box.y + rect.y * box.h);
  const right = Math.round(box.x + (rect.x + rect.w) * box.w);
  const bottom = Math.round(box.y + (rect.y + rect.h) * box.h);
  const width = Math.max(0, right - posX);
  const hgt = Math.max(0, bottom - posY);
  const dpr = opts.dpr ?? 1;
  ctx.save();
  ctx.fillStyle = "rgba(5, 6, 8, 0.62)";
  const boxRight = box.x + box.w;
  const boxBottom = box.y + box.h;
  if (posY > box.y) ctx.fillRect(box.x, box.y, box.w, posY - box.y);
  if (bottom < boxBottom) ctx.fillRect(box.x, bottom, box.w, boxBottom - bottom);
  if (posX > box.x && hgt > 0) ctx.fillRect(box.x, posY, posX - box.x, hgt);
  if (right < boxRight && hgt > 0) ctx.fillRect(right, posY, boxRight - right, hgt);
  ctx.strokeStyle = opts.color ?? "#ffffff";
  ctx.lineWidth = 1.5 * dpr;
  ctx.strokeRect(posX, posY, width, hgt);
  if (opts.thirds) {
    ctx.strokeStyle = "rgba(255, 255, 255, 0.28)";
    ctx.lineWidth = 1 * dpr;
    ctx.beginPath();
    for (const factor of [1 / 3, 2 / 3]) {
      ctx.moveTo(posX + width * factor, posY);
      ctx.lineTo(posX + width * factor, posY + hgt);
      ctx.moveTo(posX, posY + hgt * factor);
      ctx.lineTo(posX + width, posY + hgt * factor);
    }
    ctx.stroke();
  }
  const start = 9 * dpr;
  ctx.fillStyle = opts.color ?? "#ffffff";
  for (const clip of [
    { x: posX, y: posY },
    { x: posX + width, y: posY },
    { x: posX, y: posY + hgt },
    { x: posX + width, y: posY + hgt },
  ])
    ctx.fillRect(clip.x - start / 2, clip.y - start / 2, start, start);
  if (!opts.cornersOnly) {
    for (const clip of [
      { x: posX + width / 2, y: posY },
      { x: posX + width / 2, y: posY + hgt },
      { x: posX, y: posY + hgt / 2 },
      { x: posX + width, y: posY + hgt / 2 },
    ])
      ctx.fillRect(clip.x - start / 2.5, clip.y - start / 2.5, start / 1.25, start / 1.25);
  }
  if (opts.label) {
    ctx.font = `${12 * dpr}px "Segoe UI", sans-serif`;
    const tw = ctx.measureText(opts.label).width;
    ctx.fillStyle = "rgba(0, 0, 0, 0.7)";
    const ly = posY > 24 * dpr ? posY - 22 * dpr : posY + 4 * dpr;
    ctx.fillRect(posX, ly, tw + 12 * dpr, 18 * dpr);
    ctx.fillStyle = "#fff";
    ctx.textBaseline = "middle";
    ctx.fillText(opts.label, posX + 6 * dpr, ly + 9 * dpr);
  }
  ctx.restore();
}

export function cropLock(project: Project, src: Size, isFree = false): number | null {
  if (isFree) return null;
  const ratio = cropRatioOf(project, src);
  if (!ratio || ratio === "free") return null;
  return (ratio[0] / ratio[1]) * (src.h / src.w);
}

function pixelScale(src: Size, key: keyof Rect): number {
  return key === "x" || key === "w" ? src.w : src.h;
}

function setPixel(ed: EditorHost, key: keyof Rect, pixels: number): void {
  const src = ed.src;
  const lock = cropLock(ed.project, src, ed.isCropFree);
  ed.edit((project) => {
    const rect = project.crop;
    if (!rect) return;
    const value = pixels / pixelScale(src, key);
    if (key === "x" || key === "y") {
      rect[key] = clamp(value, 0, 1 - (key === "x" ? rect.w : rect.h));
      return;
    }
    const centerX = rect.x + rect.w / 2;
    const centerY = rect.y + rect.h / 2;
    if (lock) {
      const minWidth = Math.max(16 / src.w, (16 * lock) / src.h);
      rect.w = clamp(key === "w" ? value : value * lock, minWidth, Math.min(1, lock));
      rect.h = rect.w / lock;
    } else rect[key] = clamp(value, 16 / pixelScale(src, key), 1);
    rect.x = clamp(centerX - rect.w / 2, 0, 1 - rect.w);
    rect.y = clamp(centerY - rect.h / 2, 0, 1 - rect.h);
  });
}

export function cropPanel(ed: EditorHost): { root: HTMLDivElement; render: () => void; sync: () => void } {
  const root = elem("div", { class: "side-body crop-tools" });
  let outSizeEl: HTMLElement | null = null;
  let srcSizeEl: HTMLElement | null = null;
  const pixels = new Map<keyof Rect, HTMLInputElement>();

  function sync(): void {
    const project = ed.project;
    const size = outputSize(project, ed.src);
    const crop = project.crop ?? FULL;
    for (const [key, input] of pixels) if (input !== document.activeElement) input.value = String(Math.round(crop[key] * pixelScale(ed.src, key)));
    if (outSizeEl) outSizeEl.textContent = `${size.w} × ${size.h}`;
    if (srcSizeEl) srcSizeEl.textContent = project.crop ? ` · ${Math.round(crop.w * ed.src.w)} × ${Math.round(crop.h * ed.src.h)} of the source` : "";
  }
  function current(): string {
    const project = ed.project;
    if (!project.crop) return ed.isCropFree ? "free" : "none";
    if (ed.isCropFree) return "free";
    const res = cropRatioOf(project, ed.src);
    if (res === "free" || !res) return "free";
    return `${res[0]}:${res[1]}`;
  }

  function apply(value: string): void {
    const preset = PRESETS.find((preset) => preset.value === value);
    if (value === "none") {
      ed.isCropFree = false;
      ed.edit((project) => {
        project.crop = null;
        clearOutputAspect(project);
      });
      return;
    }
    if (value === "free") {
      ed.isCropFree = true;
      ed.edit((project) => {
        project.crop = project.crop ? { ...project.crop } : { x: 0.1, y: 0.1, w: 0.8, h: 0.8 };
        clearOutputAspect(project);
      });
      return;
    }
    ed.isCropFree = false;
    ed.edit((project) => {
      project.crop = presetCrop(preset?.ratio ?? null, ed.src, project.crop);
      clearOutputAspect(project);
    });
  }

  function shapeButtons(): HTMLElement {
    const controls = seg<string>(
      PRESETS.map(({ value, label }) => ({ value, label })),
      current(),
      apply,
      { "aria-labelledby": "crop-shape" }
    );
    controls.querySelectorAll("button").forEach((control, index) => {
      const preset = PRESETS[index];
      if (!preset) return;
      control.setAttribute("aria-label", preset.label);
      if (!preset.ratio) {
        control.prepend(icon(preset.value === "none" ? "focus" : "crop"));
        return;
      }
      const [width, height] = preset.ratio;
      const scale = 20 / Math.max(width, height);
      control.prepend(
        elem("span", {
          class: "shape-guide",
          "aria-hidden": "true",
          style: {
            "--shape-w": `${Math.round(width * scale)}px`,
            "--shape-h": `${Math.round(height * scale)}px`,
          },
        })
      );
    });
    return controls;
  }

  function transform(action: Transform): void {
    ed.edit((project) => transformPicture(project, action));
  }

  function dimensions(crop: Rect): HTMLDivElement {
    const field = (label: string, key: keyof Rect) => {
      const max = pixelScale(ed.src, key);
      const min = key === "w" || key === "h" ? 16 : 0;
      const initial = String(Math.round(crop[key] * max));
      const input = elem("input", {
        type: "number",
        step: "1",
        min: String(min),
        max: String(max),
        value: initial,
        inputmode: "numeric",
        "aria-label": "Crop " + label.toLowerCase(),
      });
      input.addEventListener("change", () => {
        const value = Number(input.value);
        if (!input.value || !Number.isInteger(value) || value < min || value > max) {
          input.value = initial;
          toast(`Enter a value from ${min} to ${max} pixels.`);
          return;
        }
        setPixel(ed, key, value);
        if (ed.project.crop) input.value = String(Math.round(ed.project.crop[key] * max));
      });
      input.addEventListener("keydown", (event) => {
        if (event.key === "Escape") input.value = initial;
        if (event.key === "Escape" || event.key === "Enter") input.blur();
      });
      pixels.set(key, input);
      return elem("label", null, label, input);
    };
    return elem("div", { class: "crop-dimensions" }, field("Width", "w"), field("Height", "h"), field("Left", "x"), field("Top", "y"));
  }

  function render(): void {
    clear(root);
    pixels.clear();
    const project = ed.project;
    const size = outputSize(project, ed.src);
    const crop = project.crop ?? FULL;
    outSizeEl = elem("b", { class: "num" }, `${size.w} × ${size.h}`);
    srcSizeEl = elem("span", { class: "num" }, project.crop ? ` · ${Math.round(crop.w * ed.src.w)} × ${Math.round(crop.h * ed.src.h)} of the source` : "");
    append(root, [
      elem("div", { class: "prop" }, elem("div", { class: "tool-heading" }, icon("crop"), elem("h3", { id: "crop-shape" }, "Shape")), shapeButtons()),
      elem(
        "section",
        { class: "transform-tools" },
        elem(
          "div",
          { class: "tool-heading" },
          icon("turnRight"),
          elem("h3", null, "Orientation"),
          elem("span", { class: "num dim" }, `${project.rotation}°`),
          elem("div", { class: "spacer" }),
          hasTransform(project) ? button("Reset", { cls: "small quiet", onclick: () => transform("reset") }) : null
        ),
        elem(
          "div",
          { class: "transform-actions" },
          iconButton("turnLeft", "Rotate left", { onclick: () => transform("left") }),
          iconButton("turnRight", "Rotate right", { onclick: () => transform("right") }),
          iconButton("flipX", "Flip horizontally", { "aria-pressed": String(project.flip_x), onclick: () => transform("horizontal") }),
          iconButton("flipY", "Flip vertically", { "aria-pressed": String(project.flip_y), onclick: () => transform("vertical") })
        )
      ),
      elem("div", { class: "out-summary" }, "Output ", outSizeEl, srcSizeEl),
      project.crop ? dimensions(project.crop) : null,
      project.crop
        ? elem(
            "div",
            { class: "crop-actions" },
            button("Center", {
              cls: "small",
              onclick: () =>
                ed.edit((pr) => {
                  if (pr.crop) pr.crop = { ...pr.crop, x: (1 - pr.crop.w) / 2, y: (1 - pr.crop.h) / 2 };
                }),
            }),
            button("Largest", {
              cls: "small",
              onclick: () => {
                const res = cropRatioOf(ed.project, ed.src);
                if (!ed.isCropFree && res && res !== "free")
                  ed.edit((pr) => {
                    pr.crop = presetCrop(res, ed.src, pr.crop);
                  });
                else
                  ed.edit((pr) => {
                    pr.crop = { x: 0, y: 0, w: 1, h: 1 };
                  });
              },
            }),
            button("Remove crop", { cls: "small quiet", onclick: () => apply("none") })
          )
        : null,
    ]);
  }

  return { root, render, sync };
}
