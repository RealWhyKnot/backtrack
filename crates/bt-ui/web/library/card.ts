import { api } from "../api.ts";
import { elem, clear, button, icon, iconButton, toast, fmtDuration, fmtBytes, fmtDay, fmtClock, stem, codecName } from "../dom.ts";
import { openInEditor } from "../app.ts";
import { isClipResponse, type Clip } from "../shapes.ts";
import { fire, messageOf, type LibraryState } from "./state.ts";
import type { ClipMenu } from "./actions.ts";
import type { ClipSkimmer } from "./skim.ts";
import { clipThumb, type ThumbLoader } from "./thumbs.ts";

export type CardContext = {
  state: LibraryState;
  thumbs: ThumbLoader;
  menu: ClipMenu;
  skim: ClipSkimmer;
  toggleSelect: (id: number, isOn: boolean, isRange: boolean) => void;
  setFavorite: (clip: Clip, isFavorite: boolean) => void;
  reveal: (clip: Clip) => void;
  remove: (ids: number[]) => void;
  focusIndex: (index: number) => void;
  focusVertical: (index: number, dir: number) => void;
  finishRename: (hasChanged: boolean) => void;
};

function subline(clip: Clip): string {
  const parts = [clip.game || "Desktop", fmtClock(clip.created)];
  if (clip.facts.codec) parts.push(codecName(clip.facts.codec));
  if (clip.size) parts.push(fmtBytes(clip.size));
  return parts.join(" · ");
}

export function paintStar(star: HTMLElement, clip: Clip, state: LibraryState | null): void {
  const label = clip.favorite ? "Remove from favorites" : "Add to favorites";
  const isBusy = !!state && state.starring.has(clip.id);
  if (isBusy) star.setAttribute("aria-disabled", "true");
  else star.removeAttribute("aria-disabled");
  star.title = label;
  star.setAttribute("aria-label", label);
  star.setAttribute("aria-pressed", String(clip.favorite));
}

export function clipCard(clip: Clip, index: number, ctx: CardContext, isSingle = false): HTMLElement {
  const { state } = ctx;
  const isProbe = index < 0;
  const isSelected = state.selected.has(clip.id);
  const { thumb, img, format } = clipThumb(clip);
  const pick = elem(
    "label",
    { class: "pick", title: "Select", onclick: (event) => event.stopPropagation() },
    elem("input", {
      type: "checkbox",
      checked: isSelected,
      "aria-label": `Select ${clip.title || stem(clip.path)}`,
      onclick: (event) => {
        if (event.target instanceof HTMLInputElement) ctx.toggleSelect(clip.id, event.target.checked, event.shiftKey);
      },
    })
  );
  const star = elem(
    "button",
    {
      type: "button",
      class: "star",
      onclick: (event) => {
        event.stopPropagation();
        ctx.setFavorite(clip, !clip.favorite);
      },
    },
    icon("star")
  );
  paintStar(star, clip, state);
  const title = elem("div", { class: "title", title: clip.path }, clip.title || stem(clip.path));
  const subId = isProbe ? null : `clip-sub-${clip.id}`;
  const line = [clip.game || "Desktop", fmtClock(clip.created)].join(" · ");
  const facts = [subline(clip), format].filter(Boolean).join(" · ");
  const meta = elem(
    "div",
    { class: "meta" },
    title,
    elem(
      "div",
      { class: "sub", id: subId, title: facts },
      elem("span", { class: "sr" }, `${fmtDay(clip.created)}, ${facts}`),
      elem("span", { "aria-hidden": "true" }, line)
    )
  );
  const detail = elem(
    "div",
    { class: "clip-details num" },
    elem("span", null, format),
    elem("span", null, clip.facts.codec ? codecName(clip.facts.codec) : ""),
    elem("span", null, clip.size ? fmtBytes(clip.size) : "")
  );
  const more = iconButton("more", "Clip actions", {
    cls: "quiet clip-more",
    "aria-haspopup": "menu",
    "aria-expanded": "false",
    onclick: (event) => {
      event.stopPropagation();
      showMenu();
    },
    onkeydown: (event) => {
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      event.preventDefault();
      showMenu(event.key === "ArrowUp");
    },
  });
  function showMenu(isFromEnd = false): void {
    ctx.skim.stop();
    ctx.menu.show(
      more,
      [
        { label: "Edit", icon: "scissors", disabled: clip.missing, run: () => openInEditor(clip.path) },
        { label: "Show in folder", icon: "folder", disabled: clip.missing, run: () => ctx.reveal(clip) },
        { label: "Rename", icon: "edit", run: () => startRename(ctx, clip, title) },
        { label: "Delete", icon: "trash", run: () => ctx.remove([clip.id]) },
      ],
      isFromEnd
    );
  }
  const el = elem(
    "div",
    {
      class: "card" + (isSelected ? " sel" : "") + (clip.missing ? " missing" : ""),
      role: isProbe ? null : "listitem",
      tabindex: isProbe ? null : "0",
      "aria-label": `${clip.title || stem(clip.path)}, ${fmtDuration(clip.facts.duration)}`,
      "aria-describedby": subId,
      "aria-posinset": isProbe ? null : String(index + 1),
      "aria-setsize": isProbe ? null : String(state.hasMore ? -1 : state.clips.length),
      dataset: { id: String(clip.id), index: String(index) },
    },
    pick,
    thumb,
    meta,
    detail,
    isSingle && !clip.missing
      ? button(
          "Edit clip",
          {
            cls: "edit-clip",
            onclick: (event) => {
              event.stopPropagation();
              openInEditor(clip.path);
            },
          },
          "scissors"
        )
      : null,
    star,
    more
  );
  if (isProbe) return el;
  if (!clip.missing) {
    thumb.addEventListener("pointermove", (event) => {
      if (!state.selected.size && state.renaming === null) ctx.skim.move(thumb, event, clip.id);
    });
    thumb.addEventListener("pointerleave", () => ctx.skim.stop(thumb));
  }
  el.addEventListener("contextmenu", (event) => {
    if (event.target instanceof HTMLInputElement) return;
    event.preventDefault();
    showMenu();
  });
  el.addEventListener("click", (event) => {
    if (event.ctrlKey || event.metaKey) ctx.toggleSelect(clip.id, !state.selected.has(clip.id), false);
    else if (event.shiftKey) ctx.toggleSelect(clip.id, true, true);
    else if (state.selected.size) ctx.toggleSelect(clip.id, !state.selected.has(clip.id), false);
    else if (!clip.missing && state.renaming !== clip.id) openInEditor(clip.path);
  });
  el.addEventListener("keydown", (event) => {
    if (event.target !== el) return;
    const key = event.key;
    if (key === "Enter" && !clip.missing && state.renaming !== clip.id) openInEditor(clip.path);
    else if (key === "F2") {
      event.preventDefault();
      startRename(ctx, clip, title);
    } else if (key === "Delete") {
      event.preventDefault();
      ctx.remove(state.selected.size ? [...state.selected] : [clip.id]);
    } else if (key === " ") {
      event.preventDefault();
      ctx.toggleSelect(clip.id, !state.selected.has(clip.id), event.shiftKey);
    } else if (key === "ArrowRight") {
      event.preventDefault();
      ctx.focusIndex(index + 1);
    } else if (key === "ArrowLeft") {
      event.preventDefault();
      ctx.focusIndex(index - 1);
    } else if (key === "ArrowDown") {
      event.preventDefault();
      ctx.focusVertical(index, 1);
    } else if (key === "ArrowUp") {
      event.preventDefault();
      ctx.focusVertical(index, -1);
    } else if (key === "Home") {
      event.preventDefault();
      ctx.focusIndex(0);
    } else if (key === "End") {
      event.preventDefault();
      ctx.focusIndex(state.clips.length - 1);
    }
  });
  ctx.thumbs.watch(thumb, clip, img);
  return el;
}

function startRename({ state, finishRename }: CardContext, clip: Clip, titleEl: HTMLElement): void {
  if (state.renaming !== null) return;
  state.renaming = clip.id;
  const old = clip.title || stem(clip.path);
  const input = elem("input", { type: "text", value: old, "aria-label": "Clip name", maxlength: "200" });
  clear(titleEl);
  titleEl.append(input);
  input.focus();
  input.select();
  let isDone = false;
  const finish = async (isSaving: boolean): Promise<void> => {
    if (isDone) return;
    isDone = true;
    const name = input.value.trim();
    let hasChanged = false;
    try {
      if (isSaving && name && name !== old) {
        input.readOnly = true;
        const entry = await api.post(`/api/clips/${clip.id}/rename`, { title: name }, isClipResponse);
        Object.assign(clip, entry.clip);
        hasChanged = true;
        titleEl.title = clip.path;
        const card = titleEl.closest(".card");
        const label = clip.title || stem(clip.path);
        card?.setAttribute("aria-label", `${label}, ${fmtDuration(clip.facts.duration)}`);
        card?.querySelector(".pick input")?.setAttribute("aria-label", `Select ${label}`);
      }
    } catch (err) {
      toast(messageOf(err), { bad: true });
    } finally {
      const card = document.activeElement === input ? titleEl.closest<HTMLElement>(".card") : null;
      titleEl.textContent = clip.title || stem(clip.path);
      state.renaming = null;
      card?.focus();
      finishRename(hasChanged);
    }
  };
  input.addEventListener("click", (event) => {
    event.stopPropagation();
  });
  input.addEventListener("keydown", (event) => {
    event.stopPropagation();
    if (event.key === "Enter") fire(finish(true));
    else if (event.key === "Escape") fire(finish(false));
  });
  input.addEventListener("blur", () => {
    fire(finish(true));
  });
}
