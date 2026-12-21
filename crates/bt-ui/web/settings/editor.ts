import { api, watchJob, cancelJob, ApiError } from "../api.ts";
import { elem, clear, icon, button, toast, DEVICES } from "../dom.ts";
import { isFfmpegResponse, isJobStartResponse } from "../shapes.ts";
import { background, errorText, ref, type Kit, type Ref } from "./form.ts";

export function editorSection({ s: settings, update, refreshers, alive, section, group, row, field, checkField, segField, belowField, pathRow }: Kit): void {
  const ffState = elem("div", { class: "ff-state" });
  const ffHelp = elem("div", { class: "help" });
  const ffBar = elem("div");
  const ffProgress = elem("div", { class: "progress", hidden: true }, ffBar);
  let ffJob: number | null = null;

  async function drawFfmpeg(): Promise<void> {
    let res;
    try {
      res = await api.get("/api/ffmpeg", isFfmpegResponse);
    } catch (err) {
      clear(ffState);
      clear(ffHelp).append(elem("span", { class: "error-text" }, errorText(err)));
      return;
    }
    clear(ffState);
    clear(ffHelp);
    if (res.job && !ffJob) followDownload(res.job);
    if (ffJob) {
      ffHelp.textContent = "Downloading ffmpeg";
      ffState.append(
        ffProgress,
        button("Cancel", {
          onclick: () => {
            if (ffJob !== null) background(cancelJob(ffJob));
          },
        })
      );
      return;
    }
    if (res.ffmpeg.found) {
      ffHelp.append(elem("span", null, res.ffmpeg.version ? `Version ${res.ffmpeg.version}` : "ffmpeg is ready"));
      if (res.ffmpeg.path) ffHelp.append(elem("span", { class: "path-text", title: res.ffmpeg.path }, res.ffmpeg.path));
      ffState.append(elem("span", { class: "ok-text" }, icon("check"), elem("span", null, "Ready")));
    } else {
      ffHelp.textContent = "ffmpeg isn't installed. The editor needs it to export and to open some videos.";
      ffState.append(
        button("Download ffmpeg", {
          cls: "primary",
          onclick: () => {
            background(startDownload());
          },
        })
      );
    }
  }

  async function startDownload(): Promise<void> {
    try {
      const res = await api.post("/api/ffmpeg/download", {}, isJobStartResponse);
      followDownload(res.job);
    } catch (err) {
      toast(errorText(err), { bad: true });
    }
  }

  function followDownload(id: number): void {
    ffJob = id;
    ffProgress.hidden = false;
    background(drawFfmpeg());
    background(
      watchJob(id, (factor) => {
        ffBar.style.setProperty("--progress", String(factor));
      })
        .then(() => toast("ffmpeg is ready"))
        .catch((err: unknown) => {
          if (!(err instanceof ApiError && err.isCancelled)) toast(`Couldn't download ffmpeg. ${errorText(err)}`, { bad: true });
        })
        .finally(() => {
          ffJob = null;
          ffProgress.hidden = true;
          ffBar.style.setProperty("--progress", "0");
          if (alive()) background(drawFfmpeg());
        })
    );
  }
  background(drawFfmpeg());

  const fadeInput = (target: Ref<number>, label: string): HTMLInputElement => {
    const input = elem("input", { type: "number", min: "0", max: "5", step: "0.1", value: String(target.read(settings)), "aria-label": label });
    input.addEventListener("input", () => {
      const value = input.valueAsNumber;
      if (Number.isFinite(value)) update(target, Math.round(value * 10) / 10);
    });
    refreshers.push(() => {
      if (document.activeElement !== input) input.value = String(target.read(settings));
    });
    return input;
  };
  const fadeIn = ref("editor", "fade_in_s");
  const fadeOut = ref("editor", "fade_out_s");
  const ffmpegPath = ref("editor", "ffmpeg");
  const fadeRow = elem(
    "div",
    { class: "row" },
    elem("span", { class: "dim" }, "In"),
    fadeInput(fadeIn, "Fade in"),
    elem("span", { class: "dim" }, "Out"),
    fadeInput(fadeOut, "Fade out"),
    elem("span", { class: "dim" }, "seconds")
  );

  section(
    "editor",
    null,
    group(
      "ffmpeg",
      row(elem("div", { class: "label" }, "Status"), ffState, ffHelp, null),
      belowField(
        "Location",
        ffmpegPath.path,
        pathRow(ffmpegPath, "program", "Find it automatically"),
        "Leave empty to use the copy Backtrack downloads or one on your PATH."
      )
    ),
    group(
      "New clips",
      segField("Export with", ref("editor", "export_device"), DEVICES, "The default for new exports. You can change it for each export."),
      field("Fade new clips", fadeIn.path, fadeRow, "Fade from and to black. 0 means no fade.", { group: true, extraPaths: [fadeOut.path] }),
      checkField("Snap to quiet moments", ref("editor", "snap_to_quiet"), "Trim handles stick to pauses in the sound.")
    )
  );
}
