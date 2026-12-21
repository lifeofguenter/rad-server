import { QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, screen, waitFor } from "@testing-library/react";
import { HttpResponse } from "msw";
import type { ReactNode } from "react";
import { MemoryRouter, useNavigate } from "react-router";
import { Toaster } from "sonner";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import type { Current } from "@/api/types/Current";
import { api, ApiError, createQueryClient, download, useApi, useChange, withQuery } from "@/lib/api";
import { answer, MANAGER, open, refusal } from "@/test/app";

/** Hooks with a client of their own, and the messages they show. */
function withClient() {
  const client = createQueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/zones/1"]}>{children}</MemoryRouter>
      <Toaster />
    </QueryClientProvider>
  );
  return { client, wrapper };
}

/** What a promise is rejected with. */
async function failure(promise: Promise<unknown>): Promise<ApiError> {
  const error: unknown = await promise.catch((error: unknown) => error);
  expect(error).toBeInstanceOf(ApiError);
  return error as ApiError;
}

describe("addresses", () => {
  test("carry only the parameters that have a value", () => {
    expect(withQuery("/zones", {})).toBe("/zones");
    expect(withQuery("/zones", { query: "", page: null, size: undefined })).toBe("/zones");
    expect(withQuery("/zones", { query: "top & more", page: 2, all: false })).toBe(
      "/zones?query=top+%26+more&page=2&all=false",
    );
  });
});

describe("requests", () => {
  test("send a form as it is, and an empty answer is nothing", async () => {
    const sent = answer({ "POST /banners/3/file": () => new HttpResponse(null, { status: 204 }) });
    const form = new FormData();
    form.set("name", "Jackets");
    expect(await api.post("/banners/3/file", form)).toBeUndefined();
    expect(sent).toHaveLength(1);
    expect(sent[0]?.body).toContain('name="name"');
    expect(sent[0]?.body).toContain("Jackets");
  });

  test("a body is sent as JSON, and only where there is one", async () => {
    const sent = answer({ "DELETE /zones/1": null, "PUT /zones/1": null });
    await api.delete("/zones/1");
    await api.put("/zones/1");
    expect(sent.map(({ body }) => body)).toEqual(["", {}]);
  });

  test("a server that cannot be reached is a problem of its own", async () => {
    answer({ "GET /zones": () => HttpResponse.error() });
    const error = await failure(api.get("/zones"));
    expect(error.status).toBe(0);
    expect(error.message).toBe("The server cannot be reached");
  });

  test("a problem that is not the server's own still has a status and a message", async () => {
    answer({ "GET /zones": () => new HttpResponse("<h1>Bad gateway</h1>", { status: 502 }) });
    const error = await failure(api.get("/zones"));
    expect(error.status).toBe(502);
    expect(error.problem).toEqual({ message: "Something went wrong", fields: {} });
  });

  test("the server's own problem is passed on", async () => {
    answer({ "PUT /zones/1": refusal(422, "Please check the marked fields", { name: "Required" }) });
    const error = await failure(api.put("/zones/1", { name: "" }));
    expect(error.status).toBe(422);
    expect(error.problem).toEqual({ message: "Please check the marked fields", fields: { name: "Required" } });
  });
});

describe("downloads", () => {
  const clicked: HTMLAnchorElement[] = [];
  const later: (() => void)[] = [];

  beforeEach(() => {
    clicked.length = 0;
    later.length = 0;
    Object.defineProperty(URL, "createObjectURL", { value: vi.fn(() => "blob:report"), configurable: true });
    Object.defineProperty(URL, "revokeObjectURL", { value: vi.fn(), configurable: true });
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      clicked.push(this);
    });
    const original = globalThis.setTimeout;
    vi.spyOn(globalThis, "setTimeout").mockImplementation(((callback: () => void, delay?: number) => {
      if (delay !== 60_000) return original(callback, delay);
      later.push(callback);
      return 0;
    }) as typeof setTimeout);
  });
  afterEach(() => {
    Reflect.deleteProperty(URL, "createObjectURL");
    Reflect.deleteProperty(URL, "revokeObjectURL");
  });

  test("are saved under the name the server gives them, and let go of later", async () => {
    answer({
      "GET /reports/history": () =>
        new HttpResponse("day,impressions", {
          headers: { "Content-Disposition": 'attachment; filename="history.csv"' },
        }),
    });
    await download("/reports/history");
    expect(clicked.map(({ download, href }) => [download, href])).toEqual([["history.csv", "blob:report"]]);
    expect(URL.revokeObjectURL).not.toHaveBeenCalled();
    for (const callback of later) callback();
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:report");
  });

  test("without a name are still saved", async () => {
    answer({ "GET /reports/history": () => new HttpResponse("day,impressions") });
    await download("/reports/history");
    expect(clicked.map(({ download }) => download)).toEqual(["download"]);
  });

  test("that fail are not saved", async () => {
    answer({ "GET /reports/history": refusal(403, "You do not have access to this") });
    expect((await failure(download("/reports/history"))).message).toBe("You do not have access to this");
    expect(clicked).toEqual([]);
  });

  test("that the browser cannot keep say so", async () => {
    vi.mocked(URL.createObjectURL).mockImplementation(() => {
      throw new DOMException("No room", "QuotaExceededError");
    });
    answer({ "GET /reports/history": () => new HttpResponse("day,impressions") });
    const error = await failure(download("/reports/history"));
    expect(error.status).toBe(0);
    expect(error.message).toBe("The file could not be saved");
    expect(clicked).toEqual([]);
  });
});

describe("loading", () => {
  test("tries again twice, and only where the server may answer later", () => {
    const retry = createQueryClient().getDefaultOptions().queries?.retry as (
      failures: number,
      error: Error,
    ) => boolean;
    const problem = (status: number) => new ApiError(status, { message: "", fields: {} });
    expect(retry(0, problem(0))).toBe(true);
    expect(retry(1, problem(503))).toBe(true);
    expect(retry(2, problem(503))).toBe(false);
    expect(retry(0, problem(404))).toBe(false);
    expect(retry(0, new TypeError("broken"))).toBe(false);
  });

  test("a page that is not there is not asked for again", async () => {
    const sent = answer({ "GET /websites": refusal(404, "Not found") });
    const { wrapper } = withClient();
    const { result } = renderHook(() => useApi("/websites"), { wrapper });
    await waitFor(() => expect(result.current.error?.status).toBe(404));
    expect(sent).toHaveLength(1);
  });

  test("nothing is loaded without a path, and something can be shown before", async () => {
    const { wrapper } = withClient();
    const { result } = renderHook(() => useApi<number[]>(null, { placeholderData: [1] }), { wrapper });
    expect(result.current.data).toEqual([1]);
    expect(result.current.fetchStatus).toBe("idle");
  });

  test("what is not a problem of the server leaves the session alone", async () => {
    const client = createQueryClient();
    client.setQueryData(["/session"], MANAGER);
    const broken = new TypeError("broken");
    const loading = client.fetchQuery({ queryKey: ["/broken"], queryFn: () => Promise.reject(broken) });
    await expect(loading).rejects.toBe(broken);
    expect(client.getQueryData(["/session"])).toEqual(MANAGER);
    expect(client.getQueryState(["/session"])?.isInvalidated).toBe(false);
  });

  test("an ended session is nobody", async () => {
    answer({ "GET /zones": refusal(401, "Please log in") });
    const client = createQueryClient();
    client.setQueryData(["/session"], MANAGER);
    await expect(client.fetchQuery({ queryKey: ["/zones"], queryFn: () => api.get("/zones") })).rejects.toThrow(
      "Please log in",
    );
    expect(client.getQueryData(["/session"])).toBeNull();
  });

  test("another account chosen in another tab is taken over, and nothing of the old one stays", async () => {
    const other: Current = { ...MANAGER, account: { ...MANAGER.account, id: 9, name: "Southern Media" } };
    let session = MANAGER;
    let campaigns = 0;
    const sent = answer({
      "GET /session": () => session,
      "GET /campaigns": () => {
        campaigns += 1;
        if (campaigns > 1) return [];
        session = other;
        return refusal(412, "This tab works as another account");
      },
    });
    open("/campaigns");
    expect(await screen.findByText("Southern Media")).toBeVisible();
    expect(await screen.findByText("No campaigns")).toBeVisible();
    const pages = sent.filter(({ path }) => path === "/campaigns");
    expect(pages.map(({ account }) => account)).toEqual(["2", "9"]);
    expect(sent.filter(({ path }) => path === "/session").map(({ account }) => account)).toEqual([null, null]);
  });
});

describe("changes", () => {
  test("say that they are done, and everything is loaded again", async () => {
    let zones = [{ id: 1 }];
    answer({
      "GET /zones": () => zones,
      "DELETE /zones/1": () => {
        zones = [];
        return null;
      },
    });
    const { wrapper } = withClient();
    const done = vi.fn();
    const { result } = renderHook(
      () => ({
        zones: useApi<{ id: number }[]>("/zones"),
        remove: useChange((id: number) => api.delete(`/zones/${id}`), { done: "Deleted", onSuccess: done }),
      }),
      { wrapper },
    );
    await waitFor(() => expect(result.current.zones.data).toHaveLength(1));
    act(() => result.current.remove.mutate(1));
    expect(await screen.findByText("Deleted")).toBeVisible();
    await waitFor(() => expect(done).toHaveBeenCalledWith(null, 1));
    // The hook learns of the new list in TanStack's next batch, which may come after `done`.
    await waitFor(() => expect(result.current.zones.data).toEqual([]));
  });

  test("without a message say nothing when they work, and show what went wrong unless asked not to", async () => {
    answer({
      "PUT /zones/1": null,
      "PUT /zones/2": refusal(409, "Still in use"),
      "PUT /zones/3": refusal(409, "Not shown"),
    });
    const { wrapper } = withClient();
    const { result } = renderHook(
      () => ({
        loud: useChange((id: number) => api.put(`/zones/${id}`)),
        silent: useChange((id: number) => api.put(`/zones/${id}`), { silent: true }),
      }),
      { wrapper },
    );
    await act(() => result.current.loud.mutateAsync(1));
    await act(() => result.current.loud.mutateAsync(2).catch(() => {}));
    expect(await screen.findByText("Still in use")).toBeVisible();
    await act(() => result.current.silent.mutateAsync(3).catch(() => {}));
    await waitFor(() => expect(result.current.silent.error?.message).toBe("Not shown"));
    expect(screen.queryByText("Not shown")).not.toBeInTheDocument();
  });

  test("go on only from where they began, while it is still shown", async () => {
    let finish = () => {};
    const sent = answer({ "POST /zones/1/copies": () => new Promise((resolve) => (finish = () => resolve({ id: 2 }))) });
    const { client, wrapper } = withClient();
    const done = vi.fn();
    const { result, unmount } = renderHook(
      () => ({
        navigate: useNavigate(),
        copy: useChange(() => api.post<{ id: number }>("/zones/1/copies"), { onSuccess: done }),
      }),
      { wrapper },
    );
    const copied = (times: number) =>
      waitFor(() => expect(client.getMutationCache().findAll({ status: "success" })).toHaveLength(times));
    const copy = async () => {
      const before = sent.length;
      act(() => result.current.copy.mutate());
      await waitFor(() => expect(sent).toHaveLength(before + 1));
    };

    // Another zone, on a page of the same kind.
    await copy();
    await act(() => result.current.navigate("/zones/2"));
    finish();
    await copied(1);
    expect(done).not.toHaveBeenCalled();

    await copy();
    finish();
    await copied(2);
    expect(done).toHaveBeenCalledWith({ id: 2 }, undefined);

    await copy();
    unmount();
    finish();
    await copied(3);
    expect(done).toHaveBeenCalledOnce();
  });
});
