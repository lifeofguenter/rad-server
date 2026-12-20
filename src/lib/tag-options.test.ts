import { describe, expect, test } from "vitest";

import { tagKinds, tagOptions, tagParams } from "@/lib/tag-options";

describe("tag options", () => {
  test("a zone offers the tags that fit its type, the recommended one first", () => {
    expect(tagKinds("banner")).toEqual(["async", "javascript", "iframe", "image", "popup", "layer"]);
    expect(tagKinds("interstitial")).toEqual(["layer", "async", "javascript", "iframe", "image", "popup"]);
    expect(tagKinds("popup")).toEqual(["popup", "async", "javascript", "iframe", "image", "layer"]);
    expect(tagKinds("text")).toEqual(["async", "javascript"]);
    expect(tagKinds("email")).toEqual(["email"]);
    expect(tagKinds("video_inline")).toEqual(["vast"]);
    expect(tagKinds("video_overlay")).toEqual(["vast"]);
  });

  test("a layer of a style that is not known has only the options all layers have", () => {
    const names = tagOptions("layer", { layerstyle: "sideways" }).map(({ name }) => name);
    expect(names).toEqual(["layerstyle", "target", "source", "ct0"]);
  });

  test("only what a type knows is sent", () => {
    expect(tagParams("popup", { delay: "exit", refresh: "30", toolbars: "1" })).toEqual({ delay: "exit", toolbars: "1" });
  });
});
