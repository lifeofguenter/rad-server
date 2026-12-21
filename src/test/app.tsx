import { QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { http, HttpResponse, type JsonBodyType } from "msw";
import { createMemoryRouter } from "react-router";
import { RouterProvider } from "react-router/dom";
import { Toaster } from "sonner";

import type { CampaignView } from "@/api/types/CampaignView";
import type { Current } from "@/api/types/Current";
import { routes } from "@/app";
import { createQueryClient } from "@/lib/api";
import { server, unexpected } from "@/test/setup";

export const MANAGER: Current = {
  user: { id: 2, username: "maria", name: "Maria", email: "maria@example.com" },
  account: { id: 2, kind: "manager", name: "Northern Media", entity_id: 1, has_other_accounts: false },
  is_admin: false,
  permissions: [
    "banner_activate",
    "banner_deactivate",
    "banner_add",
    "banner_edit",
    "zone_add",
    "zone_delete",
    "zone_edit",
    "zone_invocation",
    "zone_link",
    "super_account",
    "user_log_access",
    "manager_delete",
  ],
  preferences: {
    timezone: "Europe/Stockholm",
    default_banner_image_url: "",
    default_banner_destination_url: "",
    default_banner_weight: 1,
    default_campaign_weight: 1,
    warn_email_admin: false,
    warn_email_admin_impression_limit: 100,
    warn_email_admin_day_limit: 1,
    warn_email_manager: false,
    warn_email_manager_impression_limit: 100,
    warn_email_manager_day_limit: 1,
    warn_email_advertiser: false,
    warn_email_advertiser_impression_limit: 100,
    warn_email_advertiser_day_limit: 1,
    contract_ecpm_enabled: false,
    tracker_default_status: "approved",
    tracker_default_kind: "sale",
    tracker_link_campaigns: false,
    week_start_day: 1,
    percentage_decimals: 2,
    show_entity_id: false,
    hide_inactive: false,
    statistics_columns: ["impressions", "clicks", "ctr"],
  },
  features: {
    name: "reoxide Ad Server",
    support_url: "",
    conversions: true,
    requests: true,
    direct_selection: true,
    cookies: true,
    delivery_url: "https://ads.example",
    password_min_length: 12,
    disabled_banner_kinds: [],
    disabled_tags: [],
    geo: ["country", "city"],
  },
};

export const CAMPAIGN: CampaignView = {
  id: 7,
  advertiser_id: 1,
  advertiser: "Alpine Outfitters",
  name: "Winter jackets",
  status: "running",
  banners: 2,
  inactive_reasons: [],
  priority: 5,
  weight: 0,
  target_impressions: 1000,
  target_clicks: null,
  target_conversions: null,
  delivered_impressions: 400,
  delivered_clicks: 3,
  delivered_conversions: 0,
  daily_target: null,
  revenue: "4.5",
  revenue_type: "cpm",
  ecpm: 4.5,
  updated_at: "2026-12-18T09:30:00Z",
  starts_on: null,
  ends_on: "2027-01-31",
  show_capped_without_cookie: false,
  companion: false,
  anonymous: false,
  comments: "",
  total_cap: 0,
  session_cap: 0,
  block_seconds: 0,
} as CampaignView;

export type Sent = {
  method: string;
  path: string;
  body: unknown;
  /** The account the interface believes to work as. */
  account: string | null;
};

type Result = Response | JsonBodyType;
type Answer = JsonBodyType | ((sent: Sent) => Result | Promise<Result>);

/** What the login page asks first, and the choices of the filter above the campaigns. */
const START: Record<string, Answer> = {
  "GET /start": { needs_setup: false, passkey_host: null },
  "GET /advertisers": [],
};

/** Answers by "METHOD /path", without the query. Functions can look at the request. */
export function answer(given: Record<string, Answer>): Sent[] {
  const answers = { ...START, ...given };
  const sent: Sent[] = [];
  server.use(
    http.all("*/api/*", async ({ request }) => {
      const url = new URL(request.url);
      const path = url.pathname.replace(/^\/api/, "");
      const found = answers[`${request.method} ${path}`];
      if (found === undefined) {
        unexpected.push(`${request.method} ${path}`);
        return refusal(500, "Not expected by the test");
      }
      const text = await request.text();
      const isJson = request.headers.get("Content-Type")?.includes("json") ?? false;
      const call: Sent = {
        method: request.method,
        path: path + url.search,
        body: isJson ? JSON.parse(text) : text,
        account: request.headers.get("X-Account"),
      };
      sent.push(call);
      const result = typeof found === "function" ? await found(call) : found;
      return result instanceof Response ? result : HttpResponse.json(result);
    }),
  );
  return sent;
}

export const refusal = (status: number, message: string, fields: Record<string, string> = {}) =>
  HttpResponse.json({ message, fields }, { status });

/** Opens the real interface at an address. */
export function open(path: string) {
  const router = createMemoryRouter(routes, { initialEntries: [path] });
  const user = userEvent.setup();
  const client = createQueryClient();
  const { unmount } = render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
      <Toaster />
    </QueryClientProvider>,
  );
  return { router, user, unmount, client };
}
