import { screen } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { SystemCheck } from "@/api/types/SystemCheck";
import { browserTimezone } from "@/lib/format";
import { answer, open, refusal } from "@/test/app";

const START = { "GET /start": { needs_setup: true, passkey_host: null } };

const CHECK: SystemCheck = {
  postgres: null,
  redis: "connection refused",
  storage: null,
  password_min_length: 12,
  timezones: ["UTC", browserTimezone()].filter((name, index, all) => all.indexOf(name) === index),
};

describe("the setup", () => {
  test("says what is wrong with the first administrator, and keeps what was typed", async () => {
    const sent = answer({
      ...START,
      "GET /setup/c0de": CHECK,
      "POST /setup/c0de": refusal(422, "Please check the marked fields", { email: "Not an email address" }),
    });
    const { user } = open("/setup/c0de");
    expect(await screen.findByText("connection refused")).toBeVisible();
    expect(screen.getByRole("button", { name: "Check again" })).toBeVisible();
    await user.type(screen.getByLabelText("Username"), "root");
    await user.type(screen.getByLabelText("Email address"), "root@localhost");
    await user.type(screen.getByLabelText("Password (at least 12 characters)"), "a long password");
    await user.click(screen.getByRole("button", { name: "Create administrator" }));
    expect(await screen.findByText("Not an email address")).toBeVisible();
    expect(screen.getByLabelText("Username")).toHaveValue("root");
    expect(sent.filter(({ method }) => method === "POST")).toHaveLength(1);
  });

  test("the new administrator who goes back from the second factor gets to the login", async () => {
    let needsSetup = true;
    answer({
      "GET /start": () => ({ needs_setup: needsSetup, passkey_host: null }),
      "GET /setup/c0de": { ...CHECK, redis: null },
      "GET /session": () => refusal(401, "Please log in"),
      "POST /setup/c0de": () => {
        needsSetup = false;
        return { username: "root", is_new: true, has_passkey: false, has_app: false, passkey_host: null };
      },
    });
    const { user, router } = open("/setup/c0de");
    await user.type(await screen.findByLabelText("Username"), "root");
    await user.type(screen.getByLabelText("Email address"), "root@example.com");
    await user.type(screen.getByLabelText("Password (at least 12 characters)"), "a long password");
    await user.click(screen.getByRole("button", { name: "Create administrator" }));
    await user.click(await screen.findByRole("button", { name: "Back" }));
    expect(await screen.findByRole("button", { name: "Log in" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/");
  });

  test("a check that cannot be made says why", async () => {
    answer({ ...START, "GET /setup/c0de": refusal(403, "This link is not valid") });
    open("/setup/c0de");
    expect(await screen.findByText("This link is not valid")).toBeVisible();
    expect(screen.getByText("Open the link in the log of the server")).toBeVisible();
  });
});
