import { clearOutputAspect, type Project, type Rect, type Size } from "./model.ts";

type Orientation = Pick<Project, "rotation" | "flip_x" | "flip_y">;
export type Transform = "left" | "right" | "horizontal" | "vertical" | "reset";

const CLOCKWISE = { 0: 90, 90: 180, 180: 270, 270: 0 } as const;
const COUNTERCLOCKWISE = { 0: 270, 90: 0, 180: 90, 270: 180 } as const;

export function hasTransform(project: Orientation): boolean {
  return project.rotation !== 0 || project.flip_x || project.flip_y;
}

export function displaySize(project: Orientation | null, source: Size): Size {
  return project?.rotation === 90 || project?.rotation === 270 ? { w: source.h, h: source.w } : source;
}

function opposite(start: number, length: number): number {
  return Math.max(0, 1 - (start + length));
}

function moveRect(rect: Rect, action: Exclude<Transform, "reset">): Rect {
  const { x: left, y: top, w: width, h: height } = rect;
  switch (action) {
    case "left":
      return { x: top, y: opposite(left, width), w: height, h: width };
    case "right":
      return { x: opposite(top, height), y: left, w: height, h: width };
    case "horizontal":
      return { ...rect, x: opposite(left, width) };
    case "vertical":
      return { ...rect, y: opposite(top, height) };
  }
}

export function sourceRect(project: Orientation, rect: Rect): Rect {
  let source = rect;
  if (project.flip_x) source = moveRect(source, "horizontal");
  if (project.flip_y) source = moveRect(source, "vertical");
  switch (project.rotation) {
    case 0:
      return source;
    case 90:
      return moveRect(source, "left");
    case 180:
      return moveRect(moveRect(source, "left"), "left");
    case 270:
      return moveRect(source, "right");
  }
}

export function transformPicture(project: Project, action: Transform): void {
  const move = (rect: Rect) => (action === "reset" ? sourceRect(project, rect) : moveRect(rect, action));
  if (project.crop) project.crop = move(project.crop);
  for (const key of project.zoom) key.rect = move(key.rect);
  if (action === "horizontal") project.flip_x = !project.flip_x;
  else if (action === "vertical") project.flip_y = !project.flip_y;
  else if (action === "reset") {
    project.rotation = 0;
    project.flip_x = false;
    project.flip_y = false;
    clearOutputAspect(project);
  } else {
    project.rotation = action === "right" ? CLOCKWISE[project.rotation] : COUNTERCLOCKWISE[project.rotation];
    [project.flip_x, project.flip_y] = [project.flip_y, project.flip_x];
    clearOutputAspect(project);
  }
}

export function drawSource(ctx: CanvasRenderingContext2D, video: HTMLVideoElement, project: Orientation, region: Rect, frame: Rect): void {
  const source = sourceRect(project, region);
  const size = displaySize(project, frame);
  ctx.save();
  ctx.translate(frame.x + frame.w / 2, frame.y + frame.h / 2);
  ctx.scale(project.flip_x ? -1 : 1, project.flip_y ? -1 : 1);
  ctx.rotate((project.rotation * Math.PI) / 180);
  ctx.drawImage(
    video,
    source.x * video.videoWidth,
    source.y * video.videoHeight,
    source.w * video.videoWidth,
    source.h * video.videoHeight,
    -size.w / 2,
    -size.h / 2,
    size.w,
    size.h
  );
  ctx.restore();
}
