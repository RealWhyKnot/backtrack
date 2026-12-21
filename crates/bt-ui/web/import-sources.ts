import { api } from "./api.ts";
import { elem, clear, button, fmtBytes } from "./dom.ts";
import { isImportSourcesResponse, type ImportSource } from "./shapes.ts";

export type QuickImportOptions = {
  host: HTMLElement;
  signal: AbortSignal;
  isCurrent: () => boolean;
  onImport: (paths: string[]) => void;
};

function clipCountText(count: number): string {
  return count === 1 ? "1 clip" : `${count} clips`;
}

function conversionText(source: ImportSource, isFfmpegReady: boolean): string | null {
  if (source.needs_conversion <= 0) return null;
  return isFfmpegReady ? "converts to MP4" : "needs ffmpeg for MP4";
}

function renderSources(host: HTMLElement, sources: readonly ImportSource[], isFfmpegReady: boolean, onImport: (paths: string[]) => void): void {
  clear(host);
  if (!sources.length) {
    host.append(elem("p", { class: "note-text imp-sources-status" }, "No other clipping apps found. Pick a folder or videos below."));
    return;
  }
  const boxes = sources.map((source) => {
    const checkbox = elem("input", { type: "checkbox", checked: true, "aria-label": `Include ${source.name}` });
    return { source, checkbox };
  });
  const importBtn = button("Import selected", {
    cls: "primary",
    onclick: () => {
      const paths = boxes.filter((item) => item.checkbox.checked).flatMap((item) => item.source.paths);
      if (paths.length) onImport(paths);
    },
  });
  const syncButton = (): void => {
    importBtn.disabled = !boxes.some((item) => item.checkbox.checked);
  };
  for (const item of boxes) {
    item.checkbox.addEventListener("change", syncButton);
  }
  const rows = boxes.map(({ source, checkbox }) => {
    const tag = conversionText(source, isFfmpegReady);
    return elem(
      "label",
      { class: "imp-source-row" },
      checkbox,
      elem("span", { class: "imp-source-name", title: source.name }, source.name),
      tag ? elem("span", { class: "imp-source-tag" }, tag) : null,
      elem("span", { class: "dim num imp-source-meta" }, `${clipCountText(source.clip_count)}, ${fmtBytes(source.total_bytes)}`)
    );
  });
  host.append(
    elem(
      "section",
      { class: "imp-group imp-quick" },
      elem("h3", null, "Quick import"),
      elem("div", { class: "imp-source-list" }, rows),
      elem("div", { class: "row imp-quick-actions" }, importBtn)
    )
  );
}

export async function loadQuickImport({ host, signal, isCurrent, onImport }: QuickImportOptions): Promise<void> {
  clear(host).append(elem("p", { class: "note-text imp-sources-status", role: "status" }, "Looking for other clipping apps..."));
  try {
    const reply = await api.get("/api/import/sources", isImportSourcesResponse, { signal });
    if (signal.aborted || !isCurrent()) return;
    renderSources(host, reply.sources, reply.ffmpeg_ready, onImport);
  } catch (err) {
    if (signal.aborted || !isCurrent()) return;
    console.warn(err);
    clear(host).append(elem("p", { class: "note-text imp-sources-status" }, "Couldn't look for other clipping apps. Pick a folder or videos below."));
  }
}
