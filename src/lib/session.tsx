import { type Query, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createContext, type ReactNode, use, useState } from "react";
import { flushSync } from "react-dom";
import { useNavigate } from "react-router";
import { toast } from "sonner";

import type { Current } from "@/api/types/Current";
import type { LoggedOut } from "@/api/types/LoggedOut";
import type { Permission } from "@/api/types/Permission";
import { api, type ApiError, SESSION } from "@/lib/api";
import { forget } from "@/lib/remember";

const Session = createContext<Current | null>(null);

export function SessionProvider({ current, children }: { current: Current; children: ReactNode }) {
  return <Session value={current}>{children}</Session>;
}

/** Who is logged in, and the account they work as. */
export function useSession(): Current {
  const session = use(Session);
  if (!session) throw new Error("There is no session here");
  return session;
}

export function useCan(): (permission: Permission) => boolean {
  const { permissions } = useSession();
  return (permission) => permissions.includes(permission);
}

const isOther = { predicate: (query: Query) => query.queryKey[0] !== SESSION };

const isSame = (before: Current, current: Current) =>
  before.account.id === current.account.id && before.user.id === current.user.id;

/** Loads the session. Null means nobody. */
export function useCurrent() {
  const client = useQueryClient();
  return useQuery<Current | null, ApiError>({
    queryKey: [SESSION],
    queryFn: async () => {
      const before = client.getQueryData<Current | null>([SESSION]);
      const current = await api.get<Current>(SESSION);
      // Another tab has changed the account. Nothing of the old one may stay.
      if (before && !isSame(before, current)) client.removeQueries(isOther);
      return current;
    },
  });
}

const Changing = createContext<(isChanging: boolean) => void>(() => {});

/**
 * Takes everything off the screen while the session changes. Otherwise the page that is left
 * would load itself once more for an account that may have no access to it.
 */
export function SessionChange({ fallback, children }: { fallback: ReactNode; children: ReactNode }) {
  const [isChanging, setChanging] = useState(false);
  return <Changing value={setChanging}>{isChanging ? fallback : children}</Changing>;
}

type ChangeOptions<T> = {
  /** Page to go to. */
  to?: (value: T) => string;
  /** The page that is left makes no sense any more. */
  replace?: boolean;
  done?: string;
  silent?: boolean;
};

/** A change that the server answers with another session: a login, or another account. */
export function useSessionChange<T>(
  change: (value: T) => Promise<Current>,
  { to, replace, done, silent }: ChangeOptions<T> = {},
) {
  const client = useQueryClient();
  const setChanging = use(Changing);
  const navigate = useNavigate();
  return useMutation<Current, ApiError, T>({
    mutationFn: change,
    onSuccess: async (current, value) => {
      if (done) toast.success(done);
      const before = client.getQueryData<Current | null>([SESSION]);
      if (!before || !isSame(before, current)) {
        flushSync(() => setChanging(true));
        client.setQueryData([SESSION], current);
        client.removeQueries(isOther);
      }
      if (to) await navigate(to(value), { replace, flushSync: true });
      setChanging(false);
    },
    onError: (error) => {
      if (!silent) toast.error(error.message);
    },
  });
}

export function useLogOut(): () => void {
  const client = useQueryClient();
  const { mutate } = useMutation<LoggedOut, ApiError>({
    mutationFn: () => api.delete<LoggedOut>(SESSION),
    onSuccess: ({ url }) => {
      forget();
      client.setQueryData([SESSION], null);
      client.removeQueries(isOther);
      if (url) window.location.assign(url);
    },
    onError: (error) => toast.error(error.message),
  });
  return () => mutate();
}
