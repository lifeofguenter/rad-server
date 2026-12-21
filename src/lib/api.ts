import {
  MutationCache,
  type Query,
  QueryCache,
  QueryClient,
  useMutation,
  useQuery,
  useQueryClient,
  type UseQueryOptions,
} from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { useLocation } from "react-router";
import { toast } from "sonner";

import type { Current } from "@/api/types/Current";
import type { Problem } from "@/api/types/Problem";
import { browserTimezone } from "@/lib/format";

/** An answer of the server that is not a success. Status 0 means there was no answer. */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly problem: Problem,
  ) {
    super(problem.message);
  }
}

export type Params = Record<string, string | number | boolean | null | undefined>;

/** A path with the parameters that have a value. */
export function withQuery(path: string, params: Params): string {
  const query = new URLSearchParams();
  for (const [name, value] of Object.entries(params)) {
    if (value !== undefined && value !== null && value !== "") query.set(name, String(value));
  }
  return query.size > 0 ? `${path}?${query}` : path;
}

/** Path of the session. Its data is null for nobody. */
export const SESSION = "/session";

/** The account on the screen. Another tab may have left it for another one. */
let shownAccount = (): number | undefined => undefined;

async function send(method: string, path: string, body?: unknown): Promise<Response> {
  // The server refuses changes without this header, which other websites cannot send.
  const headers: Record<string, string> = {
    "X-Requested-With": "admin",
    // For accounts that have not chosen a timezone yet.
    "X-Timezone": browserTimezone(),
  };
  const account = path.startsWith(SESSION) ? undefined : shownAccount();
  if (account !== undefined) headers["X-Account"] = String(account);
  let content: BodyInit | undefined;
  if (body instanceof FormData) {
    content = body;
  } else if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    content = JSON.stringify(body);
  }
  let response: Response;
  try {
    response = await fetch(`/api${path}`, { method, headers, body: content });
  } catch {
    throw new ApiError(0, { message: "The server cannot be reached", fields: {} });
  }
  if (response.ok) return response;
  let problem: Problem = { message: "Something went wrong", fields: {} };
  try {
    problem = { ...problem, ...((await response.json()) as Problem) };
  } catch {
    // A proxy in between answered.
  }
  throw new ApiError(response.status, problem);
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const text = await (await send(method, path, body)).text();
  return (text ? JSON.parse(text) : undefined) as T;
}

/** Saves a file of the API. Unlike with a link, problems can be shown. */
export async function download(path: string): Promise<void> {
  const response = await send("GET", path);
  const disposition = response.headers.get("Content-Disposition") ?? "";
  const link = document.createElement("a");
  try {
    link.href = URL.createObjectURL(await response.blob());
  } catch {
    // The connection broke off, or the browser has no room for the file.
    throw new ApiError(0, { message: "The file could not be saved", fields: {} });
  }
  link.download = /filename="([^"]+)"/.exec(disposition)?.[1] ?? "download";
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
}

export const api = {
  get: <T>(path: string) => request<T>("GET", path),
  post: <T = void>(path: string, body: unknown = {}) => request<T>("POST", path, body),
  put: <T = void>(path: string, body: unknown = {}) => request<T>("PUT", path, body),
  delete: <T = void>(path: string, body?: unknown) => request<T>("DELETE", path, body),
};

export function createQueryClient(): QueryClient {
  const onError = (error: Error) => {
    if (!(error instanceof ApiError)) return;
    // A session can end at any time. The login page is shown instead of an error then.
    if (error.status === 401) client.setQueryData([SESSION], null);
    // Another tab works as another account now, so this one has to as well.
    if (error.status === 412) void client.invalidateQueries({ queryKey: [SESSION] });
  };
  const client = new QueryClient({
    queryCache: new QueryCache({ onError }),
    mutationCache: new MutationCache({ onError }),
    defaultOptions: {
      queries: {
        staleTime: 10_000,
        retry: (failures, error) =>
          failures < 2 && error instanceof ApiError && (error.status === 0 || error.status >= 500),
      },
    },
  });
  shownAccount = () => client.getQueryData<Current | null>([SESSION])?.account.id;
  return client;
}

type Options<T> = Pick<UseQueryOptions<T, ApiError, T, (string | null)[]>, "placeholderData">;

/** Loads a path of the API. `null` loads nothing. */
export function useApi<T>(path: string | null, options?: Options<T>) {
  return useQuery<T, ApiError, T, (string | null)[]>({
    ...options,
    queryKey: [path],
    queryFn: () => api.get<T>(path as string),
    enabled: path !== null,
  });
}

/**
 * Loads everything on the screen again, and forgets the rest, so that no page begins with what was
 * true before. What could not be loaded before is not waited for: it is
 * tried several times, and would hold up whatever comes after a change for seconds.
 */
export async function refresh(client: QueryClient): Promise<void> {
  client.removeQueries({ type: "inactive" });
  const isLoaded = (query: Query) => query.state.status === "success";
  void client.invalidateQueries({ predicate: (query) => !isLoaded(query) });
  await client.invalidateQueries({ predicate: isLoaded });
}

/**
 * Shows the error page for what went wrong in another way than the server answered, such as a bug,
 * as React does for errors while showing a page. Otherwise nobody would see it.
 */
export function useCrash(): (error: unknown) => void {
  const [, setCrashed] = useState<never>();
  return useCallback((error: unknown) => {
    setCrashed(() => {
      throw error;
    });
  }, []);
}

/**
 * The page somebody is on, while what asks is shown. What follows a change, such as going to what
 * it made, only happens where it began: a page left meanwhile, or another one of its kind, stays.
 */
export function useWhere(): () => string | null {
  const { pathname } = useLocation();
  const where = useRef<string | null>(pathname);
  useEffect(() => {
    where.current = pathname;
    return () => {
      where.current = null;
    };
  }, [pathname]);
  return useCallback(() => where.current, []);
}

/** A change, after which everything on the screen is loaded again. */
export function useChange<T, R = void>(
  change: (value: T) => Promise<R>,
  options: { done?: string; onSuccess?: (result: R, value: T) => void; silent?: boolean } = {},
) {
  const client = useQueryClient();
  const where = useWhere();
  return useMutation<R, ApiError, T, string | null>({
    mutationFn: change,
    onMutate: where,
    onSuccess: async (result, value, started) => {
      if (options.done) toast.success(options.done);
      await refresh(client);
      if (where() === started) options.onSuccess?.(result, value);
    },
    onError: (error) => {
      if (!options.silent) toast.error(error.message);
    },
  });
}
