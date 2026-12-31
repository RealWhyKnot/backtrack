import { api, query } from "../api.ts";
import { button, clamp, elem, fmtTime } from "../dom.ts";
import { isPeaksResponse } from "../shapes.ts";
import { trackName, visibleAudio } from "./audio-mix.ts";
import { type AudioRange, MIN_AUDIO_SPAN, muteRange, rangeLimits, resizeRange } from "./audio-ranges.ts";
import { warn } from "./errors.ts";
import { editorHost } from "./host.ts";
import { type AudioEdit, type Project } from "./model.ts";
import { drawPeaks } from "./timeline-draw.ts";
import { snapTime } from "./timeline-hit.ts";
import { audioMode, type Scene } from "./timeline-scene.ts";

type Lane = { track: number; root: HTMLDivElement; solo: HTMLButtonElement; canvas: HTMLCanvasElement; ctx: CanvasRenderingContext2D };
type Target = { index: number; edge: "start" | "end" | "move" | "fade_down" | "fade_up"; original: AudioRange };
type Drag = {
  lane: Lane;
  id: number;
  from: number;
  startY: number;
  adjustsVolume: boolean;
  target: Target | null;
  draft: AudioRange | null;
  project: Project;
  fade: boolean;
};

const HINT = "Drag to mute or Shift+drag to fade";

function fadeHandles(scene: Scene, range: AudioRange) {
  const left = scene.xAt(range.start);
  const right = scene.xAt(range.end);
  const inset = 14 * scene.dpr;
  if (right - left < inset * 4) return null;
  const down = clamp(scene.xAt(range.start + range.fade_down), left + inset, right - inset * 2);
  const up = clamp(scene.xAt(range.end - range.fade_up), down + inset, right - inset);
  return { down, up };
}

function hit(scene: Scene, track: number, time: number, top: number): Target | null {
  let nearest: Target | null = null;
  let best = 7 * scene.dpr;
  const px = scene.xAt(time);
  for (const [index, range] of (scene.ed.project?.audio_ranges ?? []).entries()) {
    if (range.track !== track) continue;
    const left = scene.xAt(range.start);
    const right = scene.xAt(range.end);
    const selected = scene.ed.selection;
    if (selected?.kind === "audio" && selected.index === index && top <= 14) {
      const points = fadeHandles(scene, range);
      if (points) {
        const down = Math.abs(px - points.down);
        const up = Math.abs(px - points.up);
        if (Math.min(down, up) <= 8 * scene.dpr) return { index, original: range, edge: down < up ? "fade_down" : "fade_up" };
      }
    }
    const grip = Math.min(7 * scene.dpr, Math.max(2 * scene.dpr, (right - left) / 3));
    const dl = Math.abs(px - left);
    const dr = Math.abs(px - right);
    const distance = Math.min(dl, dr);
    if (distance <= grip && distance <= best) {
      nearest = { index, original: range, edge: dl < dr ? "start" : "end" };
      best = distance;
    } else if (!nearest && px >= left && px < right) {
      nearest = { index, original: range, edge: "move" };
    }
  }
  return nearest;
}

function draftRange(scene: Scene, drag: Drag, time: number, event: PointerEvent): AudioRange {
  const { target, from } = drag;
  const duration = scene.ed.duration;
  const snap = (at: number) => snapTime(scene, at, event, target ? { audioIndex: target.index } : {});
  if (!target) {
    const start = snap(from);
    const end = snap(time);
    return {
      track: drag.lane.track,
      start: Math.min(start, end),
      end: Math.max(start, end),
      volume: 0,
      fade_down: drag.fade ? Math.max(0, end - start) : 0,
      fade_up: drag.fade ? Math.max(0, start - end) : 0,
    };
  }
  const { original, edge, index } = target;
  if (drag.adjustsVolume) {
    const value = Math.round(original.volume * 100 + drag.startY - event.clientY);
    return { ...original, volume: clamp(value, 0, 100) / 100 };
  }
  const { start, end } = rangeLimits(drag.project, index, duration);
  const length = original.end - original.start;
  const minimum = Math.min(length, MIN_AUDIO_SPAN);
  if (edge === "fade_down") return { ...original, fade_down: clamp(snap(time) - original.start, 0, length - original.fade_up) };
  if (edge === "fade_up") return { ...original, fade_up: clamp(original.end - snap(time), 0, length - original.fade_down) };
  if (edge === "start") return resizeRange(original, clamp(snap(time), start, original.end - minimum), original.end);
  if (edge === "end") return resizeRange(original, original.start, clamp(snap(time), original.start + minimum, end));
  const raw = original.start + time - from;
  const left = snap(raw);
  const at = clamp(left === raw ? snap(raw + length) - length : left, start, end - length);
  return { ...original, start: at, end: Math.min(end, at + length) };
}

function drawRange(ctx: CanvasRenderingContext2D, scene: Scene, range: AudioRange, isSelected: boolean, heading?: string): void {
  const { colors, dpr } = scene;
  const height = ctx.canvas.height;
  const left = scene.xAt(range.start);
  const right = scene.xAt(range.end);
  const width = Math.max(2 * dpr, right - left);
  if (right < 0 || left > ctx.canvas.width) return;
  const hasCurve = range.fade_down > 0 || range.fade_up > 0;
  const isMuted = range.volume === 0 && !hasCurve;
  ctx.fillStyle = isMuted ? colors.cut : colors.seg;
  ctx.globalAlpha = isMuted ? 0.94 : 0.76;
  ctx.fillRect(left, 0, width, height);
  ctx.globalAlpha = 1;
  ctx.strokeStyle = isSelected ? colors.segSel : isMuted ? colors.cutSel : colors.wave;
  ctx.lineWidth = isSelected ? 2 * dpr : dpr;
  ctx.strokeRect(left + dpr, dpr, Math.max(dpr, width - 2 * dpr), height - 2 * dpr);
  if (isSelected) {
    ctx.fillStyle = colors.segSel;
    for (const grip of [left + 2 * dpr, right - 5 * dpr]) ctx.fillRect(grip, height / 4, 3 * dpr, height / 2);
  }
  const low = height - 6 * dpr - (height - 12 * dpr) * range.volume;
  const high = 6 * dpr;
  ctx.strokeStyle = isMuted ? colors.cutSel : colors.headEdge;
  ctx.lineWidth = 1.5 * dpr;
  ctx.beginPath();
  ctx.moveTo(left, range.fade_down > 0 ? high : low);
  ctx.lineTo(scene.xAt(range.start + range.fade_down), low);
  ctx.lineTo(scene.xAt(range.end - range.fade_up), low);
  ctx.lineTo(right, range.fade_up > 0 ? high : low);
  ctx.stroke();
  if (isSelected) {
    const handles = fadeHandles(scene, range);
    if (handles) {
      for (const pos of [handles.down, handles.up]) {
        ctx.beginPath();
        ctx.moveTo(pos - 6 * dpr, 0);
        ctx.lineTo(pos + 6 * dpr, 0);
        ctx.lineTo(pos + 6 * dpr, 6 * dpr);
        ctx.lineTo(pos, 12 * dpr);
        ctx.lineTo(pos - 6 * dpr, 6 * dpr);
        ctx.closePath();
        ctx.fillStyle = colors.segSel;
        ctx.fill();
      }
    }
  }
  const label = heading ?? (isMuted ? "Muted" : `${Math.round(range.volume * 100)}%`);
  ctx.font = `600 ${12 * dpr}px ${colors.body}`;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillStyle = isMuted ? colors.cutLabel : colors.headEdge;
  const visibleLeft = Math.max(left, 0);
  const visibleRight = Math.min(right, ctx.canvas.width);
  const textWidth = ctx.measureText(label).width;
  if (visibleRight - visibleLeft > textWidth + 16 * dpr) {
    const mid = (visibleLeft + visibleRight) / 2;
    if (!isMuted) {
      ctx.fillStyle = colors.seg;
      ctx.fillRect(mid - textWidth / 2 - 3 * dpr, height / 2 - 9 * dpr, textWidth + 6 * dpr, 18 * dpr);
      ctx.fillStyle = colors.headEdge;
    }
    ctx.fillText(label, mid, height / 2);
  }
}

function drawLane(scene: Scene, lane: Lane, track: AudioEdit, peaks: readonly number[] | undefined, drag: Drag | null): void {
  const { ed, dpr, colors } = scene;
  const project = ed.project;
  if (!project) return;
  const { ctx, canvas, solo } = lane;
  const height = Math.max(1, Math.round(canvas.getBoundingClientRect().height * dpr));
  const width = scene.canvas.width;
  if (canvas.width !== width) canvas.width = width;
  if (canvas.height !== height) canvas.height = height;
  const isSolo = ed.soloTrack === track.index;
  const isQuiet = track.mute || track.volume === 0 || (ed.soloTrack !== null && !isSolo);
  solo.disabled = track.mute || track.volume === 0;
  solo.setAttribute("aria-pressed", String(isSolo));
  lane.root.dataset["muted"] = String(isQuiet);
  ctx.fillStyle = colors.lane;
  ctx.fillRect(0, 0, width, height);
  ctx.globalAlpha = isQuiet ? 0.24 : 0.78;
  if (peaks?.length) drawPeaks(ctx, scene, peaks, 2 * dpr, height - 2 * dpr);
  else {
    ctx.fillStyle = colors.laneLine;
    ctx.fillRect(0, height / 2, width, dpr);
  }
  ctx.globalAlpha = 1;
  for (const [index, range] of project.audio_ranges.entries()) {
    if (range.track !== track.index || (drag?.draft && drag.target?.index === index)) continue;
    drawRange(ctx, scene, range, ed.selection?.kind === "audio" && ed.selection.index === index);
  }
  if (drag?.draft && drag.lane === lane) {
    const { start, end } = drag.draft;
    const label = drag.adjustsVolume ? `${Math.round(drag.draft.volume * 100)}%` : `${fmtTime(start)} to ${fmtTime(end)}`;
    drawRange(ctx, scene, drag.draft, true, label);
  }
  ctx.fillStyle = colors.out;
  const shade = (start: number, end: number) => {
    const left = Math.max(0, scene.xAt(start));
    const right = Math.min(width, scene.xAt(end));
    if (right > left) ctx.fillRect(left, 0, right - left, height);
  };
  shade(0, project.trim.start);
  shade(project.trim.end, ed.duration);
  for (const cut of project.cuts) shade(cut.start, cut.end);
}

export class AudioLanes {
  readonly root = elem("div", { class: "audio-lanes", hidden: true });
  private readonly scene: Scene;
  private readonly refresh: () => void;
  private readonly leaving = new AbortController();
  private readonly waves = new Map<number, readonly number[]>();
  private lanes: Lane[] = [];
  private drag: Drag | null = null;
  version = 0;

  constructor(scene: Scene, refresh: () => void) {
    this.scene = scene;
    this.refresh = refresh;
    this.root.addEventListener("wheel", (event) => {
      if (this.root.scrollHeight > this.root.clientHeight && !event.ctrlKey && !event.metaKey && !event.deltaX) event.stopPropagation();
    });
  }

  destroy(): void {
    this.leaving.abort();
    this.drag = null;
    this.waves.clear();
  }

  peaks(track: number): readonly number[] | undefined {
    const existing = this.waves.get(track);
    if (existing) return existing;
    const { project, duration } = this.scene.ed;
    if (!project || duration <= 0 || this.leaving.signal.aborted) return undefined;
    const buckets = clamp(Math.round(duration * 40), 400, 8000);
    const signal = AbortSignal.any([this.leaving.signal, AbortSignal.timeout(120000)]);
    this.waves.set(track, []);
    void api
      .get("/api/peaks" + query({ path: project.source, track, buckets }), isPeaksResponse, { signal })
      .then((res) => {
        if (this.leaving.signal.aborted) return;
        this.waves.set(track, res.peaks);
        this.version++;
        this.refresh();
      })
      .catch((error: unknown) => {
        if (!this.leaving.signal.aborted) warn(error);
      });
    return undefined;
  }

  sync(container: HTMLDivElement): void {
    const { project, info } = this.scene.ed;
    const tracks = project && audioMode(this.scene) ? visibleAudio(project, info) : [];
    if (tracks.length !== this.lanes.length || tracks.some((track, index) => this.lanes[index]?.track !== track.index)) {
      this.drag = null;
      this.lanes = tracks.map((track) => this.makeLane(track, tracks.length));
      this.root.replaceChildren(...this.lanes.map((lane) => lane.root));
      this.root.hidden = !this.lanes.length;
      container.dataset["audio"] = String(!this.root.hidden);
      this.version++;
    }
    if (!this.root.hidden) {
      const width = `${this.root.offsetWidth - this.root.clientWidth}px`;
      if (container.style.getPropertyValue("--lane-scrollbar") !== width) container.style.setProperty("--lane-scrollbar", width);
    }
  }

  draw(): void {
    const { project, info } = this.scene.ed;
    if (!project || !audioMode(this.scene)) return;
    const tracks = visibleAudio(project, info);
    this.lanes.forEach((lane, index) => {
      const track = tracks[index];
      if (track) drawLane(this.scene, lane, track, this.peaks(track.index), this.drag);
    });
  }

  private makeLane(track: AudioEdit, count: number): Lane {
    const { ed } = this.scene;
    const name = trackName(ed.info, track, track.index);
    const solo = button("Solo", {
      cls: "small",
      "aria-pressed": String(ed.soloTrack === track.index),
      hidden: count === 1,
      title: `Hear only ${name} in the preview`,
      "aria-label": `Solo ${name}`,
      onclick: () => ed.setSolo(ed.soloTrack === track.index ? null : track.index),
    });
    const canvas = elem("canvas", { role: "img", "aria-label": `${name} waveform`, title: HINT });
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("The waveform has no 2D context");
    const root = elem(
      "div",
      { class: "audio-lane", "data-track": String(track.index) },
      elem("div", { class: "lane-label" }, elem("span", { title: name }, name), solo),
      canvas
    );
    const lane = { track: track.index, canvas, ctx, root, solo };
    const point = (event: PointerEvent) => {
      const rect = canvas.getBoundingClientRect();
      const px = ((event.clientX - rect.left) * canvas.width) / Math.max(1, rect.width);
      return { time: clamp(this.scene.timeAt(px), 0, ed.duration), top: event.clientY - rect.top };
    };
    canvas.addEventListener("pointerdown", (event) => {
      if (event.button !== 0 || this.drag || !ed.project) return;
      ed.pause();
      this.scene.canvas.focus({ preventScroll: true });
      const { time: from, top } = point(event);
      this.drag = {
        lane,
        project: ed.project,
        id: event.pointerId,
        from,
        startY: event.clientY,
        adjustsVolume: false,
        target: hit(this.scene, track.index, from, top),
        draft: null,
        fade: event.shiftKey,
      };
      canvas.setPointerCapture(event.pointerId);
      event.preventDefault();
    });
    canvas.addEventListener("pointermove", (event) => {
      const drag = this.drag;
      const { time, top } = point(event);
      if (!drag) {
        const target = hit(this.scene, track.index, time, top);
        const hint =
          target?.edge === "fade_down"
            ? "Drag to change the fade down"
            : target?.edge === "fade_up"
              ? "Drag to change the fade up"
              : target?.edge === "move"
                ? "Drag up or down for volume, left or right to move"
                : target
                  ? "Drag to resize the range"
                  : HINT;
        if (canvas.title !== hint) canvas.title = hint;
        const cursor = !target ? "crosshair" : target.edge === "move" ? "grab" : "ew-resize";
        if (canvas.style.getPropertyValue("--cursor") !== cursor) canvas.style.setProperty("--cursor", cursor);
        return;
      }
      if (drag.id !== event.pointerId || drag.lane !== lane) return;
      if (!drag.draft) {
        const dx = Math.abs(this.scene.xAt(time) - this.scene.xAt(drag.from)) / this.scene.dpr;
        const dy = drag.target?.edge === "move" ? Math.abs(drag.startY - event.clientY) : 0;
        if (Math.max(dx, dy) < 3) return;
        drag.adjustsVolume = dy > dx;
        if (drag.adjustsVolume) canvas.style.setProperty("--cursor", "ns-resize");
      }
      drag.draft = draftRange(this.scene, drag, time, event);
      this.refresh();
    });
    const finish = (event: PointerEvent) => {
      const drag = this.drag;
      if (drag?.id !== event.pointerId || drag.lane !== lane) return;
      this.drag = null;
      canvas.style.removeProperty("--cursor");
      if (canvas.hasPointerCapture(event.pointerId)) canvas.releasePointerCapture(event.pointerId);
      this.refresh();
      if (event.type !== "pointerup" || drag.project !== ed.project) return;
      const { target, draft } = drag;
      if (!draft) {
        ed.select(target ? { kind: "audio", index: target.index } : null);
        ed.seek(snapTime(this.scene, drag.from, event, { playhead: true }));
      } else if (target) {
        if (ed.project.audio_ranges[target.index] !== target.original) return;
        ed.edit(
          (project) => {
            project.audio_ranges[target.index] = draft;
          },
          null,
          { panel: false }
        );
        ed.select({ kind: "audio", index: target.index });
      } else {
        muteRange(editorHost(ed), track.index, draft, draft.fade_down > 0 ? "out" : draft.fade_up > 0 ? "in" : "flat");
      }
    };
    canvas.addEventListener("pointerup", finish);
    canvas.addEventListener("pointercancel", finish);
    canvas.addEventListener("lostpointercapture", finish);
    return lane;
  }
}
