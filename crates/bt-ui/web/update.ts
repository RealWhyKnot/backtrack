import { api, on, currentStatus } from "./api.ts";
import { elem, button, toast } from "./dom.ts";
import { messageOf } from "./error-message.ts";
import type { StatusEvent, UpdateStatus } from "./shapes.ts";
import { ref, type Form } from "./settings/form.ts";

type Tone = "good" | "bad" | "dim";

type Line = { text: string; tone: Tone };

function line(url: UpdateStatus | null, fallback: string): Line {
  if (!url) return { text: "Start Backtrack to check for updates.", tone: "dim" };
  const current = url.current ? url.current : fallback;
  if (!url.can_update) {
    return {
      text: /-(dev|[0-9a-f]{4})$/i.test(current) ? "This is a development build, so it doesn't update." : "This copy of Backtrack can't update itself.",
      tone: "dim",
    };
  }
  switch (url.state) {
    case "checking":
      return { text: "Checking for updates", tone: "dim" };
    case "downloading":
      return { text: `Downloading ${url.version ?? ""}`, tone: "dim" };
    case "up_to_date":
      return { text: "You're up to date.", tone: "good" };
    case "ready":
      return { text: `${url.version ?? ""} is ready to install.`, tone: "good" };
    case "unreachable":
      return { text: "Couldn't reach the update server. Check your internet connection and try again.", tone: "bad" };
    case "failed":
      return { text: url.notes, tone: "bad" };
    case "idle":
      return { text: "", tone: "dim" };
  }
}

export type UpdatesKit = Pick<Form, "section" | "group" | "checkField" | "segField" | "row">;

export type Updates = { banner: HTMLDivElement; off: () => void };

function warn(error: unknown): void {
  console.warn(error);
}

export function updates({ section, group, checkField, segField, row, version }: UpdatesKit & { version: string }): Updates {
  const versionText = elem("span", { class: "num" }, version);
  const stateText = elem("div", { class: "update-state dim", role: "status", hidden: true });
  const checkButton = button("Check now", {
    onclick: () => {
      void send("/api/update/check").catch(warn);
    },
  });
  const supportButton = button("Support", {
    title: "After you support me on Patreon, you can choose to show your display name and tier on my sites.",
    onclick: () => {
      void send("/api/support").catch(warn);
    },
  });
  const versionLabel = elem("div", { class: "label", id: "f-updates-version-label" }, "Version");
  const versionActions = elem("div", { class: "update-line", role: "group", "aria-labelledby": versionLabel.id }, checkButton, supportButton);
  const versionRow = row(versionLabel, versionActions, versionText, null, { below: stateText });

  const bannerTitle = elem("h3");
  const bannerNotes = elem("div", { class: "update-notes" });
  const applyButton = button("Restart to update", {
    cls: "primary",
    onclick: () => {
      void apply().catch(warn);
    },
  });
  const skipButton = button("Skip this version", {
    onclick: () => {
      void skip().catch(warn);
    },
  });
  const banner = elem(
    "div",
    { class: "update-banner", role: "region", "aria-label": "Update", hidden: true },
    bannerTitle,
    bannerNotes,
    elem("div", { class: "row" }, applyButton, skipButton)
  );

  section(
    "updates",
    null,
    group(
      null,
      checkField("Check for updates", ref("updates", "check"), "Checks daily while no game is recording."),
      segField(
        "Channel",
        ref("updates", "channel"),
        [
          { value: "stable", label: "Stable" },
          { value: "beta", label: "Beta" },
        ],
        "Beta gets updates sooner and may have more bugs."
      ),
      versionRow
    )
  );

  let shown: string | null = null;
  let isRestarting = false;

  async function send(path: string, body?: unknown): Promise<boolean> {
    try {
      await api.send("POST", path, body);
      return true;
    } catch (err) {
      toast(messageOf(err), { bad: true });
      return false;
    }
  }

  async function apply(): Promise<void> {
    applyButton.disabled = true;
    skipButton.disabled = true;
    isRestarting = true;
    stateText.className = "update-state dim";
    stateText.hidden = false;
    stateText.textContent = "Restarting to update";
    if (!(await send("/api/update/apply"))) {
      isRestarting = false;
      render(currentStatus());
    }
  }

  async function skip(): Promise<void> {
    if (shown && (await send("/api/update/skip", { version: shown }))) {
      banner.hidden = true;
    }
  }

  function render(message: StatusEvent | null): void {
    const isRunning = message?.running === true;
    const url = message?.running ? message.status.update : null;
    versionText.textContent = url?.current === undefined || url.current === "" ? version : url.current;
    checkButton.disabled = !url?.can_update || url.state === "checking" || url.state === "downloading";
    if (isRestarting && isRunning && url?.state !== "ready") isRestarting = false;
    if (isRestarting) return;
    const said = line(url, version);
    stateText.className = `update-state ${said.tone === "bad" ? "bad-text" : said.tone === "good" ? "ok-text" : "dim"}`;
    stateText.hidden = !said.text;
    if (stateText.textContent !== said.text) stateText.textContent = said.text;
    const readyVersion = url?.state === "ready" && url.version ? url.version : null;
    banner.hidden = readyVersion === null;
    applyButton.disabled = false;
    skipButton.disabled = false;
    if (readyVersion !== null && shown !== readyVersion) {
      shown = readyVersion;
      bannerTitle.textContent = `Backtrack ${readyVersion} is ready to install`;
    }
    bannerNotes.textContent = readyVersion !== null && url ? url.notes : "";
    bannerNotes.hidden = !bannerNotes.textContent.trim();
  }

  render(currentStatus());
  const off = on("status", render);
  return { banner, off };
}
