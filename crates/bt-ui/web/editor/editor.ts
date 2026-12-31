import { displaySize } from "./orientation.ts";
import { api, query, watchJob, cancelJob, loadSettings } from "../api.ts";
import { go, openInEditor, openFileDialog } from "../app.ts";
import { elem, clear, icon, button, toast, fmtTime, parseTime, stem, codecName, clamp } from "../dom.ts";
import type { PageHandle } from "../page.ts";
import { isString } from "../shape.ts";
import { isFfmpegResponse, isOpenResponse, isPeaksResponse, type OpenResponse } from "../shapes.ts";
import { createAutosave } from "./autosave.ts";
import { buildBar, buildTransport } from "./editor-chrome.ts";
import { audioPanel } from "./audio.ts";
import { TABS, type Editor, type TabId } from "./context.ts";
import { cropPanel } from "./crop.ts";
import { messageOf } from "../error-message.ts";
import { warn, wasCancelled } from "./errors.ts";
import { openExport, runningExport } from "./export.ts";
import { editorHost, type EditOptions, type SelectOptions, type Selection } from "./host.ts";
import { addMarker } from "./markers.ts";
import { visibleAudio } from "./audio-mix.ts";
import { History, normalize, outputDuration, sourceSize, EPS, type Project } from "./model.ts";
import { openScreen } from "./open-screen.ts";
import { Player } from "./player.ts";
import { isProject } from "./project-guard.ts";
import { editorKeys } from "./editor-keys.ts";
import { reveal } from "./reveal.ts";
import { Timeline } from "./timeline.ts";
import { textPanel } from "./text.ts";
import { trimPanel } from "./trim-panel.ts";
import { subtitlesPanel } from "./subtitles.ts";
import { zoomPanel } from "./zoom.ts";

export function mount(root: HTMLElement, params: URLSearchParams): Promise<PageHandle> {
  if (navigator.userAgent.includes("Pageframe")) document.documentElement.dataset["engine"] = "pageframe";
  const path = params.get("path");
  return path ? Promise.resolve(editorPage(root, path)) : openScreen(root);
}

function editorPage(root: HTMLElement, path: string): PageHandle {
  let isAlive = true;
  const leaving = new AbortController();
  const clipSignal = (): AbortSignal => AbortSignal.any([leaving.signal, AbortSignal.timeout(120_000)]);
  const settingsReady = loadSettings().catch(warn);
  let slowTimer = 0;
  let previewJob: number | null = null;

  let originalSize = { w: 1920, h: 1080 };
  const ed: Editor = {
    project: null,
    info: null,
    get src() {
      return displaySize(ed.project, originalSize);
    },
    duration: 0,
    selection: null,
    soloTrack: null,
    setSolo: (track) => {
      ed.soloTrack = track;
      player.applyVolume(player.time);
      timeline.refresh();
    },
    isLooping: false,
    snapOn: true,
    snapQuiet: true,
    history: new History(),
    clip: null,
    tab: "trim",
    verticalCrop: null,
    isCropFree: false,
    time: () => player.time,
    frame: () => 1 / ((ed.info?.fps ?? 0) || 60),
    parseTime,
    seek: (time) => player.seek(time),
    seekLive: (time) => player.seekLive(time),
    pause: () => player.pause(),
    playSelection: (padding) => player.playSelection(padding),
    togglePlay,
    openPath: (path) => openInEditor(path),
    edit,
    settle,
    select,
    onMetadata,
    onTime,
    onPlayState: (isPlaying) => {
      clear(playButton).append(icon(isPlaying ? "pause" : "play"));
      playButton.title = isPlaying ? "Pause (Space)" : "Play (Space)";
      playButton.setAttribute("aria-label", playButton.title);
    },
    onRate: (ratio) => {
      rateEl.textContent = ratio === 1 ? "" : `${Math.round(ratio * 100) / 100}×`;
    },
    onVideoError: () => {
      if (!isAlive) return;
      clearTimeout(slowTimer);
      const { currentSrc, src, error, currentTime, readyState, networkState } = player.video;
      const url = (currentSrc || src).split(/[?#]/, 1)[0];
      const details = { path, url, code: error?.code, message: error?.message, playback: opened?.playback, currentTime, readyState, networkState };
      console.error("Editor video playback failed", JSON.stringify(details));
      const isFfmpegMissing = !ed.info;
      player.showNote([
        elem("h2", null, "This video can't play here"),
        elem("p", null, isFfmpegMissing ? "Set up ffmpeg so Backtrack can make a copy that plays." : "The format isn't supported for preview."),
        isFfmpegMissing ? button("Set up ffmpeg", { onclick: () => go("settings", { section: "editor" }) }) : null,
      ]);
    },
  };

  const host = editorHost(ed);
  const { autosave, saveNow, stop: stopAutosave } = createAutosave(path, () => ed.project);
  const { bar, titleEl, infoEl, ffButton, undoButton, redoButton, exportButton } = buildBar(path, { undo, redo, startExport });

  const player = new Player(ed);
  infoEl.after(player.toolLabel);
  const timeline = new Timeline(ed);

  const panels = {
    trim: trimPanel(host),
    crop: cropPanel(host),
    zoom: zoomPanel(host),
    text: textPanel(host),
    subtitles: subtitlesPanel(host),
    audio: audioPanel(host),
  } satisfies Record<TabId, { root: HTMLElement; render: () => void; sync?: () => void }>;
  const pickedBy = new Map<TabId, string>();
  const tabButtons = TABS.map((tab) => ({
    id: tab.id,
    el: elem(
      "button",
      {
        type: "button",
        role: "tab",
        id: "tab-" + tab.id,
        "aria-controls": "side-panel",
        onclick: () => setTab(tab.id),
      },
      icon(tab.icon),
      tab.label
    ),
  }));
  const tabs = elem(
    "div",
    { class: "tabs", role: "tablist", "aria-label": "Tools" },
    tabButtons.map((btn) => btn.el)
  );
  const panelHost = elem("div", { id: "side-panel", class: "side-panel", role: "tabpanel" });
  const side = elem("div", { class: "ed-side" }, tabs, panelHost);
  const main = elem("div", { class: "ed-main" }, player.root, side);

  const { transport, playButton, timeEl, rateEl, lengthEl, loopButton, expandButton } = buildTransport(ed, {
    togglePlay,
    step,
    markIn: () => markEdge("start"),
    markOut: () => markEdge("end"),
    split,
    addMarker: () => {
      if (ed.project) addMarker(host);
    },
    setExpanded: (isExpanded) => {
      player.setMode(isExpanded ? "output" : (TABS.find((tab) => tab.id === ed.tab)?.mode ?? "output"));
    },
    zoomBy: (factor) => timeline.zoomBy(factor),
    fit: () => timeline.fit(),
  });

  const page = elem("div", { class: "editor" }, bar, main, transport, timeline.root);
  root.append(page);
  const positionEl = elem("b");
  let shownTime = "";
  timeEl.append(positionEl);
  const lengthValue = elem("b");
  let shownLength = "";
  player.layout();

  function edit(fn: (project: Project) => void, key: string | null = null, opts: EditOptions = {}): void {
    const project = ed.project;
    if (!project || !isAlive) return;
    const speed = project.speed;
    const aspect = player.aspect();
    const before = ed.history.isGrouping(key) ? null : JSON.stringify(project);
    fn(project);
    if (aspect !== player.aspect()) player.layout();
    if (speed !== project.speed) player.syncSpeed();
    if (before !== null) {
      if (JSON.stringify(project) === before) return;
      ed.history.record(before, key);
    } else ed.history.touch(key);
    changed(opts);
  }

  let pendingSync = 0;

  function syncPanel(): void {
    if (pendingSync) return;
    pendingSync = requestAnimationFrame(() => {
      pendingSync = 0;
      if (!isAlive || !ed.project) return;
      const panel = panels[ed.tab];
      if ("sync" in panel) panel.sync();
    });
  }

  function changed(opts: EditOptions = {}): void {
    if (ed.project) {
      if (ed.soloTrack !== null && !visibleAudio(ed.project, ed.info).some((track) => track.index === ed.soloTrack && !track.mute && track.volume > 0))
        ed.soloTrack = null;
      player.applyVolume(player.time);
    }
    if (opts.timeline !== false) timeline.refresh();
    player.invalidate();
    if (opts.panel === "sync") syncPanel();
    else if (opts.panel === undefined || opts.panel === true || opts.panel === ed.tab) {
      cancelAnimationFrame(pendingSync);
      pendingSync = 0;
      renderPanel();
    }
    updateBar();
    autosave();
  }

  function settle(): void {
    cancelAnimationFrame(pendingSync);
    pendingSync = 0;
    ed.history.lastKey = null;
    renderPanel();
  }

  function select(sel: Selection | null, opts: SelectOptions = {}): void {
    ed.selection = sel;
    if (!opts.quiet) {
      if ((sel?.kind === "marker" || sel?.kind === "cut" || sel?.kind === "split") && ed.tab !== "trim") setTab("trim");
      else if (sel?.kind === "audio" && ed.tab !== "audio") setTab("audio");
      else if (sel?.kind === "text" && ed.tab !== "text") setTab("text");
      else if (sel?.kind === "zoom" && ed.tab !== "zoom") setTab("zoom");
      else renderPanel();
    }
    timeline.refresh();
    player.invalidate();
  }

  function setTab(id: TabId): void {
    ed.tab = id;
    for (const btn of tabButtons) {
      const isOn = btn.id === id;
      btn.el.setAttribute("aria-selected", String(isOn));
      btn.el.tabIndex = isOn ? 0 : -1;
    }
    panelHost.setAttribute("aria-labelledby", "tab-" + id);
    const tab = TABS.find((item) => item.id === id);
    if (tab && expandButton.getAttribute("aria-pressed") !== "true") player.setMode(tab.mode);
    if (ed.selection && ((ed.selection.kind === "text" && id !== "text" && id !== "subtitles") || (ed.selection.kind === "zoom" && id !== "zoom"))) {
      ed.selection = null;
      timeline.refresh();
    }
    renderPanel();
  }

  tabs.addEventListener("keydown", (event) => {
    const index = TABS.findIndex((tab) => tab.id === ed.tab);
    const last = TABS.length - 1;
    let target: number;
    if (event.key === "ArrowRight") target = index === last ? 0 : index + 1;
    else if (event.key === "ArrowLeft") target = index === 0 ? last : index - 1;
    else if (event.key === "Home") target = 0;
    else if (event.key === "End") target = last;
    else return;
    event.preventDefault();
    const next = tabButtons[target];
    if (!next) return;
    setTab(next.id);
    next.el.focus();
  });

  function renderPanel(): void {
    if (!ed.project) return;
    const panel = panels[ed.tab];
    const scroll = panel.root.scrollTop;
    const active = document.activeElement;
    const activeLabel = active && panel.root.contains(active) ? active.getAttribute("aria-label") : null;
    const listTops = new Map([...panel.root.querySelectorAll(".list[role=listbox]")].map((el) => [el.getAttribute("aria-label"), el.scrollTop]));
    panel.render();
    if (panelHost.firstChild !== panel.root) clear(panelHost).append(panel.root);
    panel.root.scrollTop = scroll;
    const picked = JSON.stringify(ed.selection ?? null);
    const hasMoved = picked !== pickedBy.get(ed.tab);
    pickedBy.set(ed.tab, picked);
    for (const list of panel.root.querySelectorAll(".list[role=listbox]")) {
      list.scrollTop = listTops.get(list.getAttribute("aria-label")) ?? 0;
      const on = list.querySelector('.item[aria-selected="true"]');
      if (!on || !hasMoved) continue;
      reveal(list, on);
      let block: Element = list;
      while (block.parentElement && block.parentElement !== panel.root) block = block.parentElement;
      if (block.nextElementSibling) reveal(panel.root, block.nextElementSibling);
    }
    if (hasMoved && ed.tab === "trim" && ed.selection?.kind === "marker") {
      const list = panel.root.querySelector<HTMLElement>(".marker-list");
      const row = list?.querySelector<HTMLElement>('[data-selected="true"]');
      if (list && row) {
        reveal(list, row);
        reveal(panel.root, list);
      }
    }
    if (activeLabel) {
      const again = panel.root.querySelector(`[aria-label="${CSS.escape(activeLabel)}"]`);
      if (again instanceof HTMLElement) again.focus();
    }
  }

  function updateBar(): void {
    undoButton.disabled = !ed.history.canUndo;
    redoButton.disabled = !ed.history.canRedo;
    if (ed.project) {
      const lengthText = fmtTime(outputDuration(ed.project), 2);
      if (!lengthValue.isConnected) lengthEl.append("Clip ", lengthValue);
      if (shownLength !== lengthText) {
        shownLength = lengthText;
        lengthValue.textContent = lengthText;
      }
    }
  }

  function onTime(time: number, isImmediate = false): void {
    const position = fmtTime(time, 2);
    if (shownTime !== position) {
      shownTime = position;
      positionEl.textContent = position;
    }
    timeline.follow(time);
    if (isImmediate) timeline.drawNow(true);
    else timeline.schedule();
  }

  function togglePlay(): void {
    if (!ed.project) return;
    if (!player.video.paused || player.reverseTimer) player.pause();
    else player.play();
  }

  function step(count: number): void {
    if (!ed.project) return;
    player.pause();
    player.seek(clamp(player.time + count * ed.frame(), 0, ed.duration));
  }

  function markEdge(which: "start" | "end"): void {
    const project = ed.project;
    if (!project) return;
    const time = player.time;
    const isInvalid = which === "start" ? time >= project.trim.end - 0.1 : time <= project.trim.start + 0.1;
    if (isInvalid) {
      toast(which === "start" ? "The start has to be before the end." : "The end has to be after the start.");
      return;
    }
    edit((pr) => {
      pr.trim[which] = time;
    });
  }

  function split(): void {
    const project = ed.project;
    if (!project) return;
    const time = player.time;
    if (time <= ed.frame() || time >= ed.duration - ed.frame()) return;
    if (project.splits.some((start) => Math.abs(start - time) < ed.frame())) return;
    edit((pr) => {
      pr.splits = [...pr.splits, time].sort((first, second) => first - second);
    });
    select({ kind: "split", t: time });
  }

  function restore(snapshot: string): void {
    const parsed: unknown = JSON.parse(snapshot);
    if (!isProject(parsed)) {
      console.warn("An undo snapshot was not a project");
      return;
    }
    ed.project = parsed;
    player.layout();
    player.syncSpeed();
    const sel = ed.selection;
    if (sel?.kind === "text" && !parsed.texts.some((layer) => layer.id === sel.id)) ed.selection = null;
    if (sel?.kind === "zoom" && !parsed.zoom.some((key) => Math.abs(key.t - sel.t) < EPS)) ed.selection = null;
    if (sel && sel.kind !== "text" && sel.kind !== "zoom") ed.selection = null;
    changed();
  }

  function undo(): void {
    const start = ed.history.undo(JSON.stringify(ed.project));
    if (start) restore(start);
  }

  function redo(): void {
    const start = ed.history.redo(JSON.stringify(ed.project));
    if (start) restore(start);
  }

  function startExport(): void {
    if (!ed.project) return;
    player.pause();
    void showExport(true).catch(warn);
  }

  const onKey = editorKeys(ed, host, player, timeline, {
    undo,
    redo,
    startExport,
    markIn: () => markEdge("start"),
    markOut: () => markEdge("end"),
    split,
    step,
    loopButton,
    expandButton,
    timeEl,
  });
  document.addEventListener("keydown", onKey, true);

  let opened: OpenResponse | null = null;
  function onMetadata(video: HTMLVideoElement): void {
    clearTimeout(slowTimer);
    if (ed.project) {
      player.hideNote();
      player.invalidate();
    } else void start(video).catch(warn);
  }

  async function start(video: HTMLVideoElement): Promise<void> {
    const settings = (await settingsReady)?.settings ?? null;
    const saved = opened;
    if (!isAlive || ed.project || !saved) return;
    ed.snapQuiet = settings?.editor.snap_to_quiet ?? true;
    player.hideNote();
    const known = ed.info?.duration ?? 0;
    const duration = known || (Number.isFinite(video.duration) ? video.duration : 0);
    if (!duration) {
      player.showNote([elem("h2", null, "This video has no length"), elem("p", null, "It may still be recording, or the file is damaged.")]);
      return;
    }
    ed.duration = duration;
    originalSize = sourceSize(ed.info, video);
    ed.project = normalize(saved.project, path, ed.info, duration, settings);
    player.syncSpeed();
    player.applyVolume(player.time);
    timeline.fit();
    setTab("trim");
    updateBar();
    timeEl.append(` / ${fmtTime(ed.duration, 2)}`);
    onTime(player.time);
    exportButton.disabled = !ed.info;
    player.layout();
    timeline.layout();
    timeline.filmstrip.load(video.currentSrc || video.src, duration);
    panels.subtitles.begin();
    void loadPeaks().catch(warn);
    void showExport(false).catch(warn);
  }

  async function showExport(isAsked: boolean): Promise<void> {
    let job;
    try {
      job = await runningExport(path);
    } catch (err) {
      warn(err);
      if (!isAsked) return;
    }
    if (!isAlive || document.querySelector("dialog[open]") || (!isAsked && !job)) return;
    player.pause();
    openExport(ed, { job });
  }

  async function loadPeaks(): Promise<void> {
    const track = ed.info?.audio[0];
    if (!track) return;
    try {
      const buckets = clamp(Math.round(ed.duration * 40), 400, 8000);
      const res = await api.get("/api/peaks" + query({ path, track: track.index, buckets }), isPeaksResponse, { signal: clipSignal() });
      if (isAlive) timeline.setPeaks(res.peaks);
    } catch (err) {
      if (isAlive) warn(err);
    }
  }

  async function openClip(): Promise<void> {
    if (!isAlive) return;
    try {
      opened = await api.post("/api/media/open", { path }, isOpenResponse, { signal: clipSignal() });
    } catch (err) {
      if (leaving.signal.aborted) return;
      console.error("Couldn't open the video in the editor", path, err);
      player.showNote([
        elem("h2", null, "Couldn't open this video"),
        elem("p", { class: "error-text" }, messageOf(err)),
        elem(
          "div",
          { class: "note-actions" },
          button("Open another file", { onclick: () => void openFileDialog().catch(warn) }),
          button("Back to the library", { onclick: () => go("library") })
        ),
      ]);
      return;
    }
    if (leaving.signal.aborted) return;
    const loaded = opened;
    ed.info = loaded.info;
    ed.clip = loaded.clip;
    const clipTitle = loaded.clip?.title ?? "";
    titleEl.textContent = clipTitle || stem(path);
    titleEl.title = path;
    if (ed.info) {
      const info = ed.info;
      const tracks = info.audio.length === 1 ? "1 sound track" : info.audio.length ? `${info.audio.length} sound tracks` : "no sound";
      infoEl.replaceChildren(
        elem("span", { class: "num" }, `${info.width} × ${info.height}`),
        " · ",
        elem("span", null, `${Math.round(info.fps * 100) / 100} fps`),
        " · ",
        elem("span", null, codecName(info.video_codec)),
        " · ",
        elem("span", null, tracks)
      );
      infoEl.title = infoEl.textContent;
    } else {
      infoEl.textContent = "Couldn't read the video details, so export is off.";
      void api
        .get("/api/ffmpeg", isFfmpegResponse)
        .then((res) => {
          if (!isAlive || res.ffmpeg.found) return;
          ffButton.hidden = false;
          infoEl.textContent = "Without ffmpeg you can watch the video, but not export it.";
        })
        .catch(warn);
    }

    if (loaded.url) {
      loadVideo(loaded.url);
    } else if (loaded.job !== null) {
      void waitForCopy(loaded.job, loaded.playback === "proxy").catch(warn);
    }
  }

  function loadVideo(url: string): void {
    player.showNote([elem("p", null, "Opening the video")]);
    slowTimer = window.setTimeout(() => {
      if (isAlive && !player.isReady) player.showNote([elem("p", null, "Still loading the video")]);
    }, 4000);
    player.load(url);
    const sound = ed.info?.audio ?? [];
    if (sound.length > 1) player.tracks.load(sound.map((track) => ({ index: track.index, url: "/media/track" + query({ path, track: track.index }) })));
  }

  async function waitForCopy(jobId: number, isProxy: boolean): Promise<void> {
    previewJob = jobId;
    const fill = elem("div");
    const progressBar = elem("div", { class: "progress bar" }, fill);
    const label = elem("p", null, isProxy ? "Making a copy that plays in the editor" : "Getting the video ready");
    player.showNote([label, progressBar, button("Cancel", { cls: "small", onclick: () => void cancelJob(jobId).catch(warn) })]);
    try {
      const url = await watchJob(jobId, (factor) => fill.style.setProperty("--progress", String(factor)), leaving.signal);
      if (!isAlive) return;
      if (!isString(url)) throw new Error("Backtrack didn't say where the video copy is.");
      loadVideo(url);
    } catch (err) {
      if (!isAlive) return;
      const isStopped = wasCancelled(err);
      player.showNote([
        elem("h2", null, isStopped ? "Stopped" : "Couldn't get the video ready"),
        isStopped ? null : elem("p", { class: "error-text" }, messageOf(err)),
        button("Back to the library", { onclick: () => go("library") }),
      ]);
    } finally {
      previewJob = null;
    }
  }

  function cleanup(): void {
    if (!isAlive) return;
    isAlive = false;
    clearTimeout(slowTimer);
    cancelAnimationFrame(pendingSync);
    if (previewJob !== null) {
      void api.send("POST", `/api/jobs/${previewJob}/cancel`, {}, { keepalive: true }).catch(warn);
    }
    leaving.abort();
    panels.subtitles.stop();
    saveNow();
    stopAutosave();
    window.removeEventListener("pagehide", cleanup);
    document.removeEventListener("keydown", onKey, true);
    player.destroy();
    timeline.destroy();
    for (const el of document.querySelectorAll("dialog[open]")) if (el instanceof HTMLDialogElement) el.close();
  }

  window.addEventListener("pagehide", cleanup);
  player.showNote([elem("p", null, "Opening the video")]);
  void openClip().catch(warn);
  return { cleanup };
}
