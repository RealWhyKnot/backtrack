import { elem, button, fmtDay, dayKey } from "../dom.ts";
import type { Clip } from "../shapes.ts";
import type { LibraryState } from "./state.ts";

const GAP = 16;
const MIN_CARD = 248;
const MAX_LEAD_WIDTH = 672;
const MAX_COLUMNS = 8;
const OVERSCAN = 600;
const MORE_HEIGHT = 66;

export function groupCount(count: number): string {
  return count === 1 ? "1 clip" : `${count} clips`;
}

export type Layout = "grid" | "list";

export function readLayout(): Layout {
  try {
    return localStorage.getItem("library-layout") === "list" ? "list" : "grid";
  } catch {
    return "grid";
  }
}

type Group = { key: string; title: string | null; clips: Clip[] };

function grouped(clips: Clip[], sort: string): Group[] {
  const isByDate = sort === "newest" || sort === "oldest";
  if (!isByDate) return [{ key: "all", title: null, clips }];
  const groups: Group[] = [];
  for (const clip of clips) {
    const key = dayKey(clip.created);
    let game = groups[groups.length - 1];
    if (game?.key !== key) {
      game = { key, title: fmtDay(clip.created), clips: [] };
      groups.push(game);
    }
    game.clips.push(clip);
  }
  return groups;
}

type RowBase = { top: number; h: number; head: number; next: number };
type HeadRow = RowBase & { kind: "head"; title: string; n: number };
type CardsRow = RowBase & { kind: "cards"; start: number; n: number };
type Row = HeadRow | CardsRow;

export type GridOptions = {
  state: LibraryState;
  card: (clip: Clip, index: number, isSingle?: boolean) => HTMLElement;
  empty: () => HTMLElement;
  more: () => void;
  release: (el: HTMLElement) => void;
  rendered: () => void;
};

export type ClipGrid = {
  scroller: HTMLDivElement;
  list: HTMLDivElement;
  render: () => void;
  setLayout: (mode: Layout) => void;
  layout: () => void;
  paint: () => void;
  focusIndex: (index: number) => void;
  focusVertical: (index: number, dir: number) => void;
  focusedClipId: () => number | null;
  cleanup: () => void;
};

export function clipGrid({ state, card, empty, more, release, rendered }: GridOptions): ClipGrid {
  const pinTitle = elem("h2");
  const pinCount = elem("span");
  const pinHead = elem("div", { class: "group-head" }, pinTitle, pinCount);
  const pin = elem("div", { class: "pin", "aria-hidden": "true", hidden: true }, pinHead);
  const list = elem("div", { class: "vlist", role: "list", "aria-label": "Clips" });
  const moreRow = elem(
    "div",
    { class: "more vrow", hidden: true },
    button("Show more", {
      onclick: () => {
        more();
      },
    })
  );
  const space = elem("div", { class: "vspace" }, list, moreRow);
  const scroller = elem("div", { class: "lib-scroll", tabindex: "-1", "data-focus-home": "" }, pin, space);

  let rows: Row[] = [];
  let gap = GAP;
  let clipRow: (number | undefined)[] = [];
  let total = 0;
  let cols = 1;
  let cardH = 0;
  let headH = 0;
  let measuredWidth = -1;
  let gen = 0;
  let keepRow = -1;
  let pinned = -1;
  let pinPush = 0;
  let listStart = 0;
  let frame = 0;
  let emptyEl: HTMLElement | null = null;
  const shown = new Map<number, { key: string; el: HTMLElement }>();

  function rowOf(index: number): Row {
    const row = rows[index];
    if (!row) throw new RangeError(`no row ${index}`);
    return row;
  }

  function measure(): void {
    const width = space.clientWidth;
    measuredWidth = width;
    const isList = scroller.dataset["layout"] === "list";
    gap = isList ? 4 : GAP;
    cols = isList ? 1 : Math.min(MAX_COLUMNS, Math.max(1, Math.floor((width + GAP) / (MIN_CARD + GAP))));
    const first = state.clips[0];
    if (!first) return;
    const cardEl = card(first, -1);
    const headEl = elem("div", { class: "group-head" }, elem("h2", null, "Today"), elem("span", null, "1 clip"));
    const probe = elem("div", { class: "probe", style: { "--probe-width": `${(width - (cols - 1) * GAP) / cols}px` } }, cardEl, headEl);
    space.append(probe);
    cardH = cardEl.getBoundingClientRect().height;
    headH = headEl.getBoundingClientRect().height;
    probe.remove();
  }

  function leadColumns(start: number, count: number): number {
    if (start !== 0 || state.sort !== "newest") return cols;
    if (count === 1) return 1;
    return Math.max(count, Math.ceil((measuredWidth + GAP) / (MAX_LEAD_WIDTH + GAP)));
  }

  function layout(): void {
    rows = [];
    clipRow = new Array<number | undefined>(state.clips.length);
    let posY = 0;
    let index = 0;
    for (const game of grouped(state.clips, state.sort)) {
      let head = -1;
      if (game.title !== null) {
        head = rows.length;
        rows.push({ kind: "head", top: posY, h: headH, head, next: -1, title: game.title, n: game.clips.length });
        posY += headH;
      } else {
        posY += GAP;
      }
      for (let idx = 0; idx < game.clips.length; idx += cols) {
        if (idx) posY += gap;
        const count = Math.min(cols, game.clips.length - idx);
        for (let key = 0; key < count; key++) clipRow[index + idx + key] = rows.length;
        const columns = leadColumns(index + idx, count);
        const extraWidth = (measuredWidth + GAP) * (1 / columns - 1 / cols);
        const height = columns > 1 ? cardH + (extraWidth * 9) / 16 : cardH;
        rows.push({ kind: "cards", top: posY, h: height, head, next: -1, start: index + idx, n: count });
        posY += height;
      }
      index += game.clips.length;
    }
    let next = -1;
    for (let index = rows.length - 1; index >= 0; index--) {
      rowOf(index).next = next;
      if (rowOf(index).kind === "head") next = index;
    }
    moreRow.hidden = !state.hasMore;
    moreRow.style.setProperty("--row-top", `${posY}px`);
    if (state.hasMore) posY += MORE_HEIGHT;
    total = posY;
    space.style.setProperty("--space-height", `${total}px`);
    pinned = -1;
  }

  function rowKey(index: number): string {
    const row = rowOf(index);
    return `${gen}:${row.kind}:${row.kind === "cards" ? row.start : index}:${row.n}`;
  }

  function rowAt(posY: number): number {
    let lo = 0;
    let hi = rows.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (rowOf(mid).top <= posY) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  }

  function schedule(): void {
    if (!frame) frame = requestAnimationFrame(paint);
  }

  function paint(): void {
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
    if (!rows.length) return;
    const top = scroller.scrollTop;
    const view = scroller.clientHeight;
    const first = rowAt(top - OVERSCAN);
    const second = rowAt(top + view + OVERSCAN);
    let refocus = -1;
    for (const [index, item] of shown) {
      const isStale = index >= rows.length || item.key !== rowKey(index);
      if (isStale || ((index < first || index > second) && index !== keepRow)) {
        const active = document.activeElement;
        if (active && item.el.contains(active)) {
          const el = active.closest<HTMLElement>(".card");
          if (el) refocus = Number(el.dataset["index"]);
        }
        dropRow(item.el);
        shown.delete(index);
      }
    }
    for (let index = first; index <= second; index++) if (!shown.has(index)) addRow(index);
    if (keepRow >= 0 && keepRow < rows.length && !shown.has(keepRow)) addRow(keepRow);
    if (refocus >= 0) cardAt(refocus)?.focus({ preventScroll: true });
    pinUpdate(top);
    if (state.hasMore && !state.isLoading && top + view > total - view * 2) more();
  }

  function addRow(index: number): void {
    const row = rowOf(index);
    let el: HTMLDivElement;
    if (row.kind === "head") {
      el = elem("div", { class: "group-head vrow", "aria-hidden": "true" }, elem("h2", null, row.title), elem("span", null, groupCount(row.n)));
    } else {
      el = elem("div", { class: "cards vrow", role: "none" });
      const columns = leadColumns(row.start, row.n);
      if (columns < cols) el.classList.add(columns === 1 ? "solo" : "wide");
      el.style.setProperty("--cols", String(columns));
      for (let key = 0; key < row.n; key++) {
        const clip = state.clips[row.start + key];
        if (clip) el.append(card(clip, row.start + key, columns === 1 && cols > 1));
      }
    }
    el.style.setProperty("--row-top", `${row.top}px`);
    el.style.setProperty("--row-height", `${row.h}px`);
    el.dataset["row"] = String(index);
    let after: HTMLElement | null = null;
    let best = Infinity;
    for (const [inner, item] of shown) {
      if (inner > index && inner < best) {
        best = inner;
        after = item.el;
      }
    }
    list.insertBefore(el, after);
    shown.set(index, { key: rowKey(index), el });
  }

  function dropRow(el: HTMLElement): void {
    release(el);
    el.remove();
  }

  function pinUpdate(top: number): void {
    const row = rowOf(rowAt(top));
    const head = row.head;
    const headRow = head < 0 ? undefined : rows[head];
    if (headRow?.kind !== "head" || headRow.top >= top) {
      if (!pin.hidden) pin.hidden = true;
      pinned = -1;
      clipList(0);
      return;
    }
    if (pin.hidden) pin.hidden = false;
    if (pinned !== head) {
      pinned = head;
      pinTitle.textContent = headRow.title;
      pinCount.textContent = groupCount(headRow.n);
    }
    const push = row.next >= 0 ? Math.min(0, rowOf(row.next).top - top - headH) : 0;
    if (push !== pinPush) {
      pinPush = push;
      if (push) pinHead.style.setProperty("--pin-shift", `translateY(${push}px)`);
      else pinHead.style.removeProperty("--pin-shift");
    }
    clipList(Math.min(total, top + headH + push));
  }

  function clipList(start: number): void {
    if (start === listStart) return;
    listStart = start;
    list.style.setProperty("--list-start", `${start}px`);
  }

  function cardAt(index: number): HTMLElement | null {
    const res = clipRow[index];
    if (res === undefined) return null;
    const item = shown.get(res);
    const row = rows[res];
    if (!item || row?.kind !== "cards") return null;
    const el = item.el.children[index - row.start];
    return el instanceof HTMLElement ? el : null;
  }

  function focusIndex(index: number): void {
    if (index < 0 || index >= state.clips.length) return;
    const res = clipRow[index];
    if (res === undefined) return;
    const row = rowOf(res);
    const cover = row.head >= 0 ? headH : 0;
    const top = scroller.scrollTop;
    const view = scroller.clientHeight;
    if (row.top - cover < top) scroller.scrollTop = row.top - cover;
    else if (row.top + row.h > top + view) scroller.scrollTop = row.top + row.h + GAP - view;
    keepRow = res;
    paint();
    cardAt(index)?.focus({ preventScroll: true });
  }

  function focusVertical(index: number, dir: number): void {
    const res = clipRow[index];
    if (res === undefined) return;
    const current = rowOf(res);
    if (current.kind !== "cards") return;
    const col = index - current.start;
    let inner = res + dir;
    while (inner >= 0 && inner < rows.length && rowOf(inner).kind !== "cards") inner += dir;
    if (inner < 0 || inner >= rows.length) return;
    const target = rowOf(inner);
    if (target.kind !== "cards") return;
    focusIndex(target.start + Math.min(col, target.n - 1));
  }

  function focusedClipId(): number | null {
    const el = document.activeElement;
    const cardEl = el && list.contains(el) ? el.closest<HTMLElement>(".card") : null;
    return cardEl ? Number(cardEl.dataset["id"]) : null;
  }

  function render(): void {
    gen++;
    for (const item of shown.values()) dropRow(item.el);
    shown.clear();
    keepRow = -1;
    scroller.classList.toggle("selecting", state.selected.size > 0);
    if (emptyEl) {
      emptyEl.remove();
      emptyEl = null;
    }
    if (!state.clips.length) {
      rows = [];
      clipRow = [];
      total = 0;
      space.hidden = true;
      pin.hidden = true;
      emptyEl = empty();
      scroller.append(emptyEl);
      rendered();
      return;
    }
    space.hidden = false;
    measure();
    layout();
    paint();
    rendered();
  }

  function setLayout(mode: Layout): void {
    const header = rows[0]?.kind === "head" ? headH : 0;
    const first = rowAt(scroller.scrollTop + header);
    const row = rows[rows[first]?.kind === "head" ? first + 1 : first];
    const anchor = row?.kind === "cards" ? row.start : 0;
    scroller.dataset["layout"] = mode;
    if (state.clips.length) {
      render();
      const index = clipRow[anchor];
      if (index !== undefined) scroller.scrollTop = Math.max(0, rowOf(index).top - (rowOf(index).head >= 0 ? headH : 0));
      paint();
    }
    try {
      localStorage.setItem("library-layout", mode);
    } catch {
      return;
    }
  }

  scroller.addEventListener("scroll", schedule, { passive: true });
  scroller.addEventListener("focusin", (event) => {
    const target = event.target;
    const rowEl = target instanceof Element ? target.closest<HTMLElement>(".vrow") : null;
    keepRow = rowEl && list.contains(rowEl) ? Number(rowEl.dataset["row"]) : -1;
  });
  scroller.addEventListener("focusout", (event) => {
    if (!(event.relatedTarget instanceof Node) || !list.contains(event.relatedTarget)) keepRow = -1;
  });
  const resize = new ResizeObserver(() => {
    if (!state.clips.length) return;
    if (space.clientWidth !== measuredWidth) {
      const id = focusedClipId();
      render();
      if (id !== null) focusIndex(state.clips.findIndex((clip) => clip.id === id));
    } else {
      schedule();
    }
  });
  resize.observe(scroller);

  return {
    scroller,
    list,
    render,
    setLayout,
    layout,
    paint,
    focusIndex,
    focusVertical,
    focusedClipId,
    cleanup() {
      for (const item of shown.values()) release(item.el);
      resize.disconnect();
      if (frame) cancelAnimationFrame(frame);
    },
  };
}
