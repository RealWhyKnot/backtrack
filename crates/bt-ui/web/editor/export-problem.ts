import { ApiError } from "../api.ts";
import { elem, button, toast } from "../dom.ts";
import { messageOf } from "../error-message.ts";
import { isString } from "../shape.ts";

export const PROCESSOR_RETRY = "Export on the processor";

export type ExportTrouble = { canRetryOnCpu: boolean; details: string | null };

export function troubleOf(err: unknown): ExportTrouble {
  if (!(err instanceof ApiError)) return { canRetryOnCpu: false, details: null };
  const { cpu_retry: cpuRetry, details } = err.data;
  return { canRetryOnCpu: cpuRetry === true, details: isString(details) ? details : null };
}

function copyDetails(details: string): void {
  navigator.clipboard.writeText(details).then(
    () => toast("Details copied"),
    (err: unknown) => toast(messageOf(err), { bad: true })
  );
}

export function problemBody(message: string, trouble: ExportTrouble): HTMLElement[] {
  const body: HTMLElement[] = [elem("p", null, "The export didn't finish."), elem("div", { class: "error-text out-summary fail-text" }, message)];
  if (trouble.canRetryOnCpu)
    body.push(
      elem("div", { class: "note-text" }, "Your graphics card couldn't encode this video. You can export it on the processor instead, which is slower.")
    );
  const { details } = trouble;
  if (details !== null) {
    body.push(
      elem(
        "div",
        { class: "row" },
        button("Copy details", {
          onclick: () => {
            copyDetails(details);
          },
        })
      )
    );
  }
  return body;
}
