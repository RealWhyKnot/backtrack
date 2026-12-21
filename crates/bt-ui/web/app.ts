import { api, connect, on, loadSettings, forgetSettings, currentStatus, pick } from "./api.ts";
import { elem, clear, icon, toast, byId, fmtDuration, fmtShortLength, fileName, samePath } from "./dom.ts";
import { messageOf } from "./error-message.ts";
import { canKeepPageWhileAway, canShowStartNotices, showsHere, tellHost } from "./host.ts";
import type { Page, PageHandle } from "./page.ts";
import { captureFormat } from "./perf/format.ts";
import { isJobResponse, isJobsResponse, isNoticeResponse, type Problem, type SettingsResponse, type StatusEvent } from "./shapes.ts";

const PAGES = {
  library: () => import("./library.ts"),
  editor: () => import("./editor/editor.ts"),
  settings: () => import("./settings.ts"),
  welcome: () => import("./welcome.ts"),
  perf: () => import("./perf.ts"),
} satisfies Record<string, () => Promise<Page>>;

export type PageName = keyof typeof PAGES;

const TITLES = { library: "Library", editor: "Editor", settings: "Settings", welcome: "Welcome", perf: "Performance" } satisfies Record<PageName, string>;

function isPageName(value: string): value is PageName {
  return Object.hasOwn(PAGES, value);
}

function warn(error: unknown): void {
  console.warn(error);
}

const view = byId("view", HTMLElement);
let current: PageHandle | null = null;
let routeToken = 0;
let saveHotkey = "";
let bufferSeconds = 120;
let isDebugOn = false;

export type Route = { page: PageName; params: URLSearchParams };

export function parseRoute(hash = location.hash): Route {
  const raw = hash.replace(/^#\/?/, "");
  const query = raw.indexOf("?");
  const page = (query >= 0 ? raw.slice(0, query) : raw) || "library";
  const params = new URLSearchParams(query >= 0 ? raw.slice(query + 1) : "");
  if (isPageName(page) && (page !== "perf" || isDebugOn)) return { page, params };
  return { page: "library", params };
}

export function pageLink(page: PageName, params?: Record<string, string> | null): string {
  const query = params ? "?" + new URLSearchParams(params).toString() : "";
  return `#/${page}${query}`;
}

export function go(page: PageName, params?: Record<string, string> | null): void {
  const next = pageLink(page, params);
  if (location.hash === next) void route().catch(warn);
  else location.hash = next;
}

export function openInEditor(path: string): void {
  go("editor", { path });
}

let shownHash: string | null = null;

export function setAddress(hash: string): void {
  history.replaceState(null, "", hash);
  shownHash = location.hash;
}

async function route(): Promise<void> {
  const leaving = current;
  if (leaving?.canLeave && shownHash !== null && location.hash !== shownHash) {
    const wanted = location.hash;
    history.replaceState(null, "", shownHash);
    if (!(await leaving.canLeave())) return;
    history.replaceState(null, "", wanted);
  }
  shownHash = location.hash;
  const token = ++routeToken;
  const { page, params } = parseRoute();
  current?.cleanup?.();
  current = null;
  document.querySelectorAll("#nav a").forEach((el) => {
    if (!(el instanceof HTMLElement)) return;
    const isOn = el.dataset["page"] === page;
    if (isOn) el.setAttribute("aria-current", "page");
    else el.removeAttribute("aria-current");
  });
  byId("nav", HTMLElement).hidden = page === "welcome";
  if (showsHere(page) || !canKeepPageWhileAway) clear(view);
  tellHost(location.hash || `#/${page}`);
  if (!showsHere(page)) return;
  let mod: Page;
  try {
    mod = await PAGES[page]();
  } catch (err) {
    console.error(err);
    view.append(
      elem(
        "div",
        { class: "empty" },
        elem("h2", null, "This page didn't load"),
        elem("p", null, err instanceof Error && err.message ? err.message : String(err))
      )
    );
    return;
  }
  if (token !== routeToken) return;
  const container = elem("div", { class: "page", id: "page-" + page });
  view.append(container);
  document.title = TITLES[page] + " - Backtrack";
  const handle = await mod.mount(container, params);
  if (token !== routeToken) {
    handle.cleanup?.();
    return;
  }
  current = handle;
}

function part(root: Element, selector: string): HTMLElement {
  const el = root.querySelector(selector);
  if (!(el instanceof HTMLElement)) throw new Error(`${selector} is missing from the page`);
  return el;
}

const rec = byId("rec", HTMLElement);
const recText = part(rec, ".rec-text");
const recTime = part(rec, ".rec-time");
const recDetail = part(rec, ".rec-detail");
const recMeter = part(rec, ".rec-meter");
const navIcons = { library: "grid", editor: "scissors", settings: "sliders", perf: "pulse" } as const;
for (const [page, glyph] of Object.entries(navIcons)) {
  document.querySelector(`#nav a[data-page="${page}"]`)?.prepend(icon(glyph));
}
const saveButton = byId("save-clip", HTMLButtonElement);
const toggleButton = byId("rec-toggle", HTMLButtonElement);
const problems = byId("problems", HTMLElement);
const saveKey = elem("kbd", { hidden: true, "aria-hidden": "true" });
saveButton.prepend(icon("record"));
saveButton.append(saveKey);
let isSavePending = false;
let hasLostConnection = false;
let shownProblems = "[]";

type StatusLine = { cls: string; text: string; detail: string; canSave: boolean };

function statusLine(message: StatusEvent | null): StatusLine {
  if (!message?.running) {
    return { cls: "off", text: "Recorder off", detail: "Start Backtrack to record", canSave: false };
  }
  const settings = message.status;
  const game = settings.game ? settings.game.name || fileName(settings.game.exe) : null;
  switch (settings.state) {
    case "recording":
      return {
        cls: "recording",
        text: game ? `Recording ${game}` : "Recording desktop",
        detail: [
          settings.encoder,
          captureFormat(settings.width, settings.height, settings.fps),
          settings.dropped_frames > 0 ? `${settings.dropped_frames} dropped frames` : "",
        ]
          .filter(Boolean)
          .join(" · "),
        canSave: settings.buffered_seconds > 0,
      };
    case "starting":
      return { cls: "starting", text: game ? `Starting on ${game}` : "Starting", detail: "", canSave: false };
    case "paused":
      return {
        cls: "paused",
        text: "Paused",
        detail: "",
        canSave: settings.buffered_seconds > 0,
      };
    case "error":
      return { cls: "error", text: "Recording stopped", detail: settings.problems[0] ? settings.problems[0].text : "", canSave: settings.buffered_seconds > 0 };
    case "idle":
      return {
        cls: "idle",
        text: "Waiting for a game",
        detail: settings.buffered_seconds > 0 ? "" : "Recording starts when a game opens",
        canSave: settings.buffered_seconds > 0,
      };
  }
}

function showStatus(message: StatusEvent | null): void {
  if (hasLostConnection) message = null;
  const line = hasLostConnection ? { cls: "off", text: "Lost contact with Backtrack", detail: "Trying again", canSave: false } : statusLine(message);
  rec.dataset["state"] = line.cls;
  const dropped = message?.running && line.cls === "recording" ? message.status.dropped_frames : 0;
  const heading = dropped ? `${dropped} dropped · ${line.text}` : line.text;
  if (recText.textContent !== heading) recText.textContent = heading;
  recText.dataset["warning"] = String(dropped > 0);
  const buffered = message?.running ? message.status.buffered_seconds : 0;
  const hasBuffer = buffered > 0;
  rec.dataset["buffer"] = String(hasBuffer);
  recTime.hidden = !hasBuffer;
  recDetail.hidden = !line.detail;
  if (recDetail.textContent !== line.detail) recDetail.textContent = line.detail;
  recMeter.hidden = !hasBuffer;
  const time = hasBuffer ? fmtDuration(buffered) : "";
  if (recTime.textContent !== time) recTime.textContent = time;
  recMeter.style.setProperty("--buffer-fill", String(Math.min(1, buffered / Math.max(1, bufferSeconds))));
  rec.title = [line.text, time ? `${time} buffered` : "", line.detail].filter(Boolean).join("\n");
  saveButton.disabled = isSavePending || !line.canSave;
  saveButton.title = saveHotkey ? `Save the last ${fmtShortLength(bufferSeconds)} (${saveHotkey})` : `Save the last ${fmtShortLength(bufferSeconds)}`;
  const state = message?.running ? message.status.state : null;
  if (state === "recording" || state === "starting") {
    toggleButton.hidden = false;
    if (toggleButton.textContent !== "Pause") toggleButton.replaceChildren(icon("pause"), "Pause");
    toggleButton.dataset["action"] = "pause";
  } else if (state === "paused") {
    toggleButton.hidden = false;
    if (toggleButton.textContent !== "Resume") toggleButton.replaceChildren(icon("play"), "Resume");
    toggleButton.dataset["action"] = "resume";
  } else {
    toggleButton.hidden = true;
  }
  showProblems(message?.running ? message.status.problems : []);
}

function showProblems(list: readonly Problem[]): void {
  const key = JSON.stringify(list);
  if (key === shownProblems) return;
  shownProblems = key;
  clear(problems);
  for (const project of list) problems.append(elem("div", { class: project.urgent ? "" : "mild" }, project.text));
  problems.hidden = list.length === 0;
}

async function saveClip(): Promise<void> {
  isSavePending = true;
  saveButton.disabled = true;
  try {
    await api.send("POST", "/api/recorder/save", {});
  } catch (err) {
    toast(messageOf(err), { bad: true });
  } finally {
    isSavePending = false;
    showStatus(currentStatus());
  }
}

async function toggleRecording(): Promise<void> {
  const action = toggleButton.dataset["action"];
  if (!action) return;
  try {
    await api.send("POST", `/api/recorder/${action}`, {});
  } catch (err) {
    toast(messageOf(err), { bad: true });
  }
}

saveButton.addEventListener("click", () => {
  void saveClip().catch(warn);
});

toggleButton.addEventListener("click", () => {
  void toggleRecording().catch(warn);
});

on("status", (status) => {
  hasLostConnection = false;
  showStatus(status);
});

on("clip_saved", (match) => {
  const what = match.game ? `${fmtDuration(match.seconds)} of ${match.game}` : `${fmtDuration(match.seconds)} clip`;
  toast(`Saved ${what}`, {
    action: "Edit",
    onAction: () => {
      openInEditor(match.path);
    },
  });
});

on("clip_failed", (match) => {
  toast(`Couldn't save the clip. ${match.error}`, { bad: true });
});

on("open", (match) => {
  isDropWaiting = false;
  if (match.page === "editor" && match.path) openInEditor(match.path);
  else go(match.page);
});

on("settings_changed", () => {
  forgetSettings();
  void readSettings().catch(warn);
});

on("connection", (match) => {
  if (!match.isUp) {
    hasLostConnection = true;
    showStatus(null);
  }
});

export function debugMode(): boolean {
  return isDebugOn;
}

function setDebug(isOn: boolean): void {
  const was = isDebugOn;
  isDebugOn = isOn;
  const link = document.querySelector('#nav a[data-page="perf"]');
  if (link instanceof HTMLElement) link.hidden = !isOn;
  if (was && !isOn && current && location.hash.replace(/^#\/?/, "").split("?")[0] === "perf") go("library");
}

async function readSettings(): Promise<SettingsResponse | null> {
  try {
    const settings = await loadSettings();
    saveHotkey = settings.settings.hotkeys.save_clip;
    saveKey.hidden = !saveHotkey || saveHotkey.length > 12;
    saveKey.textContent = saveHotkey;
    bufferSeconds = settings.settings.buffer.seconds;
    setDebug(settings.debug.on);
    const status = currentStatus();
    if (status) showStatus(status);
    return settings;
  } catch (err) {
    toast(messageOf(err), { bad: true });
    return null;
  }
}

const drop = byId("drop", HTMLElement);
let dragDepth = 0;
let isDropWaiting = false;

function droppedPath(event: DragEvent): string | null {
  const file = event.dataTransfer?.files[0];
  const path: unknown = file ? Reflect.get(file, "path") : undefined;
  return typeof path === "string" && path.length > 0 ? path : null;
}

function hasFiles(event: DragEvent): boolean {
  return event.dataTransfer !== null && Array.from(event.dataTransfer.types).includes("Files");
}

window.addEventListener("dragenter", (event) => {
  if (!hasFiles(event)) return;
  event.preventDefault();
  dragDepth++;
  drop.hidden = false;
});
window.addEventListener("dragover", (event) => {
  if (!hasFiles(event)) return;
  event.preventDefault();
  if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
});
window.addEventListener("dragleave", (event) => {
  if (!hasFiles(event)) return;
  dragDepth = Math.max(0, dragDepth - 1);
  if (dragDepth === 0) drop.hidden = true;
});
window.addEventListener("drop", (event) => {
  if (!hasFiles(event)) return;
  event.preventDefault();
  dragDepth = 0;
  drop.hidden = true;
  const path = droppedPath(event);
  if (path) {
    openInEditor(path);
    return;
  }
  isDropWaiting = true;
  setTimeout(() => {
    if (isDropWaiting) {
      isDropWaiting = false;
      toast("This window can't see where that file is. Use Open file to pick it.", {
        action: "Open file",
        onAction: () => {
          void openFileDialog().catch(warn);
        },
      });
    }
  }, 1500);
});

let isPickingVideo = false;

export async function openFileDialog(): Promise<void> {
  if (isPickingVideo) return;
  isPickingVideo = true;
  const token = routeToken;
  try {
    const path = await pick("video", null);
    if (path && token === routeToken) openInEditor(path);
  } catch (err) {
    toast(messageOf(err), { bad: true });
  } finally {
    isPickingVideo = false;
  }
}

window.addEventListener("keydown", (event) => {
  if (event.defaultPrevented || !(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey || event.key.toLowerCase() !== "o") return;
  if (document.querySelector("dialog[open]")) return;
  const { page } = parseRoute();
  if ((page !== "library" && page !== "editor") || !showsHere(page)) return;
  event.preventDefault();
  if (!event.repeat) void openFileDialog().catch(warn);
});

let needsStartNotices = canShowStartNotices;

function showStartNotices(): void {
  if (!needsStartNotices || !showsHere(parseRoute().page)) return;
  needsStartNotices = false;
  void noticeExports().catch(warn);
  void libraryNotice().catch(warn);
}

async function start(): Promise<void> {
  connect();
  noticeFinishedJobs();
  const settings = await readSettings();
  const { page } = parseRoute();
  if (settings && !settings.settings.general.first_run_done && page !== "welcome" && page !== "editor") {
    location.replace("#/welcome");
  }
  window.addEventListener("hashchange", () => {
    void route().then(showStartNotices).catch(warn);
  });
  await route();
  showStartNotices();
}

async function libraryNotice(): Promise<void> {
  try {
    const { notice } = await api.post("/api/library/notice", {}, isNoticeResponse);
    if (notice) toast(notice, { bad: true, timeout: 0 });
  } catch (err) {
    warn(err);
  }
}

async function noticeExports(): Promise<void> {
  let jobs;
  try {
    jobs = (await api.get("/api/jobs", isJobsResponse)).jobs;
  } catch (err) {
    warn(err);
    return;
  }
  const { page, params } = parseRoute();
  for (const job of jobs) {
    const source = job.source;
    if (job.kind !== "export" || !source) continue;
    if (page === "editor" && samePath(params.get("path"), source)) continue;
    toast(`Still exporting ${fileName(job.output ?? source)}`, {
      action: "Show",
      onAction: () => {
        openInEditor(source);
      },
    });
  }
}

function noticeFinishedJobs(): void {
  on("export_done", (match) => {
    if (isShowing(match.job)) return;
    toast(`Exported ${fileName(match.path)}`, {
      action: "Show",
      onAction: () => {
        void api.send("POST", "/api/reveal", { path: match.path }).catch((err: unknown) => toast(messageOf(err), { bad: true }));
      },
    });
  });
  on("export_failed", (match) => {
    if (isShowing(match.job) || match.error === "Export cancelled.") return;
    void noticeFailure(match.job, "export", match.error).catch(warn);
  });
  on("job_done", (match) => {
    if (match.kind === "subtitles") void noticeSubtitles(match.job).catch(warn);
  });
  on("job_failed", (match) => {
    if (match.kind === "subtitles" && !match.cancelled) void noticeFailure(match.job, "make subtitles for", match.error).catch(warn);
  });
}

function isShowing(job: number): boolean {
  return document.querySelector(`dialog[data-job="${job}"]`) !== null;
}

function isEditing(source: string): boolean {
  const { page, params } = parseRoute();
  return page === "editor" && samePath(params.get("path"), source);
}

async function jobSource(id: number): Promise<{ source: string; name: string } | null> {
  const { job } = await api.get(`/api/jobs/${id}`, isJobResponse);
  if (!job.source) return null;
  return { source: job.source, name: fileName(job.output ?? job.source) };
}

async function noticeSubtitles(id: number): Promise<void> {
  const job = await jobSource(id);
  if (!job || isEditing(job.source)) return;
  const { source } = job;
  toast(`Subtitles for ${fileName(source)} are ready`, {
    action: "Open",
    onAction: () => {
      openInEditor(source);
    },
  });
}

async function noticeFailure(id: number, doing: string, error: string): Promise<void> {
  const job = await jobSource(id);
  if (!job || (doing !== "export" && isEditing(job.source))) return;
  toast(`Couldn't ${doing} ${job.name}. ${error}`, { bad: true });
}

void start().catch((err: unknown) => {
  console.error(err);
});
