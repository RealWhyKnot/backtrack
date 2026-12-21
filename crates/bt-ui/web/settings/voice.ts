import { api, on, watchJob, cancelJob, ApiError } from "../api.ts";
import { elem, clear, icon, button, select, toast, fmtBytes, type Choice } from "../dom.ts";
import { isJobStartResponse, isVoiceResponse, type VoiceStatus } from "../shapes.ts";
import { background, errorText, ref, type Kit } from "./form.ts";

function spoken(text: string): string {
  const named = text.replace(/\bbacktrack\b/g, "Backtrack");
  return named.charAt(0).toUpperCase() + named.slice(1);
}

export function voiceSection({ s: settings, info, update, refreshers, offs, alive, section, group, row, field, checkField }: Kit): void {
  const packState = elem("div", { class: "ff-state" });
  const packHelp = elem("div", { class: "help" });
  const packBar = elem("div");
  const packProgress = elem("div", { class: "progress", hidden: true }, packBar);
  const examples = elem("ul", { class: "phrases" });
  const aliases = elem("ul", { class: "voice-aliases" });
  const others = elem(
    "dl",
    { class: "help voice-more" },
    elem("dt", null, "After “Backtrack”"),
    elem("dd", null, aliases),
    elem("dt", null, "Clip lengths"),
    elem("dd", null, "“Clip the last” or “save the last”"),
    elem("dd", null, "10, 15, 20, 30, 45 or 90 seconds"),
    elem("dd", null, "1, 2, 3 or 5 minutes"),
    elem("dt", null, "Optional words"),
    elem("dd", null, "“Hey” or “okay” before, “please” after")
  );
  const heardText = elem("span", { class: "heard-text dim" }, "Nothing yet");
  const heardResult = elem("span", { class: "heard-result" });
  let packJob: number | null = null;

  async function drawPack(): Promise<void> {
    let res;
    try {
      res = await api.get("/api/voice", isVoiceResponse);
    } catch (err) {
      clear(packState).append(
        button("Try again", {
          onclick: () => {
            background(drawPack());
          },
        })
      );
      clear(packHelp).append(elem("span", { class: "error-text" }, errorText(err)));
      return;
    }
    clear(packState);
    clear(packHelp);
    if (res.job && !packJob) followDownload(res.job);
    drawPhrases(res.voice);
    if (packJob) {
      packHelp.textContent = "Downloading speech recognition";
      packState.append(
        packProgress,
        button("Cancel", {
          onclick: () => {
            if (packJob !== null) background(cancelJob(packJob));
          },
        })
      );
      return;
    }
    if (res.voice.ready) {
      packHelp.textContent = "English only. Speech stays on this PC.";
      packState.append(elem("span", { class: "ok-text" }, icon("check"), elem("span", null, "Ready")));
    } else {
      packHelp.textContent = `English on this PC · one-time ${fmtBytes(res.voice.download_bytes)} download.`;
      packState.append(
        button("Download", {
          cls: "primary",
          onclick: () => {
            background(startDownload());
          },
        })
      );
    }
  }

  function drawPhrases(voice: VoiceStatus): void {
    clear(examples).append(...voice.phrases.map((phrase) => elem("li", { title: spoken(phrase) }, `"${spoken(phrase)}"`)));
    const extra = voice.commands.filter((command) => !voice.phrases.some((phrase) => phrase.endsWith(` ${command}`)));
    aliases.replaceChildren(...extra.map((command) => elem("li", null, command)));
  }

  async function startDownload(): Promise<void> {
    try {
      const res = await api.post("/api/voice/download", {}, isJobStartResponse);
      followDownload(res.job);
    } catch (err) {
      toast(errorText(err), { bad: true });
    }
  }

  function followDownload(id: number): void {
    packJob = id;
    packProgress.hidden = false;
    background(drawPack());
    background(
      watchJob(id, (factor) => {
        packBar.style.setProperty("--progress", String(factor));
      })
        .then(() => toast("Speech recognition is ready"))
        .catch((err: unknown) => {
          if (!(err instanceof ApiError && err.isCancelled)) toast(`Couldn't download speech recognition. ${errorText(err)}`, { bad: true });
        })
        .finally(() => {
          packJob = null;
          packProgress.hidden = true;
          packBar.style.setProperty("--progress", "0");
          if (alive()) background(drawPack());
        })
    );
  }
  background(drawPack());

  offs.push(
    on("voice_heard", (match) => {
      heardText.className = "heard-text";
      heardText.textContent = `"${spoken(match.text)}"`;
      heardText.title = match.text;
      clear(heardResult);
      if (match.saved) heardResult.append(elem("span", { class: "ok-text" }, icon("check"), elem("span", null, "Command heard")));
      else heardResult.append(elem("span", { class: "dim" }, "Not a command"));
    })
  );

  const micOptions: Choice<string>[] = [{ value: "", label: "Default microphone" }].concat(
    info.microphones.map((match) => ({ value: match.id, label: match.name }))
  );
  const micDevice = ref("voice", "microphone_device");
  const micSelect = select(micOptions, settings.voice.microphone_device || "", (value) => {
    update(micDevice, value);
  });
  refreshers.push(() => {
    micSelect.value = settings.voice.microphone_device || "";
    micSelect.disabled = !settings.voice.enabled;
  });

  section(
    "voice",
    null,
    group(
      null,
      checkField("Listen for voice commands", ref("voice", "enabled"), "Start commands with “Backtrack”."),
      row(elem("div", { class: "label" }, "Speech recognition"), packState, packHelp, null),
      field("Microphone", micDevice.path, micSelect, () =>
        !info.microphones.length
          ? "No microphones found"
          : settings.voice.enabled
            ? "Can differ from your recording microphone."
            : "Enable voice commands to choose a microphone."
      )
    ),
    group(
      "What to say",
      row(elem("div", { class: "label" }, "Examples"), null, null, null, { below: elem("div", { class: "stack" }, examples, others) }),
      row(elem("div", { class: "label" }, "Last heard"), heardResult, elem("div", { class: "help heard" }, heardText), null)
    )
  );
}
