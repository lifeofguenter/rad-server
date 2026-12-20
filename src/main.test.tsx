import { screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { answer, refusal } from "@/test/app";

beforeEach(() => {
  vi.resetModules();
});
afterEach(() => {
  document.getElementById("root")?.remove();
  document.documentElement.classList.remove("dark");
});

test("without a place on the page nothing is shown", async () => {
  await expect(import("@/main")).rejects.toThrow("There is nowhere to show anything");
});

test("the interface starts at the address of the browser, in the theme of the system", async () => {
  const system = { matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() };
  vi.spyOn(window, "matchMedia").mockReturnValue(system as unknown as MediaQueryList);
  const root = document.createElement("div");
  root.id = "root";
  document.body.append(root);
  const sent = answer({ "GET /session": refusal(401, "Please log in") });
  await import("@/main");
  expect(await screen.findByRole("button", { name: "Log in" })).toBeVisible();
  expect(root).toContainElement(screen.getByRole("button", { name: "Log in" }));
  expect(document.documentElement).toHaveClass("dark");
  expect(system.addEventListener).toHaveBeenCalledWith("change", expect.any(Function));
  await waitFor(() => expect(sent.map(({ path }) => path).sort()).toEqual(["/session", "/start"]));
});
