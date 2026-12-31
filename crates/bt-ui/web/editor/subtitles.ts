import { api, cancelJob, pick, watchJob } from "../api.ts";
import { elem, clear, button, iconButton, select, toast, confirmBox, fmtBytes, fmtTime, samePath } from "../dom.ts";
import { messageOf } from "../error-message.ts";
import { isBoolean, isNumber, isString, list, nullable, object, oneOf, type Infer } from "../shape.ts";
import { isJobStartResponse } from "../shapes.ts";
import { trackName } from "./audio-mix.ts";
import { wasCancelled, warn } from "./errors.ts";
import type { EditorHost } from "./host.ts";
import { defaultText, toOutputTime, type Project, type TextLayer } from "./model.ts";
import { newLayerSpan, nextLayerId } from "./layer-tools.ts";

export const SUBTITLE_MAX = 300;
export const LINE_MAX = 200;

const isModel = oneOf("base", "small", "turbo");
type Model = Infer<typeof isModel>;

const isStatusResponse = object({
  status: object({
    recommended: object({ build: oneOf("cpu", "cuda"), model: isModel }),
    build: oneOf("cpu", "cuda"),
    has_build: isBoolean,
    build_bytes: isNumber,
    models: list(object({ model: isModel, bytes: isNumber, is_installed: isBoolean })),
  }),
  hardware: object({ gpu: nullable(isString), vram: isNumber, ram: isNumber, cores: isNumber }),
  download: nullable(isNumber),
  making: nullable(object({ job: isNumber, path: isString })),
  made: list(object({ job: isNumber, path: isString })),
});
type StatusResponse = Infer<typeof isStatusResponse>;

const isClaimResponse = object({ lines: isString });

const isLines = list(object({ start: isNumber, end: isNumber, text: isString }));

const MODEL_NAMES = { base: "Fast", small: "Balanced", turbo: "Best" } as const satisfies Record<Model, string>;

export function subtitleLayer(id: string, start: number, end: number, text: string): TextLayer {
  return { ...defaultText(), id, text: text.slice(0, LINE_MAX), start, end, size: 0.055, y: 0.88, fade_in: 0.1, fade_out: 0.1, subtitle: true };
}

export function placeLines(project: Project, lines: readonly { start: number; end: number; text: string }[]): TextLayer[] {
  const kept = lines
    .map((layer) => ({ start: Math.max(layer.start, project.trim.start), end: Math.min(layer.end, project.trim.end), text: layer.text.trim() }))
    .filter((layer) => layer.text && layer.end > layer.start)
    .slice(0, SUBTITLE_MAX);
  return kept.map((layer, index) => subtitleLayer(`sub-${index + 1}`, layer.start, layer.end, layer.text));
}

function hardwareText(res: StatusResponse): string {
  const gb = (bytes: number): string => `${Math.max(1, Math.round(bytes / 1024 ** 3))} GB`;
  const { gpu, vram, ram, cores } = res.hardware;
  if (res.status.build === "cuda" && gpu) return `${gpu} · ${gb(vram)} VRAM`;
  return `${cores}-core CPU · ${gb(ram)} RAM`;
}

export function subtitlesPanel(ed: EditorHost): { root: HTMLDivElement; render: () => void; begin: () => void; stop: () => void } {
  const root = elem("div", { class: "side-body subtitles" });
  let status: StatusResponse | null = null;
  let loadError: string | null = null;
  let model: Model | null = null;
  let job: { id: number; kind: "download" | "make"; fraction: number } | null = null;
  let bar: HTMLDivElement | null = null;
  let isSaving = false;
  let isStarting = false;
  const watching = new AbortController();
  const isAlive = () => !watching.signal.aborted;
  const isBusy = () => isStarting || job !== null;

  async function load(): Promise<void> {
    try {
      const got = await api.get("/api/subtitles", isStatusResponse, { signal: AbortSignal.any([watching.signal, AbortSignal.timeout(120_000)]) });
      if (!isAlive()) return;
      status = got;
      loadError = null;
      model ??= status.status.recommended.model;
      if (!job && status.download !== null) follow(status.download, "download");
      if (!job && status.making && samePath(status.making.path, ed.project.source)) follow(status.making.job, "make");
      const made = job ? undefined : status.made.findLast((match) => samePath(match.path, ed.project.source));
      if (made) await take(made.job);
    } catch (err) {
      if (!isAlive()) return;
      loadError = messageOf(err);
    }
    render();
  }

  function follow(id: number, kind: "download" | "make"): void {
    job = { id, kind, fraction: 0 };
    render();
    watchJob(
      id,
      (factor) => {
        if (job?.id !== id) return;
        job.fraction = factor;
        bar?.style.setProperty("--progress", String(factor));
      },
      watching.signal
    )
      .then(async (result) => {
        if (!isAlive()) return;
        if (kind === "make") await take(id, result);
        else toast("The speech model is ready");
      })
      .catch((err: unknown) => {
        if (isAlive() && !wasCancelled(err))
          toast(kind === "make" ? `Couldn't make subtitles. ${messageOf(err)}` : `Couldn't download the speech model. ${messageOf(err)}`, { bad: true });
      })
      .finally(() => {
        if (!isAlive()) return;
        job = null;
        void load().catch(warn);
      });
  }

  async function take(id: number, fallback?: unknown): Promise<void> {
    let result = fallback;
    try {
      result = (await api.post("/api/subtitles/claim", { job: id }, isClaimResponse)).lines;
    } catch (err) {
      if (fallback === undefined) {
        warn(err);
        return;
      }
    }
    if (isAlive()) apply(result);
  }

  function apply(result: unknown): void {
    let lines: unknown;
    try {
      lines = typeof result === "string" ? JSON.parse(result) : null;
    } catch (err) {
      warn(err);
    }
    if (!isLines(lines)) {
      toast("Couldn't read the subtitles that came back.", { bad: true });
      return;
    }
    const made = placeLines(ed.project, lines);
    if (!made.length) {
      toast("No speech found in this part of the clip.");
      return;
    }
    ed.edit((pr) => {
      pr.texts = pr.texts.filter((layer) => !layer.subtitle).concat(made);
    });
    toast(made.length === 1 ? "Made 1 subtitle" : `Made ${made.length} subtitles`);
  }

  function chosen(): { model: Model; bytes: number } | null {
    if (!status || !model) return null;
    const match = status.status.models.find((posX) => posX.model === model);
    if (!match) return null;
    const bytes = (match.is_installed ? 0 : match.bytes) + (status.status.has_build ? 0 : status.status.build_bytes);
    return { model, bytes };
  }

  function listening(): number[] {
    return ed.project.audio.filter((track) => !track.mute && track.volume > 0).map((track) => track.index);
  }

  async function start(kind: "download" | "make"): Promise<void> {
    if (!isAlive() || isBusy()) return;
    const clip = chosen();
    if (!clip) return;
    isStarting = true;
    try {
      const project = ed.project;
      if (kind === "make" && project.texts.some((layer) => layer.subtitle)) {
        const isOk = await confirmBox({ title: "Make new subtitles?", text: "This replaces the subtitles you have now, including your edits.", ok: "Replace" });
        if (!isOk || !isAlive()) return;
      }
      render();
      const body =
        kind === "make"
          ? {
              path: project.source,
              model: clip.model,
              tracks: listening(),
              audio_ranges: project.audio_ranges,
              start: project.trim.start,
              end: project.trim.end,
            }
          : { model: clip.model };
      const res = await api.post(`/api/subtitles/${kind}`, body, isJobStartResponse);
      if (isAlive()) follow(res.job, kind);
    } catch (err) {
      if (isAlive()) {
        const action = kind === "make" ? "make subtitles" : "download the speech model";
        toast(`Couldn't ${action}. ${messageOf(err)}`, { bad: true });
      }
    } finally {
      isStarting = false;
      if (isAlive() && !job) render();
    }
  }

  async function saveSrt(): Promise<void> {
    if (isSaving) return;
    const project = ed.project;
    const lines = project.texts
      .filter((layer) => layer.subtitle && layer.text.trim())
      .map((layer) => ({ start: toOutputTime(project, layer.start), end: toOutputTime(project, layer.end), text: layer.text }))
      .filter((line) => Math.round(line.end * 1000) > Math.round(line.start * 1000))
      .sort((left, right) => left.start - right.start);
    if (!lines.length) {
      toast("No subtitles fall inside the edited clip.");
      return;
    }
    isSaving = true;
    const start = project.source.replace(/\.[^.\\/]+$/, ".srt");
    try {
      const path = await pick("save_subtitles", start);
      if (!path || !isAlive()) return;
      await api.post("/api/subtitles/save", { path, lines }, object({}));
      toast("Saved the subtitles");
    } catch (err) {
      toast(`Couldn't save the subtitles. ${messageOf(err)}`, { bad: true });
    } finally {
      isSaving = false;
    }
  }

  function progress(label: string): HTMLDivElement {
    const fill = elem("div");
    fill.style.setProperty("--progress", String(job?.fraction ?? 0));
    bar = fill;
    const id = job?.id;
    return elem(
      "div",
      { class: "sub-job" },
      elem(
        "div",
        { class: "sub-job-head" },
        elem("span", null, label),
        button("Cancel", {
          cls: "small",
          onclick: () => {
            if (id !== undefined) void cancelJob(id).catch(warn);
          },
        })
      ),
      elem("div", { class: "progress", role: "progressbar", "aria-label": label }, fill)
    );
  }

  function lineEditor(layer: TextLayer): HTMLDivElement {
    const input = elem("input", {
      type: "text",
      value: layer.text,
      maxlength: String(LINE_MAX),
      placeholder: "Subtitle",
      "aria-label": `Subtitle at ${fmtTime(layer.start, 1)}`,
      spellcheck: "true",
    });
    input.addEventListener("input", () => {
      if (input.value.length > LINE_MAX) input.value = input.value.slice(0, LINE_MAX);
      ed.edit(
        (pr) => {
          const label = pr.texts.find((label) => label.id === layer.id);
          if (label) label.text = input.value;
        },
        `sub-${layer.id}`,
        { panel: false }
      );
    });
    input.addEventListener("focus", () => {
      ed.select({ kind: "text", id: layer.id }, { quiet: true });
      ed.seek(layer.start);
    });
    const remove = iconButton("trash", "Remove this subtitle", {
      cls: "small",
      onclick: () =>
        ed.edit((pr) => {
          pr.texts = pr.texts.filter((label) => label.id !== layer.id);
        }),
    });
    const time = button(fmtTime(layer.start, 1), {
      cls: "when quiet small",
      title: "Edit subtitle timing and style",
      "aria-label": `Edit subtitle at ${fmtTime(layer.start)}`,
      onclick: () => {
        ed.pause();
        ed.seek(layer.start);
        ed.select({ kind: "text", id: layer.id });
      },
    });
    return elem("div", { class: "sub-line", "data-id": layer.id }, time, input, remove);
  }

  function speechControls(project: Project): void {
    if (loadError) {
      root.append(elem("p", { class: "help bad" }, loadError), button("Try again", { cls: "small", onclick: () => void load().catch(warn) }));
      return;
    }
    if (!status) {
      root.append(elem("p", { class: "help" }, "Checking your PC…"));
      return;
    }
    const settings = status;
    const options = settings.status.models.map((match) => ({
      value: match.model,
      label: `${MODEL_NAMES[match.model]}${match.model === settings.status.recommended.model ? " (recommended)" : ""}, ${fmtBytes(match.bytes)}${match.is_installed ? ", downloaded" : ""}`,
    }));
    root.append(
      elem(
        "div",
        { class: "prop" },
        elem("label", null, elem("span", null, "Speech model")),
        select(
          options,
          model ?? settings.status.recommended.model,
          (value) => {
            if (isModel(value)) model = value;
            render();
          },
          { "aria-label": "Speech model", disabled: isBusy() }
        )
      ),
      elem("p", { class: "help" }, hardwareText(settings))
    );
    const clip = chosen();
    const tracks = listening();
    if (job) root.append(progress(job.kind === "make" ? "Making subtitles…" : "Downloading the speech model…"));
    else if (isStarting) root.append(elem("p", { class: "help", role: "status" }, "Starting…"));
    else if (clip && clip.bytes > 0) {
      root.append(button(`Download (${fmtBytes(clip.bytes)})`, { cls: "primary", onclick: () => void start("download").catch(warn) }));
    } else if (!project.audio.length) {
      root.append(elem("p", { class: "help" }, ed.info ? "This video has no sound." : "Sound tracks show up here once ffmpeg is set up."));
    } else if (!tracks.length) {
      root.append(elem("p", { class: "help" }, "Turn on a track in Audio to transcribe it."));
    } else {
      const names = tracks.map((time) => {
        const index = project.audio.findIndex((track) => track.index === time);
        const audio = project.audio[index];
        return audio ? trackName(ed.info, audio, index) : `Track ${time + 1}`;
      });
      root.append(
        button("Make subtitles", { cls: "primary", onclick: () => void start("make").catch(warn) }),
        elem("p", { class: "help" }, `Uses ${names.join(" and ")} from Audio.`)
      );
    }
  }

  function addLine(): void {
    if (isBusy()) return;
    ed.pause();
    const { start, end } = newLayerSpan(ed, 2);
    const captions = ed.project.texts.filter((layer) => layer.subtitle);
    const existing = captions.find((line) => line.start <= start && start < line.end);
    const id = existing?.id ?? nextLayerId(ed.project, "sub");
    if (!existing) {
      if (captions.length >= SUBTITLE_MAX) return;
      const limit = captions.reduce((until, line) => (line.start > start ? Math.min(line.start, until) : until), end);
      ed.edit((project) => project.texts.push(subtitleLayer(id, start, limit, "")));
    }
    const input = root.querySelector<HTMLInputElement>(`.sub-line[data-id="${CSS.escape(id)}"] input`);
    input?.focus();
    input?.select();
  }

  function shiftControls(lines: readonly TextLayer[]): HTMLElement {
    const input = elem("input", {
      type: "number",
      step: "0.1",
      value: "0",
      inputmode: "decimal",
      "aria-label": "Subtitle offset in seconds",
      title: "Use a negative offset to move subtitles earlier",
    });
    const shift = () => {
      const offset = Number(input.value);
      if (!Number.isFinite(offset) || offset === 0) {
        toast("Enter a positive or negative offset in seconds.");
        return;
      }
      if (lines.some((line) => line.start + offset < -1e-6 || line.end + offset > ed.duration + 1e-6)) {
        toast("That would move a subtitle outside the video.");
        return;
      }
      ed.edit((project) => {
        for (const line of project.texts) {
          if (!line.subtitle) continue;
          line.start = Math.max(0, line.start + offset);
          line.end = Math.min(ed.duration, line.end + offset);
        }
      });
    };
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") shift();
    });
    return elem("div", { class: "sub-offset" }, elem("label", null, "Offset", input, "s"), button("Shift all", { cls: "small", onclick: shift }));
  }

  function render(): void {
    clear(root);
    bar = null;
    const project = ed.project;
    speechControls(project);
    const subs = project.texts.filter((layer) => layer.subtitle).sort((first, layer) => first.start - layer.start);
    root.append(button("Add subtitle", { cls: "small", onclick: addLine, disabled: isBusy() || subs.length >= SUBTITLE_MAX }, "plus"));
    if (!subs.length) return;
    root.append(
      shiftControls(subs),
      elem("div", { class: "sub-list", role: "list", "aria-label": "Subtitles" }, ...subs.map(lineEditor)),
      elem(
        "div",
        { class: "sub-actions" },
        button("Save as .srt", { cls: "small", onclick: () => void saveSrt().catch(warn) }),
        button("Remove all", {
          cls: "small",
          onclick: () =>
            ed.edit((pr) => {
              pr.texts = pr.texts.filter((layer) => !layer.subtitle);
            }),
        })
      )
    );
  }

  function stop(): void {
    watching.abort();
  }

  function begin(): void {
    void load().catch(warn);
  }

  return { root, render, begin, stop };
}
