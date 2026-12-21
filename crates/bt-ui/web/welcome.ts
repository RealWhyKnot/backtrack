import { api, ApiError, pick, loadSettings, forgetSettings } from "./api.ts";
import { elem, icon, append, clear, button, toast, fmtShortLength, type Child } from "./dom.ts";
import { messageOf } from "./error-message.ts";
import { keyCapture, sameKeys } from "./keys.ts";
import { go } from "./app.ts";
import { openImport } from "./import.ts";
import type { PageHandle } from "./page.ts";
import { list } from "./shape.ts";
import { isInvalid, type CaptureMode } from "./shapes.ts";

const LENGTHS = [
  { value: 30, label: "30 seconds", note: "Smallest files" },
  { value: 60, label: "1 minute", note: "Quick moments" },
  { value: 120, label: "2 minutes", note: "The default" },
  { value: 300, label: "5 minutes", note: "Whole rounds" },
];

const MODES: { value: CaptureMode; label: string; note: string }[] = [
  { value: "game", label: "Games only", note: "Records while a game is open" },
  { value: "desktop", label: "Everything", note: "Records your main screen all the time" },
];

const isInvalidList = list(isInvalid);

type FooterOptions = { isDisabled?: boolean; hasSkip?: boolean };

function warn(error: unknown): void {
  console.warn(error);
}

export async function mount(root: HTMLElement): Promise<PageHandle> {
  let res;
  try {
    res = await loadSettings(true);
  } catch (err) {
    root.append(elem("div", { class: "empty" }, elem("h2", null, "Settings didn't load"), elem("p", null, messageOf(err))));
    return {};
  }
  const settings = structuredClone(res.settings);
  const defaultFolder = res.default_clips_folder;
  let step = 0;
  const steps = [
    { label: "Folder", icon: "folder", build: folderStep },
    { label: "Shortcut", icon: "keyboard", build: keyStep },
    { label: "Replay length", icon: "clock", build: lengthStep },
    { label: "Finish", icon: "check", build: doneStep },
  ] as const;
  const card = elem("div", { class: "wcard" });
  const measure = elem("div", { class: "wcard wmeasure", "aria-hidden": "true", inert: "" });
  const page = elem("div", { class: "welcome" }, card, measure);
  root.append(page);

  function progress(): HTMLElement {
    return elem(
      "div",
      {
        class: "wsteps",
        role: "progressbar",
        "aria-label": "Setup progress",
        "aria-valuemin": 1,
        "aria-valuemax": steps.length,
        "aria-valuenow": step + 1,
        "aria-valuetext": steps[step]?.label,
      },
      steps.map((entry, index) =>
        elem("span", { dataset: { reached: String(index <= step), current: String(index === step) } }, icon(index < step ? "check" : entry.icon), entry.label)
      )
    );
  }

  function footer(nextLabel: string, onNext: () => void, opts: FooterOptions = {}): HTMLElement {
    const next = button(nextLabel, { cls: "primary", onclick: onNext, disabled: opts.isDisabled });
    return elem(
      "div",
      { class: "wfoot" },
      step > 0 && step < steps.length - 1
        ? button("Back", {
            onclick: () => {
              show(step - 1);
            },
          })
        : null,
      elem("div", { class: "spacer" }),
      opts.hasSkip ? button("Skip setup", { cls: "quiet", onclick: onFinish }) : null,
      next
    );
  }

  function fitHeight(): void {
    const at = step;
    measure.style.setProperty("--measure-width", `${card.getBoundingClientRect().width}px`);
    let tallest = 0;
    for (const [index, { build }] of steps.entries()) {
      step = index;
      append(clear(measure), [progress(), ...build()]);
      tallest = Math.max(tallest, measure.getBoundingClientRect().height);
    }
    step = at;
    clear(measure);
    card.style.setProperty("--card-min-height", `${Math.ceil(tallest)}px`);
  }

  function show(index: number): void {
    const build = steps[index]?.build;
    if (!build) return;
    step = index;
    fitHeight();
    clear(card);
    append(card, [progress(), ...build()]);
    const focus = card.querySelector("[data-focus]") ?? card.querySelector("button.primary");
    if (focus instanceof HTMLElement) focus.focus();
  }

  function folderStep(): Child[] {
    const input = elem("input", {
      type: "text",
      value: settings.library.clips_folder,
      placeholder: defaultFolder,
      spellcheck: "false",
      maxlength: "32767",
      "aria-label": "Clips folder",
      class: "folder-input",
      "aria-labelledby": "welcome-folder-label",
      "data-focus": "",
    });
    const msg = elem("div", { class: "error-text" });
    input.addEventListener("input", () => {
      settings.library.clips_folder = input.value;
      msg.textContent = "";
    });
    const next = (): void => {
      const value = input.value.trim();
      if (value && !/^([a-zA-Z]:[\\/]|\\\\)/.test(value)) {
        msg.textContent = "Use a full path, like D:\\Clips.";
        return;
      }
      settings.library.clips_folder = value;
      show(1);
    };
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") next();
    });
    const browse = async (): Promise<void> => {
      try {
        const point = await pick("folder", input.value || defaultFolder);
        if (point) {
          input.value = point;
          settings.library.clips_folder = point;
          msg.textContent = "";
        }
      } catch (err) {
        toast(messageOf(err), { bad: true });
      }
    };
    return [
      elem("h1", null, "Set up Backtrack"),
      elem("p", { class: "lead" }, "Save moments from a rolling replay of your game."),
      elem("h2", { id: "welcome-folder-label" }, "Where should clips go?"),
      elem(
        "div",
        { class: "folder-row" },
        input,
        button("Browse", {
          onclick: () => {
            void browse().catch(warn);
          },
        })
      ),
      elem("p", { class: "note-text" }, "Defaults to Videos, grouped by game."),
      msg,
      footer("Next", next, { hasSkip: true }),
    ];
  }

  function keyStep(): Child[] {
    const msg = elem("div", { class: "error-text" });
    const others: [string, string][] = [
      ["Pause or resume", settings.hotkeys.toggle_recording],
      ["Open the library", settings.hotkeys.open_library],
    ];
    const cap = keyCapture(
      settings.hotkeys.save_clip,
      (value) => {
        settings.hotkeys.save_clip = value;
        const other = others.find(([, key]) => sameKeys(key, value));
        msg.textContent = other ? `The ${other[0]} shortcut already uses this key. Pick another one.` : "";
      },
      { label: "Save clip shortcut" }
    );
    cap.classList.add("welcome-key");
    cap.input.setAttribute("aria-labelledby", "welcome-shortcut-title");
    cap.input.dataset["focus"] = "";
    return [
      elem("h1", { id: "welcome-shortcut-title" }, "Pick your save shortcut"),
      elem("p", { class: "lead" }, "Select the keycap and press your shortcut."),
      cap,
      msg,
      footer("Next", () => {
        if (others.some(([, key]) => sameKeys(key, settings.hotkeys.save_clip))) return;
        if (!settings.hotkeys.save_clip) {
          msg.textContent = "Pick a shortcut, or you'll only be able to save clips from the tray icon.";
          settings.hotkeys.save_clip = "";
          if (msg.dataset["warned"]) show(2);
          msg.dataset["warned"] = "1";
          return;
        }
        show(2);
      }),
    ];
  }

  function lengthStep(): Child[] {
    const lengthButtons = LENGTHS.map((layer) =>
      elem(
        "button",
        {
          type: "button",
          class: "choice",
          "aria-pressed": String(settings.buffer.seconds === layer.value),
          onclick: () => {
            settings.buffer.seconds = layer.value;
            show(2);
          },
        },
        elem("span", null, layer.label),
        elem("small", null, layer.note)
      )
    );
    const modeButtons = MODES.map((match) =>
      elem(
        "button",
        {
          type: "button",
          class: "choice",
          "aria-pressed": String(settings.capture.mode === match.value),
          onclick: () => {
            settings.capture.mode = match.value;
            show(2);
          },
        },
        elem("span", null, match.label),
        elem("small", null, match.note)
      )
    );
    return [
      elem("h1", null, "How much to keep"),
      elem("p", { class: "lead" }, "Choose how far back a saved clip goes."),
      elem("div", { class: "choices", role: "group", "aria-label": "Replay length" }, lengthButtons),
      elem("h2", null, "When to record"),
      elem("div", { class: "choices", role: "group", "aria-label": "When to record" }, modeButtons),
      footer("Finish", onFinish),
    ];
  }

  function doneStep(): Child[] {
    const key = settings.hotkeys.save_clip;
    const how = elem(
      "div",
      { class: "howto" },
      elem(
        "div",
        null,
        settings.capture.mode === "game" ? "1. Start a game. Backtrack starts recording on its own." : "1. Backtrack is recording your screen now."
      ),
      elem(
        "div",
        null,
        key ? ["2. When something good happens, press ", elem("kbd", null, key), "."] : "2. When something good happens, save a clip from the tray icon."
      ),
      elem("div", null, `3. Backtrack saves the last ${fmtShortLength(settings.buffer.seconds)} as a clip. You can trim it in the library.`)
    );
    return [
      elem("h1", null, "You're set"),
      how,
      elem("p", { class: "note-text" }, "You can change any of this in Settings."),
      elem(
        "div",
        { class: "wfoot" },
        elem("div", { class: "spacer" }),
        button("Import existing clips", {
          onclick: () => {
            go("library");
            openImport();
          },
        }),
        button("Open settings", {
          onclick: () => {
            go("settings");
          },
        }),
        button("Go to the library", {
          cls: "primary",
          onclick: () => {
            go("library");
          },
        })
      ),
    ];
  }

  function onFinish(): void {
    void finish().catch(warn);
  }

  async function finish(): Promise<void> {
    if (card.inert) return;
    card.inert = true;
    settings.general.first_run_done = true;
    let nextStep = 3;
    try {
      await api.send("PUT", "/api/settings", settings);
      forgetSettings();
    } catch (err) {
      const invalid = err instanceof ApiError && isInvalidList(err.data["invalid"]) ? err.data["invalid"] : [];
      toast(invalid.length ? invalid.map((index) => index.message).join(" ") : messageOf(err), { bad: true });
      settings.general.first_run_done = false;
      const field = invalid[0] ? invalid[0].field : "";
      nextStep = field.startsWith("library") ? 0 : field.startsWith("hotkeys") ? 1 : step;
    } finally {
      card.inert = false;
    }
    if (card.isConnected) show(nextStep);
  }

  show(0);
  const resized = new ResizeObserver(fitHeight);
  resized.observe(page);
  return {
    cleanup: () => {
      resized.disconnect();
    },
  };
}
