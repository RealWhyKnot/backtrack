import { api } from "../api.ts";
import { debounce, toast } from "../dom.ts";
import { isEmptyResponse } from "../shapes.ts";
import { messageOf } from "../error-message.ts";
import { warn } from "./errors.ts";
import { toSaved, type Project } from "./model.ts";

export type Autosave = { autosave: () => void; saveNow: () => void; stop: () => void };

export function createAutosave(path: string, getProject: () => Project | null): Autosave {
  let hasSaveFailed = false;
  let isUnsaved = false;
  let savedText: string | null = null;
  let saving = Promise.resolve();
  let isStopped = false;

  function snapshot(): { text: string; body: { path: string; project: Project } } | null {
    const project = getProject();
    if (!project) return null;
    const body = { path, project: toSaved(project) };
    return { text: JSON.stringify(body), body };
  }

  async function putProject(): Promise<void> {
    if (isStopped) return;
    const sent = snapshot();
    if (!sent) return;
    try {
      await api.put("/api/project", sent.body, isEmptyResponse);
      savedText = sent.text;
      if (snapshot()?.text === sent.text) isUnsaved = false;
      hasSaveFailed = false;
    } catch (err) {
      if (!hasSaveFailed) toast(`Your edits couldn't be saved. ${messageOf(err)}`, { bad: true });
      hasSaveFailed = true;
    }
  }

  const save = debounce(() => {
    saving = saving.then(putProject);
  }, 800);

  function autosave(): void {
    isUnsaved = true;
    save();
  }

  function saveNow(): void {
    if (!getProject() || !isUnsaved) return;
    save.cancel();
    const sent = snapshot();
    if (!sent || sent.text === savedText) return;
    void api.put("/api/project", sent.body, isEmptyResponse, { keepalive: true }).catch(warn);
    savedText = sent.text;
    isUnsaved = false;
  }

  function onUnload(event: BeforeUnloadEvent): void {
    const hasFailed = hasSaveFailed;
    saveNow();
    if (hasFailed) event.preventDefault();
  }

  window.addEventListener("beforeunload", onUnload);
  window.addEventListener("pagehide", saveNow);

  function stop(): void {
    isStopped = true;
    save.cancel();
    window.removeEventListener("beforeunload", onUnload);
    window.removeEventListener("pagehide", saveNow);
  }

  return { autosave, saveNow, stop };
}
