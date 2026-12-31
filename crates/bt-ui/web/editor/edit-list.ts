import { button, elem, fmtTime, icon, iconButton, modal, type IconName } from "../dom.ts";
import type { Editor } from "./context.ts";
import { reveal } from "./reveal.ts";
import type { Selection } from "./host.ts";
import { trackName, visibleAudio } from "./audio-mix.ts";

type Entry = { at: number; name: string; symbol: IconName; target: Selection };
const PAGE = 50;
const RAIL_WIDTH = 288;

function entries(ed: Editor): Entry[] {
  const project = ed.project;
  if (!project) return [];
  const rows: Entry[] = [];
  for (const [index, marker] of project.markers.entries())
    rows.push({ at: marker.t, name: marker.label || `Marker ${index + 1}`, symbol: "marker", target: { kind: "marker", t: marker.t } });
  for (const time of project.splits) rows.push({ at: time, name: "Split", symbol: "split", target: { kind: "split", t: time } });
  for (const [index, cut] of project.cuts.entries())
    rows.push({ at: cut.start, name: `Cut to ${fmtTime(cut.end)}`, symbol: "scissors", target: { kind: "cut", index } });
  for (const key of project.zoom) rows.push({ at: key.t, name: `Zoom ${Math.round(100 / key.rect.w)}%`, symbol: "zoomIn", target: { kind: "zoom", t: key.t } });
  for (const layer of project.texts) {
    rows.push({
      at: layer.start,
      name: layer.text.trim() || (layer.subtitle ? "Subtitle" : "Text"),
      symbol: layer.subtitle ? "subtitles" : "text",
      target: { kind: "text", id: layer.id },
    });
  }
  const tracks = new Map(visibleAudio(project, ed.info).map((track) => [track.index, trackName(ed.info, track, track.index)]));
  for (const [index, range] of project.audio_ranges.entries()) {
    const name = tracks.get(range.track);
    if (!name) continue;
    const isMuted = range.volume === 0 && !range.fade_up && !range.fade_down;
    const effect = range.fade_down ? (range.fade_up ? "Dip" : "Fade out") : range.fade_up ? "Fade in" : isMuted ? "Mute" : `${Math.round(range.volume * 100)}%`;
    rows.push({ at: range.start, name: `${name} · ${effect}`, symbol: isMuted ? "mute" : "volume", target: { kind: "audio", index } });
  }
  return rows.sort((left, right) => left.at - right.at);
}

export function editList(ed: Editor, main: HTMLElement, side: HTMLElement, aspect: () => number) {
  const rail = elem("aside", { class: "edit-rail", style: { "--rail-width": `${RAIL_WIDTH}px` }, hidden: true, "aria-label": "Edits" });
  const trigger = iconButton("rows", "Edit list", { title: "Show edits in time order", hidden: true, onclick: toggle });
  const list = elem("div", { class: "edit-entries" });
  const section = elem("div", { class: "edit-list" }, list);
  const count = elem("span", { class: "num dim" });
  const close = iconButton("close", "Hide edit list", { cls: "quiet small", onclick: toggle });
  rail.append(elem("div", { class: "tool-heading" }, elem("h3", null, "Edits"), count, elem("div", { class: "spacer" }), close), section);
  main.prepend(rail);
  let dialog: HTMLDialogElement | null = null;
  let page = 0;
  let isClosed = false;
  let key = "";
  let active = "";
  let pending = 0;

  function canDock(): boolean {
    if (innerWidth < 2100 || innerWidth < innerHeight * 2) return false;
    const video = (main.clientHeight - 24) * aspect() + 24;
    return main.clientWidth - side.offsetWidth - video >= RAIL_WIDTH;
  }

  function jump(entry: Entry): void {
    dialog?.close();
    ed.pause();
    ed.select(entry.target);
    ed.seek(entry.at);
  }

  function draw(all: Entry[]): void {
    const sel = JSON.stringify(ed.selection);
    const current = all.findIndex((row) => JSON.stringify(row.target) === sel);
    if (current !== -1 && active !== sel) page = Math.floor(current / PAGE);
    active = sel;
    page = Math.max(0, Math.min(page, Math.ceil(all.length / PAGE) - 1));
    const first = page * PAGE;
    const rows = all.slice(first, first + PAGE);
    const stamp = JSON.stringify([first, all.length, rows]);
    if (key !== stamp) {
      key = stamp;
      const top = list.scrollTop;
      const buttons = rows.map((entry) => {
        const at = fmtTime(entry.at);
        return elem(
          "button",
          { type: "button", class: "edit-entry quiet", title: `${entry.name} at ${at}`, onclick: () => jump(entry) },
          icon(entry.symbol),
          elem("span", { class: "entry-name" }, entry.name),
          elem("span", { class: "num" }, at)
        );
      });
      list.replaceChildren(...buttons);
      list.scrollTop = top;
      count.textContent = String(all.length);
      section.querySelector(".edit-pages")?.remove();
      if (all.length > PAGE) {
        const turn = (delta: number) => {
          page += delta;
          draw(entries(ed));
          list.scrollTop = 0;
        };
        section.append(
          elem(
            "div",
            { class: "edit-pages" },
            iconButton("back", "Previous edits", { disabled: page === 0, onclick: () => turn(-1) }),
            elem("span", { class: "num" }, `${first + 1} to ${first + rows.length} of ${all.length}`),
            iconButton("forward", "Next edits", { disabled: first + PAGE >= all.length, onclick: () => turn(1) })
          )
        );
      }
    }
    const was = list.querySelector('[aria-current="true"]');
    const selected = list.children[current - first] ?? null;
    if (was !== selected) {
      was?.removeAttribute("aria-current");
      selected?.setAttribute("aria-current", "true");
      if (selected) reveal(list, selected);
    }
  }

  function sync(): void {
    const all = entries(ed);
    trigger.hidden = all.length === 0;
    const canShow = all.length > 0 && canDock() && !dialog;
    rail.hidden = !canShow || isClosed;
    trigger.setAttribute("aria-expanded", String(!!dialog || !rail.hidden));
    if (!rail.hidden || dialog) draw(all);
  }

  function schedule(): void {
    if (pending) return;
    pending = requestAnimationFrame(() => {
      pending = 0;
      sync();
    });
  }

  function toggle(): void {
    if (dialog) {
      dialog.close();
      return;
    }
    if (canDock()) {
      isClosed = !isClosed;
      sync();
      return;
    }
    ed.pause();
    dialog = modal({
      title: "Edits",
      wide: 460,
      body: section,
      foot: button("Close", { onclick: () => dialog?.close() }),
      onClose: () => {
        rail.append(section);
        dialog = null;
        sync();
      },
    });
    sync();
    list.querySelector<HTMLElement>('[aria-current="true"],button')?.focus();
  }

  const resize = new ResizeObserver(schedule);
  resize.observe(main);
  resize.observe(document.documentElement);
  return {
    trigger,
    schedule,
    destroy: () => {
      resize.disconnect();
      cancelAnimationFrame(pending);
      dialog?.close();
    },
  };
}
