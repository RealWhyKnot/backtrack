import { api, on, pick } from "../api.ts";
import { elem, clear, button, toast, fileName } from "../dom.ts";
import { isCandidatesResponse, type Candidate } from "../shapes.ts";
import { background, errorText, partList, ref, type Kit, type Ref } from "./form.ts";

const CAND_WAIT_MS = 15000;
const CANDS_SHOWN = 10;

export function detectionSection({ s: settings, update, refreshers, offs, section, group, row, checkField, belowField, listEditor }: Kit): void {
  const always = ref("detection", "always");
  const never = ref("detection", "never");

  function addExe(target: Ref<string[]>, other: Ref<string[]>, exe: string): void {
    const name = exe.trim();
    if (!name) return;
    const lower = name.toLowerCase();
    const list = target.read(settings).filter((posX) => posX.toLowerCase() !== lower);
    list.push(name);
    update(
      other,
      other.read(settings).filter((posX) => posX.toLowerCase() !== lower)
    );
    update(target, list);
  }

  function addProgram(target: Ref<string[]>, other: Ref<string[]>): () => void {
    return () => {
      pick("program", null)
        .then((point) => {
          if (!point) return;
          addExe(target, other, fileName(point));
        })
        .catch((err: unknown) => {
          toast(errorText(err), { bad: true });
        });
    };
  }

  const candList = elem("div", { class: "cands", role: "group", "aria-labelledby": "f-detection-candidates-label", hidden: true });
  const candNote = elem("div", { class: "help" });
  let candidates: Candidate[] | null = null;
  let isCandWaiting = false;
  let isCandLate = false;
  let candTimer = 0;
  const candPart = partList(CANDS_SHOWN, () => {
    drawCandidates();
  });

  function drawCandidates(): void {
    clear(candList);
    candList.hidden = true;
    candPart.search.hidden = true;
    if (isCandWaiting && !candidates) {
      candNote.textContent = "Looking at what's running";
      return;
    }
    if (!candidates) {
      candNote.textContent = isCandLate ? "Backtrack didn't answer in time. Try again." : "Shows how Backtrack identifies games.";
      return;
    }
    candNote.textContent = candidates.length ? "Programs with a window, best match first." : "Nothing with a window is running.";
    candList.hidden = candidates.length === 0;
    const { shown, extra, none } = candPart.pick(candidates, (clip) => `${clip.name || ""} ${clip.exe}`);
    if (none) candList.append(elem("div", { class: "dim" }, "Nothing matches"));
    for (const clip of shown) {
      const lower = clip.exe.toLowerCase();
      const isAlways = settings.detection.always.some((posX) => posX.toLowerCase() === lower);
      const isNever = settings.detection.never.some((posX) => posX.toLowerCase() === lower);
      candList.append(
        elem(
          "div",
          { class: "cand" },
          elem("div", { class: "who", title: clip.exe }, elem("span", null, clip.name || clip.exe), elem("small", null, clip.exe)),
          elem("span", { class: "score" + (clip.is_game ? " game" : "") }, clip.is_game ? "Game" : "Not a game"),
          elem(
            "div",
            { class: "acts" },
            button("Always record", {
              cls: "small",
              "aria-pressed": String(isAlways),
              onclick: () => {
                addExe(always, never, clip.exe);
              },
            }),
            button("Never record", {
              cls: "small",
              "aria-pressed": String(isNever),
              onclick: () => {
                addExe(never, always, clip.exe);
              },
            })
          ),
          clip.reasons.length ? elem("div", { class: "why" }, clip.reasons.join(" · ")) : null
        )
      );
    }
    if (extra) candList.append(elem("div", null, candPart.more(extra)));
  }
  refreshers.push(drawCandidates);
  offs.push(
    on("candidates", (match) => {
      clearTimeout(candTimer);
      candidates = match.candidates;
      isCandWaiting = false;
      isCandLate = false;
      drawCandidates();
    })
  );
  offs.push(() => {
    clearTimeout(candTimer);
  });

  const candButton = button(
    "Check running programs",
    {
      onclick: () => {
        isCandWaiting = true;
        isCandLate = false;
        candidates = null;
        drawCandidates();
        clearTimeout(candTimer);
        candTimer = setTimeout(() => {
          if (!isCandWaiting) return;
          isCandWaiting = false;
          isCandLate = true;
          drawCandidates();
        }, CAND_WAIT_MS);
        background(
          api.send("POST", "/api/detection/candidates", {}).catch((err: unknown) => {
            clearTimeout(candTimer);
            isCandWaiting = false;
            drawCandidates();
            toast(errorText(err), { bad: true });
          })
        );
      },
    },
    "refresh"
  );
  background(
    api.get("/api/detection/candidates", isCandidatesResponse).then((res) => {
      if (res.candidates && !candidates) {
        candidates = res.candidates;
        drawCandidates();
      }
    })
  );

  section(
    "detection",
    null,
    group(
      null,
      checkField("Detect games automatically", ref("detection", "enabled"), "With detection off, only Always entries record."),
      checkField("Use games installed through Steam, Epic, GOG, EA, Ubisoft and Battle.net", ref("detection", "use_launcher_libraries")),
      checkField("Use the Xbox Game Bar list", ref("detection", "use_game_bar_list")),
      checkField("Use Discord's list of games", ref("detection", "use_discord_list"), "Downloaded from Discord about once a week.")
    ),
    group(
      "Your lists",
      belowField("Always record", always.path, listEditor(always, "Nothing yet"), null, button("Add program", { onclick: addProgram(always, never) }, "plus")),
      belowField("Never record", never.path, listEditor(never, "Nothing yet"), null, button("Add program", { onclick: addProgram(never, always) }, "plus"))
    ),
    group(
      null,
      row(elem("div", { class: "label", id: "f-detection-candidates-label" }, "Running now"), candButton, candNote, null, {
        below: elem("div", { class: "stack" }, candPart.search, candList),
      })
    )
  );
}
