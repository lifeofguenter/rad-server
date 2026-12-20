import type { TagKind } from "@/api/types/TagKind";
import type { ZoneKind } from "@/api/types/ZoneKind";

export const TAG_KINDS: Record<TagKind, string> = {
  async: "Asynchronous JavaScript",
  javascript: "JavaScript",
  iframe: "Iframe",
  image: "Image",
  popup: "Popup",
  layer: "Interstitial or floating layer",
  email: "Email or newsletter",
  vast: "VAST",
};

export type TagOption = {
  name: string;
  label: string;
  suffix?: string;
  /** Switches are sent when they differ from this. */
  isOn?: boolean;
  type: "text" | "number" | "switch" | "select" | "color";
  choices?: [string, string][];
  placeholder?: string;
};

const text = (name: string, label: string, placeholder?: string): TagOption => ({
  name,
  label,
  placeholder,
  type: "text",
});
const number = (name: string, label: string, suffix?: string, placeholder?: string): TagOption => ({
  name,
  label,
  suffix,
  placeholder,
  type: "number",
});
const flag = (name: string, label: string, isOn = false): TagOption => ({
  name,
  label,
  isOn,
  type: "switch",
});
const select = (name: string, label: string, choices: [string, string][]): TagOption => ({
  name,
  label,
  choices,
  type: "select",
});
const color = (name: string, label: string, placeholder: string): TagOption => ({
  name,
  label,
  placeholder,
  type: "color",
});

const TARGET = select("target", "Target frame", [
  ["", "Default"],
  ["_blank", "New window"],
  ["_top", "Same window"],
]);
const SOURCE = text("source", "Source");
const CLICKS = text("ct0", "Click tracking URL of another ad server");
const ONCE = [
  flag("block", "Don't show the banner again on the same page"),
  flag("blockcampaign", "Don't show a banner of the same campaign again on the same page"),
];

const WINDOW_PARTS = [
  flag("toolbars", "Toolbars"),
  flag("location", "Location bar"),
  flag("menubar", "Menu bar"),
  flag("status", "Status bar"),
  flag("resizable", "Resizable"),
  flag("scrollbars", "Scrollbars"),
];

const OPTIONS: Record<Exclude<TagKind, "layer">, TagOption[]> = {
  async: [TARGET, SOURCE, ...ONCE, CLICKS],
  javascript: [
    TARGET,
    SOURCE,
    flag("withtext", "Show the text below the banner"),
    ...ONCE,
    text("charset", "Character set"),
    CLICKS,
  ],
  iframe: [
    TARGET,
    SOURCE,
    number("refresh", "Refresh after", "seconds"),
    number("width", "Frame width", "px"),
    number("height", "Frame height", "px"),
    flag("resize", "Resize the iframe to the banner"),
    flag("transparent", "Transparent background"),
    CLICKS,
  ],
  image: [SOURCE],
  popup: [
    TARGET,
    SOURCE,
    text("delay", "Show after, in seconds, or exit", "0"),
    text("left", "Left position", "px or center"),
    text("top", "Top position", "px or center"),
    number("timeout", "Close after", "seconds"),
    ...WINDOW_PARTS,
    CLICKS,
  ],
  email: [SOURCE],
  vast: [
    select("version", "VAST version", [
      ["", "3.0"],
      ["2", "2.0"],
    ]),
    number("skipoffset", "Can be skipped after", "seconds"),
    SOURCE,
    ...ONCE,
  ],
};

const LAYER_STYLE = select("layerstyle", "Style", [
  ["", "Window"],
  ["simple", "Simple"],
  ["floater", "Floater"],
  ["cursor", "Cursor"],
]);
const ALIGN = select("align", "Horizontal alignment", [
  ["", "Right"],
  ["left", "Left"],
  ["center", "Center"],
]);
const COLORS = [
  color("backcolor", "Background color", "FFFFFF"),
  color("bordercolor", "Border color", "000000"),
];
const PADDING = number("padding", "Banner padding", "px", "2");

const LAYERS: Record<string, TagOption[]> = {
  "": [ALIGN, number("collapsetime", "Collapse after", "seconds"), PADDING, text("closetext", "Close text"), ...COLORS],
  simple: [
    ALIGN,
    select("valign", "Vertical alignment", [
      ["", "Top"],
      ["middle", "Middle"],
      ["bottom", "Bottom"],
    ]),
    flag("closebutton", "Show a close button"),
    number("closetime", "Close after", "seconds"),
    PADDING,
    number("shifth", "Horizontal shift", "px"),
    number("shiftv", "Vertical shift", "px"),
    ...COLORS,
    flag("nobg", "No background"),
    flag("noborder", "No border"),
  ],
  floater: [
    flag("ltr", "From left to right"),
    number("loop", "Loops", undefined, "Unlimited"),
    number("speed", "Speed", "1 to 10", "3"),
    number("pause", "Pause", "seconds", "10"),
    number("shiftv", "Vertical shift", "px"),
    flag("limited", "Limit the area"),
    number("lmargin", "Left margin", "px"),
    number("rmargin", "Right margin", "px"),
    flag("transparent", "Transparent background", true),
    ...COLORS,
  ],
  cursor: [
    number("stickyness", "Stickiness", "0 to 9", "5"),
    number("offsetx", "Horizontal shift", "px", "10"),
    number("offsety", "Vertical shift", "px", "10"),
    flag("hide", "Hide when the cursor stops moving"),
    number("delay", "Hide after", "ms", "90"),
    number("transparancy", "Opacity", "%"),
    flag("trail", "Leave a trail"),
  ],
};

/** What can be chosen for a tag. Layers have other options for each style. */
export function tagOptions(kind: TagKind, values: Record<string, string>): TagOption[] {
  if (kind !== "layer") return OPTIONS[kind];
  const own = LAYERS[values.layerstyle ?? ""] ?? [];
  return [LAYER_STYLE, ...own, TARGET, SOURCE, CLICKS];
}

/** Only what the tag knows, so that changing its type leaves nothing behind. */
export function tagParams(kind: TagKind, values: Record<string, string>): Record<string, string> {
  const known = tagOptions(kind, values).map(({ name }) => name);
  return Object.fromEntries(Object.entries(values).filter(([name]) => known.includes(name)));
}

/** The tags a zone can have, the recommended one first. The server checks the same. */
export function tagKinds(zone: ZoneKind): TagKind[] {
  switch (zone) {
    case "banner":
      return ["async", "javascript", "iframe", "image", "popup", "layer"];
    case "interstitial":
      return ["layer", "async", "javascript", "iframe", "image", "popup"];
    case "popup":
      return ["popup", "async", "javascript", "iframe", "image", "layer"];
    case "text":
      return ["async", "javascript"];
    case "email":
      return ["email"];
    default:
      return ["vast"];
  }
}
