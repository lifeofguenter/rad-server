import { act, renderHook } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import { forget, useRemembered } from "@/lib/remember";

describe("remembered state", () => {
  test("is there again on the next visit", () => {
    const first = renderHook(() => useRemembered("sort Zones", "name"));
    expect(first.result.current[0]).toBe("name");
    act(() => first.result.current[1]("size"));
    expect(first.result.current[0]).toBe("size");
    first.unmount();
    const again = renderHook(() => useRemembered("sort Zones", "name"));
    expect(again.result.current[0]).toBe("size");
  });

  test("that cannot be read is as if there was none", () => {
    sessionStorage.setItem("view sort Zones", "{not json");
    const { result } = renderHook(() => useRemembered("sort Zones", "name"));
    expect(result.current[0]).toBe("name");
  });

  test("is forgotten at the end, but nothing else is", () => {
    sessionStorage.setItem("view sort Zones", '"size"');
    sessionStorage.setItem("other", "kept");
    forget();
    expect(sessionStorage.getItem("view sort Zones")).toBeNull();
    expect(sessionStorage.getItem("other")).toBe("kept");
  });
});
