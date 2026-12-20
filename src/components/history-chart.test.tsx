import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";

import HistoryChart from "@/components/history-chart";

/** jsdom lays nothing out. The chart gets the room it would have on a page. */
function giveRoom() {
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
    return this.classList.contains("recharts-responsive-container") ? 600 : 0;
  });
}

const DAYS = [
  { name: "17 Dec", value: 4 },
  { name: "18 Dec", value: 12 },
  { name: "19 Dec", value: 9 },
];

const ads = (value: number) => `${value} ads`;

describe("the history chart", () => {
  test("says its average and its highest point", () => {
    render(<HistoryChart label="Impressions" points={DAYS} average={8.5} format={ads} formatTick={String} />);
    expect(screen.getByRole("img", { name: "Impressions: average 8.5 ads, highest 12 ads (18 Dec)" })).toBeVisible();
    expect(screen.getByText("Average 8.5 ads")).toBeVisible();
  });

  test("has no highest point without points", () => {
    render(<HistoryChart label="Clicks" points={[]} average={0} format={ads} formatTick={String} />);
    expect(screen.getByRole("img", { name: "Clicks: average 0 ads, highest 0 ads (-)" })).toBeVisible();
  });

  test("labels its axis in the short form, and tells the point under the pointer", async () => {
    giveRoom();
    const { container } = render(
      <HistoryChart label="Impressions" points={DAYS} average={8.5} format={ads} formatTick={(value) => `${value} k`} />,
    );
    expect((await screen.findAllByText(/^\d+ k$/)).length).toBeGreaterThan(1);
    expect(screen.queryByText("12 ads")).not.toBeInTheDocument();
    const chart = container.querySelector(".recharts-wrapper") as HTMLElement;
    fireEvent.mouseMove(chart, { clientX: 300, clientY: 100 });
    expect(await screen.findByText("12 ads")).toBeVisible();
    expect(screen.getAllByText("18 Dec").length).toBeGreaterThan(1);
  });

  test("draws one point alone as a dot, and more as a line", () => {
    giveRoom();
    const one = render(
      <HistoryChart label="Impressions" points={DAYS.slice(0, 1)} average={4} format={ads} formatTick={String} />,
    );
    expect(one.container.querySelectorAll(".recharts-area-dots circle")).toHaveLength(1);
    one.unmount();
    const many = render(<HistoryChart label="Impressions" points={DAYS} average={8.5} format={ads} formatTick={String} />);
    expect(many.container.querySelector(".recharts-area-curve")).toBeInTheDocument();
    expect(many.container.querySelectorAll(".recharts-area-dots circle")).toHaveLength(0);
  });
});
