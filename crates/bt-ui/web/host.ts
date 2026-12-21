type Bridge = { postMessage: (message: string) => void };

function isBridge(value: unknown): value is Bridge {
  return typeof value === "object" && value !== null && typeof Reflect.get(value, "postMessage") === "function";
}

function bridge(): Bridge | null {
  const candidate: unknown = Reflect.get(globalThis, "ipc");
  return isBridge(candidate) ? candidate : null;
}

function names(value: string | null): string[] {
  return (value ?? "")
    .split(",")
    .map((name) => name.trim())
    .filter((name) => name !== "");
}

const search = new URLSearchParams(location.search);
const only = names(search.get("only"));
const elsewhere = names(search.get("elsewhere"));

export const canShowStartNotices = search.get("notices") !== "0";

export const canKeepPageWhileAway = only.length > 0;

export function showsHere(page: string): boolean {
  if (only.length > 0) return only.includes(page);
  return !elsewhere.includes(page);
}

export function tellHost(hash: string): void {
  bridge()?.postMessage(JSON.stringify({ type: "page", hash }));
}
