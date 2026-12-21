import { elem, clear, iconButton, seg, slider } from "../dom.ts";
import type { MediaInfo } from "../shapes.ts";
import type { EditorHost } from "./host.ts";
import { hasMix, type AudioEdit } from "./model.ts";

export function trackName(info: MediaInfo | null, edit: AudioEdit, index: number): string {
  const time = info ? info.audio.find((first) => first.index === edit.index) : null;
  if (time?.title) return time.title;
  return `Track ${index + 1}`;
}

const seconds = (value: number): string => `${value.toFixed(1)} s`;

export function audioPanel(ed: EditorHost): { root: HTMLDivElement; render: () => void } {
  const root = elem("div", { class: "side-body" });

  function render(): void {
    clear(root);
    const project = ed.project;
    root.append(
      elem(
        "div",
        { class: "pair" },
        slider("Fade in", project.fade_in, {
          min: 0,
          max: 5,
          step: 0.1,
          fmt: seconds,
          onInput: (value) =>
            ed.edit(
              (pr) => {
                pr.fade_in = value;
              },
              "fade-in",
              { panel: false, timeline: false }
            ),
        }),
        slider("Fade out", project.fade_out, {
          min: 0,
          max: 5,
          step: 0.1,
          fmt: seconds,
          onInput: (value) =>
            ed.edit(
              (pr) => {
                pr.fade_out = value;
              },
              "fade-out",
              { panel: false, timeline: false }
            ),
        })
      )
    );
    root.append(elem("p", { class: "help" }, "Picture and sound fade together."));
    if (!project.audio.length) {
      root.append(elem("p", { class: "help" }, ed.info ? "This video has no sound." : "Sound tracks show up here once ffmpeg is set up."));
      return;
    }
    const titles = project.audio.map((track, index) => trackName(ed.info, track, index));
    const hasMixedTrack = hasMix(ed.info);
    if (hasMixedTrack) {
      const pick = (isSplit: boolean): void => {
        if (isSplit === project.separate_audio) return;
        ed.edit((pr) => {
          pr.separate_audio = isSplit;
          pr.audio.forEach((track, index) => {
            track.mute = index === 0 ? isSplit : !isSplit;
          });
        });
      };
      root.append(
        elem(
          "div",
          { class: "prop" },
          elem("label", null, elem("span", null, "Sound")),
          seg(
            [
              { value: "mixed", label: "Mixed" },
              { value: "separate", label: "Separate" },
            ],
            project.separate_audio ? "separate" : "mixed",
            (value) => {
              pick(value === "separate");
            },
            { "aria-label": "Sound" }
          )
        ),
        elem("p", { class: "help" }, project.separate_audio ? "Adjust each track independently." : "Separate unlocks per-track volume.")
      );
    }
    project.audio.forEach((audio, index) => {
      if (hasMixedTrack && (index === 0) === project.separate_audio) return;
      const name = titles[index] ?? trackName(ed.info, audio, index);
      const mute = iconButton(audio.mute ? "mute" : "volume", audio.mute ? `Turn on ${name}` : `Mute ${name}`, {
        cls: "small",
        "aria-pressed": String(audio.mute),
        onclick: () =>
          ed.edit((pr) => {
            const track = pr.audio[index];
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
              const track = pr.audio[index];
              if (track) track.volume = value / 100;
            },
            `vol-${index}`,
            { panel: false, timeline: false }
          ),
      });
      root.append(
        elem("div", { class: "track", "data-track": String(audio.index) }, elem("div", { class: "head" }, elem("span", { class: "name" }, name), mute), vol)
      );
    });
  }

  return { root, render };
}
