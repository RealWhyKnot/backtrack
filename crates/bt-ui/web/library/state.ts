import type { Clip } from "../shapes.ts";

export const SORTS = [
  { value: "newest", label: "Newest first" },
  { value: "oldest", label: "Oldest first" },
  { value: "longest", label: "Longest first" },
  { value: "largest", label: "Largest first" },
  { value: "title", label: "Name" },
] as const;

export type Sort = (typeof SORTS)[number]["value"];

export function isSort(value: string): value is Sort {
  return SORTS.some((start) => start.value === value);
}

export type LibraryState = {
  search: string;
  game: string;
  isFavoritesOnly: boolean;
  sort: Sort;
  clips: Clip[];
  hasMore: boolean;
  selected: Set<number>;
  starring: Set<number>;
  anchor: number | null;
  renaming: number | null;
  isLoading: boolean;
  total: number | null;
};

export function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function warn(error: unknown): void {
  console.warn(error);
}

export function fire(task: Promise<unknown>): void {
  void task.catch(warn);
}
