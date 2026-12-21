import { api, on, loadSettings, forgetSettings, systemInfo, ApiError } from "./api.ts";
import { elem, button, toast, confirmBox } from "./dom.ts";
import { keyCapture, sameKeys } from "./keys.ts";
import type { PageHandle } from "./page.ts";
import { list } from "./shape.ts";
import { isInvalid, isSettings, isSettingsSavedResponse, type Settings } from "./shapes.ts";
import { updates } from "./update.ts";
import { background, errorText, getAt, ref, settingsForm, type Kit, type Msg, type Ref, type Update } from "./settings/form.ts";
import { captureSections } from "./settings/capture.ts";
import { detectionSection } from "./settings/detection.ts";
import { librarySection } from "./settings/library.ts";
import { editorSection } from "./settings/editor.ts";
import { voiceSection } from "./settings/voice.ts";
import { sectionNav } from "./settings/nav.ts";

const SECTIONS = [
  { id: "general", title: "General", icon: "sliders" },
  { id: "updates", title: "Updates", icon: "refresh" },
  { id: "recording", title: "Recording", icon: "record" },
  { id: "video", title: "Video", icon: "film" },
  { id: "audio", title: "Audio", icon: "volume" },
  { id: "shortcuts", title: "Shortcuts", icon: "keyboard" },
  { id: "voice", title: "Voice", icon: "mic" },
  { id: "detection", title: "Game detection", icon: "gamepad" },
  { id: "library", title: "Library", icon: "grid" },
  { id: "editor", title: "Editor", icon: "scissors" },
] as const;

const isInvalidList = list(isInvalid);

function isObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

export function keepEdits(fresh: unknown, sent: unknown, now: unknown): unknown {
  if (JSON.stringify(sent) === JSON.stringify(now)) return fresh;
  if (!isObject(fresh) || !isObject(sent) || !isObject(now)) return now;
  const out = { ...fresh };
  for (const key of Object.keys(now)) out[key] = keepEdits(fresh[key], sent[key], now[key]);
  return out;
}

type Hotkey = { label: string; target: Ref<string>; help: string | null };

export async function mount(root: HTMLElement, params: URLSearchParams): Promise<PageHandle> {
  let saved;
  let info;
  try {
    [saved, info] = await Promise.all([loadSettings(true), systemInfo()]);
  } catch (err) {
    root.append(elem("div", { class: "empty" }, elem("h2", null, "Settings didn't load"), elem("p", null, errorText(err))));
    return {};
  }
  let original = JSON.stringify(saved.settings);
  let originalSettings: Settings = structuredClone(saved.settings);
  const cfg: Settings = structuredClone(saved.settings);
  const messages = new Map<string, Msg>();
  const offs: (() => void)[] = [];
  const refreshers: (() => void)[] = [];
  let isSaving = false;
  let isAlive = true;

  const nav = elem("nav", { class: "set-nav", "aria-label": "Settings sections" });
  const scroll = elem("div", { class: "set-scroll" });
  const column = elem("div", { class: "set-col" });
  scroll.append(column);
  const stateText = elem("span", { class: "state", role: "status" });
  const saveButton = button("Save", {
    cls: "primary",
    disabled: true,
    onclick: () => {
      background(save());
    },
  });
  const undoButton = button("Undo changes", { disabled: true, onclick: () => discard() });
  const savebar = elem("div", { class: "savebar" }, elem("div", { class: "set-col" }, stateText, elem("div", { class: "spacer" }), undoButton, saveButton));
  root.append(elem("div", { class: "settings" }, nav, elem("div", { class: "set-main" }, scroll, savebar)));

  if (saved.load_error) {
    toast(`Your settings file couldn't be read, so these are the defaults. ${saved.load_error}`, { bad: true, timeout: 0 });
  }

  function setOriginal(settings: Settings): void {
    original = JSON.stringify(settings);
    originalSettings = structuredClone(settings);
  }

  function changed(): void {
    const isDirty = JSON.stringify(cfg) !== original;
    saveButton.disabled = !isDirty || isSaving;
    undoButton.disabled = !isDirty || isSaving;
    if (isDirty && !stateText.dataset["keep"]) {
      stateText.className = "state";
      stateText.textContent = "You have unsaved changes";
    } else if (!stateText.dataset["keep"] && (stateText.textContent === "You have unsaved changes" || stateText.classList.contains("bad"))) {
      stateText.className = "state";
      stateText.textContent = "";
    }
    delete stateText.dataset["keep"];
    refreshers.forEach((fn) => {
      fn();
    });
    pages.markChanged((path) => JSON.stringify(getAt(cfg, path)) !== JSON.stringify(getAt(originalSettings, path)));
  }

  const update: Update = (target, value) => {
    target.write(cfg, value);
    for (const key of [...messages.keys()]) {
      if (key === target.path || key.startsWith(target.path + ".")) form.showMessage(key, "");
    }
    changed();
  };

  const form = settingsForm({ s: cfg, update, messages, refreshers, sections: SECTIONS });
  const kit: Kit = { ...form, s: cfg, info, saved, update, messages, refreshers, offs, alive: () => isAlive };
  const { section, group, field, checkField, segField } = form;

  const debugInfo = saved.debug;
  const isDebugForced = debugInfo.forced !== null;
  const debugHelp = (): string => {
    if (isDebugForced) return `BACKTRACK_DEBUG is set, so it stays ${debugInfo.forced ? "on" : "off"}.`;
    const base = "Adds a Performance page with live memory, video memory and replay buffer numbers.";
    return debugInfo.default ? base + " This build turns it on unless you turn it off." : base;
  };

  section(
    "general",
    null,
    group(
      null,
      checkField("Start Backtrack with Windows", ref("general", "start_with_windows")),
      checkField("Show a notification when a clip is saved", ref("general", "notify_on_save")),
      checkField("Play a sound when a clip is saved", ref("general", "save_sound")),
      checkField("Open the library after saving a clip", ref("general", "open_library_after_save"))
    ),
    group(
      "Troubleshooting",
      checkField("Debug mode", ref("general", "debug"), debugHelp, {
        read: () => cfg.general.debug ?? debugInfo.default,
        disabled: () => isDebugForced,
      })
    )
  );

  captureSections(kit);

  const hotkeys: Hotkey[] = [
    { label: "Save clip", target: ref("hotkeys", "save_clip"), help: "Saves the replay as a clip." },
    { label: "Pause or resume", target: ref("hotkeys", "toggle_recording"), help: null },
    { label: "Open the library", target: ref("hotkeys", "open_library"), help: null },
  ];
  const takenBy = new Map<Hotkey, string>();
  const checkTaken = (hotkey: Hotkey): void => {
    const path = hotkey.target.path;
    const other = hotkeys.find((opt) => opt.target.path !== path && sameKeys(opt.target.read(cfg), hotkey.target.read(cfg)));
    const text = other ? `The ${other.label} shortcut already uses this key.` : "";
    if (text) {
      takenBy.set(hotkey, text);
      form.showMessage(path, text);
    } else if (takenBy.has(hotkey)) {
      if (messages.get(path)?.textContent === takenBy.get(hotkey)) form.showMessage(path, "");
      takenBy.delete(hotkey);
    }
  };
  refreshers.push(() => {
    for (const hotkey of [...takenBy.keys()]) checkTaken(hotkey);
  });
  const hotkeyRows = hotkeys.map((hotkey) => {
    const cap = keyCapture(
      hotkey.target.read(cfg),
      (value) => {
        update(hotkey.target, value);
        checkTaken(hotkey);
      },
      { label: hotkey.label }
    );
    refreshers.push(() => {
      cap.set(hotkey.target.read(cfg));
    });
    const el = field(hotkey.label, hotkey.target.path, cap, hotkey.help);
    const note = cap.querySelector(".help");
    const text = el.querySelector(".text");
    if (note && text) text.insertBefore(note, el.querySelector(".msg"));
    return el;
  });
  section(
    "shortcuts",
    "Select a keycap to set a shortcut.",
    group(null, hotkeyRows),
    group(
      "Controller",
      checkField("Press Back and Start together to save a clip", ref("hotkeys", "gamepad_save"), "On newer Xbox controllers, use View and Menu.")
    )
  );

  voiceSection(kit);
  detectionSection(kit);
  const watch = librarySection(kit);
  editorSection(kit);

  const updater = updates({ section, group, row: form.row, checkField, segField, version: info.version });
  offs.push(updater.off);
  column.append(
    updater.banner,
    ...SECTIONS.flatMap((sec) => {
      const el = form.sectionEls.get(sec.id);
      return el ? [el] : [];
    })
  );

  const pages = sectionNav({ nav, scroll, column, sections: SECTIONS, sectionEls: form.sectionEls });

  changed();
  const start = params.get("section");
  const first = start !== null && form.sectionEls.has(start) ? start : SECTIONS[0].id;
  pages.show(first, false);
  const initialScrollTop = scroll.scrollTop;
  requestAnimationFrame(() => {
    if (!isAlive) return;
    if (scroll.scrollTop === initialScrollTop) pages.show(first, false);
    pages.start();
  });

  async function save(): Promise<void> {
    isSaving = true;
    changed();
    stateText.textContent = "Saving";
    const sent = structuredClone(cfg);
    try {
      const settings = await api.put("/api/settings", sent, isSettingsSavedResponse);
      setOriginal(settings.settings);
      const fresh = structuredClone(settings.settings);
      const kept = keepEdits(fresh, sent, cfg);
      Object.assign(cfg, isSettings(kept) ? kept : fresh);
      forgetSettings();
      stateText.className = "state";
      stateText.textContent = settings.note ?? "Saved";
      if (JSON.stringify(cfg) === original) stateText.dataset["keep"] = "1";
      for (const key of messages.keys()) form.showMessage(key, "");
    } catch (err) {
      stateText.className = "state bad";
      stateText.dataset["keep"] = "1";
      stateText.textContent = errorText(err);
      const invalid = err instanceof ApiError && isInvalidList(err.data["invalid"]) ? err.data["invalid"] : [];
      for (const item of invalid) {
        if (messages.has(item.field)) form.showMessage(item.field, item.message);
        else toast(item.message, { bad: true });
      }
      const firstBad = invalid.map((index) => messages.get(index.field)).find((match) => match !== undefined);
      const where = firstBad?.closest(".set-section");
      const row = firstBad?.closest<HTMLElement>(".field");
      if (firstBad && where && row) {
        const target = firstBad.control ?? row.querySelector<HTMLElement>("input, select, textarea, button");
        if (target) target.focus({ preventScroll: true });
        pages.stopFollowing();
        row.scrollIntoView({ block: "center", behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
      }
    } finally {
      isSaving = false;
      changed();
    }
  }

  function discard(): void {
    stateText.textContent = "";
    Object.assign(cfg, structuredClone(originalSettings));
    for (const key of messages.keys()) form.showMessage(key, "");
    watch.redraw();
    changed();
  }

  function onKey(event: KeyboardEvent): void {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
      event.preventDefault();
      if (!saveButton.disabled) background(save());
    }
  }
  document.addEventListener("keydown", onKey);

  async function reload(): Promise<void> {
    if (JSON.stringify(cfg) !== original || isSaving) return;
    try {
      const settings = await loadSettings(true);
      setOriginal(settings.settings);
      Object.assign(cfg, structuredClone(settings.settings));
      watch.redraw();
      changed();
    } catch (err) {
      console.warn(err);
    }
  }
  offs.push(
    on("settings_changed", () => {
      background(reload());
    })
  );

  const isUnsaved = (): boolean => isAlive && JSON.stringify(cfg) !== original;
  const onUnload = (event: BeforeUnloadEvent): void => {
    if (isUnsaved()) event.preventDefault();
  };
  window.addEventListener("beforeunload", onUnload);

  return {
    canLeave() {
      if (!isUnsaved()) return Promise.resolve(true);
      return confirmBox({ title: "Leave without saving?", text: "You haven't saved your settings changes.", ok: "Leave", cancel: "Stay", danger: true });
    },
    cleanup() {
      isAlive = false;
      pages.cleanup();
      offs.forEach((off) => {
        off();
      });
      document.removeEventListener("keydown", onKey);
      window.removeEventListener("beforeunload", onUnload);
    },
  };
}
