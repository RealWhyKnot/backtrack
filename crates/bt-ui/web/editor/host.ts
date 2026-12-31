import type { Editor } from "./context.ts";
import type { MediaInfo } from "../shapes.ts";
import type { Project, Size } from "./model.ts";

export type Selection =
  | { kind: "text"; id: string }
  | { kind: "zoom"; t: number }
  | { kind: "marker"; t: number }
  | { kind: "cut"; index: number }
  | { kind: "split"; t: number }
  | { kind: "audio"; index: number }
  | { kind: "range"; start: number; end: number }
  | { kind: "segment"; start: number; end: number };

export type EditOptions = { panel?: boolean | string; quiet?: boolean; timeline?: boolean };

export type SelectOptions = { quiet?: boolean };

export type EditorHost = {
  project: Project;
  info: MediaInfo | null;
  src: Size;
  duration: number;
  selection: Selection | null;
  isCropFree: boolean;
  pause: () => void;
  playSelection: (padding?: number) => void;
  time: () => number;
  frame: () => number;
  parseTime: (text: string) => number;
  seek: (time: number) => void;
  seekLive?: (time: number) => void;
  edit: (fn: (project: Project) => void, key?: string | null, opts?: EditOptions) => void;
  select: (selection: Selection | null, opts?: SelectOptions) => void;
};

export function editorHost(ed: Editor): EditorHost {
  return {
    get project(): Project {
      if (!ed.project) throw new Error("The editor has no project yet");
      return ed.project;
    },
    get info() {
      return ed.info;
    },
    get src() {
      return ed.src;
    },
    get duration() {
      return ed.duration;
    },
    get selection() {
      return ed.selection;
    },
    get isCropFree() {
      return ed.isCropFree;
    },
    set isCropFree(isFree: boolean) {
      ed.isCropFree = isFree;
    },
    pause: ed.pause,
    playSelection: ed.playSelection,
    time: ed.time,
    frame: ed.frame,
    parseTime: ed.parseTime,
    seek: ed.seek,
    seekLive: ed.seekLive,
    edit: (fn, key, opts) => {
      ed.edit(fn, key, opts);
    },
    select: (sel, opts) => {
      ed.select(sel, opts);
    },
  };
}
