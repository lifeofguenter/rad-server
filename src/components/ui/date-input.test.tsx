import { render, screen, waitFor, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, test } from "vitest";

import { DateInput, parseDay } from "@/components/ui/date-input";
import { SessionProvider } from "@/lib/session";
import { MANAGER } from "@/test/app";

/** A day of a form, and a way for somebody else to change it. */
function Harness({ initial, invalid, disabled }: { initial: string | null; invalid?: boolean; disabled?: boolean }) {
  const [value, setValue] = useState(initial);
  return (
    <SessionProvider current={MANAGER}>
      <DateInput aria-label="Ends on" value={value} onChange={setValue} invalid={invalid} disabled={disabled} />
      <output aria-label="Value">{JSON.stringify(value)}</output>
      <button type="button" onClick={() => setValue("2027-03-01")}>
        March
      </button>
    </SessionProvider>
  );
}

const value = () => JSON.parse(screen.getByRole("status", { name: "Value" }).textContent ?? "") as unknown;
const box = () => screen.getByRole("textbox", { name: "Ends on" });

describe("days", () => {
  test("are read as year, month and day, and only if there is such a day", () => {
    expect(parseDay(" 2027-1-5 ")).toBe("2027-01-05");
    expect(parseDay("2028-02-29")).toBe("2028-02-29");
    expect(parseDay("2027-02-29")).toBeNull();
    expect(parseDay("2027-13-01")).toBeNull();
    expect(parseDay("5 January 2027")).toBeNull();
  });
});

describe("a box for a day", () => {
  test("changes the day once a whole one is typed, and an empty box is no day", async () => {
    const user = userEvent.setup();
    render(<Harness initial="2027-01-31" />);
    expect(box()).toHaveValue("2027-01-31");
    expect(box()).toHaveAttribute("placeholder", "YYYY-MM-DD");
    await user.clear(box());
    expect(value()).toBeNull();
    await user.type(box(), "2027-02-1");
    expect(value()).toBeNull();
    await user.type(box(), "5");
    expect(value()).toBe("2027-02-15");
    await user.clear(box());
    await user.type(box(), "2027-02-30");
    expect(value()).toBeNull();
  });

  test("takes a short day when somebody leaves it or presses Enter, and forgets one that is not a day", async () => {
    const user = userEvent.setup();
    render(<Harness initial="2027-01-31" />);
    await user.clear(box());
    await user.type(box(), "2027-2-3");
    await user.tab();
    expect(value()).toBe("2027-02-03");
    expect(box()).toHaveValue("2027-02-03");

    await user.clear(box());
    await user.type(box(), "2027-4-1{Enter}");
    expect(value()).toBe("2027-04-01");

    await user.clear(box());
    await user.type(box(), "tomorrow");
    await user.tab();
    expect(value()).toBeNull();
    expect(box()).toHaveValue("");

    await user.type(box(), "2027-05-06");
    expect(value()).toBe("2027-05-06");
    await user.type(box(), " {Enter}");
    expect(box()).toHaveValue("2027-05-06");
    await user.type(box(), "x");
    await user.tab();
    expect(box()).toHaveValue("2027-05-06");
  });

  test("shows a day that was changed somewhere else", async () => {
    const user = userEvent.setup();
    render(<Harness initial={null} />);
    expect(box()).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "March" }));
    expect(box()).toHaveValue("2027-03-01");
  });

  test("offers a calendar at the month of the day, where a day is picked", async () => {
    const user = userEvent.setup();
    render(<Harness initial="2027-01-31" />);
    await user.click(screen.getByRole("button", { name: "Calendar" }));
    expect(await screen.findByRole("button", { name: "Sunday, January 31st, 2027, selected" })).toBeVisible();
    // Weeks begin on the day of the preferences, so the first Friday is the fifth day of its week.
    const [firstWeek] = within(screen.getByRole("grid")).getAllByRole("row");
    expect(within(firstWeek!).getAllByRole("gridcell")[4]).toHaveTextContent(/^1$/);
    await user.click(screen.getByRole("button", { name: "Friday, January 15th, 2027" }));
    expect(value()).toBe("2027-01-15");
    await waitFor(() => expect(screen.queryByRole("grid")).not.toBeInTheDocument());
    expect(box()).toHaveValue("2027-01-15");
  });

  test("without a day opens the calendar at today", async () => {
    const user = userEvent.setup();
    render(<Harness initial={null} />);
    await user.click(screen.getByRole("button", { name: "Calendar" }));
    expect(await screen.findByRole("button", { name: /^Today, / })).toBeVisible();
  });

  test("can be marked as wrong, or be closed", () => {
    render(<Harness initial={null} invalid disabled />);
    expect(box()).toBeInvalid();
    expect(box()).toBeDisabled();
    expect(screen.getByRole("button", { name: "Calendar" })).toBeDisabled();
  });
});
