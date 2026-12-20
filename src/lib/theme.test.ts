import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";

import { applyTheme, currentTheme, followSystemTheme, setTheme, useTheme } from "@/lib/theme";

const isDark = () => document.documentElement.classList.contains("dark");

/** A system that prefers this, and tells about changes to whoever listens. */
function prefer(dark: boolean) {
  const system = { matches: dark, addEventListener: vi.fn(), removeEventListener: vi.fn() };
  vi.spyOn(window, "matchMedia").mockReturnValue(system as unknown as MediaQueryList);
  return system;
}

afterEach(() => document.documentElement.classList.remove("dark"));

describe("the theme", () => {
  test("follows the system unless one was chosen", () => {
    expect(currentTheme()).toBe("system");
    prefer(true);
    applyTheme();
    expect(isDark()).toBe(true);
    setTheme("light");
    expect(currentTheme()).toBe("light");
    expect(isDark()).toBe(false);
  });

  test("a chosen one is kept, and something else in its place is not", () => {
    setTheme("dark");
    expect(localStorage.getItem("theme")).toBe("dark");
    expect(isDark()).toBe(true);
    setTheme("system");
    expect(localStorage.getItem("theme")).toBeNull();
    expect(isDark()).toBe(false);
    localStorage.setItem("theme", "purple");
    expect(currentTheme()).toBe("system");
  });

  test("changes with the system while it follows it", () => {
    const system = prefer(false);
    followSystemTheme();
    expect(isDark()).toBe(false);
    expect(system.addEventListener).toHaveBeenCalledWith("change", applyTheme);
    system.matches = true;
    const [, changed] = system.addEventListener.mock.calls[0] as [string, () => void];
    changed();
    expect(isDark()).toBe(true);
  });

  test("whoever shows it learns of a new one", () => {
    const { result, unmount } = renderHook(() => useTheme());
    expect(result.current).toBe("system");
    act(() => setTheme("dark"));
    expect(result.current).toBe("dark");
    unmount();
    act(() => setTheme("light"));
    expect(result.current).toBe("dark");
  });
});
