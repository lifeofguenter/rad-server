import { act, render, screen } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { Toaster } from "sonner";
import { afterEach, describe, expect, test, vi } from "vitest";

import { CopyBox } from "@/components/copy";

afterEach(() => vi.useRealTimers());

/** Shows a box, with the clipboard of a browser. */
function show(box: React.ReactElement) {
  // Only timeouts are faked, and they still go on by themselves, which Testing Library waits for.
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"], shouldAdvanceTime: true });
  const user = userEvent.setup({ advanceTimers: (time) => vi.advanceTimersByTime(time) });
  render(
    <>
      {box}
      <Toaster />
    </>,
  );
  return user;
}

describe("a box to copy from", () => {
  test("copies its text, and says so for two seconds", async () => {
    const user = show(<CopyBox label="Link" text="https://ads.example/password/x" rows={3} />);
    const text = screen.getByRole("textbox", { name: "Link" });
    expect(text).toHaveAttribute("readonly");
    expect(text).toHaveAttribute("rows", "3");
    await user.click(screen.getByRole("button", { name: "Copy to clipboard" }));
    expect(screen.getByRole("button", { name: "Copied" })).toBeVisible();
    expect(await navigator.clipboard.readText()).toBe("https://ads.example/password/x");
    act(() => vi.advanceTimersByTime(1000));
    expect(screen.getByRole("button", { name: "Copied" })).toBeVisible();
    act(() => vi.advanceTimersByTime(1000));
    expect(screen.getByRole("button", { name: "Copy to clipboard" })).toBeVisible();
  });

  test("selects all of its text when it gets the focus", async () => {
    const user = show(<CopyBox label="Code" text={"<script>\n</script>"} />);
    const text = screen.getByRole("textbox", { name: "Code" });
    await user.click(text);
    expect([(text as HTMLTextAreaElement).selectionStart, (text as HTMLTextAreaElement).selectionEnd]).toEqual([0, 18]);
  });

  test("is as high as its lines, up to a limit", () => {
    show(
      <>
        <CopyBox label="Short" text={"one\ntwo"} />
        <CopyBox label="Long" text={Array.from({ length: 30 }, (_, line) => `line ${line}`).join("\n")} />
      </>,
    );
    expect(screen.getByRole("textbox", { name: "Short" })).toHaveAttribute("rows", "4");
    expect(screen.getByRole("textbox", { name: "Long" })).toHaveAttribute("rows", "16");
  });

  test("cannot be copied while its text is about to change", () => {
    show(<CopyBox label="Code" text="<script></script>" disabled />);
    expect(screen.getByRole("button", { name: "Copy to clipboard" })).toBeDisabled();
  });

  test("says when the browser does not allow copying", async () => {
    const user = show(<CopyBox label="Link" text="https://ads.example/password/x" />);
    vi.spyOn(navigator.clipboard, "writeText").mockRejectedValue(new DOMException("Denied", "NotAllowedError"));
    await user.click(screen.getByRole("button", { name: "Copy to clipboard" }));
    expect(await screen.findByText("The browser does not allow copying")).toBeVisible();
    expect(screen.getByRole("button", { name: "Copy to clipboard" })).toBeVisible();
  });
});
