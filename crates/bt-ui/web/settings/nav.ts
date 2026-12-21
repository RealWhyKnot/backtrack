import { elem, icon } from "../dom.ts";
import { setAddress } from "../app.ts";
import { rowPaths, type SectionInfo } from "./form.ts";

const TOP_GAP = 32;
const KEEP = 160;

export type NavInit = {
  nav: HTMLElement;
  scroll: HTMLElement;
  column: HTMLElement;
  sections: readonly SectionInfo[];
  sectionEls: Map<string, HTMLElement>;
};

export type SectionNav = {
  show: (id: string, isSmooth: boolean) => void;
  markChanged: (isDirty: (path: string) => boolean) => void;
  start: () => void;
  stopFollowing: () => void;
  cleanup: () => void;
};

export function sectionNav({ nav, scroll, column, sections, sectionEls }: NavInit): SectionNav {
  const links = sections.map((sec) =>
    elem(
      "a",
      {
        href: "#/settings?section=" + sec.id,
        dataset: { id: sec.id },
        title: sec.title,
        onclick: (event) => {
          event.preventDefault();
          setAddress("#/settings?section=" + sec.id);
          show(sec.id, true);
        },
      },
      icon(sec.icon),
      elem("span", { class: "set-nav-label" }, sec.title),
      elem("span", { class: "sr changed-note" }, ", changed")
    )
  );
  nav.append(...links);

  let currentId: string | null = null;
  let isReady = false;
  let going: string | null = null;

  function elOf(id: string): HTMLElement {
    const el = sectionEls.get(id);
    if (!el) throw new Error(`settings section ${id} has no element`);
    return el;
  }

  function mark(id: string): void {
    currentId = id;
    links.forEach((el) => {
      const isOn = el.dataset["id"] === id;
      if (isOn) el.setAttribute("aria-current", "true");
      else el.removeAttribute("aria-current");
    });
  }

  function setActive(id: string): void {
    if (id === currentId) return;
    mark(id);
    if (isReady) setAddress("#/settings?section=" + id);
  }

  const lastSection = sections.at(-1);
  if (!lastSection) throw new Error("settings has no sections");
  const lastId = lastSection.id;
  const last = elOf(lastId);
  function fitSpace(): void {
    const padding = Number(getComputedStyle(scroll).paddingBottom.replace(/px$/, ""));
    const pad = Number.isFinite(padding) ? padding : 0;
    column.style.setProperty("--tail-space", `${Math.max(0, scroll.clientHeight - TOP_GAP - pad - last.offsetHeight)}px`);
  }
  const resize = new ResizeObserver(fitSpace);
  resize.observe(scroll);
  resize.observe(last);

  function show(id: string, isSmooth: boolean): void {
    fitSpace();
    setActive(id);
    const top = Math.max(0, Math.min(elOf(id).offsetTop - TOP_GAP, scroll.scrollHeight - scroll.clientHeight));
    if (Math.abs(top - scroll.scrollTop) < 1) return;
    const isCalm = matchMedia("(prefers-reduced-motion: reduce)").matches;
    going = isSmooth && !isCalm ? id : null;
    scroll.scrollTo({ top, behavior: going ? "smooth" : "auto" });
  }

  function spy(): void {
    if (going) return;
    const line = scroll.scrollTop + KEEP;
    const sec = sections.find((posX) => {
      const el = elOf(posX.id);
      return el.offsetTop + el.offsetHeight > line;
    });
    setActive(sec ? sec.id : lastId);
  }
  scroll.addEventListener("scroll", spy, { passive: true });
  scroll.addEventListener("scrollend", () => {
    going = null;
    spy();
  });

  function markChanged(isDirty: (path: string) => boolean): void {
    for (const el of links) {
      const id = el.dataset["id"];
      const section = id === undefined ? undefined : sectionEls.get(id);
      const fields = section ? [...section.querySelectorAll(".field")] : [];
      el.classList.toggle(
        "changed",
        fields.some((el) => (rowPaths.get(el) ?? []).some((path) => isDirty(path)))
      );
    }
  }

  return {
    show,
    markChanged,
    start() {
      isReady = true;
    },
    stopFollowing() {
      going = null;
    },
    cleanup() {
      resize.disconnect();
    },
  };
}
