import { elem } from "../dom.ts";

export type Surface = {
  readonly canvas: HTMLCanvasElement;
  readonly ctx: CanvasRenderingContext2D | null;
  w: number;
  h: number;
  dpr: number;
  resize: (width: number, height: number) => void;
  begin: () => CanvasRenderingContext2D | null;
};

export function createSurface(wrap: HTMLElement, label: string): Surface {
  const canvas = elem("canvas", { role: "img", "aria-label": label });
  wrap.append(canvas);
  const ctx = canvas.getContext("2d");
  const scale: Surface = {
    canvas,
    ctx,
    w: 0,
    h: 0,
    dpr: 1,
    resize: (width, height) => {
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const boxW = Math.max(0, Math.floor(width));
      const hgt = Math.max(0, Math.floor(height));
      if (boxW === scale.w && hgt === scale.h && dpr === scale.dpr) return;
      scale.w = boxW;
      scale.h = hgt;
      scale.dpr = dpr;
      canvas.width = Math.max(1, Math.round(boxW * dpr));
      canvas.height = Math.max(1, Math.round(hgt * dpr));
    },
    begin: () => {
      if (scale.w < 2 || scale.h < 2 || !ctx) return null;
      ctx.setTransform(scale.dpr, 0, 0, scale.dpr, 0, 0);
      ctx.clearRect(0, 0, scale.w, scale.h);
      return ctx;
    },
  };
  return scale;
}
