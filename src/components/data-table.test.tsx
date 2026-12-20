import { render, screen, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { afterEach, describe, expect, test, vi } from "vitest";

import { type Column, DataTable } from "@/components/data-table";
import { Button } from "@/components/ui/button";

type Zone = { id: number; name: string; size: number };

const zone = (id: number, name: string, size = id): Zone => ({ id, name, size });

const COLUMNS: Column<Zone>[] = [
  { key: "name", title: "Zone", width: 16, grow: true, sort: (row) => row.name, cell: (row) => row.name },
  { key: "size", title: "Size", width: 8, end: true, sort: (row) => row.size, cell: (row) => `${row.size} px` },
  { key: "note", title: "Note", width: 10, isOptional: true, cell: () => "note" },
  { key: "actions", title: "Actions", width: 8, isTitleHidden: true, cell: () => "..." },
];

/** The text of the first cell of every row, from top to bottom. */
const names = () =>
  within(screen.getByRole("table"))
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("cell")[0]?.textContent);

afterEach(() => {
  vi.unstubAllGlobals();
  document.documentElement.style.fontSize = "";
});

describe("a data table", () => {
  test("without rows says what is missing", () => {
    render(<DataTable label="Zones" rows={[]} columns={COLUMNS} id={(row) => row.id} empty="No zones" />);
    expect(screen.getByText("No zones")).toBeVisible();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
  });

  test("shows rows as they come until it is sorted, numbers by their value and names as people read them", async () => {
    const user = userEvent.setup();
    const rows = [zone(1, "Zone 10", 300), zone(2, "zone 9", 20), zone(3, "Banner", 1000)];
    render(<DataTable label="Zones" kind="zone" rows={rows} columns={COLUMNS} id={(row) => row.id} empty="No zones" />);
    expect(names()).toEqual(["Zone 10", "zone 9", "Banner"]);
    expect(screen.getByText("3 zones")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Note" })).not.toBeInTheDocument();
    expect(screen.getByRole("columnheader", { name: "Actions" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Size" }));
    expect(screen.getAllByRole("cell").filter((cell) => cell.textContent?.endsWith("px")).map((cell) => cell.textContent)).toEqual([
      "20 px",
      "300 px",
      "1000 px",
    ]);
    expect(screen.getByRole("columnheader", { name: "Size" })).toHaveAttribute("aria-sort", "ascending");

    await user.click(screen.getByRole("button", { name: "Zone" }));
    expect(names()).toEqual(["Banner", "zone 9", "Zone 10"]);
    await user.click(screen.getByRole("button", { name: "Zone" }));
    expect(names()).toEqual(["Zone 10", "zone 9", "Banner"]);
    expect(screen.getByRole("columnheader", { name: "Zone" })).toHaveAttribute("aria-sort", "descending");
    expect(screen.getByRole("columnheader", { name: "Size" })).not.toHaveAttribute("aria-sort");
  });

  test("keeps the order somebody chose for the next visit", async () => {
    const user = userEvent.setup();
    const rows = [zone(1, "Top"), zone(2, "Bottom")];
    const table = <DataTable label="Zones" rows={rows} columns={COLUMNS} id={(row) => row.id} empty="No zones" />;
    const { unmount } = render(table);
    await user.click(screen.getByRole("button", { name: "Zone" }));
    unmount();
    render(table);
    expect(names()).toEqual(["Bottom", "Top"]);
  });

  test("is cut into pages, and how many there are on one can be chosen", async () => {
    const user = userEvent.setup();
    const rows = Array.from({ length: 30 }, (_, index) => zone(index + 1, `Zone ${index + 1}`));
    const initialSort = { key: "size", descending: false };
    render(
      <DataTable label="Zones" rows={rows} columns={COLUMNS} id={(row) => row.id} initialSort={initialSort} empty="No zones" />,
    );
    expect(names()).toHaveLength(25);
    expect(screen.getByText("1 / 2")).toBeVisible();
    expect(screen.getByRole("button", { name: "Previous" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Next" }));
    expect(names()).toEqual(["Zone 26", "Zone 27", "Zone 28", "Zone 29", "Zone 30"]);
    expect(screen.getByRole("button", { name: "Next" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Previous" }));
    expect(names()[0]).toBe("Zone 1");
    await user.click(screen.getByRole("button", { name: "Next" }));
    await user.selectOptions(screen.getByRole("combobox", { name: "Items per page" }), "10");
    expect(screen.getByText("1 / 3")).toBeVisible();
    expect(names()).toHaveLength(10);
  });

  test("short lists have no pages", () => {
    const rows = Array.from({ length: 10 }, (_, index) => zone(index + 1, `Zone ${index + 1}`));
    render(<DataTable label="Zones" rows={rows} columns={COLUMNS} id={(row) => row.id} empty="No zones" />);
    expect(screen.queryByRole("navigation", { name: "Pages" })).not.toBeInTheDocument();
  });

  test("goes to the page before when the last one is gone", async () => {
    const user = userEvent.setup();
    const rows = Array.from({ length: 26 }, (_, index) => zone(index + 1, `Zone ${index + 1}`));
    const table = (rows: Zone[]) => (
      <DataTable label="Zones" rows={rows} columns={COLUMNS} id={(row) => row.id} empty="No zones" />
    );
    const { rerender } = render(table(rows));
    await user.click(screen.getByRole("button", { name: "Next" }));
    expect(names()).toEqual(["Zone 26"]);
    rerender(table(rows.slice(0, 25)));
    expect(names()).toHaveLength(25);
    expect(names()[0]).toBe("Zone 1");
  });

  test("rows are chosen one by one or all together, and what can be done with them is offered", async () => {
    const user = userEvent.setup();
    let chosen: number[] = [];
    const rows = [zone(1, "Top"), zone(2, "Bottom"), zone(3, "Side")];
    const table = () => (
      <DataTable
        label="Zones"
        kind="zone"
        rows={rows}
        columns={COLUMNS}
        id={(row) => row.id}
        name={(row) => row.name}
        // A row that is not in the list any more is not counted.
        selection={{ ids: [...chosen, 99], onChange, actions: (ids) => <Button>Delete {ids.join(", ")}</Button> }}
        empty="No zones"
      />
    );
    const onChange = (ids: number[]) => {
      chosen = ids;
      rerender(table());
    };
    const { rerender } = render(table());
    const all = screen.getByRole("checkbox", { name: "Select all zones" });
    expect(all).not.toBeChecked();
    expect(screen.getByText("3 zones")).toBeVisible();

    await user.click(screen.getByRole("checkbox", { name: "Bottom" }));
    expect(all).toHaveProperty("indeterminate", true);
    expect(screen.getByRole("group", { name: "Selection" })).toHaveTextContent("1 selected");
    expect(screen.getByRole("button", { name: "Delete 2" })).toBeVisible();
    expect(screen.queryByText("3 zones")).not.toBeInTheDocument();

    await user.click(all);
    expect(chosen).toEqual([1, 2, 3]);
    expect(all).toBeChecked();
    expect(all).toHaveProperty("indeterminate", false);

    await user.click(screen.getByRole("checkbox", { name: "Top" }));
    expect(chosen).toEqual([2, 3]);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(chosen).toEqual([]);

    await user.click(screen.getByRole("checkbox", { name: "Side" }));
    await user.click(all);
    await user.click(all);
    expect(chosen).toEqual([]);
  });

  test("rows without a name are chosen by their id", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <DataTable
        label="Zones"
        rows={[zone(4, "Top")]}
        columns={COLUMNS}
        id={(row) => row.id}
        selection={{ ids: [], onChange, actions: () => null }}
        empty="No zones"
      />,
    );
    await user.click(screen.getByRole("checkbox", { name: "4" }));
    expect(onChange).toHaveBeenCalledWith([4]);
  });

  test("leaves out optional columns where there is no room, also for the boxes to choose rows", () => {
    // 16 pixels to a rem, so the table has 42 rem.
    document.documentElement.style.fontSize = "16px";
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(672);
    const rows = [zone(1, "Top")];
    const { unmount } = render(
      <DataTable label="Zones" rows={rows} columns={COLUMNS} id={(row) => row.id} empty="No zones" />,
    );
    expect(screen.getByRole("columnheader", { name: "Note" })).toBeInTheDocument();
    unmount();
    render(
      <DataTable
        label="Zones"
        rows={rows}
        columns={COLUMNS}
        id={(row) => row.id}
        selection={{ ids: [], onChange: () => {}, actions: () => null }}
        empty="No zones"
      />,
    );
    expect(screen.queryByRole("columnheader", { name: "Note" })).not.toBeInTheDocument();
    expect(screen.getAllByRole("columnheader")).toHaveLength(4);
  });

  test("that is wider than its place can be scrolled with the keyboard", () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(private readonly changed: () => void) {}
        observe() {
          this.changed();
        }
        disconnect() {}
      },
    );
    vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockReturnValue(800);
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(400);
    render(<DataTable label="Zones" rows={[zone(1, "Top")]} columns={COLUMNS} id={(row) => row.id} empty="No zones" />);
    const frame = screen.getByRole("group", { name: "Zones" });
    expect(frame).toHaveAttribute("tabindex", "0");
    expect(within(frame).getByRole("table", { name: "Zones" })).toBeVisible();
  });
});
