import type { AccountChoice } from "../src/api/types/AccountChoice.ts";
import type { AddedUser } from "../src/api/types/AddedUser.ts";
import type { BannerForm } from "../src/api/types/BannerForm.ts";
import type { BannerKind } from "../src/api/types/BannerKind.ts";
import type { CampaignForm } from "../src/api/types/CampaignForm.ts";
import type { Created } from "../src/api/types/Created.ts";
import type { ManagerView } from "../src/api/types/ManagerView.ts";
import type { Rule } from "../src/api/types/Rule.ts";
import type { SecondHalf } from "../src/api/types/SecondHalf.ts";
import type { ZoneForm } from "../src/api/types/ZoneForm.ts";
import { Client } from "./client.ts";

export const ADMIN = { username: "admin", password: "correct horse battery" };
export const PEOPLE = {
  manager: { username: "maria", password: "maria has a long password" },
  advertiser: { username: "adam", password: "adam has a long password" },
  website: { username: "wendy", password: "wendy has a long password" },
};

/** What was created, for tests that look at something in particular. */
export type Seeded = Record<
  "manager" | "advertiser" | "website" | "contract" | "remnant" | "image" | "html" | "zone" | "tracker" | "ruleSet",
  number
>;

export const CAMPAIGN: CampaignForm = {
  name: "",
  priority: 0,
  weight: 1,
  target_impressions: null,
  target_clicks: null,
  target_conversions: null,
  daily_target: null,
  revenue: null,
  revenue_type: "cpm",
  starts_on: null,
  ends_on: null,
  show_capped_without_cookie: false,
  companion: false,
  anonymous: false,
  comments: "",
  total_cap: 0,
  session_cap: 0,
  block_seconds: 0,
};

export const BANNER: BannerForm = {
  name: "",
  click_url: "https://example.com/",
  target: "",
  alt: "",
  body: "",
  image_url: "",
  html: "",
  ad_server: "",
  iframe_friendly: true,
  width: 0,
  height: 0,
  video: null,
  weight: 1,
  keywords: "",
  comments: "",
};

export const ZONE: ZoneForm = { name: "", description: "", kind: "banner", width: 468, height: 60, comments: "" };

/** A picture with a size that fits the zone. */
export const PICTURE = `<svg xmlns="http://www.w3.org/2000/svg" width="468" height="60"><rect width="468" height="60" fill="#1f5f99"/><circle cx="40" cy="30" r="18" fill="#fff"/></svg>`;

export async function addBanner(
  client: Client,
  campaign_id: number,
  kind: BannerKind,
  form: Partial<BannerForm>,
  file?: File,
): Promise<number> {
  const parts = new FormData();
  parts.set("form", JSON.stringify({ ...BANNER, ...form, campaign_id, kind }));
  if (file) parts.set("file", file);
  return (await client.post<Created>("/banners", parts)).id;
}

const dayFromNow = (days: number) => new Date(Date.now() + days * 86_400_000).toISOString().slice(0, 10);

/** Adds somebody, who logs in for the first time. */
export async function addUser(
  client: Client,
  base: string,
  account: number,
  person: { username: string; password: string },
  permissions: string[],
): Promise<Client> {
  const added = await client.post<AddedUser>(`/accounts/${account}/users`, {
    username: person.username,
    name: person.username,
    email: `${person.username}@example.com`,
    permissions,
  });
  const token = added.password_link?.split("/").at(-1);
  if (!token) throw new Error("There is no link to set the password with");
  const user = new Client(base);
  await user.setUpApp(await user.put<SecondHalf>(`/password-links/${token}`, { password: person.password }));
  return user;
}

/** Fills an empty server with a small but complete inventory. */
export async function seed(base: string): Promise<{ seeded: Seeded; people: Record<string, Client> }> {
  const client = new Client(base);
  await client.setUpApp(await client.post<SecondHalf>("/session", ADMIN));
  // The first administrator starts as the manager that came with the account.
  const accounts = await client.get<AccountChoice[]>("/session/accounts");
  const own = { account_id: accounts.find(({ kind }) => kind === "admin")?.id };
  await client.put("/session/account", own);
  const { id: manager } = await client.post<Created>("/managers", {
    name: "Northern Media",
    status: "active",
    contact: "Maria Berg",
    email: "maria@example.com",
    logout_url: "",
  });
  const { account_id } = await client.get<ManagerView>(`/managers/${manager}`);
  const maria = await addUser(client, base, account_id, PEOPLE.manager, ["super_account", "manager_delete", "user_log_access"]);
  await client.put("/session/account", { account_id });

  const account = async (path: string, form: object) => {
    const { id } = await client.post<Created>(path, form);
    const view = await client.get<{ account_id: number }>(`${path}/${id}`);
    return { id, account: view.account_id };
  };
  const advertiser = await account("/advertisers", {
    name: "Alpine Outfitters",
    contact: "Adam Lund",
    email: "adam@example.com",
    report: false,
    report_interval: 7,
    report_status_changes: false,
    one_campaign_per_page: false,
    comments: "",
  });
  const website = await account("/websites", {
    url: "https://news.example",
    name: "Daily News",
    contact: "Wendy Holm",
    email: "wendy@example.com",
    comments: "",
  });
  const adam = await addUser(client, base, advertiser.account, PEOPLE.advertiser, ["banner_edit", "banner_deactivate"]);
  const wendy = await addUser(client, base, website.account, PEOPLE.website, ["zone_edit", "zone_link", "zone_invocation"]);

  const campaign = async (form: Partial<CampaignForm>) => {
    const sent = { ...CAMPAIGN, ...form, advertiser_id: advertiser.id };
    return (await client.post<Created>("/campaigns", sent)).id;
  };
  const contract = await campaign({
    name: "Winter jackets",
    priority: 5,
    weight: 0,
    target_impressions: 500_000,
    starts_on: dayFromNow(-10),
    ends_on: dayFromNow(20),
    revenue: "4.50",
  });
  const remnant = await campaign({ name: "Brand awareness", weight: 3, revenue: "1.20" });
  const paused = await campaign({ name: "Summer sale", revenue: "0.80" });

  const picture = new File([PICTURE], "jackets.svg", { type: "image/svg+xml" });
  const image = await addBanner(client, contract, "image", { name: "Jackets 468x60", alt: "Winter jackets" }, picture);
  const html = await addBanner(client, remnant, "html", {
    name: "Brand HTML",
    html: '<a href="https://example.com/brand"><b>Alpine Outfitters</b></a>',
    width: 468,
    height: 60,
  });
  await addBanner(client, remnant, "text", { name: "Brand text", body: "Everything for the mountains" });
  await addBanner(client, paused, "html", { name: "Sale HTML", html: "<p>Sale</p>" });
  await client.put("/campaigns/status", { ids: [paused], active: false });

  const zone = async (form: Partial<ZoneForm>) =>
    (await client.post<Created>("/zones", { ...ZONE, ...form, website_id: website.id })).id;
  const top = await zone({ name: "Front page top", description: "Above the headline" });
  await zone({ name: "Article sidebar", width: 300, height: 250 });
  const texts = await zone({ name: "Text links", kind: "text", width: null, height: null });
  for (const id of [contract, remnant]) {
    await client.put(`/campaigns/${id}/zones`, { link: [top], unlink: [] });
  }
  await client.put(`/campaigns/${remnant}/zones`, { link: [texts], unlink: [] });

  const { id: ruleSet } = await client.post<Created>("/rule-sets", {
    website_id: null,
    name: "Nordic weekdays",
    description: "Sweden, Norway, Denmark and Finland",
    comments: "",
  });
  const rules: Rule[] = [
    { logical: "and", type: "country", op: "any_of", values: ["SE", "NO", "DK", "FI"] },
    { logical: "and", type: "day", op: "any_of", values: [1, 2, 3, 4, 5], timezone: "Europe/Stockholm" },
  ];
  await client.put(`/rule-sets/${ruleSet}/rules`, { rules });

  const { id: tracker } = await client.post<Created>("/trackers", {
    advertiser_id: advertiser.id,
    name: "Order completed",
    description: "Thank you page",
    status: "approved",
    kind: "sale",
    view_window: 259_200,
    click_window: 259_200,
    link_campaigns: true,
  });
  await client.put(`/trackers/${tracker}/campaigns`, {
    links: [contract, remnant].map((id) => ({ id, status: "approved" })),
  });
  // Until now this was work for the manager.
  await client.put("/session/account", own);
  const seeded = {
    manager,
    advertiser: advertiser.id,
    website: website.id,
    contract,
    remnant,
    image,
    html,
    zone: top,
    tracker,
    ruleSet,
  };
  return { seeded, people: { admin: client, manager: maria, advertiser: adam, website: wendy } };
}
