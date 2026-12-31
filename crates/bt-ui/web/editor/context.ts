import type { IconName } from "../dom.ts";
import type { Clip, MediaInfo } from "../shapes.ts";
import type { EditOptions, SelectOptions, Selection } from "./host.ts";
import type { History, Project, Rect, Size } from "./model.ts";
import type { PlayerMode } from "./player.ts";

export const TABS = [
  { id: "trim", icon: "scissors", label: "Trim", mode: "output" },
  { id: "crop", icon: "crop", label: "Crop", mode: "crop" },
  { id: "zoom", icon: "zoomIn", label: "Zoom", mode: "zoom" },
  { id: "text", icon: "text", label: "Text", mode: "text" },
  { id: "subtitles", icon: "subtitles", label: "Subtitles", mode: "text" },
  { id: "audio", icon: "volume", label: "Audio", mode: "output" },
] as const satisfies readonly { id: string; icon: IconName; label: string; mode: PlayerMode }[];

export type TabId = (typeof TABS)[number]["id"];

export type VerticalCrop = { before: Rect | null; crop: Rect; free: boolean };

export type Editor = {
  project: Project | null;
  info: MediaInfo | null;
  readonly src: Size;
  duration: number;
  selection: Selection | null;
  soloTrack: number | null;
  setSolo: (track: number | null) => void;
  isLooping: boolean;
  snapOn: boolean;
  snapQuiet: boolean;
  history: History;
  clip: Clip | null;
  tab: TabId;
  verticalCrop: VerticalCrop | null;
  isCropFree: boolean;
  time: () => number;
  frame: () => number;
  parseTime: (text: string) => number;
  seek: (time: number) => void;
  seekLive: (time: number) => void;
  pause: () => void;
  togglePlay: () => void;
  playSelection: (padding?: number) => void;
  openPath: (path: string) => void;
  edit: (fn: (project: Project) => void, key?: string | null, opts?: EditOptions) => void;
  settle: () => void;
  select: (sel: Selection | null, opts?: SelectOptions) => void;
  onMetadata: (video: HTMLVideoElement) => void;
  onTime: (time: number, isImmediate?: boolean) => void;
  onPlayState: (isPlaying: boolean) => void;
  onRate: (rate: number) => void;
  onVideoError: () => void;
};
