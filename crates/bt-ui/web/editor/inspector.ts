import { elem, icon, clear } from "../dom.ts";
import type { EditorHost } from "./host.ts";
import type { PlayerMode } from "./player.ts";
import { audioPanel } from "./audio.ts";
import { TABS, type Editor, type TabId } from "./context.ts";
import { cropPanel } from "./crop.ts";
import { reveal } from "./reveal.ts";
import { textPanel } from "./text.ts";
import { trimPanel } from "./trim-panel.ts";
import { subtitlesPanel } from "./subtitles.ts";
import { zoomPanel } from "./zoom.ts";

export function createInspector(ed: Editor, host: EditorHost, signal: AbortSignal, onTab: (mode: PlayerMode) => void, onSelection: () => void) {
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
  let pressed: number | null = null;
  let needsRender = false;
  let pending = 0;

  function release(event?: PointerEvent): void {
    if (pressed === null || (event && event.pointerId !== pressed)) return;
    pressed = null;
    if (needsRender) pending = requestAnimationFrame(renderPanel);
  }

  panelHost.addEventListener(
    "pointerdown",
    (event) => {
      const active = document.activeElement;
      if (event.button !== 0 || !(active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement)) return;
      if (active !== event.target && panelHost.contains(active)) pressed = event.pointerId;
    },
    true
  );
  window.addEventListener("pointerup", release, { capture: true, signal });
  window.addEventListener("pointercancel", release, { capture: true, signal });
  window.addEventListener("blur", () => release(), { signal });
  signal.addEventListener("abort", () => cancelAnimationFrame(pending), { once: true });

  function setTab(id: TabId): void {
    pressed = null;
    ed.tab = id;
    if (id !== "audio") {
      if (ed.selection?.kind === "audio") ed.selection = null;
      if (ed.soloTrack !== null) ed.setSolo(null);
    }
    for (const btn of tabButtons) {
      const isOn = btn.id === id;
      btn.el.setAttribute("aria-selected", String(isOn));
      btn.el.tabIndex = isOn ? 0 : -1;
    }
    panelHost.setAttribute("aria-labelledby", "tab-" + id);
    const tab = TABS.find((item) => item.id === id);
    if (tab) onTab(tab.mode);
    if (ed.selection && ((ed.selection.kind === "text" && id !== "text" && id !== "subtitles") || (ed.selection.kind === "zoom" && id !== "zoom"))) {
      ed.selection = null;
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
    if (!ed.project || signal.aborted) return;
    if (pressed !== null) {
      needsRender = true;
      return;
    }
    cancelAnimationFrame(pending);
    pending = 0;
    needsRender = false;
    onSelection();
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
      const firstSetting = block.nextElementSibling?.firstElementChild;
      if (firstSetting) reveal(panel.root, firstSetting);
      reveal(panel.root, on);
    }
    if (hasMoved && ed.tab === "trim" && ed.selection?.kind === "marker") {
      const list = panel.root.querySelector<HTMLElement>(".marker-list");
      const row = list?.querySelector<HTMLElement>('[data-selected="true"]');
      if (list && row) {
        reveal(list, row);
        reveal(panel.root, list);
      }
    }
    if (hasMoved && ed.tab === "audio") {
      panel.root.scrollTop = 0;
      if (activeLabel && ed.selection?.kind === "audio") {
        panel.root.querySelector<HTMLElement>(".range-controls input")?.focus({ preventScroll: true });
        return;
      }
    }
    if (activeLabel) {
      const again = panel.root.querySelector(`[aria-label="${CSS.escape(activeLabel)}"]`);
      if (again instanceof HTMLElement) again.focus();
    }
  }

  function sync(): void {
    const panel = panels[ed.tab];
    if ("sync" in panel) panel.sync();
  }
  return { side, renderPanel, setTab, sync, subtitles: panels.subtitles };
}
