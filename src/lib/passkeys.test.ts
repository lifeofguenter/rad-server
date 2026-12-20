import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { ApiError } from "@/lib/api";
import { askForPasskey, canUsePasskeys, createPasskey } from "@/lib/passkeys";

const credentials = { create: vi.fn(), get: vi.fn() };

beforeEach(() => {
  const same = (options: unknown) => options;
  vi.stubGlobal(
    "PublicKeyCredential",
    Object.assign(() => {}, { parseCreationOptionsFromJSON: same, parseRequestOptionsFromJSON: same }),
  );
  vi.stubGlobal("isSecureContext", true);
  Object.defineProperty(navigator, "credentials", { value: credentials, configurable: true });
  credentials.create.mockReset();
  credentials.get.mockReset();
});
afterEach(() => vi.unstubAllGlobals());

/** The message of what a promise is rejected with. */
async function refusal(promise: Promise<unknown>) {
  const error: unknown = await promise.catch((error: unknown) => error);
  expect(error).toBeInstanceOf(ApiError);
  return (error as ApiError).message;
}

describe("passkeys", () => {
  test("work only on their own host, over HTTPS, in a browser that has them", () => {
    expect(canUsePasskeys("localhost")).toBe(true);
    expect(canUsePasskeys("ads.example")).toBe(false);
    expect(canUsePasskeys(null)).toBe(false);
    vi.stubGlobal("isSecureContext", false);
    expect(canUsePasskeys("localhost")).toBe(false);
    vi.stubGlobal("isSecureContext", true);
    vi.stubGlobal("PublicKeyCredential", Object.assign(() => {}, {}));
    expect(canUsePasskeys("localhost")).toBe(false);
    vi.stubGlobal("PublicKeyCredential", undefined);
    expect(canUsePasskeys("localhost")).toBe(false);
  });

  test("what the browser signs is passed on", async () => {
    credentials.get.mockResolvedValue({ toJSON: () => ({ id: "signed" }) });
    expect(await askForPasskey({ publicKey: { challenge: "x" } })).toEqual({ id: "signed" });
    expect(credentials.get).toHaveBeenCalledWith({ publicKey: { challenge: "x" } });
  });

  test("a device that has one already says so", async () => {
    credentials.create.mockRejectedValue(new DOMException("exists", "InvalidStateError"));
    const options = { publicKey: { challenge: "new" } } as unknown as Parameters<typeof createPasskey>[0];
    expect(await refusal(createPasskey(options))).toBe("This device has a passkey already");
  });

  test("somebody who cancels has used no passkey", async () => {
    credentials.get.mockRejectedValue(new DOMException("cancelled", "NotAllowedError"));
    expect(await refusal(askForPasskey({ publicKey: { challenge: "x" } }))).toBe("No passkey was used");
  });

  test("a browser that gives nothing is the same as one that was cancelled", async () => {
    credentials.get.mockResolvedValue(null);
    expect(await refusal(askForPasskey({ publicKey: { challenge: "x" } }))).toBe("No passkey was used");
  });

  test("a problem that is not about passkeys is passed on as it is", async () => {
    const broken = new TypeError("broken");
    credentials.get.mockRejectedValue(broken);
    await expect(askForPasskey({ publicKey: { challenge: "x" } })).rejects.toBe(broken);
  });
});
