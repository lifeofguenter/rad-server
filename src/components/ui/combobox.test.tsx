import { render, screen, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, test, vi } from "vitest";

import { type Choice, Combobox, MultiCombobox } from "@/components/ui/combobox";

const WEBSITES: Choice<number>[] = [
  { value: 1, label: "Daily News", group: "News" },
  { value: 2, label: "Evening Post", group: "News" },
  { value: 3, label: "Ski Shop" },
];

function Single({ onSearch }: { onSearch?: (text: string) => void }) {
  const [value, setValue] = useState<number | null>(null);
  return <Combobox label="Website" choices={WEBSITES} value={value} onChange={setValue} onSearch={onSearch} />;
}

function Many({ initial }: { initial: number[] }) {
  const [values, setValues] = useState(initial);
  return <MultiCombobox label="Websites" choices={WEBSITES} values={values} onChange={setValues} />;
}

describe("a box with one of many choices", () => {
  test("shows the choices in their groups, finds them by name and says what was chosen", async () => {
    const user = userEvent.setup();
    render(<Single />);
    await user.click(screen.getByRole("button", { name: "Website" }));
    const news = screen.getByRole("group", { name: "News" });
    expect(within(news).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Daily News",
      "Evening Post",
    ]);
    expect(screen.getByRole("option", { name: "Ski Shop" })).toBeVisible();
    await user.type(screen.getByPlaceholderText("Search"), "nothing like it");
    expect(screen.getByText("Nothing found")).toBeVisible();
    await user.clear(screen.getByPlaceholderText("Search"));
    await user.type(screen.getByPlaceholderText("Search"), "ski");
    expect(screen.getAllByRole("option").map(({ textContent }) => textContent)).toEqual(["Ski Shop"]);
    await user.click(screen.getByRole("option", { name: "Ski Shop" }));
    expect(screen.queryByRole("option")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Website: Ski Shop" })).toHaveTextContent("Ski Shop");
  });

  test("leaves the search to whoever is told about it, and lists everything again once it is closed", async () => {
    const user = userEvent.setup();
    const onSearch = vi.fn();
    render(<Single onSearch={onSearch} />);
    await user.click(screen.getByRole("button", { name: "Website" }));
    await user.type(screen.getByPlaceholderText("Search"), "zzz");
    expect(onSearch).toHaveBeenLastCalledWith("zzz");
    // Nothing is left out here, as the search is somewhere else.
    expect(screen.getAllByRole("option")).toHaveLength(3);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("option")).not.toBeInTheDocument();
    expect(onSearch).toHaveBeenLastCalledWith("");
  });
});

describe("a box with several of many choices", () => {
  test("adds what is chosen, and removes it when it is chosen again or crossed out", async () => {
    const user = userEvent.setup();
    render(<Many initial={[]} />);
    expect(screen.queryByRole("list")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Websites" }));
    await user.click(screen.getByRole("option", { name: "Daily News" }));
    await user.click(screen.getByRole("option", { name: "Ski Shop" }));
    const chosen = () => screen.getAllByRole("listitem").map(({ textContent }) => textContent);
    expect(chosen()).toEqual(["Daily News", "Ski Shop"]);
    await user.click(screen.getByRole("option", { name: "Daily News" }));
    expect(chosen()).toEqual(["Ski Shop"]);
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "Remove Ski Shop" }));
    expect(screen.queryByRole("list")).not.toBeInTheDocument();
  });

  test("shows the number of a choice it does not know", async () => {
    const user = userEvent.setup();
    render(<Many initial={[9]} />);
    expect(screen.getByRole("listitem")).toHaveTextContent("9");
    await user.click(screen.getByRole("button", { name: "Remove 9" }));
    expect(screen.queryByRole("listitem")).not.toBeInTheDocument();
  });
});
