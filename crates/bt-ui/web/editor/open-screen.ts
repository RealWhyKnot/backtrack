import { api, query } from "../api.ts";
import { pageLink, openFileDialog } from "../app.ts";
import { elem, button, fmtDuration, fmtDay, fmtClock, icon, stem } from "../dom.ts";
import { clipThumb, thumbLoader, type ThumbLoader } from "../library/thumbs.ts";
import type { PageHandle } from "../page.ts";
import { isClipsResponse, type Clip } from "../shapes.ts";
import { warn } from "./errors.ts";

function recentClip(clip: Clip, thumbs: ThumbLoader): HTMLAnchorElement {
  const { img, thumb } = clipThumb(clip);
  const title = clip.title || stem(clip.path);
  const when = `${fmtDay(clip.created)} ${fmtClock(clip.created)}`;
  const item = elem(
    "a",
    {
      href: pageLink("editor", { path: clip.path }),
      class: "item",
      title: clip.path,
      "aria-label": `Edit ${title}, ${when}, ${fmtDuration(clip.facts.duration)}`,
    },
    thumb,
    elem("span", { class: "recent-info" }, elem("span", { class: "name" }, title), elem("span", { class: "when" }, `${clip.game || "Desktop"} · ${when}`)),
    elem("span", { class: "recent-edit" }, icon("scissors"), elem("span", { class: "edit-label" }, "Edit clip"))
  );
  thumbs.watch(thumb, clip, img);
  return item;
}

export async function openScreen(root: HTMLElement): Promise<PageHandle> {
  const recent = elem("div", { class: "list recent" });
  const section = elem(
    "section",
    { hidden: true, "aria-labelledby": "recent-title" },
    elem("div", { class: "group-head" }, elem("h2", { id: "recent-title" }, "Recent clips")),
    recent
  );
  const file = button(
    "Open file",
    {
      cls: "primary",
      title: "Open file (Ctrl+O)",
      onclick: () => {
        void openFileDialog().catch(warn);
      },
    },
    "open"
  );
  const desk = elem(
    "div",
    { class: "open-screen", "data-focus-home": "", tabindex: "-1" },
    elem(
      "div",
      { class: "open-content" },
      elem(
        "div",
        { class: "open-heading" },
        elem("h1", null, "Open a video to edit"),
        elem("a", { class: "browse-clips", href: "#/library" }, icon("grid"), "Library"),
        file
      ),
      section
    )
  );
  root.append(desk);
  const thumbs = thumbLoader(desk);
  try {
    const result = await api.get("/api/clips" + query({ limit: 20 }), isClipsResponse);
    const clips = result.clips.filter((clip) => !clip.missing).slice(0, 5);
    if (root.isConnected && clips.length) {
      section.hidden = false;
      if (clips.length > 3) recent.classList.add("with-lead");
      for (const clip of clips) recent.append(recentClip(clip, thumbs));
    }
  } catch (err) {
    if (root.isConnected) warn(err);
  }
  return { cleanup: () => thumbs.stopAll() };
}
