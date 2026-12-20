import { QueryClientProvider } from "@tanstack/react-query";
import { render, renderHook, screen, waitFor } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { createMemoryRouter, RouterProvider } from "react-router";
import { Toaster } from "sonner";
import { describe, expect, test, vi } from "vitest";

import type { Current } from "@/api/types/Current";
import { api, createQueryClient, SESSION } from "@/lib/api";
import { SessionChange, SessionProvider, useCan, useSession, useSessionChange } from "@/lib/session";
import { answer, MANAGER } from "@/test/app";

describe("the session", () => {
  test("is only known inside of one", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    expect(() => renderHook(() => useSession())).toThrow("There is no session here");
  });

  test("says what the user may do", () => {
    const { result } = renderHook(() => useCan(), {
      wrapper: ({ children }) => <SessionProvider current={MANAGER}>{children}</SessionProvider>,
    });
    expect(result.current("zone_add")).toBe(true);
    expect(result.current("manager_delete")).toBe(true);
    const fewer: Current = { ...MANAGER, permissions: ["zone_invocation"] };
    const { result: website } = renderHook(() => useCan(), {
      wrapper: ({ children }) => <SessionProvider current={fewer}>{children}</SessionProvider>,
    });
    expect(website.current("zone_add")).toBe(false);
  });

  test("changed for the same account says so, keeps what was loaded and goes where it was told", async () => {
    const user = userEvent.setup();
    answer({ "PUT /session/object": MANAGER });
    function Open() {
      const open = useSessionChange((id: number) => api.put<Current>("/session/object", { kind: "zone", id }), {
        to: (id) => `/zones/${id}`,
        done: "Opened",
      });
      return (
        <button type="button" onClick={() => open.mutate(4)}>
          Open zone
        </button>
      );
    }
    const client = createQueryClient();
    client.setQueryData([SESSION], MANAGER);
    client.setQueryData(["/zones"], []);
    const router = createMemoryRouter(
      [
        {
          path: "*",
          element: (
            <SessionChange fallback={<p>Changing</p>}>
              <Open />
            </SessionChange>
          ),
        },
      ],
      { initialEntries: ["/search"] },
    );
    render(
      <QueryClientProvider client={client}>
        <RouterProvider router={router} />
        <Toaster />
      </QueryClientProvider>,
    );
    await user.click(screen.getByRole("button", { name: "Open zone" }));
    expect(await screen.findByText("Opened")).toBeVisible();
    await waitFor(() => expect(router.state.location.pathname).toBe("/zones/4"));
    expect(client.getQueryData(["/zones"])).toEqual([]);
    expect(screen.queryByText("Changing")).not.toBeInTheDocument();
  });
});
