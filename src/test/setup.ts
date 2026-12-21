import "@testing-library/jest-dom/vitest";

import { cleanup, configure } from "@testing-library/react";
import { setupServer } from "msw/node";
import { toast } from "sonner";
import { afterAll, afterEach, beforeAll, expect } from "vitest";

// How long `findBy` and `waitFor` wait. They go on as soon as what they wait for is there, so this
// only matters for a test that fails anyway. One second, the default, was too short on a busy CI
// machine with coverage.
configure({ asyncUtilTimeout: 10_000 });

/** Stands in for the server. */
export const server = setupServer();

/** Requests that a test did not say an answer for. They fail it. */
export const unexpected: string[] = [];

beforeAll(() => server.listen({ onUnhandledFrame: "error" }));
afterEach(() => {
  cleanup();
  // Messages outlive the page that shows them.
  toast.dismiss();
  server.resetHandlers();
  localStorage.clear();
  sessionStorage.clear();
  expect(unexpected.splice(0)).toEqual([]);
});
afterAll(() => server.close());

// Parts of browsers that jsdom does not have, and that nothing here depends on.
class Observer {
  observe() {}
  unobserve() {}
  disconnect() {}
}
window.ResizeObserver = Observer;
window.scrollTo = () => {};
Element.prototype.scrollIntoView = () => {};
Element.prototype.hasPointerCapture = () => false;
window.matchMedia = (media) =>
  ({ media, matches: false, addEventListener() {}, removeEventListener() {} }) as unknown as MediaQueryList;
