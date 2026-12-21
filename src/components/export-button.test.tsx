import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { Toaster } from "sonner";
import { describe, expect, test, vi } from "vitest";

import { ExportButton } from "@/components/export-button";
import { createQueryClient } from "@/lib/api";
import { answer, refusal } from "@/test/app";

/** The names of the files the browser was asked to save. */
function saved() {
  const names: string[] = [];
  vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:export");
  vi.spyOn(URL, "revokeObjectURL").mockReturnValue();
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
    names.push(this.download);
  });
  return names;
}

function show(params: Record<string, string | null>) {
  const user = userEvent.setup();
  render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter>
        <ExportButton path="/statistics/export" params={params} />
      </MemoryRouter>
      <Toaster />
    </QueryClientProvider>,
  );
  return user;
}

describe("the export button", () => {
  test("saves what the page shows as an Excel file, and is busy until then", async () => {
    const names = saved();
    let finish: (response: Response) => void = () => {};
    const sent = answer({
      "GET /statistics/export": () => new Promise<Response>((resolve) => (finish = resolve)),
    });
    const user = show({ from: "2026-12-01", to: "2026-12-19", by: "day", website: null });
    const button = screen.getByRole("button", { name: "Export to Excel" });
    await user.click(button);
    await waitFor(() => expect(button).toHaveAttribute("aria-busy", "true"));
    expect(button).toBeDisabled();
    finish(
      new Response("sheet", {
        headers: { "Content-Disposition": 'attachment; filename="statistics-2026-12-01.xlsx"' },
      }),
    );
    await waitFor(() => expect(button).toBeEnabled());
    expect(names).toEqual(["statistics-2026-12-01.xlsx"]);
    expect(sent.map(({ path }) => path)).toEqual(["/statistics/export?from=2026-12-01&to=2026-12-19&by=day"]);
  });

  test("says why nothing could be exported", async () => {
    const names = saved();
    answer({ "GET /statistics/export": refusal(403, "Not your statistics") });
    const user = show({ by: "advertiser" });
    await user.click(screen.getByRole("button", { name: "Export to Excel" }));
    expect(await screen.findByText("Not your statistics")).toBeVisible();
    expect(screen.getByRole("button", { name: "Export to Excel" })).toBeEnabled();
    expect(names).toEqual([]);
  });
});
