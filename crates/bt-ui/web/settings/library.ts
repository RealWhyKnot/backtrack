import { pick } from "../api.ts";
import { elem, clear, iconButton, button, toast } from "../dom.ts";
import { openImport } from "../import.ts";
import { errorText, ref, type Kit, type Msg } from "./form.ts";

export function librarySection({ s: settings, saved, update, messages, section, group, field, belowField, pathRow }: Kit): { redraw: () => void } {
  const watch = elem("div", { class: "stack" });
  const folders = ref("library", "watch_folders");

  function drawWatch(): void {
    clear(watch);
    for (const key of [...messages.keys()]) if (key.startsWith("library.watch_folders.")) messages.delete(key);
    watch.hidden = settings.library.watch_folders.length === 0;
    settings.library.watch_folders.forEach((folder, index) => {
      const input = elem("input", {
        type: "text",
        class: "path",
        value: folder,
        spellcheck: "false",
        maxlength: "32767",
        "aria-label": `Extra folder ${index + 1}`,
      });
      input.addEventListener("change", () => {
        const next = settings.library.watch_folders.slice();
        next[index] = input.value;
        update(folders, next);
      });
      const msg: Msg = Object.assign(elem("div", { class: "msg", role: "alert" }), { control: input });
      messages.set(`library.watch_folders.${index}`, msg);
      watch.append(
        elem(
          "div",
          { class: "row" },
          input,
          iconButton("close", "Remove folder", {
            onclick: () => {
              const next = settings.library.watch_folders.slice();
              next.splice(index, 1);
              update(folders, next);
              drawWatch();
            },
          })
        ),
        msg
      );
    });
  }
  drawWatch();

  const addFolder = button(
    "Add folder",
    {
      onclick: () => {
        pick("folder", null)
          .then((point) => {
            if (point && !settings.library.watch_folders.includes(point)) {
              update(folders, settings.library.watch_folders.concat([point]));
              drawWatch();
            }
          })
          .catch((err: unknown) => {
            toast(errorText(err), { bad: true });
          });
      },
    },
    "plus"
  );

  section(
    "library",
    null,
    group(
      null,
      belowField("Clips folder", "library.clips_folder", pathRow(ref("library", "clips_folder"), "folder", saved.default_clips_folder), "One folder per game"),
      belowField("Also show videos from", folders.path, watch, "Videos stay in their folders.", addFolder),
      field("Import videos", "library.import", button("Import videos", { onclick: openImport }, "folder"), "Copy or move existing videos into game folders.", {
        group: true,
      })
    )
  );

  return { redraw: drawWatch };
}
