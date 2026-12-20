import { ApiError } from "@/lib/api";

/** What something new is added to: the one that was chosen, or the only one there is. */
export function parentOf(all: { id: number }[], chosen: number | null): number | null {
  const only = all.length === 1 ? all[0] : undefined;
  return (all.find(({ id }) => id === chosen) ?? only)?.id ?? null;
}

/** Keeps a form from being sent before there is one. */
export function requireParent(id: number | null, message: string): number {
  if (id === null) throw new ApiError(422, { message, fields: {} });
  return id;
}
