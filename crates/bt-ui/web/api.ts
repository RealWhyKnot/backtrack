import { expect, isRecord, isString, type Guard } from "./shape.ts";
import { EVENTS, isJobResponse, isPickResponse, isSettingsResponse, isSystem, type Events, type Job, type SettingsResponse, type System } from "./shapes.ts";

export class ApiError extends Error {
  override name = "ApiError";
  readonly status: number;
  readonly data: Record<string, unknown>;
  readonly isCancelled: boolean;

  constructor(message: string, status: number, data: Record<string, unknown> = {}, isCancelled = false, options?: ErrorOptions) {
    super(message, options);
    this.status = status;
    this.data = data;
    this.isCancelled = isCancelled;
  }
}

export type RequestOptions = { keepalive?: boolean; signal?: AbortSignal | undefined; timeout?: number };

const DEFAULT_TIMEOUT = 120_000;

function parse(text: string): unknown {
  if (!text) return {};
  try {
    return JSON.parse(text);
  } catch {
    return {};
  }
}

async function request(method: string, path: string, body: unknown, opts: RequestOptions = {}): Promise<unknown> {
  const headers = new Headers({ Accept: "application/json" });
  const init: RequestInit = {
    method,
    headers,
    credentials: "same-origin",
    keepalive: opts.keepalive === true,
    signal: opts.signal ?? AbortSignal.timeout(opts.timeout ?? DEFAULT_TIMEOUT),
  };
  if (body !== undefined) {
    headers.set("Content-Type", "application/json");
    init.body = JSON.stringify(body);
  }
  let response: Response;
  try {
    response = await fetch(path, init);
  } catch (err) {
    throw new ApiError("Backtrack isn't answering. If you closed it, start it again.", 0, {}, false, { cause: err });
  }
  const data = parse(await response.text());
  const fields = isRecord(data) ? data : {};
  if (!response.ok) {
    const message = isString(fields["error"]) ? fields["error"] : `Backtrack answered with an error (${response.status}).`;
    throw new ApiError(message, response.status, fields);
  }
  return data;
}

async function checked<Value>(method: string, path: string, body: unknown, guard: Guard<Value>, opts?: RequestOptions): Promise<Value> {
  return expect(await request(method, path, body, opts), guard, path);
}

export const api = {
  get: <Value>(path: string, guard: Guard<Value>, opts?: RequestOptions): Promise<Value> => checked("GET", path, undefined, guard, opts),
  post: <Value>(path: string, body: unknown, guard: Guard<Value>, opts?: RequestOptions): Promise<Value> => checked("POST", path, body, guard, opts),
  put: <Value>(path: string, body: unknown, guard: Guard<Value>, opts?: RequestOptions): Promise<Value> => checked("PUT", path, body, guard, opts),
  patch: <Value>(path: string, body: unknown, guard: Guard<Value>, opts?: RequestOptions): Promise<Value> => checked("PATCH", path, body, guard, opts),
  del: <Value>(path: string, guard: Guard<Value>, opts?: RequestOptions): Promise<Value> => checked("DELETE", path, undefined, guard, opts),
  send: (method: "POST" | "PUT" | "PATCH" | "DELETE", path: string, body: unknown = {}, opts?: RequestOptions): Promise<unknown> =>
    request(method, path, method === "DELETE" ? undefined : body, opts),
};

export function query(params: Record<string, string | number | boolean | null | undefined>): string {
  const query = new URLSearchParams();
  for (const [key, video] of Object.entries(params)) {
    if (video === undefined || video === null || video === "" || video === false) continue;
    query.set(key, String(video));
  }
  const text = query.toString();
  return text ? "?" + text : "";
}

export type Messages = Events & { connection: { type: "connection"; isUp: boolean } };

export type MessageType = keyof Messages;

export type Message = Messages[MessageType];

type Listener<Key extends MessageType> = (message: Messages[Key]) => void;

const listeners = new Map<string, Set<(message: Message) => void>>();
const anyListeners = new Set<(message: Message) => void>();
let source: EventSource | null = null;
let lastStatus: Events["status"] | null = null;
let isConnected = false;

function dispatch(message: Message): void {
  if (message.type === "status") lastStatus = message;
  for (const fn of listeners.get(message.type) ?? []) {
    try {
      fn(message);
    } catch (err) {
      console.warn(err);
    }
  }
  for (const fn of anyListeners) fn(message);
}

function isEventType(type: string): type is keyof typeof EVENTS {
  return Object.hasOwn(EVENTS, type);
}

function decode(raw: string): Message | null {
  let message: unknown;
  try {
    message = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!isRecord(message) || !isString(message["type"]) || !isEventType(message["type"])) return null;
  const guard: Guard<Message> = EVENTS[message["type"]];
  return guard(message) ? message : null;
}

export function connect(): void {
  if (source) return;
  source = new EventSource("/api/events");
  source.onmessage = (event: MessageEvent<string>) => {
    const message = decode(event.data);
    if (message) dispatch(message);
    else console.warn("Backtrack sent an event this page doesn't understand", event.data);
  };
  source.onopen = () => {
    if (!isConnected) {
      isConnected = true;
      dispatch({ type: "connection", isUp: true });
    }
  };
  source.onerror = () => {
    if (isConnected) {
      isConnected = false;
      dispatch({ type: "connection", isUp: false });
    }
  };
}

function isOfType<Key extends MessageType>(type: Key, message: Message): message is Messages[Key] {
  return message.type === type;
}

export function on<Key extends MessageType>(type: Key, fn: Listener<Key>): () => void {
  const wrapped = (message: Message): void => {
    if (isOfType(type, message)) fn(message);
  };
  let set = listeners.get(type);
  if (!set) {
    set = new Set();
    listeners.set(type, set);
  }
  set.add(wrapped);
  return () => {
    listeners.get(type)?.delete(wrapped);
  };
}

export function onAny(fn: (message: Message) => void): () => void {
  anyListeners.add(fn);
  return () => {
    anyListeners.delete(fn);
  };
}

export function currentStatus(): Events["status"] | null {
  return lastStatus;
}

const ACTIVE_POLL_MS = 150;
const BACKUP_POLL_MS = 3000;

export function watchJob(id: number, onProgress?: (fraction: number) => void, signal?: AbortSignal): Promise<unknown> {
  return new Promise((resolve, reject) => {
    let isFinished = false;
    const offs: (() => void)[] = [];
    let pending: AbortController | null = null;
    let poll = 0;
    let deadline = 0;
    let isFastJob = false;
    let isBackingOff = false;
    let lastProgress = -1;
    function cleanup(): void {
      isFinished = true;
      offs.forEach((off) => {
        off();
      });
      clearTimeout(poll);
      clearTimeout(deadline);
      pending?.abort();
    }
    function succeed(value: unknown): void {
      if (isFinished) return;
      cleanup();
      resolve(value);
    }
    function fail(err: ApiError): void {
      if (isFinished) return;
      cleanup();
      reject(err);
    }
    function progress(fraction: number): void {
      if (fraction <= lastProgress) return;
      lastProgress = fraction;
      onProgress?.(fraction);
    }
    function fromView(job: Job): void {
      if (isFinished || job.id !== id) return;
      isFastJob = job.kind === "proxy" || job.kind === "export";
      switch (job.state) {
        case "running":
          progress(job.fraction);
          break;
        case "done":
          succeed(job.result);
          break;
        case "failed":
        case "cancelled":
          fail(new ApiError(job.error ?? "That didn't work.", 0, { cpu_retry: job.cpu_retry, details: job.details }, job.state === "cancelled"));
          break;
      }
    }
    offs.push(
      on("job_progress", (match) => {
        if (match.job === id) progress(match.fraction);
      }),
      on("export_progress", (match) => {
        if (match.job === id) progress(match.fraction);
      }),
      on("job_done", (match) => {
        if (match.job === id) succeed(match.result);
      }),
      on("export_done", (match) => {
        if (match.job === id) succeed(match.path);
      }),
      on("job_failed", (match) => {
        if (match.job === id) fail(new ApiError(match.error, 0, {}, match.cancelled));
      }),
      on("export_failed", (match) => {
        if (match.job === id) fail(new ApiError(match.error, 0, { cpu_retry: match.cpu_retry, details: match.details }, match.error === "Export cancelled."));
      }),
      on("connection", schedule)
    );
    function schedule(): void {
      clearTimeout(poll);
      if (isFinished || pending) return;
      const delay = isFastJob && !isConnected && !isBackingOff ? ACTIVE_POLL_MS : BACKUP_POLL_MS;
      poll = window.setTimeout(check, delay);
    }
    function check(): void {
      const request = new AbortController();
      pending = request;
      deadline = window.setTimeout(() => {
        request.abort();
      }, BACKUP_POLL_MS);
      api
        .get(`/api/jobs/${id}`, isJobResponse, { signal: request.signal })
        .then((res) => {
          isBackingOff = false;
          fromView(res.job);
        })
        .catch((err: unknown) => {
          if (err instanceof ApiError && err.status === 404) fail(err);
          isBackingOff = true;
        })
        .finally(() => {
          clearTimeout(deadline);
          pending = null;
          schedule();
        });
    }
    const stopWatching = (): void => {
      fail(new ApiError("Stopped watching the job.", 0, {}, true));
    };
    if (signal?.aborted) {
      stopWatching();
      return;
    }
    signal?.addEventListener("abort", stopWatching, { once: true });
    offs.push(() => {
      signal?.removeEventListener("abort", stopWatching);
    });
    check();
  });
}

export function cancelJob(id: number): Promise<void> {
  return api.send("POST", `/api/jobs/${id}/cancel`).then(
    () => undefined,
    (err: unknown) => {
      console.warn(err);
    }
  );
}

const DIALOG_TIMEOUT = 3_600_000;

export async function pick(kind: string, start?: string | null): Promise<string | null> {
  const res = await api.post("/api/dialog", { kind, start: start ?? null }, isPickResponse, { timeout: DIALOG_TIMEOUT });
  return res.path ?? null;
}

let settingsCache: SettingsResponse | null = null;

export async function loadSettings(isForced = false): Promise<SettingsResponse> {
  if (!settingsCache || isForced) settingsCache = await api.get("/api/settings", isSettingsResponse);
  return settingsCache;
}

export function forgetSettings(): void {
  settingsCache = null;
}

let systemCache: System | null = null;

export async function systemInfo(): Promise<System> {
  systemCache ??= await api.get("/api/system", isSystem);
  return systemCache;
}
