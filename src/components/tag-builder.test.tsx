import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { ZoneKind } from "@/api/types/ZoneKind";
import type { ZoneView } from "@/api/types/ZoneView";
import { answer, MANAGER, open } from "@/test/app";

const zone = (kind: ZoneKind): ZoneView => ({
  id: 1,
  website_id: 5,
  website: "Daily News",
  form: { name: "Top", description: "", kind, width: 468, height: 60, comments: "" },
  advanced: {
    chain_zone_id: null,
    show_capped_without_cookie: false,
    prepend: "",
    append: "",
    append_always: false,
    total_cap: 0,
    session_cap: 0,
    block_seconds: 0,
  },
});

/** A code that says which address it came from. Asynchronous tags have a script for the head. */
const echo = ({ path }: { path: string }) => ({
  header: path.startsWith("/zones/1/tags/async") ? "<script async></script>" : null,
  code: path,
});

/** The code of a zone, with whatever the test asks for. */
function zoneTags(kind: ZoneKind, session = MANAGER) {
  return answer({
    "GET /session": session,
    "GET /zones/1": zone(kind),
    "GET /zones": [],
    "GET /zones/1/tags/async": echo,
    "GET /zones/1/tags/iframe": echo,
    "GET /zones/1/tags/image": echo,
    "GET /zones/1/tags/layer": echo,
    "GET /zones/1/tags/javascript": echo,
    "GET /zones/1/tags/vast": echo,
  });
}

/** Waits until the code is the one for this address. */
async function codeIs(path: string) {
  await waitFor(() => expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue(path));
}

describe("the code of a zone", () => {
  test("has the options of its type, and only those are sent", async () => {
    const sent = zoneTags("banner");
    const { user } = open("/zones/1/tags");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(within(type).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Asynchronous JavaScript",
      "JavaScript",
      "Iframe",
      "Image",
      "Popup",
      "Interstitial or floating layer",
    ]);
    await codeIs("/zones/1/tags/async");
    expect(screen.getByRole("textbox", { name: "Code for the head" })).toHaveValue("<script async></script>");

    await user.selectOptions(screen.getByRole("combobox", { name: "Target frame" }), "New window");
    await codeIs("/zones/1/tags/async?target=_blank");
    const once = screen.getByRole("checkbox", { name: "Don't show the banner again on the same page" });
    await user.click(once);
    await codeIs("/zones/1/tags/async?target=_blank&block=1");
    await user.click(once);
    await codeIs("/zones/1/tags/async?target=_blank");

    await user.selectOptions(type, "Iframe");
    await codeIs("/zones/1/tags/iframe?target=_blank");
    expect(screen.queryByRole("textbox", { name: "Code for the head" })).not.toBeInTheDocument();
    const refresh = screen.getByRole("textbox", { name: "Refresh after" });
    await user.type(refresh, "30");
    await codeIs("/zones/1/tags/iframe?target=_blank&refresh=30");
    await user.clear(refresh);
    await codeIs("/zones/1/tags/iframe?target=_blank");

    // What another type does not know is left behind.
    await user.selectOptions(type, "Image");
    await codeIs("/zones/1/tags/image");
    expect(screen.queryByRole("combobox", { name: "Target frame" })).not.toBeInTheDocument();
    await user.type(screen.getByRole("textbox", { name: "Source" }), "news");
    await codeIs("/zones/1/tags/image?source=news");
    expect(sent.at(-1)?.path).toBe("/zones/1/tags/image?source=news");
  });

  test("of a layer has the options of its style", async () => {
    zoneTags("interstitial");
    const { user } = open("/zones/1/tags");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(type).toHaveDisplayValue("Interstitial or floating layer");
    await codeIs("/zones/1/tags/layer");
    const color = screen.getByRole("textbox", { name: "Background color" });
    expect(color).toHaveAttribute("placeholder", "FFFFFF");
    await user.type(color, "FF0000");
    await codeIs("/zones/1/tags/layer?backcolor=FF0000");
    expect(screen.getByRole("textbox", { name: "Banner padding" })).toHaveAttribute("placeholder", "2");

    const style = screen.getByRole("combobox", { name: "Style" });
    await user.selectOptions(style, "Floater");
    await codeIs("/zones/1/tags/layer?backcolor=FF0000&layerstyle=floater");
    expect(screen.queryByRole("textbox", { name: "Banner padding" })).not.toBeInTheDocument();
    // A switch that is on by itself is only sent when it is turned off.
    const transparent = screen.getByRole("checkbox", { name: "Transparent background" });
    expect(transparent).toBeChecked();
    await user.click(transparent);
    await codeIs("/zones/1/tags/layer?backcolor=FF0000&layerstyle=floater&transparent=0");
    await user.click(transparent);
    await codeIs("/zones/1/tags/layer?backcolor=FF0000&layerstyle=floater");

    await user.selectOptions(style, "Simple");
    expect(await screen.findByRole("combobox", { name: "Vertical alignment" })).toBeVisible();
    await codeIs("/zones/1/tags/layer?backcolor=FF0000&layerstyle=simple");
    await user.selectOptions(style, "Cursor");
    expect(await screen.findByRole("textbox", { name: "Stickiness" })).toBeVisible();
    expect(screen.queryByRole("textbox", { name: "Background color" })).not.toBeInTheDocument();
    await codeIs("/zones/1/tags/layer?layerstyle=cursor");
  });

  test("can only be copied once it fits the options", async () => {
    zoneTags("text");
    const { user } = open("/zones/1/tags");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(within(type).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Asynchronous JavaScript",
      "JavaScript",
    ]);
    await codeIs("/zones/1/tags/async");
    const copy = screen.getAllByRole("button", { name: "Copy to clipboard" }).at(-1)!;
    expect(copy).toBeEnabled();
    await user.selectOptions(type, "JavaScript");
    expect(copy).toBeDisabled();
    await codeIs("/zones/1/tags/javascript");
    await waitFor(() => expect(copy).toBeEnabled());
  });

  test("of a video zone is VAST", async () => {
    zoneTags("video_inline");
    const { user } = open("/zones/1/tags");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(within(type).getAllByRole("option").map(({ textContent }) => textContent)).toEqual(["VAST"]);
    await codeIs("/zones/1/tags/vast");
    await user.selectOptions(screen.getByRole("combobox", { name: "VAST version" }), "2.0");
    await codeIs("/zones/1/tags/vast?version=2");
    expect(screen.getByText("seconds")).toBeVisible();
  });

  test("is only offered in the types that are allowed", async () => {
    const features = { ...MANAGER.features, disabled_tags: ["async" as const, "email" as const] };
    const sent = zoneTags("banner", { ...MANAGER, features });
    const first = open("/zones/1/tags");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(type).toHaveDisplayValue("JavaScript");
    await codeIs("/zones/1/tags/javascript");
    first.unmount();
    zoneTags("email", { ...MANAGER, features });
    open("/zones/1/tags");
    expect(await screen.findByText("No allowed codes")).toBeVisible();
    expect(screen.queryByRole("combobox", { name: "Type" })).not.toBeInTheDocument();
    expect(sent.some(({ path }) => path.includes("/tags/async"))).toBe(false);
  });
});
