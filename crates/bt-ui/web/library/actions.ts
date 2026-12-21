import { button, elem, type IconName } from "../dom.ts";

export type ClipAction = { label: string; icon: IconName; run: () => void; disabled?: boolean };

export class ClipMenu {
  private trigger: HTMLButtonElement | null = null;
  private readonly menu = elem("div", { class: "clip-menu", role: "menu", "aria-label": "Clip actions" });

  private readonly onClose: () => void;

  constructor(onClose: () => void) {
    this.onClose = onClose;
  }

  get isOpen(): boolean {
    return this.trigger !== null;
  }

  private readonly dismiss = (event: Event): void => {
    const target = event.target;
    if (target instanceof Node && (this.menu.contains(target) || this.trigger?.contains(target))) return;
    this.close(false);
  };

  private readonly close = (shouldRestore: boolean): void => {
    const trigger = this.trigger;
    this.trigger = null;
    document.removeEventListener("pointerdown", this.dismiss, true);
    document.removeEventListener("focusin", this.dismiss, true);
    document.removeEventListener("scroll", this.dismiss, true);
    window.removeEventListener("resize", this.dismiss);
    this.menu.onkeydown = null;
    this.menu.remove();
    this.menu.replaceChildren();
    trigger?.setAttribute("aria-expanded", "false");
    if (shouldRestore && trigger?.isConnected) trigger.focus({ preventScroll: true });
    this.onClose();
  };

  release(container: HTMLElement): void {
    if (this.trigger && container.contains(this.trigger)) this.close(false);
  }

  show(trigger: HTMLButtonElement, actions: ClipAction[], isFromEnd = false): void {
    const isOpen = this.trigger === trigger;
    if (this.trigger) this.close(isOpen);
    if (isOpen) return;
    this.trigger = trigger;
    const items = actions.map(({ label, icon, run, disabled }) =>
      button(
        label,
        {
          role: "menuitem",
          tabindex: "-1",
          disabled,
          cls: icon === "trash" ? "danger" : "quiet",
          onclick: () => {
            this.close(true);
            run();
          },
        },
        icon
      )
    );
    this.menu.append(...items);
    const active = items.filter((item) => !item.disabled);
    this.menu.onkeydown = (event) => {
      event.stopPropagation();
      const index = active.findIndex((item) => item === document.activeElement);
      let next: number;
      switch (event.key) {
        case "ArrowDown":
          next = (index + 1) % active.length;
          break;
        case "ArrowUp":
          next = (index + active.length - 1) % active.length;
          break;
        case "End":
          next = active.length - 1;
          break;
        case "Home":
          next = 0;
          break;
        case "Tab":
        case "Escape":
          this.close(true);
          if (event.key === "Escape") event.preventDefault();
          return;
        default:
          return;
      }
      event.preventDefault();
      active[next]?.focus();
    };
    trigger.setAttribute("aria-expanded", "true");
    document.body.append(this.menu);
    const anchor = trigger.getBoundingClientRect();
    const box = this.menu.getBoundingClientRect();
    const top = anchor.bottom + box.height + 8 < innerHeight ? anchor.bottom + 4 : anchor.top - box.height - 4;
    this.menu.style.setProperty("--menu-left", `${Math.max(8, anchor.right - box.width)}px`);
    this.menu.style.setProperty("--menu-top", `${Math.max(8, top)}px`);
    active[isFromEnd ? active.length - 1 : 0]?.focus({ preventScroll: true });
    document.addEventListener("pointerdown", this.dismiss, true);
    document.addEventListener("focusin", this.dismiss, true);
    document.addEventListener("scroll", this.dismiss, true);
    window.addEventListener("resize", this.dismiss);
  }
}
