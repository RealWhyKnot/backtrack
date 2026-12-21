import { api, on, watchJob, cancelJob } from "./api.ts";
import { elem, clear, button, seg, modal, toast, fmtBytes, fileName } from "./dom.ts";
import { messageOf } from "./error-message.ts";
import { loadQuickImport } from "./import-sources.ts";
import { expect } from "./shape.ts";
import {
  isImportPlanResponse,
  isImportReport,
  isImportRunResponse,
  isPickResponse,
  type ImportPlan,
  type ImportReport,
  type PlanEntry,
  type Skip,
  type SourceProblem,
} from "./shapes.ts";

const SHOWN = 6;

type ImportMode = "move" | "copy";

type Group = { game: string; entries: PlanEntry[]; input: HTMLInputElement };

function warn(error: unknown): void {
  console.warn(error);
}

function videos(count: number): string {
  return count === 1 ? "1 video" : `${count} videos`;
}

function skipText(skip: Skip | null): string {
  if (!skip) return "";
  switch (skip.kind) {
    case "duplicate":
      return `Same video as ${fileName(skip.of)}`;
    case "track":
      return `Separate audio track for ${fileName(skip.of)}`;
    case "in_clips_folder":
      return "Already in your clips folder";
    case "empty":
      return "The file is empty";
  }
}

function doneText(res: ImportReport): string {
  const size = fmtBytes(res.bytes);
  if (res.moved && res.copied) return `Moved ${videos(res.moved)} and copied ${videos(res.copied)} (${size}).`;
  if (res.moved) return `Moved ${videos(res.moved)} (${size}).`;
  if (res.copied) return `Copied ${videos(res.copied)} (${size}).`;
  return "Nothing was imported.";
}

function countsText(res: ImportReport): string {
  const parts: string[] = [];
  if (res.skipped) parts.push(`${res.skipped} skipped`);
  const failed = res.failed + res.problems.length;
  if (failed) parts.push(`${failed} failed`);
  if (res.cancelled) parts.push(`${res.cancelled} not imported because you stopped it`);
  return parts.length ? parts.join(", ") + "." : "";
}

async function pickSources(kind: "folder" | "videos"): Promise<string[]> {
  const res = await api.post("/api/dialog", { kind, start: null }, isPickResponse);
  if (res.paths.length) return res.paths;
  return res.path ? [res.path] : [];
}

function fileList(rows: HTMLElement[]): HTMLUListElement {
  const list = elem("ul", { class: "imp-files" });
  const extra = rows.length - SHOWN;
  const visible = extra > 1 ? rows.slice(0, SHOWN) : rows;
  for (const row of visible) list.append(row);
  if (extra > 1) {
    const more = elem(
      "li",
      null,
      button(`Show ${extra} more`, {
        cls: "small quiet",
        onclick: () => {
          more.remove();
          for (const row of rows.slice(SHOWN)) list.append(row);
        },
      })
    );
    list.append(more);
  }
  return list;
}

function problemRows(problems: readonly SourceProblem[]): HTMLElement[] {
  return problems.map((project) =>
    elem("li", { title: project.path }, elem("span", null, fileName(project.path)), elem("span", { class: "error-text" }, project.error))
  );
}

let hidden: HTMLDialogElement | null = null;

function reopen(dlg: HTMLDialogElement): void {
  if (dlg.open) return;
  document.body.append(dlg);
  dlg.showModal();
}

export function openImport(): HTMLDialogElement {
  if (hidden) {
    const dlg = hidden;
    hidden = null;
    reopen(dlg);
    return dlg;
  }
  let mode: ImportMode = "move";
  let job: number | null = null;
  let isStarting = false;
  let isFinished = false;
  let isStopping = false;
  let groups: Group[] = [];
  let offProgress: (() => void) | null = null;
  let sourcesAbort: AbortController | null = null;
  let stepKind: "start" | "loading" | "plan" | "run" | "result" | "error" = "start";

  function stopSourcesFetch(): void {
    sourcesAbort?.abort();
    sourcesAbort = null;
  }

  const body = elem("div", { class: "imp" });
  const dlg = modal({
    title: "Import videos",
    body,
    foot: null,
    wide: 640,
    onClose: () => {
      if ((isStarting || job !== null) && !isFinished && !isStopping) {
        hidden = dlg;
        return;
      }
      stopSourcesFetch();
      if (offProgress) offProgress();
    },
  });
  const footEl = dlg.querySelector(".dlg-foot");
  if (!(footEl instanceof HTMLElement)) throw new Error(".dlg-foot is missing from the dialog");
  const foot: HTMLElement = footEl;
  dlg.addEventListener("cancel", (event) => {
    if (isStarting) event.preventDefault();
  });

  function setFoot(...items: HTMLElement[]): void {
    clear(foot).append(elem("div", { class: "spacer" }), ...items);
  }

  function showError(message: string): void {
    body.append(elem("p", { class: "error-text", role: "alert" }, message));
  }

  function start(): void {
    stopSourcesFetch();
    stepKind = "start";
    const quickHost = elem("div", { class: "imp-quick-host" });
    clear(body).append(
      elem(
        "p",
        null,
        "Pick a folder or some videos from another recorder, like ShadowPlay, OBS or Medal. Backtrack sorts them into your clips folder by game."
      ),
      quickHost,
      elem(
        "div",
        { class: "row imp-pick" },
        button(
          "Pick a folder",
          {
            cls: "primary",
            onclick: () => {
              void choose("folder").catch(warn);
            },
          },
          "folder"
        ),
        button(
          "Pick videos",
          {
            onclick: () => {
              void choose("videos").catch(warn);
            },
          },
          "film"
        )
      )
    );
    setFoot(
      button("Cancel", {
        onclick: () => {
          dlg.close();
        },
      })
    );
    const first = body.querySelector("button");
    if (first) first.focus();
    const abort = new AbortController();
    sourcesAbort = abort;
    void loadQuickImport({
      host: quickHost,
      signal: abort.signal,
      isCurrent: () => dlg.open && stepKind === "start",
      onImport: (paths) => {
        void planPaths(paths, "copy").catch(warn);
      },
    }).catch(warn);
  }

  async function planPaths(sources: string[], defaultMode: ImportMode): Promise<void> {
    stopSourcesFetch();
    stepKind = "loading";
    mode = defaultMode;
    clear(body).append(elem("p", null, "Looking for videos"));
    setFoot(
      button("Cancel", {
        onclick: () => {
          dlg.close();
        },
      })
    );
    try {
      const reply = await api.post("/api/import/plan", { items: sources.map((source) => ({ source, game: null })) }, isImportPlanResponse);
      if (dlg.open) showPlan(reply.plan, reply.clips_dir);
    } catch (err) {
      start();
      showError(messageOf(err));
    }
  }

  async function choose(kind: "folder" | "videos"): Promise<void> {
    let sources: string[];
    try {
      sources = await pickSources(kind);
    } catch (err) {
      showError(messageOf(err));
      return;
    }
    if (!sources.length) return;
    await planPaths(sources, "move");
  }

  function showPlan(plan: ImportPlan, clipsDir: string): void {
    stepKind = "plan";
    const ready = plan.entries.filter((err) => err.destination);
    const skipped = plan.entries.filter((err) => !err.destination);
    const convertCount = plan.entries.filter((entry) => entry.will_convert).length;
    clear(body);
    if (!ready.length) {
      body.append(elem("p", null, plan.entries.length || plan.problems.length ? "None of these can be imported." : "There are no videos to import there."));
    }
    const byGame = new Map<string, PlanEntry[]>();
    for (const err of ready) {
      const key = err.game ?? "";
      const rows = byGame.get(key) ?? [];
      rows.push(err);
      byGame.set(key, rows);
    }
    groups = [...byGame.entries()]
      .sort((first, box) => Number(first[0] === "") - Number(box[0] === "") || first[0].localeCompare(box[0]))
      .map(([game, entries]) => ({
        game,
        entries,
        input: elem("input", { type: "text", value: game, placeholder: "No game", spellcheck: "false", "aria-label": `Game for ${videos(entries.length)}` }),
      }));
    if (ready.length) {
      body.append(
        elem("p", null, `${videos(ready.length)}, ${fmtBytes(plan.bytes)}, going into ${clipsDir}. Edit a game name to change where that group goes.`)
      );
      if (convertCount > 0) {
        const convertText =
          convertCount === 1 ? "1 clip will be converted to MP4 automatically." : `${convertCount} clips will be converted to MP4 automatically.`;
        body.append(elem("p", { class: "note-text imp-convert-note" }, convertText));
      }
    }
    for (const game of groups) {
      const size = game.entries.reduce((count, err) => count + err.size, 0);
      body.append(
        elem(
          "section",
          { class: "imp-group" },
          elem("div", { class: "imp-head" }, game.input, elem("span", { class: "dim num" }, `${videos(game.entries.length)}, ${fmtBytes(size)}`)),
          fileList(game.entries.map((err) => elem("li", { title: err.source }, fileName(err.source))))
        )
      );
    }
    if (skipped.length) {
      body.append(
        elem(
          "section",
          { class: "imp-group" },
          elem("h3", null, `Skipped (${skipped.length})`),
          fileList(
            skipped.map((err) =>
              elem("li", { title: err.source }, elem("span", null, fileName(err.source)), elem("span", { class: "dim" }, skipText(err.skip)))
            )
          )
        )
      );
    }
    if (plan.problems.length) {
      body.append(elem("section", { class: "imp-group" }, elem("h3", null, `Can't import (${plan.problems.length})`), fileList(problemRows(plan.problems))));
    }
    if (!ready.length) {
      setFoot(
        button("Pick something else", { onclick: start }),
        button("Close", {
          cls: "primary",
          onclick: () => {
            dlg.close();
          },
        })
      );
      return;
    }
    const help = elem("span", { class: "dim" });
    const go = button("", {
      cls: "primary",
      onclick: () => {
        void run().catch(warn);
      },
    });
    const label = (): void => {
      go.textContent = `${mode === "move" ? "Move" : "Copy"} ${videos(ready.length)}`;
      help.textContent = mode === "move" ? "The videos leave their old folder." : "The originals stay where they are.";
    };
    label();
    body.append(
      elem(
        "div",
        { class: "row imp-mode" },
        seg<ImportMode>(
          [
            { value: "move", label: "Move" },
            { value: "copy", label: "Copy" },
          ],
          mode,
          (value) => {
            mode = value;
            label();
          },
          { "aria-label": "Move or copy" }
        ),
        help
      )
    );
    setFoot(button("Back", { onclick: start }), go);
    go.focus();
  }

  async function run(): Promise<void> {
    stepKind = "run";
    const items: { source: string; game: string }[] = [];
    for (const group of groups) {
      const game = group.input.value.trim();
      for (const err of group.entries) items.push({ source: err.source, game });
    }
    const fill = elem("div");
    const bar = elem("div", { class: "progress" }, fill);
    const now = elem("div", { class: "imp-now" }, mode === "move" ? "Moving" : "Copying");
    const amount = elem("span", { class: "dim num" });
    clear(body).append(elem("div", { class: "stack imp-run" }, now, bar, amount));
    const stop = button("Stop", {
      onclick: () => {
        isStopping = true;
        stop.disabled = true;
        stop.textContent = "Stopping";
        if (job !== null) void cancelJob(job).catch(warn);
      },
    });
    setFoot(
      button("Hide", {
        onclick: () => {
          dlg.close();
        },
      }),
      stop
    );
    let res;
    isStarting = true;
    try {
      res = await api.post("/api/import", { items, mode }, isImportRunResponse);
    } catch (err) {
      showPlanError(messageOf(err));
      return;
    } finally {
      isStarting = false;
    }
    if (res.already_running) {
      showPlanError("Another import is still running. Wait for it to finish, then try again.");
      return;
    }
    const jobId = res.job;
    job = jobId;
    if (stop.disabled) void cancelJob(jobId).catch(warn);
    offProgress = on("import_progress", (match) => {
      if (match.job !== jobId) return;
      const verb = mode === "move" ? "Moving" : "Copying";
      const count = Math.min(match.files_done + 1, match.files_total);
      now.textContent = match.current ? `${verb} ${count} of ${match.files_total}: ${fileName(match.current)}` : verb;
      amount.textContent = `${fmtBytes(match.bytes_done)} of ${fmtBytes(match.bytes_total)}`;
    });
    let report: ImportReport | null = null;
    let error: string | null = null;
    try {
      const result = await watchJob(jobId, (factor) => {
        fill.style.setProperty("--progress", String(factor));
      });
      const parsed: unknown = typeof result === "string" ? JSON.parse(result) : result;
      report = parsed === null ? null : expect(parsed, isImportReport, "the import report");
    } catch (err) {
      error = messageOf(err);
    }
    isFinished = true;
    offProgress();
    offProgress = null;
    const wasHidden = hidden === dlg;
    if (wasHidden) hidden = null;
    showResult(report, error);
    if (wasHidden) noticeResult(report, error);
  }

  function noticeResult(report: ImportReport | null, error: string | null): void {
    const isBad = !report || report.failed + report.problems.length > 0;
    const text = report ? [doneText(report), countsText(report)].filter(Boolean).join(" ") : (error ?? "The import stopped.");
    toast(text, {
      bad: isBad,
      action: "Show",
      onAction: () => {
        reopen(dlg);
      },
    });
  }

  function showPlanError(message: string): void {
    stepKind = "error";
    clear(body);
    showError(message);
    setFoot(
      button("Back", { onclick: start }),
      button("Close", {
        cls: "primary",
        onclick: () => {
          dlg.close();
        },
      })
    );
  }

  function showResult(report: ImportReport | null, error: string | null): void {
    stepKind = "result";
    clear(body);
    if (!report) {
      showError(error ?? "The import stopped.");
      setFoot(
        button("Close", {
          cls: "primary",
          onclick: () => {
            dlg.close();
          },
        })
      );
      return;
    }
    body.append(elem("p", { class: "imp-done", role: "status" }, doneText(report)));
    const counts = countsText(report);
    if (counts) body.append(elem("p", null, counts));
    const failed = report.results.filter((posX) => posX.outcome === "failed").map((posX) => ({ path: posX.source, error: posX.error ?? "" }));
    const notes = report.results.flatMap((posX) => (posX.note ? [{ path: posX.source, error: posX.note }] : []));
    const problems = [...failed, ...notes, ...report.problems];
    if (problems.length) {
      body.append(elem("section", { class: "imp-group" }, elem("h3", null, "Problems"), fileList(problemRows(problems))));
    }
    const close = button("Close", {
      cls: "primary",
      onclick: () => {
        dlg.close();
      },
    });
    setFoot(
      button("Import more", {
        onclick: () => {
          job = null;
          isFinished = false;
          start();
        },
      }),
      close
    );
    close.focus();
  }

  start();
  return dlg;
}
