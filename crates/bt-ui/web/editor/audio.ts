import { elem, clear, iconButton, button, seg, slider, select, fmtTime, toast } from "../dom.ts";
import { hasMix, visibleAudio, trackName, setMixMode } from "./audio-mix.ts";
import type { EditorHost } from "./host.ts";
import { type AudioEdit } from "./model.ts";
import { markedSpan, selectedSpan } from "./selection.ts";
import { copyRange, MIN_AUDIO_SPAN, muteAtPlayhead, rangeLimits, resizeRange, type AudioRange } from "./audio-ranges.ts";
import { removeSelected } from "./remove-selected.ts";
import { timeField, timeInput } from "./time-fields.ts";

const seconds = (value: number): string => `${value.toFixed(1)} s`;
const percent = (range: AudioRange, value: number): string => (value === 0 && !range.fade_down && !range.fade_up ? "Muted" : `${value} %`);

function fades(ed: EditorHost): HTMLDivElement {
  const control = (side: "fade_in" | "fade_out", label: string) =>
    slider(label, ed.project[side], {
      min: 0,
      max: 5,
      step: 0.1,
      fmt: seconds,
      onInput: (value) =>
        ed.edit(
          (project) => {
            project[side] = value;
          },
          side,
          { panel: false, timeline: false }
        ),
    });
  return elem(
    "div",
    { class: "audio-fades" },
    elem("h3", null, "Picture and sound"),
    elem("div", { class: "pair" }, control("fade_in", "Fade in"), control("fade_out", "Fade out"))
  );
}

function chooseMix(ed: EditorHost): HTMLDivElement {
  const isSplit = ed.project.separate_audio;
  const mode = seg(
    [
      { value: "mixed", label: "Mixed" },
      { value: "separate", label: "Separate" },
    ],
    isSplit ? "separate" : "mixed",
    (value) => {
      const isSeparate = value === "separate";
      if (isSeparate === isSplit) return;
      if (ed.selection?.kind === "audio") ed.select(null, { quiet: true });
      ed.edit((project) => setMixMode(project, isSeparate));
    },
    { "aria-label": "Sound" }
  );
  return elem("div", { class: "mix-picker" }, mode);
}

function rangeFields(ed: EditorHost, range: AudioRange, index: number): HTMLDivElement {
  const field = (side: "start" | "end") => {
    const apply = (value: number) => {
      const limits = rangeLimits(ed.project, index, ed.duration);
      const min = side === "start" ? limits.start : range.start + MIN_AUDIO_SPAN;
      const max = side === "start" ? range.end - MIN_AUDIO_SPAN : limits.end;
      if (value < min - 1e-6 || value > max + 1e-6) {
        input.value = fmtTime(range[side]);
        toast(`Choose a time from ${fmtTime(min)} to ${fmtTime(max)}.`);
        return;
      }
      ed.edit(() => {
        const next = Math.min(max, Math.max(min, value));
        Object.assign(range, side === "start" ? resizeRange(range, next, range.end) : resizeRange(range, range.start, next));
      });
    };
    const input = timeInput(`Range ${side}`, range[side], apply);
    return timeField(side === "start" ? "Start" : "End", input, `Set range ${side} at the playhead`, () => apply(ed.time()));
  };
  return elem("div", { class: "pair" }, field("start"), field("end"));
}

function rangeFades(ed: EditorHost, range: AudioRange): HTMLElement {
  const set = (down: number, up: number) =>
    ed.edit(() => {
      range.fade_down = down;
      range.fade_up = up;
    });
  const side = (key: "fade_down" | "fade_up", label: string) => {
    const initial = String(Number(range[key].toFixed(3)));
    const input = elem("input", {
      type: "number",
      step: "0.01",
      min: "0",
      max: String(range.end - range.start),
      value: initial,
      inputmode: "decimal",
      "aria-label": label + " seconds",
    });
    input.addEventListener("change", () => {
      const value = Number(input.value);
      const duration = range.end - range.start;
      if (!input.value || !Number.isFinite(value) || value < 0 || value > duration + 0.0005) {
        input.value = initial;
        toast(`Enter a fade between 0 and ${Number(duration.toFixed(3))} seconds.`);
        return;
      }
      const fade = Math.min(value, duration);
      const other = duration - fade;
      if (key === "fade_down") set(fade, Math.min(other, range.fade_up));
      else set(Math.min(other, range.fade_down), fade);
    });
    input.addEventListener("keydown", (event) => {
      if (event.key === "Escape") input.value = initial;
      if (event.key === "Escape" || event.key === "Enter") input.blur();
    });
    return elem("label", { class: "fade-time" }, label + " (s)", input);
  };
  const shape = range.fade_down > 0 ? (range.fade_up > 0 ? "dip" : "out") : range.fade_up > 0 ? "in" : "flat";
  const picker = seg(
    [
      { value: "flat", label: "Flat", title: "Hold this level throughout the range" },
      { value: "out", label: "Fade out", title: "Fade from full volume to the range level" },
      { value: "dip", label: "Dip", title: "Fade down, hold, then return to full volume" },
      { value: "in", label: "Fade in", title: "Fade from the range level to full volume" },
    ],
    shape,
    (value) => {
      const duration = range.end - range.start;
      if (value === "dip") set(duration / 4, duration / 4);
      else set(value === "out" ? duration : 0, value === "in" ? duration : 0);
    },
    { "aria-label": "Volume curve" }
  );
  return elem("div", { class: "range-fades" }, picker, elem("div", { class: "pair" }, side("fade_down", "Fade down"), side("fade_up", "Fade up")));
}

function rangeControls(ed: EditorHost, track: number, name: string, indices: readonly number[]): HTMLDivElement | null {
  const ranges = ed.project.audio_ranges;
  const choices = indices.map((index) => {
    const range = ranges[index];
    if (!range) throw new Error("Audio range no longer exists");
    return { value: index, label: `${fmtTime(range.start)} to ${fmtTime(range.end)}` };
  });
  if (!choices.length) return null;
  const index = ed.selection?.kind === "audio" ? ed.selection.index : -1;
  const selected = ranges[index];
  const isOn = selected?.track === track;
  const open = (at: number) => {
    const range = ranges[at];
    if (!range) return;
    ed.pause();
    ed.select({ kind: "audio", index: at });
    ed.seek(range.start);
  };
  const first = choices[0];
  const root = elem("div", { class: "range-controls" });
  if (isOn) {
    root.append(
      elem(
        "div",
        { class: "tool-heading" },
        iconButton("back", "Back to tracks", { cls: "quiet small", onclick: () => ed.select(null) }),
        elem("h3", { title: name }, name),
        elem("div", { class: "spacer" }),
        iconButton("stepBack", "Go to range start", { cls: "quiet small", onclick: () => open(index) }),
        iconButton("trash", "Remove range", { cls: "quiet small", title: "Remove range (Delete)", onclick: () => removeSelected(ed) })
      )
    );
  }
  if (choices.length === 1 && first && !isOn) {
    const range = ranges[first.value];
    if (range)
      root.append(
        button(first.label, { cls: "range-link", onclick: () => open(first.value), title: `Edit ${name} range` }, range.volume === 0 ? "mute" : "volume"),
        elem("span", { class: "num" }, percent(range, Math.round(range.volume * 100)))
      );
    return root;
  }
  if (choices.length > 1) {
    const picker = select([{ value: -1, label: `${choices.length} ranges`, disabled: true }, ...choices], isOn ? index : -1, (value) => open(Number(value)), {
      "aria-label": `${name} ranges`,
    });
    root.append(picker);
  }
  if (isOn) {
    const volume = slider("Range volume", Math.round(selected.volume * 100), {
      min: 0,
      max: 100,
      step: 1,
      fmt: (value) => percent(selected, value),
      onInput: (value) =>
        ed.edit(
          (project) => {
            const item = project.audio_ranges[index];
            if (item) item.volume = value / 100;
          },
          `range-volume-${index}`,
          { panel: false }
        ),
    });
    root.append(
      rangeFields(ed, selected, index),
      volume,
      rangeFades(ed, selected),
      elem(
        "div",
        { class: "pair" },
        button(
          "Preview range",
          { cls: "small", title: "Play from one second before to one second after", disabled: !selectedSpan(ed), onclick: () => ed.playSelection(1) },
          "play"
        ),
        button("Copy range here", { cls: "small", title: "Copy this range to the playhead", onclick: () => copyRange(ed, selected) })
      )
    );
  }
  return root;
}

function trackControls(ed: EditorHost, audio: AudioEdit, name: string, summary: HTMLElement | null): HTMLDivElement {
  const index = audio.index;
  const mute = iconButton(audio.mute ? "mute" : "volume", audio.mute ? `Turn on ${name}` : `Mute ${name}`, {
    cls: "small",
    "aria-pressed": String(audio.mute),
    onclick: () =>
      ed.edit((pr) => {
        const track = pr.audio.find((item) => item.index === index);
        if (track) track.mute = !track.mute;
      }),
  });
  const vol = slider("Volume", Math.round(audio.volume * 100), {
    min: 0,
    max: 200,
    step: 5,
    fmt: (value) => `${value} %`,
    name: `${name} volume`,
    onInput: (value) =>
      ed.edit(
        (pr) => {
          const track = pr.audio.find((item) => item.index === index);
          if (track) track.volume = value / 100;
        },
        `vol-${index}`,
        { panel: false }
      ),
  });

  const selected = ed.selection?.kind === "audio" ? ed.project.audio_ranges[ed.selection.index] : null;
  const copy = selected && selected.track !== index ? selected : null;
  const hasSelection = markedSpan(ed) !== null;
  const label = copy ? "Copy range" : hasSelection ? "Mute selection" : "Mute range";
  const add = button(label, {
    cls: "small",
    title: copy ? `Copy this timing, volume and fades to ${name}` : hasSelection ? `Mute the selected part of ${name}` : "Mute one second at the playhead",
    "aria-label": copy ? `Copy range to ${name}` : `${label} on ${name}`,
    onclick: () => (copy ? copyRange(ed, copy, index) : muteAtPlayhead(ed, index)),
  });
  mute.title = audio.mute ? `Turn on ${name}` : `Mute all of ${name}`;
  const isSelected = selected?.track === index;
  return elem(
    "div",
    { class: "track", "data-track": String(audio.index), "data-selected": String(isSelected) },
    elem("div", { class: "head" }, elem("span", { class: "name", title: name }, name), add, mute),
    vol,
    summary
  );
}

export function audioPanel(ed: EditorHost): { root: HTMLDivElement; render: () => void } {
  const root = elem("div", { class: "side-body audio-tools" });
  function render(): void {
    clear(root);
    const project = ed.project;
    if (!ed.info || !project.audio.length) {
      root.append(elem("p", { class: "help" }, ed.info ? "This video has no sound." : "Set up ffmpeg to edit sound tracks."), fades(ed));
      return;
    }
    const ranges = new Map<number, number[]>();
    for (const [index, range] of project.audio_ranges.entries()) {
      const list = ranges.get(range.track);
      if (list) list.push(index);
      else ranges.set(range.track, [index]);
    }
    const selected = ed.selection?.kind === "audio" ? project.audio_ranges[ed.selection.index] : null;
    const controls = visibleAudio(project, ed.info).map((track) => {
      const name = trackName(ed.info, track, track.index);
      const summary = rangeControls(ed, track.index, name, ranges.get(track.index) ?? []);
      const isSelected = track.index === selected?.track;
      if (isSelected && summary) root.append(summary);
      return trackControls(ed, track, name, isSelected ? null : summary);
    });
    const isMixed = hasMix(ed.info);
    if (isMixed) root.append(chooseMix(ed));
    if (!selected)
      root.append(
        elem("p", { class: "help" }, isMixed && !project.separate_audio ? "Choose Separate to edit individual tracks." : "Drag to mute or Shift+drag to fade.")
      );
    root.append(...controls, fades(ed));
  }
  return { root, render };
}
