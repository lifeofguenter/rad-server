import { render, screen } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, test, vi } from "vitest";

import { Choices, LinesInput, NumberInput, type NumberProps, parseNumber } from "@/components/ui/controls";

type Props = Omit<NumberProps<number | null>, "value" | "onChange" | "empty">;

/** A number box, what the form has of it, and a way for somebody else to change it. */
function NumberHarness({ initial, ...props }: Props & { initial: number | null; empty?: number | null }) {
  const [value, setValue] = useState(initial);
  return (
    <>
      <NumberInput aria-label="Amount" value={value} empty={null} onChange={setValue} {...props} />
      <output aria-label="Value">{JSON.stringify(value)}</output>
      <button type="button" onClick={() => setValue(7)}>
        Seven
      </button>
      <button type="button" onClick={() => setValue(null)}>
        Nothing
      </button>
    </>
  );
}

function LinesHarness({ initial }: { initial: string[] }) {
  const [value, setValue] = useState(initial);
  return (
    <>
      <LinesInput aria-label="Hosts" value={value} onChange={setValue} />
      <output aria-label="Value">{JSON.stringify(value)}</output>
      <button type="button" onClick={() => setValue(["example.com"])}>
        Example
      </button>
    </>
  );
}

const value = () => JSON.parse(screen.getByRole("status", { name: "Value" }).textContent ?? "") as unknown;

describe("choices", () => {
  test("are all visible, and the chosen one is pressed", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <Choices
        label="Measure"
        value="clicks"
        onChange={onChange}
        choices={[
          ["impressions", "Impressions"],
          ["clicks", "Clicks"],
        ]}
      />,
    );
    expect(screen.getByRole("button", { name: "Clicks" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Impressions" })).toHaveAttribute("aria-pressed", "false");
    await user.click(screen.getByRole("button", { name: "Impressions" }));
    expect(onChange).toHaveBeenCalledWith("impressions");
  });
});

describe("a number box", () => {
  test("reads numbers as people write them, and keeps them within their limits", async () => {
    const user = userEvent.setup();
    render(<NumberHarness initial={5} min={1} max={1000} />);
    const box = screen.getByRole("textbox", { name: "Amount" });
    expect(box).toHaveValue("5");
    expect(box).toHaveAttribute("inputmode", "numeric");
    await user.clear(box);
    await user.type(box, " 1,000 ");
    expect(value()).toBe(1000);
    await user.clear(box);
    await user.type(box, "5000");
    expect(value()).toBe(1000);
    expect(box).toHaveValue("1000");
    await user.clear(box);
    await user.type(box, "0");
    expect(value()).toBe(1);
    expect(box).toHaveValue("1");
  });

  test("ignores what is not a number, until somebody leaves it", async () => {
    const user = userEvent.setup();
    render(<NumberHarness initial={5} />);
    const box = screen.getByRole("textbox", { name: "Amount" });
    await user.clear(box);
    await user.type(box, "12x");
    expect(value()).toBe(12);
    expect(box).toHaveValue("12x");
    await user.tab();
    expect(box).toHaveValue("12");
    await user.clear(box);
    await user.paste("9".repeat(400));
    expect(value()).toBeNull();
    expect(box).toHaveValue("9".repeat(400));
    await user.tab();
    expect(box).toHaveValue("");
  });

  test("an empty box stands for what it is told, or for nothing", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<NumberHarness initial={5} empty={0} />);
    await user.clear(screen.getByRole("textbox", { name: "Amount" }));
    expect(value()).toBe(0);
    // The box stays empty, as the number is what it stands for.
    expect(screen.getByRole("textbox", { name: "Amount" })).toHaveValue("");
    unmount();
    render(<NumberHarness initial={5} />);
    await user.clear(screen.getByRole("textbox", { name: "Amount" }));
    expect(value()).toBeNull();
  });

  test("with decimals lets somebody type the point before the rest", async () => {
    const user = userEvent.setup();
    render(<NumberHarness initial={null} decimals={2} />);
    const box = screen.getByRole("textbox", { name: "Amount" });
    expect(box).toHaveAttribute("inputmode", "decimal");
    expect(box).toHaveValue("");
    await user.type(box, "1.");
    expect(value()).toBe(1);
    expect(box).toHaveValue("1.");
    await user.type(box, "256");
    expect(value()).toBe(1.26);
    await user.clear(box);
    await user.type(box, "3,5");
    expect(value()).toBe(3.5);
  });

  test("shows what was changed somewhere else", async () => {
    const user = userEvent.setup();
    render(<NumberHarness initial={5} />);
    const box = screen.getByRole("textbox", { name: "Amount" });
    await user.click(screen.getByRole("button", { name: "Seven" }));
    expect(box).toHaveValue("7");
    await user.click(screen.getByRole("button", { name: "Nothing" }));
    expect(box).toHaveValue("");
  });

  test("reads a comma as a decimal point where no number reaches a thousand", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<NumberHarness initial={null} min={-180} max={180} decimals={6} />);
    await user.type(screen.getByRole("textbox", { name: "Amount" }), "13,405");
    expect(value()).toBe(13.405);
    unmount();
    // Money and counts have no such limit.
    render(<NumberHarness initial={null} decimals={2} />);
    await user.type(screen.getByRole("textbox", { name: "Amount" }), "13,405");
    expect(value()).toBe(13405);
  });

  test("reads grouped and spaced numbers", () => {
    expect(parseNumber("1 000 000", 0)).toBe(1000000);
    expect(parseNumber("-1,234.5", 1)).toBe(-1234.5);
    expect(parseNumber(".5", 1)).toBe(0.5);
    expect(parseNumber("abc", 0)).toBeNull();
  });
});

describe("a box with one value per line", () => {
  test("leaves out empty lines, but lets somebody begin a new one", async () => {
    const user = userEvent.setup();
    render(<LinesHarness initial={["ads.example"]} />);
    const box = screen.getByRole("textbox", { name: "Hosts" });
    expect(box).toHaveValue("ads.example");
    await user.type(box, "{Enter}{Enter}  news.example  {Enter}");
    expect(value()).toEqual(["ads.example", "news.example"]);
    expect(box).toHaveValue("ads.example\n\n  news.example  \n");
  });

  test("shows what was changed somewhere else", async () => {
    const user = userEvent.setup();
    render(<LinesHarness initial={[]} />);
    await user.click(screen.getByRole("button", { name: "Example" }));
    expect(screen.getByRole("textbox", { name: "Hosts" })).toHaveValue("example.com");
  });
});
