import { once } from "node:events";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";

import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test as base } from "@playwright/test";

import type { BannerForm } from "../src/api/types/BannerForm.ts";
import type { BannerKind } from "../src/api/types/BannerKind.ts";
import type { Created } from "../src/api/types/Created.ts";
import type { Current } from "../src/api/types/Current.ts";
import type { Tag } from "../src/api/types/Tag.ts";
import type { TagKind } from "../src/api/types/TagKind.ts";
import type { ZoneForm } from "../src/api/types/ZoneForm.ts";
import { Client } from "./client.ts";
import { addBanner, addUser, CAMPAIGN, type PEOPLE, type Seeded, ZONE } from "./seed.ts";
import { ACCOUNTS } from "./setup.ts";

export const seeded = () => JSON.parse(process.env.E2E_SEEDED ?? "{}") as Seeded;

/** Somebody who is logged in since the setup. */
export const saved = (kind: "admin" | keyof typeof PEOPLE) =>
  Client.saved(process.env.E2E_ADMIN ?? "", `${ACCOUNTS}/${kind}.json`);

type Wanted = {
  kind?: BannerKind;
  banner?: Partial<BannerForm>;
  zone?: Partial<ZoneForm>;
  website?: number;
  file?: File;
};

/** An ad that is the only one of its zone. */
export type Ad = {
  banner: number;
  campaign: number;
  zone: number;
  /** Text of the ad that no other ad has. */
  word: string;
  tag: (kind: TagKind, options?: Record<string, string>) => Promise<string>;
};

/** Creates what a test needs through the API, as the manager. */
export class Inventory {
  #count = 0;

  constructor(
    readonly client: Client,
    readonly worker: string,
  ) {}

  unique(name: string): string {
    this.#count += 1;
    return `${name}-${this.worker}-${this.#count}`;
  }

  /** Somebody new, whose logins and second factor no other test depends on. */
  async person(by = this.client) {
    const { account } = await by.get<Current>("/session");
    const person = { username: this.unique("person").toLowerCase(), password: "a new and long password" };
    const client = await addUser(by, process.env.E2E_ADMIN ?? "", account.id, person, []);
    return { ...person, client };
  }

  async website(): Promise<number> {
    const form = { url: "https://site.example", contact: "Wendy", email: "site@example.com", comments: "" };
    return (await this.client.post<Created>("/websites", { ...form, name: this.unique("Site") })).id;
  }

  async ad({ kind = "html", banner, zone, website, file }: Wanted = {}): Promise<Ad> {
    const { client } = this;
    const word = this.unique("ad");
    const { id: campaign } = await client.post<Created>("/campaigns", {
      ...CAMPAIGN,
      name: word,
      advertiser_id: seeded().advertiser,
    });
    const content = { name: word, html: `<b>${word}</b>`, width: 468, height: 60, ...banner };
    const id = await addBanner(client, campaign, kind, content, file);
    const website_id = website ?? (await this.website());
    const form = { ...ZONE, name: word, ...zone, website_id };
    const { id: zoneId } = await client.post<Created>("/zones", form);
    await client.put(`/campaigns/${campaign}/zones`, { link: [zoneId], unlink: [] });
    const tag = async (kind: TagKind, options: Record<string, string> = {}) => {
      const path = `/zones/${zoneId}/tags/${kind}?${new URLSearchParams(options)}`;
      const { code, header } = await client.get<Tag>(path);
      return code + (header ?? "");
    };
    // Delivery takes over changes within a second or two.
    const address = kind.startsWith("video") ? "/vast" : "/ad.js";
    await expect
      .poll(async () => (await fetch(`${process.env.E2E_SERVER}/d${address}?zoneid=${zoneId}`)).text(), {
        message: `zone ${zoneId} should have an ad`,
      })
      .toMatch(new RegExp(`\\bb=${id}\\b`));
    return { banner: id, campaign, zone: zoneId, word, tag };
  }
}

type WorkerFixtures = { inventory: Inventory; site: { url: string; pages: Map<string, string> } };
type TestFixtures = {
  /** Puts a page on another website and answers its address. */
  publish: (body: string) => string;
};

export const test = base.extend<TestFixtures, WorkerFixtures>({
  baseURL: async ({}, use) => use(process.env.E2E_ADMIN),

  inventory: [
    async ({}, use, { workerIndex }) => {
      await use(new Inventory(saved("manager"), String(workerIndex)));
    },
    { scope: "worker" },
  ],

  site: [
    async ({}, use) => {
      const pages = new Map<string, string>();
      const server = createServer((request, response) => {
        const page = pages.get(request.url?.split("?")[0] ?? "");
        response.writeHead(page === undefined ? 404 : 200, { "Content-Type": "text/html; charset=utf-8" });
        response.end(page);
      }).listen(0, "127.0.0.1");
      await once(server, "listening");
      const { port } = server.address() as AddressInfo;
      await use({ url: `http://localhost:${port}`, pages });
      server.closeAllConnections();
      server.close();
    },
    { scope: "worker" },
  ],

  publish: async ({ site }, use) => {
    await use((body) => {
      const path = `/${site.pages.size + 1}`;
      site.pages.set(
        path,
        `<!DOCTYPE html><html lang="en"><head><title>News</title></head><body>${body}</body></html>`,
      );
      return site.url + path;
    });
  },
});

/** Collects the answers to requests whose path starts with this. */
export function watch(page: Page, start: string) {
  const answers: { status: number; url: string }[] = [];
  page.on("response", (response) => {
    const { pathname } = new URL(response.url());
    if (pathname.startsWith(start)) answers.push({ status: response.status(), url: response.url() });
  });
  return answers;
}

const DESKTOP = { width: 1440, height: 900 };
const VIEWS = [
  { name: "desktop", size: DESKTOP, theme: "light", text: "100%" },
  { name: "desktop, dark", size: DESKTOP, theme: "dark", text: "100%" },
  { name: "desktop, large text", size: DESKTOP, theme: "light", text: "150%" },
  { name: "phone", size: { width: 390, height: 844 }, theme: "light", text: "100%" },
] as const;

/** On every screen, in both themes and with large text, and for everybody. */
export async function expectToFit(page: Page) {
  for (const { name, size, theme, text } of VIEWS) {
    await page.setViewportSize(size);
    await page.emulateMedia({ colorScheme: theme });
    const isDark = () => page.evaluate(() => document.documentElement.classList.contains("dark"));
    await expect.poll(isDark, `${name}: the theme should follow`).toBe(theme === "dark");
    await page.evaluate((text) => (document.documentElement.style.fontSize = text), text);
    const tooWide = () =>
      page.evaluate(() => {
        const { scrollWidth, clientWidth } = document.documentElement;
        const cut = [...document.querySelectorAll("th")].filter(
          (header) => header.scrollWidth > header.clientWidth + 1,
        );
        return [scrollWidth - clientWidth, ...cut.map(({ textContent }) => textContent)];
      });
    await expect.poll(tooWide, `${name}: page and column titles should fit`).toEqual([0]);
    const { violations } = await new AxeBuilder({ page }).exclude("iframe").analyze();
    const found = violations.map(({ id, nodes }) => `${id}: ${nodes.map(({ html }) => html).join("\n")}`);
    expect(found, `${name}: the page should be accessible`).toEqual([]);
  }
}

export { expect };
