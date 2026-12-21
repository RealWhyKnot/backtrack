import { ApiError } from "../api.ts";

export function wasCancelled(err: unknown): boolean {
  return err instanceof ApiError && err.isCancelled;
}

export function warn(err: unknown): void {
  console.warn(err);
}
