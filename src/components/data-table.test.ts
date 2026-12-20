import { describe, expect, test } from "vitest";

import { fitting } from "@/components/data-table";

const COLUMNS = [
  { key: "name", width: 16 },
  { key: "limits", width: 9, isOptional: true },
  { key: "updated", width: 10, isOptional: true },
  { key: "actions", width: 15 },
];

describe("columns of a table", () => {
  const shown = (room: number | null) => fitting(COLUMNS, room).map(({ key }) => key);

  test("all are there if they fit, or if nobody knows yet", () => {
    for (const room of [50, 80, null, 0]) expect(shown(room)).toEqual(["name", "limits", "updated", "actions"]);
  });

  test("optional ones make room, the last one first", () => {
    expect(shown(49)).toEqual(["name", "limits", "actions"]);
    expect(shown(39)).toEqual(["name", "actions"]);
  });

  test("the others stay, however narrow it is", () => {
    expect(shown(10)).toEqual(["name", "actions"]);
  });
});
