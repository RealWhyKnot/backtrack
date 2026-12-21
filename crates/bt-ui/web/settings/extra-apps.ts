import { api } from "../api.ts";
import { elem, clear, button, iconButton } from "../dom.ts";
import { isString, list } from "../shape.ts";
import { ref, type Kit } from "./form.ts";

const MAX_APPS = 16;
const MAX_NAME = 64;
const BANNED = '<>:"/\\|?*';

function warn(error: unknown): void {
  console.warn(error);
}

function normalize(input: string): string {
  const name = input.trim().toLowerCase();
  if (!name) return "";
  if (Array.from(name).some((letter) => letter < " " || BANNED.includes(letter))) throw new Error("Use an app name without a path or special characters.");
  const stem = name.endsWith(".exe") ? name.slice(0, -4) : name;
  if (!stem || /[. ]$/u.test(stem)) throw new Error("Enter an app name, like Discord.exe.");
  const full = `${stem}.exe`;
  if (Array.from(full).length > MAX_NAME) throw new Error(`App names can have up to ${MAX_NAME} characters, including .exe.`);
  return full;
}

export function extraApps(kit: Kit): HTMLElement {
  const { s: settings, info, update, refreshers, offs, alive, belowField } = kit;
  const target = ref("audio", "extra_apps");
  const input = elem("input", { type: "text", placeholder: "Discord.exe", maxlength: "64", "aria-label": "App name", spellcheck: "false" });
  const chosen = elem("div", { class: "extra-app-list", "aria-label": "Recorded apps" });
  const suggestions = elem("div", { class: "extra-app-list", "aria-label": "Apps playing sound" });
  const caption = elem("div", { class: "extra-app-caption" }, "Playing sound now");
  const error = elem("div", { class: "msg", role: "alert" });
  let playing: string[] = [];
  const add = (raw: string): void => {
    try {
      const name = normalize(raw);
      if (!name) return;
      if (!settings.audio.extra_apps.includes(name)) {
        if (settings.audio.extra_apps.length >= MAX_APPS) throw new Error(`You can add up to ${MAX_APPS} apps.`);
        update(target, [...settings.audio.extra_apps, name]);
      }
      input.value = "";
      error.textContent = "";
      draw();
    } catch (err) {
      error.textContent = err instanceof Error ? err.message : String(err);
    }
  };
  const addButton = button("Add", { onclick: () => add(input.value) });
  const draw = (): void => {
    input.disabled = !info.process_loopback;
    addButton.disabled = !info.process_loopback;
    clear(chosen);
    for (const name of settings.audio.extra_apps) {
      const remove = iconButton("close", `Remove ${name}`, {
        onclick: () =>
          update(
            target,
            settings.audio.extra_apps.filter((app) => app !== name)
          ),
      });
      remove.disabled = !info.process_loopback;
      chosen.append(elem("div", { class: "extra-app-item" }, elem("span", { class: "extra-app-name", title: name }, name), remove));
    }
    clear(suggestions);
    const query = input.value.trim().toLowerCase();
    const matches = playing.filter((name) => !settings.audio.extra_apps.includes(name) && name.includes(query));
    for (const name of query ? matches : matches.slice(0, 8)) {
      const pick = button(name, { onclick: () => add(name) });
      pick.title = name;
      pick.disabled = !info.process_loopback;
      suggestions.append(pick);
    }
    suggestions.hidden = !suggestions.childElementCount;
    caption.hidden = suggestions.hidden;
  };
  input.addEventListener("input", draw);
  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      add(input.value);
    }
  });
  const load = async (): Promise<void> => {
    if (!info.process_loopback || !alive()) return;
    const apps = await api.get("/api/audio/apps", list(isString));
    if (alive() && JSON.stringify(apps) !== JSON.stringify(playing)) {
      playing = apps;
      draw();
    }
  };
  void load().catch(warn);
  const timer = window.setInterval(() => void load().catch(warn), 3000);
  offs.push(() => window.clearInterval(timer));
  refreshers.push(draw);
  draw();
  const content = Object.assign(
    elem("div", { class: "extra-apps" }, elem("div", { class: "extra-app-entry" }, input, addButton), error, chosen, caption, suggestions),
    {
      input,
    }
  );
  return belowField(
    "Also record these apps",
    target.path,
    content,
    info.process_loopback ? "Includes apps using other devices in game-only mode." : "Needs Windows 10 version 2004 or newer."
  );
}
