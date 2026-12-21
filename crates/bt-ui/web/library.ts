import { api, on, query, loadSettings } from "./api.ts";
import { elem, clear, icon, button, iconButton, select, toast, confirmBox, debounce, fmtDuration, stem, inEditable } from "./dom.ts";
import { openFileDialog, go } from "./app.ts";
import { openImport } from "./import.ts";
import { clipGrid, readLayout, type Layout } from "./library/grid.ts";
import { ClipMenu } from "./library/actions.ts";
import { ClipSkimmer } from "./library/skim.ts";
import { emptyArt } from "./library/empty-art.ts";
import { clipCard, paintStar, type CardContext } from "./library/card.ts";
import { thumbLoader } from "./library/thumbs.ts";
import { SORTS, fire, isSort, messageOf, type LibraryState, type Sort } from "./library/state.ts";
import { isClipResponse, isClipsResponse, isDeleteManyResponse, isGamesResponse, type Clip, type ClipsResponse } from "./shapes.ts";

const PAGE_SIZE = 120;
const FETCH_MAX = 1000;

const remembered: { search: string; game: string; isFavoritesOnly: boolean; sort: Sort } = { search: "", game: "", isFavoritesOnly: false, sort: "newest" };

export type LibraryPage = { cleanup: () => void };

export async function mount(root: HTMLElement): Promise<LibraryPage> {
  const state: LibraryState = {
    ...remembered,
    clips: [],
    hasMore: false,
    selected: new Set(),
    starring: new Set(),
    anchor: null,
    renaming: null,
    isLoading: false,
    total: null,
  };
  const offs: (() => void)[] = [];
  let isAlive = true;

  const searchInput = elem("input", {
    type: "search",
    placeholder: "Search clips",
    "aria-label": "Search clips",
    maxlength: "200",
    value: state.search,
    title: state.search,
  });
  const gameSelect = select(
    [{ value: "", label: "All games" }],
    "",
    (value) => {
      state.game = value;
      fire(reload());
    },
    { "aria-label": "Game" }
  );
  const favButton = button(
    "Favorites",
    {
      title: "Favorites",
      "aria-label": "Favorites",
      "aria-pressed": String(state.isFavoritesOnly),
      onclick: () => {
        state.isFavoritesOnly = !state.isFavoritesOnly;
        favButton.setAttribute("aria-pressed", String(state.isFavoritesOnly));
        fire(reload());
      },
    },
    "star"
  );
  const sortSelect = select(
    SORTS,
    state.sort,
    (value) => {
      if (isSort(value)) state.sort = value;
      fire(reload());
    },
    { "aria-label": "Sort" }
  );
  const countText = elem("span", { class: "dim num", role: "status" });
  const menu = new ClipMenu(resumeReload);
  const skim = new ClipSkimmer();
  const initialLayout = readLayout();
  const tiles = iconButton("grid", "Grid view", { "aria-pressed": String(initialLayout === "grid"), onclick: () => switchLayout("grid") });
  const rows = iconButton("rows", "List view", { "aria-pressed": String(initialLayout === "list"), onclick: () => switchLayout("list") });
  function switchLayout(mode: Layout): void {
    if (grid.scroller.dataset["layout"] === mode) return;
    grid.setLayout(mode);
    tiles.setAttribute("aria-pressed", String(mode === "grid"));
    rows.setAttribute("aria-pressed", String(mode === "list"));
  }
  const bar = elem(
    "div",
    { class: "lib-bar" },
    countText,
    elem("div", { class: "search" }, icon("search"), searchInput),
    gameSelect,
    favButton,
    sortSelect,
    elem("div", { class: "view-options seg", role: "group", "aria-label": "Library view" }, tiles, rows),
    button(
      "Import videos",
      {
        cls: "lib-import",
        onclick: () => openImport(),
        "aria-label": "Import videos",
        title: "Bring in videos from ShadowPlay, OBS, Medal or another recorder",
      },
      "importVideo"
    )
  );
  const selbar = elem("div", { class: "selbar", hidden: true });
  const grid = clipGrid({
    state,
    card: (clip, index, isSingle) => clipCard(clip, index, cardContext, isSingle),
    empty: emptyState,
    more: () => {
      fire(loadMore());
    },
    release: (el) => {
      menu.release(el);
      skim.stop(el);
      for (const thumb of el.querySelectorAll(".thumb")) thumbs.release(thumb);
    },
    rendered: () => {
      updateCount();
      updateSelbar();
    },
  });
  grid.scroller.dataset["layout"] = initialLayout;
  const thumbs = thumbLoader(grid.scroller);
  const cardContext: CardContext = {
    state,
    thumbs,
    menu,
    skim,
    toggleSelect,
    setFavorite: (clip, isFavorite) => {
      fire(setFavorite(clip, isFavorite));
    },
    reveal: (clip) => {
      fire(reveal(clip));
    },
    remove: (ids) => {
      fire(remove(ids));
    },
    focusIndex: (index) => {
      grid.focusIndex(index);
    },
    focusVertical: (index, dir) => {
      grid.focusVertical(index, dir);
    },
    finishRename,
  };
  root.append(bar, grid.scroller, selbar);
  root.classList.add("lib-page");

  const searchLater = debounce(() => {
    state.search = searchInput.value;
    fire(reload());
  }, 220);
  searchInput.addEventListener("input", () => {
    searchInput.title = searchInput.value;
    searchLater();
  });

  let gamesToken = 0;
  async function loadGames(): Promise<void> {
    const token = ++gamesToken;
    try {
      const res = await api.get("/api/games", isGamesResponse);
      if (!isAlive || token !== gamesToken) return;
      const value = state.game;
      clear(gameSelect);
      gameSelect.append(elem("option", { value: "" }, "All games"));
      for (const entry of res.games) gameSelect.append(elem("option", { value: entry.game }, `${entry.game || "Desktop"} (${entry.clips})`));
      if (value && !res.games.some((game) => game.game === value)) gameSelect.append(elem("option", { value }, value));
      gameSelect.value = value;
      state.total = res.games.reduce((count, game) => count + game.clips, 0);
    } catch (err) {
      if (isAlive && token === gamesToken) toast(messageOf(err), { bad: true });
    }
  }

  function fetchPage(offset: number, limit = PAGE_SIZE): Promise<ClipsResponse> {
    return api.get(
      "/api/clips" + query({ search: state.search, game: state.game, favorites: state.isFavoritesOnly, sort: state.sort, limit, offset }),
      isClipsResponse
    );
  }

  let reloadToken = 0;
  let isMoreBusy = false;
  let renameRevision = 0;
  let shouldKeepDeferredPosition: boolean | null = null;

  function finishRename(hasChanged: boolean): void {
    if (hasChanged) renameRevision++;
    resumeReload();
  }

  function resumeReload(): void {
    if (!isAlive || shouldKeepDeferredPosition === null || state.renaming !== null || menu.isOpen) return;
    const isKeeping = shouldKeepDeferredPosition;
    shouldKeepDeferredPosition = null;
    fire(reload(isKeeping));
  }

  async function reload(isKeeping = false): Promise<void> {
    Object.assign(remembered, { search: state.search, game: state.game, isFavoritesOnly: state.isFavoritesOnly, sort: state.sort });
    const token = ++reloadToken;
    const revision = renameRevision;
    const want = isKeeping ? Math.max(PAGE_SIZE, state.clips.length) : PAGE_SIZE;
    state.isLoading = true;
    try {
      let clips: Clip[] = [];
      let hasMore = true;
      while (hasMore && clips.length < want) {
        const page = await fetchPage(clips.length, Math.min(FETCH_MAX, want - clips.length));
        if (!isAlive || token !== reloadToken) return;
        clips = clips.concat(page.clips);
        hasMore = page.more;
        if (!page.clips.length) break;
      }
      if (state.renaming !== null || menu.isOpen) {
        shouldKeepDeferredPosition = isKeeping && (shouldKeepDeferredPosition ?? true);
        return;
      }
      if (revision !== renameRevision) {
        await reload(isKeeping);
        return;
      }
      const top = grid.scroller.scrollTop;
      const focusId = isKeeping ? grid.focusedClipId() : null;
      const isOnMenu = document.activeElement?.matches(".clip-more");
      state.clips = clips;
      state.hasMore = hasMore;
      const ids = new Set(clips.map((clip) => clip.id));
      for (const id of [...state.selected]) if (!ids.has(id)) state.selected.delete(id);
      grid.render();
      grid.scroller.scrollTop = isKeeping ? top : 0;
      grid.paint();
      if (focusId !== null) {
        const index = state.clips.findIndex((clip) => clip.id === focusId);
        if (index >= 0) {
          grid.focusIndex(index);
          if (isOnMenu) grid.list.querySelector<HTMLButtonElement>(`.card[data-id="${focusId}"] .clip-more`)?.focus({ preventScroll: true });
        }
      }
    } catch (err) {
      if (token === reloadToken) toast(messageOf(err), { bad: true });
    } finally {
      if (token === reloadToken) state.isLoading = false;
    }
  }

  function appendClips(page: ClipsResponse): void {
    state.clips = state.clips.concat(page.clips);
    state.hasMore = page.more && page.clips.length > 0;
    updateCount();
    grid.layout();
    if (!state.hasMore) for (const el of grid.list.querySelectorAll(".card")) el.setAttribute("aria-setsize", String(state.clips.length));
    grid.paint();
  }

  async function loadMore(): Promise<void> {
    if (isMoreBusy || state.isLoading || !state.hasMore) return;
    isMoreBusy = true;
    const token = reloadToken;
    try {
      const clip = await fetchPage(state.clips.length);
      if (!isAlive || token !== reloadToken) return;
      appendClips(clip);
    } catch (err) {
      toast(messageOf(err), { bad: true });
    } finally {
      isMoreBusy = false;
    }
  }

  async function selectAll(): Promise<void> {
    if (isMoreBusy || state.isLoading || !state.clips.length) return;
    isMoreBusy = true;
    const token = reloadToken;
    try {
      while (state.hasMore) {
        const clip = await fetchPage(state.clips.length, FETCH_MAX);
        if (!isAlive || token !== reloadToken) return;
        appendClips(clip);
      }
    } catch (err) {
      toast(messageOf(err), { bad: true });
      return;
    } finally {
      isMoreBusy = false;
    }
    state.clips.forEach((clip) => state.selected.add(clip.id));
    const first = state.clips[0];
    if (first) toggleSelect(first.id, true, false);
  }

  function updateCount(): void {
    countText.textContent = state.clips.length
      ? state.hasMore
        ? `${state.clips.length}+ clips`
        : state.clips.length === 1
          ? "1 clip"
          : `${state.clips.length} clips`
      : "";
  }

  function emptyState(): HTMLElement {
    const isFiltered = state.search || state.game || state.isFavoritesOnly;
    if (isFiltered) {
      return elem(
        "div",
        { class: "empty lib-empty" },
        emptyArt("search"),
        elem("h2", null, "Nothing matches"),
        button("Clear filters", {
          cls: "primary",
          onclick: () => {
            state.search = "";
            state.game = "";
            state.isFavoritesOnly = false;
            searchInput.value = "";
            searchInput.title = "";
            gameSelect.value = "";
            favButton.setAttribute("aria-pressed", "false");
            fire(reload());
          },
        })
      );
    }
    const hint = elem("p", null, "Clips you save show up here.");
    fire(
      loadSettings().then((settings) => {
        const cfg = settings.settings;
        const key = cfg.hotkeys.save_clip;
        if (key) hint.replaceChildren(elem("kbd", null, key), " saves the last ", fmtDuration(cfg.buffer.seconds), " in game.");
        else hint.textContent = "Clips you save show up here.";
      })
    );
    return elem(
      "div",
      { class: "empty lib-empty" },
      emptyArt("replay"),
      elem("h2", null, "No clips yet"),
      hint,
      elem(
        "div",
        { class: "empty-actions" },
        button(
          "Import videos",
          {
            cls: "primary",
            onclick: () => {
              openImport();
            },
          },
          "importVideo"
        ),
        button(
          "Open file",
          {
            onclick: () => {
              fire(openFileDialog());
            },
          },
          "open"
        ),
        button("Settings", {
          onclick: () => {
            go("settings");
          },
        })
      )
    );
  }

  function toggleSelect(id: number, isOn: boolean, isRange: boolean): void {
    skim.stop();
    if (isRange && state.anchor !== null) {
      const ids = state.clips.map((clip) => clip.id);
      const first = ids.indexOf(state.anchor);
      const second = ids.indexOf(id);
      if (first >= 0 && second >= 0) {
        for (let index = Math.min(first, second); index <= Math.max(first, second); index++) {
          const rangeId = ids[index];
          if (rangeId !== undefined) state.selected.add(rangeId);
        }
      }
    } else if (isOn) state.selected.add(id);
    else state.selected.delete(id);
    state.anchor = id;
    for (const el of grid.list.querySelectorAll<HTMLElement>(".card")) {
      const isSelected = state.selected.has(Number(el.dataset["id"]));
      el.classList.toggle("sel", isSelected);
      const box = el.querySelector(".pick input");
      if (box instanceof HTMLInputElement) box.checked = isSelected;
    }
    grid.scroller.classList.toggle("selecting", state.selected.size > 0);
    updateSelbar();
  }

  function updateSelbar(): void {
    const count = state.selected.size;
    selbar.hidden = count === 0;
    if (!count) return;
    clear(selbar);
    selbar.append(
      elem("span", { class: "num sel-count" }, count === 1 ? "1 clip selected" : `${count} clips selected`),
      button("Select all", {
        cls: "small",
        onclick: () => {
          fire(selectAll());
        },
      }),
      button(
        "Delete",
        {
          cls: "small danger",
          onclick: () => {
            fire(remove([...state.selected]));
          },
        },
        "trash"
      ),
      button("Clear", {
        cls: "small quiet",
        onclick: () => {
          state.selected.clear();
          toggleSelect(-1, false, false);
        },
      })
    );
  }

  async function setFavorite(clip: Clip, isFavorite: boolean): Promise<void> {
    if (state.starring.has(clip.id)) return;
    state.starring.add(clip.id);
    const paint = (): void => {
      for (const star of grid.list.querySelectorAll<HTMLElement>(`.card[data-id="${clip.id}"] .star`)) paintStar(star, clip, state);
    };
    paint();
    try {
      const entry = await api.patch(`/api/clips/${clip.id}`, { favorite: isFavorite }, isClipResponse);
      Object.assign(clip, entry.clip);
      state.starring.delete(clip.id);
      if (state.isFavoritesOnly && !isFavorite) fire(reload(true));
      else paint();
    } catch (err) {
      state.starring.delete(clip.id);
      paint();
      toast(messageOf(err), { bad: true });
    }
  }

  async function reveal(clip: Clip): Promise<void> {
    try {
      await api.send("POST", `/api/clips/${clip.id}/reveal`, {});
    } catch (err) {
      toast(messageOf(err), { bad: true });
    }
  }

  async function remove(ids: number[]): Promise<void> {
    if (!ids.length) return;
    const only = ids.length === 1 ? state.clips.find((clip) => clip.id === ids[0]) : undefined;
    const isConfirmed = await confirmBox({
      title: only ? `Delete "${only.title || stem(only.path)}"?` : `Delete ${ids.length} clips?`,
      text: ids.length === 1 ? "The file goes to the Recycle Bin." : "The files go to the Recycle Bin.",
      ok: "Delete",
      danger: true,
    });
    if (!isConfirmed) return;
    try {
      const res = await api.post("/api/clips/delete", { ids }, isDeleteManyResponse);
      for (const id of res.deleted) state.selected.delete(id);
      const firstFailure = res.failed[0];
      if (firstFailure) {
        toast(
          res.failed.length === 1 ? `Couldn't delete one clip. ${firstFailure.error}` : `Couldn't delete ${res.failed.length} clips. ${firstFailure.error}`,
          {
            bad: true,
          }
        );
      } else toast(res.deleted.length === 1 ? "Moved 1 clip to the Recycle Bin" : `Moved ${res.deleted.length} clips to the Recycle Bin`);
      await Promise.all([reload(true), loadGames()]);
    } catch (err) {
      toast(messageOf(err), { bad: true });
    }
  }

  const refresh = debounce(() => {
    fire(loadGames());
    fire(reload(true));
  }, 400);
  offs.push(on("library_changed", refresh));
  offs.push(on("export_done", refresh));

  function onKey(event: KeyboardEvent): void {
    if (event.defaultPrevented || inEditable(event.target) || document.querySelector("dialog[open], .clip-menu")) return;
    if (event.key === "Escape" && state.selected.size) {
      state.selected.clear();
      toggleSelect(-1, false, false);
    } else if (event.key === "/" || ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f")) {
      event.preventDefault();
      searchInput.focus();
      searchInput.select();
    } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "a" && state.clips.length) {
      event.preventDefault();
      fire(selectAll());
    } else if (event.key === "Delete" && state.selected.size) {
      event.preventDefault();
      fire(remove([...state.selected]));
    }
  }
  document.addEventListener("keydown", onKey);

  await Promise.all([loadGames(), reload()]);
  gameSelect.value = state.game;

  return {
    cleanup() {
      isAlive = false;
      offs.forEach((off) => {
        off();
      });
      skim.stop();
      grid.cleanup();
      thumbs.stopAll();
      refresh.cancel();
      searchLater.cancel();
      document.removeEventListener("keydown", onKey);
    },
  };
}
