import { elem, clear, select, fmtShortLength, fmtBytes, QUALITY, DEVICES, bitrate, type Choice } from "../dom.ts";
import { isCodecChoice, isResolution, type Resolution } from "../shapes.ts";
import { ref, type Kit } from "./form.ts";
import { extraApps } from "./extra-apps.ts";

const LENGTHS = [30, 60, 120, 180, 300, 600, 900, 1200, 1800];
const BITRATES = [96, 128, 160, 192];

const HEIGHTS = { "2160p": 2160, "1440p": 1440, "1080p": 1080, "720p": 720 } as const satisfies Record<Exclude<Resolution, "native">, number>;

function heightCap(resolution: Resolution): number | null {
  return resolution === "native" ? null : HEIGHTS[resolution];
}

export function captureSections(kit: Kit): void {
  const { s: settings, info, update, refreshers, section, group, field, checkField, segField, numberField } = kit;
  const estimate = () => {
    const screen = info.screen !== null && info.screen.width > 0 && info.screen.height > 0 ? info.screen : null;
    const max = heightCap(settings.capture.resolution);
    const even = (value: number): number => Math.max(2, Math.floor(value)) & ~1;
    let height = screen ? screen.height : (max ?? 1080);
    let width = screen ? screen.width : (height * 16) / 9;
    if (max !== null && height > max) {
      width = (width * max) / height;
      height = max;
    }
    width = even(width);
    height = even(height);
    const isEfficient = settings.encoder.codec === "hevc" || settings.encoder.codec === "av1";
    const video = bitrate(settings.encoder.quality, width, height, settings.capture.fps, isEfficient);
    const hasExtra = info.process_loopback && settings.audio.extra_apps.length > 0;
    const sources = (settings.audio.system ? 1 : 0) + (settings.audio.microphone ? 1 : 0) + (hasExtra ? 1 : 0);
    const tracks = settings.audio.separate_tracks && sources > 1 ? 1 + sources : 1;
    const audio = settings.audio.bitrate_kbps * 1000 * tracks;
    const bytes = ((video + audio) / 8) * settings.buffer.seconds;
    const label = screen ? `${width} × ${height}` : settings.capture.resolution === "native" ? "a 1080p screen" : `${height}p`;
    return { mbps: video / 1e6, bytes, label };
  };

  const synced = (control: HTMLSelectElement, read: () => string): HTMLSelectElement => {
    refreshers.push(() => {
      control.value = read();
    });
    return control;
  };

  const seconds = ref("buffer", "seconds");
  const lengthOptions = (): Choice<number>[] => {
    const opts = LENGTHS.map((value) => ({ value: value, label: fmtShortLength(value) }));
    if (!LENGTHS.includes(settings.buffer.seconds)) opts.push({ value: settings.buffer.seconds, label: fmtShortLength(settings.buffer.seconds) });
    return opts.sort((first, box) => first.value - box.value);
  };
  const lengthSelect = select(lengthOptions(), settings.buffer.seconds, (value) => {
    update(seconds, Number(value));
  });
  refreshers.push(() => {
    if (Number(lengthSelect.value) !== settings.buffer.seconds) {
      clear(lengthSelect);
      lengthOptions().forEach((opt) => lengthSelect.append(elem("option", { value: String(opt.value) }, opt.label)));
      lengthSelect.value = String(settings.buffer.seconds);
    }
  });

  section(
    "recording",
    null,
    group(
      null,
      segField(
        "What to record",
        ref("capture", "mode"),
        [
          { value: "game", label: "Games only" },
          { value: "desktop", label: "Whole desktop" },
          { value: "off", label: "Off" },
        ],
        null,
        {
          helpText: () =>
            ({
              game: "Records while a game is open.",
              desktop: "Records your main screen continuously.",
              off: "Recording is off.",
            })[settings.capture.mode],
        }
      ),
      segField(
        "Capture",
        ref("capture", "target"),
        [
          { value: "window", label: "Game window" },
          { value: "monitor", label: "Whole screen" },
        ],
        "Whole screen includes windows over the game.",
        { when: () => settings.capture.mode === "game" }
      ),
      checkField("Restore a minimized game window", ref("capture", "restore_minimized"), "Restores behind other windows after 5 seconds.", {
        when: () => settings.capture.mode === "game" && settings.capture.target === "window",
      }),
      numberField("Keep after a game closes", ref("buffer", "keep_after_game_s"), {
        min: 0,
        max: 600,
        unit: "seconds",
        when: () => settings.capture.mode === "game",
      })
    ),
    group(
      "Replay",
      field("Replay length", seconds.path, lengthSelect),
      segField(
        "Keep the replay",
        ref("buffer", "storage"),
        [
          { value: "disk", label: "On disk" },
          { value: "memory", label: "In memory" },
        ],
        null,
        {
          helpText: () => {
            const err = estimate();
            const where = settings.buffer.storage === "disk" ? "of disk space" : "of memory";
            return `${fmtBytes(err.bytes)} ${where} · ${err.mbps.toFixed(0)} Mbps for ${err.label}`;
          },
        }
      )
    )
  );

  const adapterOptions: Choice<string>[] = [{ value: "", label: "Choose automatically" }].concat(
    info.adapters.map((first) => ({ value: first.luid, label: first.name }))
  );
  const adapter = ref("encoder", "adapter");
  const adapterSelect = synced(
    select(adapterOptions, settings.encoder.adapter || "", (value) => {
      update(adapter, value);
    }),
    () => settings.encoder.adapter || ""
  );
  adapterSelect.classList.add("adapter-select");
  const fps = ref("capture", "fps");
  const fpsSelect = synced(
    select(
      info.fps_choices.map((value) => ({ value: value, label: `${value} fps` })),
      settings.capture.fps,
      (value) => {
        update(fps, Number(value));
      }
    ),
    () => String(settings.capture.fps)
  );
  const resolution = ref("capture", "resolution");
  const resSelect = synced(
    select(
      [
        { value: "native", label: "Same as the game" },
        { value: "2160p", label: "2160p" },
        { value: "1440p", label: "1440p" },
        { value: "1080p", label: "1080p" },
        { value: "720p", label: "720p" },
      ],
      settings.capture.resolution,
      (value) => {
        if (isResolution(value)) update(resolution, value);
      }
    ),
    () => settings.capture.resolution
  );
  const codec = ref("encoder", "codec");
  const codecSelect = synced(
    select(
      [
        { value: "auto", label: "Automatic" },
        { value: "h264", label: "H.264" },
        { value: "hevc", label: "HEVC" },
        { value: "av1", label: "AV1" },
      ],
      settings.encoder.codec,
      (value) => {
        if (isCodecChoice(value)) update(codec, value);
      }
    ),
    () => settings.encoder.codec
  );

  section(
    "video",
    null,
    group(
      "Picture",
      field("Frame rate", fps.path, fpsSelect),
      field("Resolution", resolution.path, resSelect, "Caps the video height without upscaling."),
      segField("Quality", ref("encoder", "quality"), QUALITY, null, { helpText: () => `About ${estimate().mbps.toFixed(0)} Mbps for ${estimate().label}.` }),
      checkField("Show the mouse pointer", ref("capture", "capture_cursor"))
    ),
    group(
      "Encoding",
      field("Format", codec.path, codecSelect, "Auto tries HEVC first, then H.264."),
      segField("Encode with", ref("encoder", "device"), DEVICES, "Processor encoding can slow games."),
      info.adapters.length > 1
        ? field("Graphics card", adapter.path, adapterSelect, "Automatic uses the game's graphics card.", { when: () => settings.encoder.device !== "cpu" })
        : null,
      numberField("Keyframe every", ref("encoder", "keyframe_interval_s"), {
        min: 1,
        max: 10,
        unit: "seconds",
        help: "Shorter intervals improve trim accuracy and increase file size.",
      })
    )
  );

  const micOptions: Choice<string>[] = [{ value: "", label: "Default microphone" }].concat(
    info.microphones.map((match) => ({ value: match.id, label: match.name }))
  );
  const micDevice = ref("audio", "microphone_device");
  const micSelect = select(micOptions, settings.audio.microphone_device || "", (value) => {
    update(micDevice, value);
  });
  refreshers.push(() => {
    micSelect.value = settings.audio.microphone_device || "";
    micSelect.disabled = !settings.audio.microphone;
  });
  const micVolumeRef = ref("audio", "microphone_volume");
  const micVolume = elem("input", { type: "range", min: "0", max: "400", step: "5", value: String(Math.round(settings.audio.microphone_volume * 100)) });
  const micVolumeText = elem("span", { class: "num dim volume" });
  micVolume.addEventListener("input", () => {
    update(micVolumeRef, Number(micVolume.value) / 100);
  });
  refreshers.push(() => {
    micVolume.value = String(Math.round(settings.audio.microphone_volume * 100));
    const text = `${Math.round(settings.audio.microphone_volume * 100)} %`;
    micVolumeText.textContent = text;
    micVolume.setAttribute("aria-valuetext", text);
    micVolume.disabled = !settings.audio.microphone;
  });
  const micVolumeRow = elem("div", { class: "row" }, micVolumeText, micVolume);
  const bitrateRef = ref("audio", "bitrate_kbps");
  const bitrateSelect = synced(
    select(
      BITRATES.map((value) => ({ value: value, label: `${value} kbps` })),
      settings.audio.bitrate_kbps,
      (value) => {
        update(bitrateRef, Number(value));
      }
    ),
    () => String(settings.audio.bitrate_kbps)
  );

  section(
    "audio",
    null,
    group(
      null,
      checkField("Record game and desktop sound", ref("audio", "system")),
      checkField(
        "Only the game's sound",
        ref("audio", "game_only"),
        () =>
          !info.process_loopback
            ? "Needs Windows 10 version 2004 or newer."
            : settings.audio.system
              ? "Leaves out music, voice chat and other apps."
              : "Turn on Record game and desktop sound to use this.",
        {
          disabled: () => !settings.audio.system || !info.process_loopback,
          when: () => settings.capture.mode !== "desktop",
        }
      ),
      extraApps(kit),
      checkField("Keep each sound on its own track", ref("audio", "separate_tracks"), "Keeps the mix and editable source tracks."),
      field("Audio quality", bitrateRef.path, bitrateSelect)
    ),
    group(
      "Microphone",
      checkField("Record my microphone", ref("audio", "microphone")),
      field("Microphone", micDevice.path, micSelect, () =>
        !info.microphones.length ? "No microphones found." : settings.audio.microphone ? "" : "Turn on Record my microphone to pick one."
      ),
      field("Microphone volume", micVolumeRef.path, micVolumeRow, () => (settings.audio.microphone ? "" : "Turn on Record my microphone to change this."), {
        input: micVolume,
      })
    )
  );
}
