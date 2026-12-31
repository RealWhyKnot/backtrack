import { ApiError, api, pick, watchJob, cancelJob } from "../api.ts";
import { elem, clear, button, seg, check, modal, toast, confirmBox, fileName, samePath, QUALITY, DEVICES } from "../dom.ts";
import { isString } from "../shape.ts";
import { isExportOptionsResponse, isFastTrimResponse, isJobStartResponse, isJobsResponse, type ExportOptionsResponse, type Job } from "../shapes.ts";
import type { Editor } from "./context.ts";
import { messageOf } from "../error-message.ts";
import { warn, wasCancelled } from "./errors.ts";
import { presetCrop, cropRatioOf, toExport, type Format } from "./model.ts";
import { renderOverlays } from "./text.ts";
import { PROCESSOR_RETRY, problemBody, troubleOf, type ExportTrouble } from "./export-problem.ts";
import { CODECS, PRESETS, footerOf, presetOf, row, type Preset } from "./export-presets.ts";
import { FORMATS, exportSize, fitsFormat, formatNote, formatOfPath, isAudioFormat, videoCodec, withExtension, wrongExtension } from "./export-format.ts";
import { codecNoteOf, encoderNote, fastHelpText, fillSummary } from "./export-summary.ts";

const DEFAULT_TARGET_MB = 9.5;

export async function runningExport(source: string): Promise<Job | undefined> {
  return (await api.get("/api/jobs", isJobsResponse)).jobs.find(
    (inner) => inner.kind === "export" && inner.state === "running" && samePath(inner.source, source)
  );
}

export function openExport(ed: Editor, { job }: { job?: Job | undefined } = {}): HTMLDialogElement {
  const proj = ed.project;
  if (!proj) throw new Error("There is no project to export");
  let options: ExportOptionsResponse | null = null;
  let hasOptionsFailed = false;
  let isFast = false;
  let running: number | null = null;
  let isFinished = false;
  let outPath = proj.output.path ?? "";

  const quiet = { panel: false, quiet: true } as const;
  const leaving = new AbortController();

  const formatSeg = seg<Format>(
    FORMATS.map((format) => ({ value: format.value, label: format.label })),
    proj.output.format,
    (value) => {
      pickFormat(value);
    },
    { "aria-label": "Format" }
  );
  const presetSeg = seg<Preset>(
    PRESETS.map((posX) => ({ value: posX.value, label: posX.label })),
    presetOf(proj.output),
    applyPreset,
    { "aria-label": "Preset" }
  );
  const deviceSeg = seg(
    DEVICES,
    proj.output.device,
    (value) => {
      ed.edit(
        (pr) => {
          pr.output.device = value;
        },
        null,
        quiet
      );
      refresh();
    },
    { "aria-label": "Encode with" }
  );
  const codecSeg = seg(
    CODECS.map((clip) => ({ value: clip.value, label: clip.label, title: clip.note })),
    proj.output.codec,
    (value) => {
      ed.edit(
        (pr) => {
          pr.output.codec = value;
        },
        null,
        quiet
      );
      refresh();
    },
    { "aria-label": "Codec" }
  );
  const qualitySeg = seg(
    QUALITY,
    proj.output.quality,
    (value) => {
      ed.edit(
        (pr) => {
          pr.output.quality = value;
        },
        null,
        quiet
      );
      refresh();
    },
    { "aria-label": "Quality" }
  );
  const sizeInput = elem("input", {
    type: "number",
    min: "1",
    max: "4000",
    step: "0.5",
    value: String(proj.output.target_mb ?? DEFAULT_TARGET_MB),
    "aria-label": "File size in MB",
  });
  sizeInput.addEventListener("input", () => {
    const value = Number(sizeInput.value);
    if (Number.isFinite(value) && value > 0) {
      ed.edit(
        (pr) => {
          pr.output.target_mb = value;
        },
        "export-size",
        quiet
      );
    }
    refresh();
  });
  const modeSeg = seg(
    [
      { value: "quality", label: "Quality" },
      { value: "size", label: "File size" },
    ],
    proj.output.target_mb ? "size" : "quality",
    (value) => {
      ed.edit(
        (pr) => {
          pr.output.target_mb = value === "size" ? Number(sizeInput.value) || DEFAULT_TARGET_MB : null;
        },
        null,
        quiet
      );
      refresh();
    },
    { "aria-label": "Aim for" }
  );
  const pathInput = elem("input", {
    type: "text",
    value: outPath,
    title: outPath,
    spellcheck: "false",
    maxlength: "32767",
    "aria-label": "Save as",
  });
  const showPath = (value: string): void => {
    pathInput.value = value;
    pathInput.title = value;
    if (document.activeElement !== pathInput) pathInput.scrollLeft = pathInput.scrollWidth;
  };
  pathInput.addEventListener("input", () => {
    outPath = pathInput.value;
    pathInput.title = outPath;
  });
  pathInput.addEventListener("change", () => {
    followPath(pathInput.value);
  });
  pathInput.addEventListener("blur", () => {
    pathInput.scrollLeft = pathInput.scrollWidth;
  });
  async function browseForPath(): Promise<void> {
    try {
      const chosen = await pick("save_video", pathInput.value || null);
      if (chosen) {
        outPath = chosen;
        showPath(chosen);
        followPath(chosen);
      }
    } catch (err) {
      toast(messageOf(err), { bad: true });
    }
  }
  const browse = button("Browse", {
    onclick: () => {
      void browseForPath().catch(warn);
    },
  });
  const fastBox = check("Fast trim (no re-encode)", false, (isOn) => {
    isFast = isOn;
    refresh();
  });
  const fastHelp = elem("div", { class: "note-text" });
  const summary = elem("div", { class: "out-summary" });
  const codecNote = elem("div", { class: "note-text" });
  const formatHelp = elem("div", { class: "note-text" });
  const error = elem("div", { class: "error-text foot-msg", role: "alert" });
  const barFill = elem("div");
  const bar = elem("div", { class: "progress" }, barFill);
  const progressText = elem("span", { class: "num dim" });
  const progress = elem(
    "div",
    { class: "stack layer middle" },
    elem("div", { class: "export-progress-head" }, elem("span", null, "Exporting"), progressText),
    bar
  );
  const doneBox = elem("div", { class: "stack layer middle" });
  const failBox = elem("div", { class: "stack layer middle" });
  const qualBox = elem("div", { class: "qual" }, qualitySeg);
  const sizeBox = elem("div", { class: "size row" }, sizeInput, elem("span", { class: "dim" }, "MB"));

  const presetRow = row("Preset", presetSeg);
  const deviceRow = row("Encode with", deviceSeg);
  const codecRow = row("Codec", elem("div", { class: "stack" }, codecSeg, codecNote));
  const aimRow = row("Aim for", elem("div", { class: "stack" }, modeSeg, qualBox, sizeBox));
  const aimLabel = aimRow.firstElementChild;
  const fastRow = elem("div", { class: "stack" }, fastBox, fastHelp);
  const settingsBox = elem(
    "div",
    { class: "stack layer export-settings" },
    row("Format", elem("div", { class: "stack" }, formatSeg, formatHelp)),
    presetRow,
    deviceRow,
    codecRow,
    aimRow,
    row("Save as", elem("div", { class: "row path-row" }, pathInput, browse)),
    fastRow,
    summary
  );

  const cancelButton = button("Cancel", {
    onclick: () => {
      if (running !== null && !isFinished) void cancelJob(running).catch(warn);
      else close();
    },
  });
  const exportButton = button(
    "Export",
    {
      cls: "primary",
      onclick: () => {
        run();
      },
    },
    "export"
  );
  const stage = elem("div", { class: "layers" }, settingsBox, progress, doneBox, failBox);
  const dlg = modal({
    title: "Export",
    wide: 600,
    body: stage,
    foot: [],
    onClose: () => {
      leaving.abort();
    },
  });
  const hideButton = button("Hide", {
    onclick: () => {
      close();
    },
  });

  const footer = footerOf(dlg);
  showForm();

  function setExportLabel(text: string): void {
    if (exportButton.lastChild) exportButton.lastChild.textContent = text;
  }

  function focusPrimary(): void {
    const primary = footer.querySelector(".primary");
    if (primary instanceof HTMLElement) primary.focus();
  }

  function show(layer: HTMLElement): void {
    for (const el of [settingsBox, progress, doneBox, failBox]) el.dataset["shown"] = String(el === layer);
  }

  function setFoot(...items: HTMLElement[]): void {
    clear(footer).append(...items);
  }

  function showForm(): void {
    show(settingsBox);
    setFoot(error, cancelButton, exportButton);
  }

  function pickFormat(value: Format): void {
    ed.edit(
      (pr) => {
        pr.output.format = value;
        if (!videoCodec(pr.output)) pr.output.target_mb = null;
      },
      null,
      quiet
    );
    formatSeg.set(value);
    outPath = withExtension(outPath, value);
    showPath(outPath);
    syncControls();
  }

  function followPath(path: string): void {
    const typed = formatOfPath(path);
    if (typed && typed !== ed.project?.output.format) pickFormat(typed);
  }

  function syncControls(): void {
    const now = ed.project;
    if (!now) return;
    sizeInput.value = String(now.output.target_mb ?? DEFAULT_TARGET_MB);
    modeSeg.set(now.output.target_mb ? "size" : "quality");
    codecSeg.set(now.output.codec);
    presetSeg.set(presetOf(now.output));
    refresh();
  }

  function applyPreset(value: Preset): void {
    ed.edit(
      (pr) => {
        const opt = pr.output;
        const added = ed.verticalCrop;
        if (added && value !== "vertical" && JSON.stringify(pr.crop) === JSON.stringify(added.crop)) {
          pr.crop = added.before ? { ...added.before } : null;
          ed.isCropFree = added.free;
        }
        if (value !== "vertical") ed.verticalCrop = null;
        opt.target_mb = null;
        opt.aspect = null;
        opt.height = null;
        if (value === "1080p") opt.height = 1080;
        if (value === "720p") opt.height = 720;
        if (value === "vertical") {
          opt.aspect = [9, 16];
          const res = cropRatioOf(pr, ed.src);
          if (!res || res === "free" || res[0] !== 9 || res[1] !== 16) {
            const before = pr.crop ? { ...pr.crop } : null;
            const made = presetCrop([9, 16], ed.src, pr.crop);
            pr.crop = made;
            if (made) ed.verticalCrop = { before, crop: { ...made }, free: ed.isCropFree };
            ed.isCropFree = false;
          }
          opt.height = 1920;
        }
        if (value === "discord") {
          opt.target_mb = DEFAULT_TARGET_MB;
          opt.height = 720;
          opt.codec = "h264";
        }
      },
      null,
      quiet
    );
    if (value === "discord" && ed.project?.output.format !== "mp4") pickFormat("mp4");
    else syncControls();
  }

  function refresh(): void {
    const pr = ed.project;
    if (!pr) return;
    const out = pr.output;
    const format = out.format;
    const isAudio = isAudioFormat(format);
    const codec = videoCodec(out);
    const target = codec ? out.target_mb : null;
    const { isSilent } = fillSummary(summary, pr, ed.info, ed.src, isFast);
    presetRow.hidden = isAudio;
    deviceRow.hidden = codec === null;
    codecRow.hidden = format !== "mp4";
    aimRow.hidden = format === "wav";
    modeSeg.hidden = codec === null;
    if (aimLabel) aimLabel.textContent = codec ? "Aim for" : "Quality";
    qualBox.hidden = !!target;
    sizeBox.hidden = !target;
    const opts = options;
    const { note, isCodecMissing } = encoderNote(opts, out, hasOptionsFailed);
    codecNote.textContent = note || codecNoteOf(out);
    formatHelp.textContent = format === "mp4" ? "" : note || formatNote(out);
    const canFast = opts?.fast_trim === true && format === "mp4";
    fastRow.hidden = format !== "mp4";
    fastBox.input.disabled = !canFast;
    if (!canFast) {
      isFast = false;
      fastBox.input.checked = false;
    }
    fastHelp.textContent = fastHelpText(canFast, opts !== null, isFast);
    const isRunning = running !== null;
    for (const el of [formatSeg, presetSeg, deviceSeg, codecSeg, qualitySeg, modeSeg]) {
      el.querySelectorAll("button").forEach((btn) => {
        btn.disabled = isFast || isRunning;
      });
    }
    sizeInput.disabled = isFast || isRunning;
    pathInput.disabled = isRunning;
    browse.disabled = isRunning;
    const isFfmpegMissing = opts !== null && !opts.ffmpeg.found && !isFast;
    exportButton.disabled = isRunning || (!opts && !hasOptionsFailed) || isFfmpegMissing || (isCodecMissing && !isFast) || isSilent;
    if (isFfmpegMissing) error.textContent = "ffmpeg isn't set up yet. Get it in Settings, under Editor.";
    else if (!isRunning) error.textContent = "";
  }

  async function loadOptions(): Promise<void> {
    let failed = "";
    hasOptionsFailed = false;
    try {
      const project = ed.project;
      if (!project) return;
      const loaded = await api.post("/api/export/options", { project: toExport(project) }, isExportOptionsResponse);
      options = loaded;
      if (!outPath) {
        outPath = withExtension(loaded.output || loaded.default_output, ed.project?.output.format ?? "mp4");
        showPath(outPath);
      }
    } catch (err) {
      failed = messageOf(err);
      hasOptionsFailed = true;
    }
    refresh();
    if (failed) error.textContent = failed;
  }

  function isExportOff(): boolean {
    return exportButton.disabled;
  }

  function currentOptions(): ExportOptionsResponse | null {
    return options;
  }

  function run(shouldOverwrite = false): void {
    void start(shouldOverwrite).catch(warn);
  }

  async function start(shouldOverwrite = false): Promise<void> {
    if (!options) {
      exportButton.disabled = true;
      await loadOptions();
      if (currentOptions() === null || isExportOff()) return;
    }
    error.textContent = "";
    const path = pathInput.value.trim();
    if (!path) {
      error.textContent = "Pick where to save the video.";
      return;
    }
    const format = ed.project?.output.format ?? "mp4";
    if (!fitsFormat(path, format)) {
      error.textContent = wrongExtension(format);
      return;
    }
    ed.edit(
      (pr) => {
        pr.output.path = path;
      },
      null,
      quiet
    );
    const current = ed.project;
    if (!current) return;
    const project = toExport(current);
    exportButton.disabled = true;
    try {
      if (isFast) {
        setExportLabel("Working");
        const res = await api.post("/api/fast-trim", { project, overwrite: shouldOverwrite }, isFastTrimResponse);
        showDone(res.path);
        return;
      }
      const size = exportSize(current, ed.src);
      if (project.crop && project.output.height === null) project.output.height = size.h;
      const overlays = await renderOverlays(project, size);
      const result = await api.post("/api/export", { project, overlays, overwrite: shouldOverwrite }, isJobStartResponse);
      await follow(result.job, 0);
    } catch (err) {
      if (err instanceof ApiError && err.status === 409 && !shouldOverwrite) {
        setExportLabel("Export");
        refresh();
        const shouldReplace = await confirmBox({ title: "Replace the file?", text: `${fileName(path)} already exists.`, ok: "Replace", danger: true });
        if (shouldReplace) run(true);
        else pathInput.focus();
        return;
      }
      failed(err);
    }
  }

  async function follow(id: number, fraction: number): Promise<void> {
    running = id;
    setProgress(fraction);
    show(progress);
    cancelButton.textContent = "Cancel export";
    setFoot(elem("div", { class: "spacer" }), hideButton, cancelButton);
    dlg.dataset["job"] = String(id);
    refresh();
    cancelButton.focus();
    const saved = await watchJob(id, setProgress, leaving.signal);
    delete dlg.dataset["job"];
    if (!isString(saved)) throw new Error("Backtrack finished the export without saying where it saved the file.");
    showDone(saved);
  }

  function setProgress(factor: number): void {
    barFill.style.setProperty("--progress", String(factor));
    progressText.textContent = `${Math.floor(factor * 100)} %`;
  }

  function failed(err: unknown): void {
    delete dlg.dataset["job"];
    if (leaving.signal.aborted) return;
    running = null;
    cancelButton.textContent = "Close";
    setExportLabel("Export");
    refresh();
    if (wasCancelled(err)) {
      showForm();
      error.textContent = "Export cancelled.";
      exportButton.focus();
      return;
    }
    showProblem(messageOf(err), troubleOf(err));
  }

  function retryOnCpu(): void {
    ed.edit(
      (pr) => {
        pr.output.device = "cpu";
      },
      null,
      quiet
    );
    deviceSeg.set("cpu");
    showForm();
    run();
  }

  function showProblem(message: string, trouble: ExportTrouble): void {
    show(failBox);
    clear(failBox).append(...problemBody(message, trouble));
    const again = trouble.canRetryOnCpu
      ? button(PROCESSOR_RETRY, { cls: "primary", onclick: retryOnCpu })
      : button("Try again", {
          cls: "primary",
          onclick: () => {
            showForm();
            run();
          },
        });
    setFoot(
      button("Change settings", {
        onclick: () => {
          showForm();
          exportButton.focus();
        },
      }),
      elem("div", { class: "spacer" }),
      button("Close", {
        onclick: () => {
          close();
        },
      }),
      again
    );
    focusPrimary();
  }

  function showDone(path: string): void {
    const saved = formatOfPath(path);
    const canOpen = saved === "mp4" || saved === "webm";
    isFinished = true;
    running = null;
    show(doneBox);
    clear(doneBox).append(elem("p", null, "Saved to"), elem("div", { class: "out-summary saved-path" }, path));
    setFoot(
      button(
        "Show in folder",
        {
          onclick: () => {
            void api.send("POST", "/api/reveal", { path }).catch((err: unknown) => toast(messageOf(err), { bad: true }));
          },
        },
        "folder"
      ),
      ...(canOpen
        ? [
            button("Open in editor", {
              onclick: () => {
                dlg.close();
                ed.openPath(path);
              },
            }),
          ]
        : []),
      elem("div", { class: "spacer" }),
      button("Done", {
        cls: "primary",
        onclick: () => {
          close();
        },
      })
    );
    focusPrimary();
    toast(`Exported ${fileName(path)}`);
  }

  function close(): void {
    dlg.close();
  }

  refresh();
  void loadOptions().catch(warn);
  if (job) void follow(job.id, job.fraction).catch(failed);
  return dlg;
}
