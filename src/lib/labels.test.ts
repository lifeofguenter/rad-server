import { describe, expect, test } from "vitest";

import { levelLabel, options, priorityLabel, TRACKER_KINDS } from "@/lib/labels";

describe("priorities", () => {
  test.each([
    [-2, "Remnant, eCPM"],
    [-1, "Override"],
    [0, "Remnant"],
    [1, "Contract"],
    [10, "Contract"],
  ])("priority %d is %s", (priority, label) => {
    expect(priorityLabel(priority)).toBe(label);
  });

  test.each([
    [{ priority: 0, weight: 3 }, "Weight 3"],
    [{ priority: -1, weight: 1 }, "Weight 1"],
    [{ priority: 1, weight: 0 }, "Low (1)"],
    [{ priority: 3, weight: 0 }, "Low (3)"],
    [{ priority: 4, weight: 0 }, "Medium (4)"],
    [{ priority: 6, weight: 0 }, "Medium (6)"],
    [{ priority: 7, weight: 0 }, "High (7)"],
    [{ priority: 10, weight: 0 }, "High (10)"],
  ])("a campaign of %j is placed at %s", (campaign, label) => {
    expect(levelLabel(campaign)).toBe(label);
  });
});

test("labels become choices in their order", () => {
  expect(options(TRACKER_KINDS)).toEqual([
    ["sale", "Sale"],
    ["lead", "Lead"],
    ["signup", "Signup"],
  ]);
});
