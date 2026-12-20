import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { type ReactNode, useState } from "react";
import { createMemoryRouter, RouterProvider } from "react-router";
import { Toaster } from "sonner";
import { describe, expect, test } from "vitest";

import type { Current } from "@/api/types/Current";
import { DataTable } from "@/components/data-table";
import {
  AddLink,
  countColumn,
  DeleteButton,
  HideInactive,
  NameCell,
  SearchFilter,
  unlessGone,
  useListFilter,
  useRemove,
} from "@/components/list";
import { ConfirmProvider } from "@/components/ui/overlay";
import { ApiError, createQueryClient } from "@/lib/api";
import { SessionProvider } from "@/lib/session";
import { answer, MANAGER, refusal } from "@/test/app";

function show(ui: ReactNode, session: Current = MANAGER) {
  const router = createMemoryRouter([
    {
      path: "*",
      element: (
        <SessionProvider current={session}>
          <ConfirmProvider>{ui}</ConfirmProvider>
        </SessionProvider>
      ),
    },
  ]);
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
      <Toaster />
    </QueryClientProvider>,
  );
  return { user: userEvent.setup(), router };
}

const WITH_IDS: Current = { ...MANAGER, preferences: { ...MANAGER.preferences, show_entity_id: true } };
const HIDING: Current = { ...MANAGER, preferences: { ...MANAGER.preferences, hide_inactive: true } };

type Campaign = { id: number; name: string; status: string; banners: number };

const campaign = (id: number, name: string, status: string, banners = 0): Campaign => ({ id, name, status, banners });

const CAMPAIGNS = [
  campaign(1, "Winter jackets", "running", 1),
  campaign(2, "Ski boots", "awaiting", 3),
  campaign(3, "Summer shirts", "ended"),
  campaign(14, "Gloves", "running"),
];

const STATES = {
  names: { running: "Running", awaiting: "Awaiting", paused: "Paused", ended: "Ended" },
  active: ["running", "awaiting"],
  of: (row: Campaign) => row.status,
};

/** A list of campaigns with their filters above. */
function Campaigns({ rows, withStates = true }: { rows: Campaign[]; withStates?: boolean }) {
  const filter = useListFilter<Campaign>("campaign", withStates ? STATES : undefined);
  return (
    <>
      {filter.toolbar(rows)}
      <ul aria-label="Campaigns">
        {filter.apply(rows).map(({ id, name }) => (
          <li key={id}>{name}</li>
        ))}
      </ul>
    </>
  );
}

const listed = () =>
  within(screen.getByRole("list", { name: "Campaigns" }))
    .queryAllByRole("listitem")
    .map(({ textContent }) => textContent);

const states = () =>
  within(screen.getByRole("group", { name: "Status" }))
    .getAllByRole("button")
    .map(({ textContent }) => textContent);

describe("names in a list", () => {
  test("lead to their object, with notes and the id below if wanted", () => {
    show(
      <>
        <NameCell id={7} name="Winter jackets" to="/campaigns/7" notes={["Alpine Outfitters", "Paused"]} />
        <NameCell id={8} name="Ski boots" />
      </>,
      WITH_IDS,
    );
    expect(screen.getByRole("link", { name: "Winter jackets" })).toHaveAttribute("href", "/campaigns/7");
    expect(screen.getByText("Alpine Outfitters · Paused · ID 7")).toBeVisible();
    expect(screen.getByTitle("Ski boots").tagName).toBe("SPAN");
    expect(screen.getByText("ID 8")).toBeVisible();
  });

  test("have no notes unless there are some", () => {
    show(<NameCell id={7} name="Winter jackets" />);
    expect(screen.getByText("Winter jackets").parentElement?.nextSibling).toBeNull();
  });
});

describe("a column with a count", () => {
  test("leads to what is counted, where one may go", () => {
    const column = countColumn<Campaign>({
      title: "Banners",
      width: 8,
      of: (row) => row.banners,
      units: ["banner", "banners"],
      to: (row) => row.id !== 3 && `/campaigns/${row.id}/banners`,
    });
    show(
      <DataTable label="Campaigns" rows={CAMPAIGNS.slice(0, 3)} columns={[column]} id={(row) => row.id} empty="" />,
    );
    expect(screen.getByRole("link", { name: "1 banner" })).toHaveAttribute("href", "/campaigns/1/banners");
    expect(screen.getByRole("link", { name: "3 banners" })).toHaveAttribute("href", "/campaigns/2/banners");
    expect(screen.getAllByRole("cell").map(({ textContent }) => textContent)).toEqual(["1 banner", "3 banners", "0"]);
    expect(column.sort?.(CAMPAIGNS[1]!)).toBe(3);
  });
});

describe("deleting", () => {
  function Remove({ ids }: { ids: number[] }) {
    const [removed, setRemoved] = useState(false);
    const remove = useRemove("zone", () => setRemoved(true));
    return (
      <>
        <DeleteButton onClick={() => void remove(ids, ids.length > 1 && "Linked to 2 campaigns")} />
        {removed && <p>Removed</p>}
      </>
    );
  }

  test("asks first, and does nothing if somebody does not want it", async () => {
    const sent = answer({});
    const { user } = show(<Remove ids={[1]} />);
    await user.click(screen.getByRole("button", { name: "Delete" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Delete zone?" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
    expect(sent).toEqual([]);
  });

  test("several at once, even if some are gone already", async () => {
    const sent = answer({ "DELETE /zones/1": refusal(404, "Not found"), "DELETE /zones/2": null });
    const { user } = show(<Remove ids={[1, 2]} />);
    await user.click(screen.getByRole("button", { name: "Delete" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Delete 2 zones?" });
    expect(dialog).toHaveTextContent("Linked to 2 campaigns");
    await user.click(within(dialog).getByRole("button", { name: "Delete" }));
    expect(await screen.findByText("Removed")).toBeVisible();
    expect(screen.getByText("Deleted")).toBeVisible();
    expect(sent.map(({ method, path }) => `${method} ${path}`)).toEqual(["DELETE /zones/1", "DELETE /zones/2"]);
  });

  test("stops at the first that cannot be deleted, and says why", async () => {
    const sent = answer({ "DELETE /zones/1": refusal(409, "Still in use") });
    const { user } = show(<Remove ids={[1, 2]} />);
    await user.click(screen.getByRole("button", { name: "Delete" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    expect(await screen.findByText("Still in use")).toBeVisible();
    expect(screen.queryByText("Removed")).not.toBeInTheDocument();
    expect(sent.map(({ path }) => path)).toEqual(["/zones/1"]);
  });

  test("passes on anything but an object that is gone", () => {
    const gone = new ApiError(404, { message: "Not found", fields: {} });
    const taken = new ApiError(409, { message: "Still in use", fields: {} });
    expect(() => unlessGone(gone)).not.toThrow();
    expect(() => unlessGone(taken)).toThrow(taken);
    expect(() => unlessGone(new TypeError("broken"))).toThrow("broken");
  });
});

describe("above a list", () => {
  test("is a link to add another one", () => {
    show(<AddLink kind="rule_set" to="/rule-sets/new" />);
    expect(screen.getByRole("link", { name: "Add delivery rule set" })).toHaveAttribute("href", "/rule-sets/new");
  });

  test("rows are found by name or id, and by their state", async () => {
    const { user } = show(<Campaigns rows={CAMPAIGNS} />);
    expect(listed()).toEqual(["Winter jackets", "Ski boots", "Summer shirts", "Gloves"]);
    // There is no paused campaign, so there is no choice for them.
    expect(states()).toEqual(["All 4", "Running 2", "Awaiting 1", "Ended 1"]);
    const search = screen.getByRole("searchbox", { name: "Search" });
    expect(search).toHaveAttribute("placeholder", "Name or ID");
    await user.type(search, " SKI ");
    expect(listed()).toEqual(["Ski boots"]);
    await user.clear(search);
    await user.type(search, "14");
    expect(listed()).toEqual(["Gloves"]);
    await user.clear(search);
    await user.click(screen.getByRole("button", { name: "Running 2" }));
    expect(listed()).toEqual(["Winter jackets", "Gloves"]);
    expect(screen.getByRole("button", { name: "Running 2" })).toHaveAttribute("aria-pressed", "true");
  });

  test("the state chosen on the last visit stays chosen, also when there are no such rows any more", () => {
    sessionStorage.setItem("view state of campaign", JSON.stringify("paused"));
    show(<Campaigns rows={CAMPAIGNS} />);
    expect(states()).toEqual(["All 4", "Running 2", "Awaiting 1", "Paused 0", "Ended 1"]);
    expect(listed()).toEqual([]);
  });

  test("somebody who hides inactive rows begins with the active ones together", async () => {
    const { user } = show(<Campaigns rows={CAMPAIGNS} />, HIDING);
    expect(states()).toEqual(["All 4", "Running & Awaiting 3", "Running 2", "Awaiting 1", "Ended 1"]);
    expect(listed()).toEqual(["Winter jackets", "Ski boots", "Gloves"]);
    await user.click(screen.getByRole("button", { name: "All 4" }));
    expect(listed()).toHaveLength(4);
    // The choice is still there for the next time.
    expect(states()[1]).toBe("Running & Awaiting 3");
  });

  test("lists without states are only searched, and empty ones have nothing above them", async () => {
    const { user } = show(<Campaigns rows={CAMPAIGNS} withStates={false} />);
    expect(screen.queryByRole("group", { name: "Status" })).not.toBeInTheDocument();
    await user.type(screen.getByRole("searchbox", { name: "Search" }), "gloves");
    expect(listed()).toEqual(["Gloves"]);
    show(<Campaigns rows={[]} />);
    expect(screen.getAllByRole("searchbox")).toHaveLength(1);
  });

  test("more filters come first", () => {
    function WithMore() {
      const filter = useListFilter<Campaign>("campaign");
      return filter.toolbar([], <button type="button">All advertisers</button>);
    }
    show(<WithMore />);
    const more = screen.getByRole("button", { name: "All advertisers" });
    const search = screen.getByRole("searchbox", { name: "Search" });
    expect(more.compareDocumentPosition(search) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  test("a search box says what it searches", async () => {
    function Search() {
      const [text, setText] = useState("");
      return (
        <>
          <SearchFilter value={text} onChange={setText} />
          <output aria-label="Searched">{text}</output>
        </>
      );
    }
    const { user } = show(<Search />);
    expect(screen.getByRole("searchbox", { name: "Search" })).toHaveAttribute("placeholder", "Search");
    await user.type(screen.getByRole("searchbox", { name: "Search" }), "top");
    expect(screen.getByRole("status", { name: "Searched" })).toHaveTextContent("top");
  });

  test("inactive rows can be hidden, and how many are hidden is shown", async () => {
    function Toggle({ hidden }: { hidden: number }) {
      const [checked, setChecked] = useState(false);
      return <HideInactive checked={checked} onChange={setChecked} hidden={hidden} />;
    }
    const { user } = show(
      <>
        <Toggle hidden={2} />
        <Toggle hidden={0} />
      </>,
    );
    const [some, none] = screen.getAllByRole("checkbox", { name: /Hide inactive/ });
    expect(screen.queryByText("(2 hidden)")).not.toBeInTheDocument();
    await user.click(some!);
    expect(screen.getByText("(2 hidden)")).toBeVisible();
    await user.click(none!);
    expect(none).toBeChecked();
    expect(screen.queryByText("(0 hidden)")).not.toBeInTheDocument();
  });
});
