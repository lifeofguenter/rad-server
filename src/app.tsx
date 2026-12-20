import { QueryClientProvider } from "@tanstack/react-query";
import { type ComponentType, lazy, Suspense, useState } from "react";
import {
  createBrowserRouter,
  createRoutesFromElements,
  Link,
  Navigate,
  Outlet,
  Route,
  ScrollRestoration,
  useRouteError,
} from "react-router";
import { RouterProvider } from "react-router/dom";
import { Toaster } from "sonner";

import { Loading, PageHead } from "@/components/page";
import { Button } from "@/components/ui/button";
import { Notice } from "@/components/ui/card";
import { ConfirmProvider } from "@/components/ui/overlay";
import { Shell } from "@/layout/shell";
import { createQueryClient } from "@/lib/api";
import { SessionChange, SessionProvider, useCurrent } from "@/lib/session";
import { useTheme } from "@/lib/theme";
import { Login, NewPassword } from "@/pages/login";
import { Setup } from "@/pages/setup";

type Names<M> = { [K in keyof M]: M[K] extends ComponentType ? K : never }[keyof M];

/** Pages are only loaded once somebody opens one of their group. */
function group<M extends object>(load: () => Promise<M>) {
  return (name: Names<M>) => {
    const Page = lazy(async () => ({ default: (await load())[name] as ComponentType }));
    return <Page />;
  };
}

const access = group(() => import("@/pages/access"));
const accounts = group(() => import("@/pages/accounts"));
const banners = group(() => import("@/pages/banners"));
const campaigns = group(() => import("@/pages/campaigns"));
const conversions = group(() => import("@/pages/conversions"));
const home = group(() => import("@/pages/home"));
const me = group(() => import("@/pages/me"));
const preferences = group(() => import("@/pages/preferences"));
const reports = group(() => import("@/pages/reports"));
const ruleSets = group(() => import("@/pages/rule-sets"));
const secondFactor = group(() => import("@/pages/second-factor"));
const settings = group(() => import("@/pages/settings"));
const statistics = group(() => import("@/pages/statistics"));
const system = group(() => import("@/pages/system"));
const tags = group(() => import("@/pages/tags"));
const trackers = group(() => import("@/pages/trackers"));
const video = group(() => import("@/pages/video"));
const zones = group(() => import("@/pages/zones"));

/** Shows the login page until there is a session. */
function Gate() {
  const { data, error, refetch } = useCurrent();
  if (data) {
    return (
      // Nothing that was begun for one account goes on for another.
      <SessionProvider key={`${data.user.id} ${data.account.id}`} current={data}>
        <ConfirmProvider>
          <Shell />
          <ScrollRestoration />
        </ConfirmProvider>
      </SessionProvider>
    );
  }
  if (data === null || error?.status === 401) return <Login />;
  if (!error) return <Loading />;
  return (
    <main className="mx-auto max-w-lg p-8">
      <Notice kind="error">
        <p>{error.message}</p>
        <Button size="sm" className="mt-2 text-foreground" onClick={() => void refetch()}>
          Try again
        </Button>
      </Notice>
    </main>
  );
}

const Page = () => (
  <Suspense fallback={<Loading />}>
    <Outlet />
  </Suspense>
);

/** A bug, or a page of a version that has been replaced since it was opened. */
function Broken() {
  const error = useRouteError();
  console.error(error);
  return (
    <Notice kind="error">
      <p>This page could not be shown</p>
      <Button size="sm" className="mt-2 text-foreground" onClick={() => window.location.reload()}>
        Reload
      </Button>
    </Notice>
  );
}

function NotFound() {
  return (
    <>
      <PageHead title="Page not found" />
      <Button asChild>
        <Link to="/">Home</Link>
      </Button>
    </>
  );
}

export const routes = createRoutesFromElements(
  <>
    <Route path="/password/:token" element={<NewPassword />} />
    <Route path="/setup/:code?" element={<Setup />} />
    <Route
      element={
        <SessionChange fallback={<Loading />}>
          <Gate />
        </SessionChange>
      }
      errorElement={<Broken />}
    >
      <Route element={<Page />} errorElement={<Broken />}>
        <Route index element={home("Home")} />

        <Route path="statistics">
          <Route index element={statistics("Statistics")} />
          <Route path="inventory" element={statistics("InventoryStatistics")} />
          <Route path="distribution" element={statistics("DistributionStatistics")} />
          <Route path="history" element={statistics("GlobalHistory")} />
          <Route path="conversions" element={conversions("Conversions")} />
          <Route path="video" element={video("VideoPage")} />
          <Route path=":kinds/:id/:view?" element={statistics("ObjectStatistics")} />
        </Route>
        <Route path="reports" element={reports("Reports")} />

        <Route path="managers">
          <Route index element={accounts("Managers")} />
          <Route path="new" element={accounts("NewManager")} />
          <Route path=":id" element={accounts("Manager")} />
          <Route path=":id/users" element={accounts("ManagerUsers")} />
        </Route>
        <Route path="advertisers">
          <Route index element={accounts("Advertisers")} />
          <Route path="new" element={accounts("NewAdvertiser")} />
          <Route path=":id" element={accounts("Advertiser")} />
          <Route path=":id/campaigns" element={campaigns("AdvertiserCampaigns")} />
          <Route path=":id/trackers" element={trackers("AdvertiserTrackers")} />
          <Route path=":id/users" element={accounts("AdvertiserUsers")} />
        </Route>
        <Route path="trackers">
          <Route index element={<Navigate to="/advertisers" replace />} />
          <Route path="new" element={trackers("NewTracker")} />
          <Route path=":id" element={trackers("Tracker")} />
          <Route path=":id/campaigns" element={trackers("TrackerCampaigns")} />
          <Route path=":id/variables" element={trackers("TrackerVariablesPage")} />
          <Route path=":id/codes" element={trackers("TrackerCodes")} />
          <Route path=":id/tags" element={trackers("TrackerTags")} />
        </Route>
        <Route path="campaigns">
          <Route index element={campaigns("Campaigns")} />
          <Route path="new" element={campaigns("NewCampaign")} />
          <Route path=":id" element={campaigns("Campaign")} />
          <Route path=":id/banners" element={banners("CampaignBanners")} />
          <Route path=":id/zones" element={campaigns("CampaignZones")} />
          <Route path=":id/trackers" element={campaigns("CampaignTrackersPage")} />
        </Route>
        <Route path="banners">
          <Route index element={banners("Banners")} />
          <Route path="new" element={banners("NewBanner")} />
          <Route path=":id" element={banners("Banner")} />
          <Route path=":id/rules" element={banners("BannerRulesPage")} />
          <Route path=":id/zones" element={banners("BannerZones")} />
          <Route path=":id/advanced" element={banners("BannerAdvanced")} />
        </Route>
        <Route path="websites">
          <Route index element={accounts("Websites")} />
          <Route path="new" element={accounts("NewWebsite")} />
          <Route path=":id" element={accounts("Website")} />
          <Route path=":id/zones" element={zones("WebsiteZones")} />
          <Route path=":id/tags" element={tags("WebsiteTagsPage")} />
          <Route path=":id/users" element={accounts("WebsiteUsers")} />
        </Route>
        <Route path="zones">
          <Route index element={zones("Zones")} />
          <Route path="new" element={zones("NewZone")} />
          <Route path=":id" element={zones("Zone")} />
          <Route path=":id/advanced" element={zones("ZoneAdvanced")} />
          <Route path=":id/links" element={zones("ZoneLinksPage")} />
          <Route path=":id/probability" element={zones("ZoneProbability")} />
          <Route path=":id/tags" element={zones("ZoneTags")} />
        </Route>
        <Route path="rule-sets">
          <Route index element={ruleSets("RuleSets")} />
          <Route path="new" element={ruleSets("NewRuleSet")} />
          <Route path=":id" element={ruleSets("RuleSet")} />
          <Route path=":id/rules" element={ruleSets("RuleSetRules")} />
        </Route>
        <Route path="invocation" element={tags("OwnTags")} />
        <Route path="tags" element={tags("DirectTags")} />
        <Route path="access" element={access("OwnUsers")} />

        <Route path="me">
          <Route index element={me("OwnName")} />
          <Route path="email" element={me("OwnEmail")} />
          <Route path="password" element={me("OwnPassword")} />
          <Route path="second-factor" element={secondFactor("OwnSecondFactor")} />
        </Route>
        <Route path="preferences/:section?" element={preferences("Preferences")} />
        <Route path="settings/:section?" element={settings("Settings")} />
        <Route path="maintenance" element={system("Maintenance")} />
        <Route path="audit" element={system("Audit")} />
        <Route path="events" element={system("Events")} />
        <Route path="search" element={system("SearchPage")} />
        <Route path="*" element={<NotFound />} />
      </Route>
    </Route>
  </>,
);

export function App() {
  const [client] = useState(createQueryClient);
  const [router] = useState(() => createBrowserRouter(routes));
  const theme = useTheme();
  return (
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
      {/* Below the header. At the bottom, messages would cover the button that saves. */}
      <Toaster
        theme={theme}
        toastOptions={{
          classNames: {
            toast: "!rounded-sm !border !border-input !bg-card !font-sans !text-sm !text-foreground !shadow-none",
            success: "[&_[data-icon]]:text-success",
            error: "!border-s-3 !border-s-destructive [&_[data-icon]]:text-destructive",
          },
        }}
        position="top-center"
        offset={{ top: "4rem" }}
        mobileOffset={{ top: "4rem" }}
      />
    </QueryClientProvider>
  );
}
