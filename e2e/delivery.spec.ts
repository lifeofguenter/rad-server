import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import type { ConversionPage } from "../src/api/types/ConversionPage.ts";
import type { Created } from "../src/api/types/Created.ts";
import type { Tag } from "../src/api/types/Tag.ts";
import type { TrackerForm } from "../src/api/types/TrackerForm.ts";
import type { VariableForm } from "../src/api/types/VariableForm.ts";
import type { WebsiteTags } from "../src/api/types/WebsiteTags.ts";
import { expect, seeded, test, watch } from "./fixtures.ts";
import { PICTURE } from "./seed.ts";

/** An HTML5 ad as design tools export it. */
function archive(files: Record<string, string>): File {
  const directory = mkdtempSync(join(tmpdir(), "reoxide-ad-"));
  for (const [name, content] of Object.entries(files)) writeFileSync(join(directory, name), content);
  const zip = execFileSync("zip", ["-qr", "-", "."], { cwd: directory });
  rmSync(directory, { recursive: true });
  return new File([zip], "ad.zip", { type: "application/zip" });
}

const picture = () => new File([PICTURE], "ad.svg", { type: "image/svg+xml" });
const frame = (page: Page) => page.frameLocator('iframe[title="Advertisement"]');

test.describe("async tags", () => {
  test("show ads once, also in places that are added later", async ({ page, inventory, publish }) => {
    const ad = await inventory.ad();
    const tag = await ad.tag("async");
    const views = watch(page, "/d/view");
    // Pages that are put together from parts may have the script more than once.
    await page.goto(publish(`<div id="top">${tag}</div>${tag.slice(tag.indexOf("<script"))}`));
    await expect(frame(page).getByText(ad.word), "the ad is shown").toBeVisible();
    await expect.poll(() => views.length, "the view is counted").toBe(1);

    await page.evaluate((html) => {
      const later = document.createElement("div");
      later.id = "later";
      later.innerHTML = html;
      document.body.append(later);
      const { reoxideAsync } = window as unknown as { reoxideAsync: Record<string, { refresh: () => void }> };
      for (const instance of Object.values(reoxideAsync)) instance.refresh();
    }, tag.slice(0, tag.indexOf("<script")));
    const later = page.locator("#later").frameLocator("iframe");
    await expect(later.getByText(ad.word), "the new place is filled").toBeVisible();
    await expect.poll(() => views.map(({ status }) => status), "the first ad is kept").toEqual([200, 200]);
  });

  test("do not repeat a banner that may only be seen once", async ({ page, inventory, publish }) => {
    const ad = await inventory.ad();
    const tag = await ad.tag("async", { block: "1" });
    await page.goto(publish(`<div id="one">${tag}</div><div id="two">${tag}</div>`));
    await expect(page.locator("#one").frameLocator("iframe").getByText(ad.word), "is shown").toBeVisible();
    await expect(page.locator("#two ins"), "the second place stays empty").toBeEmpty();
  });

  test("run the scripts of ads that need the page itself", async ({ page, inventory, publish }) => {
    const ad = await inventory.ad({
      banner: {
        html: `<i id="made"></i><script>document.getElementById("made").textContent = "by a script"</script>`,
        iframe_friendly: false,
      },
    });
    await page.goto(publish(await ad.tag("async")));
    await expect(page.getByText("by a script"), "the script ran in the page").toBeVisible();
    await expect(page.locator("iframe"), "there is no frame").toHaveCount(0);
  });

  const ANY_SIZE = { width: 0, height: 0 };
  const BOX = '<div style="width: 200px; height: 90px">box</div>';

  test("give ads without a size the one of their zone", async ({ page, inventory, publish }) => {
    const ad = await inventory.ad({ banner: ANY_SIZE });
    await page.goto(publish(await ad.tag("async")));
    await expect(frame(page).getByText(ad.word), "the ad is shown").toBeVisible();
    const size = await page.locator("iframe").boundingBox();
    expect([size?.width, size?.height], "as large as the zone").toEqual([468, 60]);
  });

  for (const srcdoc of ["0", "1"]) {
    test(`make room for what is in an ad, srcdoc ${srcdoc}`, async ({ page, inventory, publish }) => {
      // The second box is added after a while, as ads of other networks do.
      const script = "setTimeout(function () { document.body.append(document.getElementById('a').cloneNode(true)) }, 300)";
      const ad = await inventory.ad({
        zone: { width: null, height: null },
        banner: { ...ANY_SIZE, html: `<div id="a">${BOX}</div><script>${script}</script>` },
      });
      const tag = (await ad.tag("async")).replace("<ins ", `<ins data-reoxide-srcdoc="${srcdoc}" `);
      await page.goto(publish(`<div style="width: 500px">${tag}</div>`));
      const size = async () => (await page.locator("iframe").boundingBox())?.height;
      await expect.poll(size, "the frame is as high as both boxes").toBe(180);
    });
  }

  test("tell the server what Chromium keeps out of its user agent", async ({
    page,
    inventory,
    publish,
    browserName,
  }) => {
    test.skip(browserName !== "chromium", "only Chromium browsers report it");
    const ad = await inventory.ad();
    const requests = watch(page, "/d/async.json");
    await page.goto(publish(await ad.tag("async")));
    await expect(frame(page).getByText(ad.word), "the ad is shown").toBeVisible();
    const sent = new URL(requests.map(({ url }) => url).join("")).searchParams;
    type Agent = { getHighEntropyValues: (hints: string[]) => Promise<Record<string, string>> };
    const reported = await page.evaluate(async () => {
      const agent = (navigator as unknown as { userAgentData: Agent }).userAgentData;
      const values = await agent.getHighEntropyValues(["platformVersion", "fullVersionList"]);
      const brands = values.fullVersionList as unknown as { brand: string; version: string }[];
      const joined = brands.map(({ brand, version }) => `${brand}/${version}`).join(";");
      return { platform: values.platform, platformVersion: values.platformVersion, brands: joined };
    });
    expect(sent.get("uap"), "the system").toBe(reported.platform);
    expect(sent.get("uapv"), "its version").toBe(reported.platformVersion);
    expect(reported.brands, "the browser reports its full versions").toContain("Chromium/");
    expect(sent.get("uafv"), "the full versions of the browser").toBe(reported.brands);
  });

  test("leave pages alone when there is nothing to show", async ({ page, inventory, publish }) => {
    const ad = await inventory.ad();
    const errors: Error[] = [];
    page.on("pageerror", (error) => errors.push(error));
    const tag = (await ad.tag("async")).replace(`zoneid="${ad.zone}"`, 'zoneid="999999"');
    const answers = watch(page, "/d/async.json");
    await page.goto(publish(`<h1>Article</h1>${tag}`));
    await expect.poll(() => answers.map(({ status }) => status), "the server answers").toEqual([200]);
    await expect(page.getByRole("heading", { name: "Article" }), "the page is there").toBeVisible();
    await expect(page.locator("ins"), "the place stays empty").toBeEmpty();
    expect(errors, "nothing breaks").toEqual([]);
  });
});

test("script tags write the ad into the page", async ({ page, inventory, publish }) => {
  const ad = await inventory.ad();
  const views = watch(page, "/d/view");
  await page.goto(publish(`<h1>Before</h1>${await ad.tag("javascript")}<h2>After</h2>`));
  await expect(page.getByText(ad.word), "the ad is shown").toBeVisible();
  await expect(page.getByRole("heading", { name: "After" }), "the rest of the page is kept").toBeVisible();
  await expect.poll(() => views.map(({ status }) => status), "the view is counted").toEqual([200]);
});

test("frames load another ad after a while", async ({ page, inventory, publish }) => {
  const ad = await inventory.ad();
  const views = watch(page, "/d/view");
  await page.goto(publish(await ad.tag("iframe", { refresh: "1" })));
  await expect(page.frameLocator("iframe").getByText(ad.word), "the ad is shown").toBeVisible();
  await expect.poll(() => views.length, "the next one follows").toBeGreaterThanOrEqual(2);
});

test("image tags lead from the picture to its destination", async ({ page, inventory, publish }) => {
  const landing = publish("<h1>Shop</h1>");
  const ad = await inventory.ad({ kind: "image", file: picture(), banner: { click_url: landing } });
  await page.goto(publish(await ad.tag("image")));
  const image = page.getByRole("link").locator("img");
  await expect
    .poll(() => image.evaluate((image: HTMLImageElement) => image.naturalWidth), "the picture loads")
    .toBe(468);
  const opened = page.waitForEvent("popup");
  await image.click();
  await expect(await opened, "a click leads to the destination").toHaveURL(landing);
});

for (const [kind, path] of [
  ["async", "/d/async.json"],
  ["page", "/d/page-ads.js"],
] as const) {
  test(`one script fills all places of a page, ${kind}`, async ({ page, inventory, publish }) => {
    const website = await inventory.website();
    const banner = { iframe_friendly: false };
    const ads = [await inventory.ad({ website, banner }), await inventory.ad({ website, banner })];
    const requests = watch(page, path);
    const { header, zones } = await inventory.client.get<WebsiteTags>(`/websites/${website}/tags/${kind}`);
    const places = zones.map(({ code }) => `<div>${code}</div>`).join("");
    expect(header.match(/<script/g), "there is one script").toHaveLength(1);
    await page.goto(publish(header + places));
    for (const { word } of ads) await expect(page.getByText(word), `${word} is shown`).toBeVisible();
    expect(requests, "all zones are asked for at once").toHaveLength(1);
  });
}

test("popups open in the size of the ad and close by themselves", async ({ page, inventory, publish }) => {
  const ad = await inventory.ad({
    zone: { kind: "popup", width: 300, height: 250 },
    banner: { width: 300, height: 250 },
  });
  const opened = page.waitForEvent("popup");
  await page.goto(publish(await ad.tag("popup", { timeout: "2" })));
  const popup = await opened;
  await expect(popup.getByText(ad.word), "the ad is shown").toBeVisible();
  if (!popup.isClosed()) await popup.waitForEvent("close");
});

test.describe("layers", () => {
  const layer = (page: Page) => page.locator("[id^=reoxide-layer-]");

  test("simple ones stay in their corner until they are closed", async ({ page, inventory, publish }) => {
    const ad = await inventory.ad();
    const options = { layerstyle: "simple", align: "left", valign: "bottom", closebutton: "t" };
    const tag = await ad.tag("layer", options);
    await page.goto(publish(`${tag}<div style="height:4000px">Long</div>`));
    await expect(page.getByText(ad.word), "the ad is shown").toBeVisible();
    const corner = () =>
      layer(page).evaluate((element) => {
        const { left, bottom } = element.getBoundingClientRect();
        return [Math.round(left), Math.round(document.documentElement.clientHeight - bottom)];
      });
    expect(await corner(), "it starts in the corner").toEqual([0, 0]);
    await page.evaluate(() => window.scrollTo(0, 1500));
    expect(await corner(), "it stays when the page moves").toEqual([0, 0]);
    await page.getByRole("button", { name: "Close" }).click();
    await expect(layer(page), "it is gone").toHaveCount(0);
  });

  test("windows collapse to their title", async ({ page, inventory, publish }) => {
    const ad = await inventory.ad();
    await page.goto(publish(await ad.tag("layer", { layerstyle: "window" })));
    const text = page.getByText(ad.word);
    await expect(text, "the ad is shown").toBeVisible();
    await page.getByRole("button", { name: "Collapse" }).click();
    await expect(text, "only the title is left").toBeHidden();
    await page.getByRole("button", { name: "Expand" }).click();
    await expect(text, "it can be opened again").toBeVisible();
    await page.getByRole("button", { name: "Close" }).click();
    await expect(layer(page), "it is gone").toHaveCount(0);
  });

  test("floating ones cross the window and end", async ({ page, inventory, publish }) => {
    const ad = await inventory.ad({ banner: { width: 120, height: 60 }, zone: { width: 120, height: 60 } });
    const options = { layerstyle: "floater", ltr: "t", loop: "1", speed: "10" };
    await page.setViewportSize({ width: 500, height: 400 });
    await page.goto(publish(await ad.tag("layer", options)));
    const left = () => layer(page).evaluate((element) => element.getBoundingClientRect().left);
    await expect.poll(left, "it comes in from the left").toBeGreaterThan(0);
    const before = await left();
    await expect.poll(left, "it goes on").toBeGreaterThan(before);
    await expect(layer(page), "it leaves on the right").toHaveCSS("visibility", "hidden");
  });

  test("cursor ones follow the pointer", async ({ page, inventory, publish }) => {
    const ad = await inventory.ad();
    const options = { layerstyle: "cursor", offsetx: "12", offsety: "8" };
    await page.goto(publish(await ad.tag("layer", options)));
    const place = () =>
      layer(page).evaluate((element) => {
        const { left, top } = element.getBoundingClientRect();
        return [Math.round(left), Math.round(top)];
      });
    for (const [x, y] of [[100, 120], [300, 60]] as const) {
      await page.mouse.move(x, y);
      await expect.poll(place, "it is next to the pointer").toEqual([x + 12, y + 8]);
    }
  });
});

test("players on other websites can read the video", async ({ page, inventory, publish }) => {
  const ad = await inventory.ad({
    kind: "video_inline",
    zone: { kind: "video_inline", width: null, height: null },
    banner: {
      video: {
        source: "url",
        wrapped_url: "",
        file_url: "https://cdn.example/ad.mp4",
        media_type: "video/mp4",
        alternatives: [],
        duration_seconds: 15,
        bitrate: 800,
        width: 640,
        height: 360,
        click_url: "https://example.com/",
        skip_after_seconds: 5,
        impression_urls: [],
        companion_id: null,
        overlay: null,
      },
    },
  });
  await page.goto(publish("<h1>Player</h1>"));
  const read = await page.evaluate(async (url) => {
    const response = await fetch(url, { credentials: "include" });
    const document = new DOMParser().parseFromString(await response.text(), "application/xml");
    const vast = document.documentElement;
    return [vast.nodeName, vast.getAttribute("version"), document.querySelector("MediaFile")?.textContent?.trim()];
  }, await ad.tag("vast"));
  expect(read, "the ad is in the answer").toEqual(["VAST", "3.0", "https://cdn.example/ad.mp4"]);
});

test("HTML5 ads run on their own, with their files, and lead to the shop", async ({
  page,
  context,
  inventory,
  publish,
}) => {
  const landing = publish("<h1>Shop</h1>");
  const html = `<html><head><script>var clickTag = "https://wrong.example/";</script></head><body>
    <button onclick="window.open(clickTag)">Buy</button><p></p><script>
      fetch("offer.json").then((answer) => answer.json()).then(({ offer }) => {
        document.querySelector("p").textContent = offer + " from " + self.origin;
      });
    </script></body></html>`;
  const ad = await inventory.ad({
    kind: "html5",
    file: archive({ "index.html": html, "offer.json": '{"offer":"Shoes"}' }),
    banner: { click_url: landing },
  });
  const views = watch(page, "/d/view");
  const article = publish(await ad.tag("async"));
  await page.goto(article);
  const creative = frame(page).frameLocator("iframe");
  await expect(creative.getByText("Shoes from null"), "it has its files, but no origin").toBeVisible();
  await expect.poll(() => views.map(({ status }) => status), "the view is counted once").toEqual([200]);
  const opened = context.waitForEvent("page");
  await creative.getByRole("button", { name: "Buy" }).click();
  await expect(await opened, "the click leads to the shop").toHaveURL(landing);
});

test("HTML5 ads count their view once, also when they go to another page", async ({ page, inventory, publish }) => {
  const html = `<html><body><script>
    if (location.search.indexOf("page=2") < 0) {
      document.write('<button onclick="location.replace(location.href + \\'&page=2\\')">Next</button>');
    } else {
      document.write("<p>Second page</p>");
    }
  </script></body></html>`;
  const ad = await inventory.ad({ kind: "html5", file: archive({ "index.html": html }) });
  // In the order they are sent, which answers do not keep.
  const views: string[] = [];
  page.on("request", (request) => {
    if (new URL(request.url()).pathname === "/d/view") views.push(request.url());
  });
  await page.goto(publish(await ad.tag("async")));
  const creative = frame(page).frameLocator("iframe");
  await expect(creative.getByRole("button", { name: "Next" }), "the ad is shown").toBeVisible();
  await expect.poll(() => views.length, "the view is counted").toBe(1);
  const outer = await (await page.locator('iframe[title="Advertisement"]').elementHandle())?.contentFrame();
  if (!outer) throw new Error("The ad has a frame");
  // Runs after what the ad server's frame does when the ad loads, as it is added later.
  await outer.evaluate(() => {
    const ad = document.querySelector("iframe");
    ad?.addEventListener("load", () => document.body.setAttribute("data-loaded", "again"));
  });
  await creative.getByRole("button", { name: "Next" }).click();
  await expect(creative.getByText("Second page"), "the ad goes on").toBeVisible();
  await expect(frame(page).locator("body[data-loaded=again]"), "its frame has noticed").toBeAttached();
  // Sent by the same frame afterwards, so it is seen after anything that the load sent.
  const marker = `${new URL(views[0] ?? "").origin}/d/view?marker=1`;
  await outer.evaluate((url) => {
    new Image().src = url;
  }, marker);
  await expect.poll(() => views.includes(marker), "the marker is sent").toBe(true);
  expect(views.filter((url) => url !== marker), "the view is counted once").toHaveLength(1);
});

test("a sale after a click is recorded with its values", async ({
  page,
  inventory,
  publish,
  browserName,
}) => {
  test.skip(browserName === "webkit", "Safari never sends cookies to other websites");
  test.slow();
  const { client } = inventory;
  const { id } = await client.post<Created>("/trackers", {
    advertiser_id: seeded().advertiser,
    name: inventory.unique("Sale"),
    description: "",
    status: "approved",
    kind: "sale",
    view_window: 0,
    click_window: 3600,
    link_campaigns: false,
  } satisfies TrackerForm & { advertiser_id: number });
  const variable = (name: string, changes: Partial<VariableForm>): VariableForm => ({
    id: null,
    name,
    description: "",
    data_type: "string",
    purpose: null,
    reject_if_empty: false,
    is_unique: false,
    unique_window: 0,
    code: "",
    hidden: false,
    websites: [],
    ...changes,
  });
  await client.put(`/trackers/${id}/variables`, {
    variable_method: "js",
    variables: [
      variable("total", { data_type: "numeric", purpose: "basket_value" }),
      variable("order", {}),
    ],
  });
  // Codes of other companies use either kind of quotes.
  const code = "<img id='pixel' alt='' src='/pixel?order={variable:order}'>";
  await client.put(`/trackers/${id}/codes`, { codes: [{ code, paused: false }] });

  const tag = (await client.get<Tag>(`/trackers/${id}/tags/javascript`)).code
    .replace(/%%TOTAL_VALUE%%/i, "129.50")
    .replace(/%%ORDER_VALUE%%/i, "A'1\\\"&<i>");
  const landing = publish(tag);
  const ad = await inventory.ad({ banner: { html: "<a href='{clickurl}'>Buy</a>", click_url: landing } });
  await client.put(`/trackers/${id}/campaigns`, { links: [{ id: ad.campaign, status: "approved" }] });
  const recorded = async () => {
    const { rows } = await client.get<ConversionPage>(`/conversions?campaign=${ad.campaign}`);
    return rows.map(({ action, status, values }) => [
      action,
      status,
      ...values.map(({ name, value }) => `${name}=${value}`).sort(),
    ]);
  };
  const article = publish(await ad.tag("async"));
  // The link between tracker and campaign needs a moment to reach the delivery.
  await expect(async () => {
    await page.goto(article);
    await frame(page).getByRole("link", { name: "Buy" }).click({ timeout: 3000 });
    await expect(page, "the click leads to the shop").toHaveURL(landing);
    const message = "the conversion is listed";
    await expect.poll(recorded, { message, timeout: 8000 }).not.toEqual([]);
  }, "a conversion should be recorded").toPass({ timeout: 25_000 });
  expect((await recorded())[0], "the sale has its values").toEqual([
    "click",
    "approved",
    `order=A'1"&<i>`,
    "total=129.50",
  ]);
  await expect(page.locator("#pixel"), "other trackers get the value too").toHaveAttribute(
    "src",
    "/pixel?order=A%271%22%26%3Ci%3E",
  );
});
