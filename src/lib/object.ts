import { useEffect } from "react";

import type { Current } from "@/api/types/Current";
import type { ObjectKind } from "@/api/types/ObjectKind";
import { api, ApiError, useApi } from "@/lib/api";
import { useSession, useSessionChange } from "@/lib/session";

/**
 * Loads an object. If the account cannot open it but another one of the user can, that one is
 * switched to, so that links in emails always work.
 */
export function useObject<T>(kind: ObjectKind, id: number, path: string) {
  const { account } = useSession();
  const query = useApi<T>(Number.isInteger(id) ? path : null);
  const switching = useSessionChange(
    (id: number) => api.put<Current>("/session/object", { kind, id }),
    { silent: true },
  );
  const { isPending, mutate, variables } = switching;
  // Something that was just deleted is missing too, but has been shown.
  const isMissing =
    query.data === undefined && (query.error?.status === 404 || query.error?.status === 403);
  // Every object is only looked for once.
  const isElsewhere = isMissing && account.has_other_accounts && variables !== id;
  useEffect(() => {
    if (isElsewhere) mutate(id);
  }, [isElsewhere, id, mutate]);
  if (!Number.isInteger(id)) {
    return { ...query, error: new ApiError(404, { message: "Not found", fields: {} }) };
  }
  return isElsewhere || isPending ? { ...query, data: undefined, error: null } : query;
}
