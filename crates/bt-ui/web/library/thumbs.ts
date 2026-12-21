import { elem, fmtDuration, icon } from "../dom.ts";
import { api } from "../api.ts";
import type { Clip } from "../shapes.ts";
import { warn } from "./state.ts";

const THUMB_DELAY = 120;

type ThumbEntry = { clip: Clip; img: HTMLImageElement };

export type ThumbLoader = {
  watch: (thumb: Element, clip: Clip, img: HTMLImageElement) => void;
  release: (thumb: Element) => void;
  stopAll: () => void;
};

function videoFormat(clip: Clip): string {
  const { height, fps } = clip.facts;
  return height ? `${height}p${fps ? Math.round(fps) : ""}` : "";
}

export function clipThumb(clip: Clip) {
  const format = videoFormat(clip);
  const duration = clip.facts.duration ? fmtDuration(clip.facts.duration) : "";
  const img = elem("img", { alt: "", draggable: "false", decoding: "async" });
  const thumb = elem(
    "span",
    { class: "thumb", dataset: { id: String(clip.id) }, title: clip.missing ? clip.path : "Open in editor" },
    elem("span", { class: "ph" }, icon("film")),
    elem(
      "span",
      { class: "thumb-strip", "aria-hidden": "true" },
      format ? elem("span", { class: "thumb-format" }, format) : null,
      duration ? elem("span", { class: "badge duration" }, duration) : null
    ),
    clip.missing ? elem("span", { class: "badge left" }, "File missing") : null
  );
  return { thumb, img, format };
}

export function thumbLoader(scroller: HTMLElement): ThumbLoader {
  const queue = new Set<Element>();
  let capture: { thumb: Element; controller: AbortController } | null = null;
  const pending = new Set<Element>();
  const timers = new Map<Element, number>();
  const entries = new Map<Element, ThumbEntry>();
  const seen = new Set<number>();
  let isInitial = true;
  const observer = new IntersectionObserver(
    (changes) => {
      for (const change of changes) {
        const thumb = change.target;
        if (!entries.has(thumb)) continue;
        if (change.isIntersecting) {
          if (isInitial) {
            observer.unobserve(thumb);
            load(thumb);
          } else if (!timers.has(thumb)) {
            timers.set(
              thumb,
              setTimeout(() => {
                timers.delete(thumb);
                observer.unobserve(thumb);
                load(thumb);
              }, THUMB_DELAY)
            );
          }
        } else {
          const timer = timers.get(thumb);
          if (timer !== undefined) {
            clearTimeout(timer);
            timers.delete(thumb);
          }
        }
      }
      isInitial = false;
    },
    { root: scroller, rootMargin: "300px" }
  );

  function load(thumb: Element): void {
    const entry = entries.get(thumb);
    if (!entry) return;
    const { clip, img } = entry;
    pending.add(thumb);
    img.onload = () => {
      pending.delete(thumb);
      seen.add(clip.id);
      thumb.querySelector(".ph")?.remove();
      if (!img.isConnected) thumb.prepend(img);
    };
    img.onerror = () => {
      pending.delete(thumb);
      img.onerror = null;
      if (clip.missing) return;
      queue.add(thumb);
      void pump().catch(warn);
    };
    img.src = `/api/clips/${clip.id}/thumb`;
  }

  async function pump(): Promise<void> {
    if (capture) return;
    for (const thumb of queue) {
      queue.delete(thumb);
      const item = entries.get(thumb);
      if (!item || !thumb.isConnected) continue;
      const { clip, img } = item;
      const controller = new AbortController();
      capture = { thumb, controller };
      try {
        const data = await grabFrame(`/media/clip/${clip.id}`, clip.facts.duration, controller.signal);
        if (!data || controller.signal.aborted) continue;
        pending.add(thumb);
        img.src = data;
        void api.send("POST", `/api/clips/${clip.id}/thumb`, { image: data }).catch(warn);
      } finally {
        capture = null;
      }
    }
  }

  function stop(thumb: Element): void {
    pending.delete(thumb);
    const img = entries.get(thumb)?.img;
    if (!img) return;
    img.onload = null;
    img.onerror = null;
    img.removeAttribute("src");
  }

  return {
    watch(thumb, clip, img) {
      entries.set(thumb, { clip, img });
      if (seen.has(clip.id)) load(thumb);
      else observer.observe(thumb);
    },
    release(thumb) {
      observer.unobserve(thumb);
      const timer = timers.get(thumb);
      if (timer !== undefined) {
        clearTimeout(timer);
        timers.delete(thumb);
      }
      if (pending.has(thumb)) stop(thumb);
      queue.delete(thumb);
      if (capture?.thumb === thumb) capture.controller.abort();
      entries.delete(thumb);
    },
    stopAll() {
      observer.disconnect();
      for (const timer of timers.values()) clearTimeout(timer);
      timers.clear();
      for (const thumb of [...pending]) stop(thumb);
      entries.clear();
      queue.clear();
      capture?.controller.abort();
    },
  };
}

function grabFrame(url: string, duration: number, signal: AbortSignal): Promise<string | null> {
  return new Promise((resolve) => {
    const video = document.createElement("video");
    video.muted = true;
    video.preload = "auto";
    let isSettled = false;
    const done = (value: string | null): void => {
      if (isSettled) return;
      isSettled = true;
      clearTimeout(timer);
      signal.removeEventListener("abort", cancel);
      video.onloadedmetadata = video.onseeked = video.onerror = null;
      video.removeAttribute("src");
      video.load();
      resolve(value);
    };
    const cancel = () => done(null);
    const timer = setTimeout(cancel, 8000);
    signal.addEventListener("abort", cancel, { once: true });
    video.onerror = cancel;
    video.onloadedmetadata = () => {
      const dur = Number.isFinite(video.duration) ? video.duration : duration || 0;
      video.currentTime = Math.min(5, Math.max(0, dur * 0.3));
    };
    video.onseeked = () => {
      if (!video.videoWidth) {
        done(null);
        return;
      }
      const width = 480;
      const hgt = Math.round((width * video.videoHeight) / video.videoWidth / 2) * 2;
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = hgt;
      const context = canvas.getContext("2d");
      if (!context) {
        done(null);
        return;
      }
      try {
        context.drawImage(video, 0, 0, width, hgt);
        done(canvas.toDataURL("image/jpeg", 0.82));
      } catch {
        done(null);
      }
    };
    video.src = url;
  });
}
