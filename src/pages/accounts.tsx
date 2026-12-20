import { Copy, LogIn, Trash2 } from "lucide-react";
import { useState } from "react";
import { useFormContext } from "react-hook-form";
import { Link, useNavigate, useParams } from "react-router";

import type { AdvertiserForm } from "@/api/types/AdvertiserForm";
import type { AdvertiserItem } from "@/api/types/AdvertiserItem";
import type { AdvertiserView } from "@/api/types/AdvertiserView";
import type { Created } from "@/api/types/Created";
import type { Current } from "@/api/types/Current";
import type { ManagerForm } from "@/api/types/ManagerForm";
import type { ManagerView } from "@/api/types/ManagerView";
import type { WebsiteForm } from "@/api/types/WebsiteForm";
import type { WebsiteItem } from "@/api/types/WebsiteItem";
import type { WebsiteView } from "@/api/types/WebsiteView";
import { DataTable } from "@/components/data-table";
import { ApiForm, AreaRow, CheckRow, NumberRow, SelectRow, TextRow } from "@/components/form";
import {
  AddLink,
  countColumn,
  DeleteButton,
  NameCell,
  useListFilter,
  useRemove,
} from "@/components/list";
import { Loaded, PageHead, type TabItem } from "@/components/page";
import { Button } from "@/components/ui/button";
import { Card, Status } from "@/components/ui/card";
import { MenuLink, RowMenu } from "@/components/ui/overlay";
import { Users } from "@/pages/access";
import { api, useApi, useChange, withQuery } from "@/lib/api";
import { formatDateTime } from "@/lib/format";
import { MANAGER_STATUSES, options } from "@/lib/labels";
import { useObject } from "@/lib/object";
import { useCan, useSession, useSessionChange } from "@/lib/session";

/** All managers, with a way to work as one of them, because advertisers and websites are theirs. */
export function ManagerList() {
  const query = useApi<ManagerView[]>("/managers");
  const [selected, setSelected] = useState<number[]>([]);
  const filter = useListFilter<ManagerView>("manager", {
    names: MANAGER_STATUSES,
    active: ["active"],
    of: ({ status }) => status,
  });
  const remove = useRemove("manager", () => setSelected([]));
  const open = useSessionChange(
    (id: number) => api.put<Current>("/session/account", { account_id: id }),
    { to: () => "/" },
  );
  return (
    <Loaded query={query}>
      {(managers) => (
        <>
          {filter.toolbar(managers)}
          <Card>
            <DataTable
              label="Managers"
              kind="manager"
              rows={filter.apply(managers)}
              id={(row) => row.id}
              name={(row) => row.name}
              selection={{
                ids: selected,
                onChange: setSelected,
                actions: (ids) => <DeleteButton onClick={() => void remove(ids)} />,
              }}
              initialSort={{ key: "name", descending: false }}
              empty={managers.length > 0 ? "No matching managers" : "No managers"}
              columns={[
                {
                  key: "name",
                  title: "Manager",
                  width: 14,
                  grow: true,
                  sort: (row) => row.name,
                  cell: (row) => <NameCell id={row.id} name={row.name} to={`/managers/${row.id}`} />,
                },
                {
                  key: "contact",
                  title: "Contact",
                  width: 14,
                  sort: (row) => row.contact,
                  cell: (row) => <div className="truncate">{row.contact || "-"}</div>,
                },
                {
                  key: "status",
                  title: "Status",
                  width: 8,
                  sort: (row) => row.status,
                  cell: (row) => (
                    <Status tone={row.status === "active" ? "success" : "warning"}>
                      {MANAGER_STATUSES[row.status]}
                    </Status>
                  ),
                },
                {
                  key: "actions",
                  title: "Actions",
                  isTitleHidden: true,
                  width: 11,
                  end: true,
                  cell: (row) => (
                    <div className="flex items-center justify-end gap-1">
                      <Button size="sm" onClick={() => open.mutate(row.account_id)}>
                        <LogIn />
                        Switch to
                      </Button>
                      <RowMenu name={row.name}>
                        <MenuLink to={`/managers/${row.id}/users`}>User access</MenuLink>
                        <MenuLink to={`/statistics/managers/${row.id}`}>Statistics</MenuLink>
                      </RowMenu>
                    </div>
                  ),
                },
              ]}
            />
          </Card>
        </>
      )}
    </Loaded>
  );
}

export function Managers() {
  return (
    <>
      <PageHead
        title="Account management"
        actions={<AddLink kind="manager" to="/managers/new" />}
      />
      <ManagerList />
    </>
  );
}

const managerTabs = (id: number): TabItem[] => [
  { title: "Properties", to: `/managers/${id}` },
  { title: "User access", to: `/managers/${id}/users` },
];

function ManagerFields() {
  return (
    <Card title="Basic information">
      <TextRow name="name" label="Name" required />
      <TextRow name="contact" label="Contact" />
      <TextRow name="email" label="Email" type="email" />
      <TextRow name="logout_url" label="Logout URL" />
      <SelectRow name="status" label="Status" options={options(MANAGER_STATUSES)} />
    </Card>
  );
}

const NEW_MANAGER: ManagerForm = { name: "", status: "active", contact: "", email: "", logout_url: "" };

export function NewManager() {
  const navigate = useNavigate();
  return (
    <>
      <PageHead title="Add manager" kind="manager" />
      <ApiForm
        values={NEW_MANAGER}
        save={(form) => api.post<Created>("/managers", form)}
        onSaved={({ id }) => void navigate(`/managers/${id}/users`)}
      >
        <ManagerFields />
      </ApiForm>
    </>
  );
}

export function Manager() {
  const id = Number(useParams().id);
  const navigate = useNavigate();
  const query = useApi<ManagerView>(`/managers/${id}`);
  const remove = useRemove("manager", () => void navigate("/managers"));
  return (
    <Loaded isPage query={query}>
      {({ id, account_id: _, ...form }) => (
        <>
          <PageHead
            title={form.name}
            kind="manager"
            id={id}
            tabs={managerTabs(id)}
            actions={
              <Button onClick={() => void remove([id], form.name)}>
                <Trash2 />
                Delete
              </Button>
            }
          />
          <ApiForm key={id} values={form} save={(form) => api.put(`/managers/${id}`, form)}>
            <ManagerFields />
          </ApiForm>
        </>
      )}
    </Loaded>
  );
}

export function ManagerUsers() {
  const id = Number(useParams().id);
  const query = useApi<ManagerView>(`/managers/${id}`);
  return (
    <Loaded isPage query={query}>
      {({ name, account_id }) => (
        <Users
          account={account_id}
          head={(actions) => (
            <PageHead title={name} kind="manager" id={id} tabs={managerTabs(id)} actions={actions} />
          )}
        />
      )}
    </Loaded>
  );
}

const ADVERTISER_STATES = { active: "Active", inactive: "Inactive" };

export function Advertisers() {
  const { preferences } = useSession();
  const can = useCan();
  const query = useApi<AdvertiserItem[]>("/advertisers");
  const [selected, setSelected] = useState<number[]>([]);
  const filter = useListFilter<AdvertiserItem>("advertiser", {
    names: ADVERTISER_STATES,
    active: ["active"],
    of: ({ running_campaigns }) => (running_campaigns > 0 ? "active" : "inactive"),
  });
  const remove = useRemove("advertiser", () => setSelected([]));
  return (
    <>
      <PageHead title="Advertisers" actions={<AddLink kind="advertiser" to="/advertisers/new" />} />
      <Loaded query={query}>
        {(all) => (
          <>
            {filter.toolbar(all)}
            <Card>
              <DataTable
                label="Advertisers"
                kind="advertiser"
                rows={filter.apply(all)}
                id={(row) => row.id}
                name={(row) => row.name}
                selection={
                  can("manager_delete")
                    ? {
                        ids: selected,
                        onChange: setSelected,
                        actions: (ids) => <DeleteButton onClick={() => void remove(ids)} />,
                      }
                    : undefined
                }
                initialSort={{ key: "name", descending: false }}
                empty={all.length > 0 ? "No matching advertisers" : "No advertisers"}
                columns={[
                  {
                    key: "name",
                    title: "Advertiser",
                    width: 16,
                    grow: true,
                    sort: (row) => row.name,
                    cell: (row) => (
                      <NameCell id={row.id} name={row.name} to={`/advertisers/${row.id}`} />
                    ),
                  },
                  countColumn<AdvertiserItem>({
                    title: "Campaigns",
                    width: 7.5,
                    of: (row) => row.campaigns,
                    units: ["campaign", "campaigns"],
                    to: (row) => `/advertisers/${row.id}/campaigns`,
                  }),
                  {
                    key: "running",
                    title: "Active campaigns",
                    width: 10,
                    end: true,
                    sort: (row) => row.running_campaigns,
                    cell: (row) => row.running_campaigns,
                  },
                  {
                    key: "updated",
                    title: "Updated",
                    isOptional: true,
                    width: 10.25,
                    sort: (row) => row.updated_at,
                    cell: (row) => formatDateTime(row.updated_at, preferences.timezone),
                  },
                  {
                    key: "actions",
                    title: "Actions",
                    isTitleHidden: true,
                    width: 3.5,
                    end: true,
                    cell: (row) => (
                      <RowMenu name={row.name}>
                        <MenuLink to={`/advertisers/${row.id}/campaigns`}>Campaigns</MenuLink>
                        <MenuLink to={`/campaigns/new?advertiser=${row.id}`}>Add campaign</MenuLink>
                        <MenuLink to={`/statistics/advertisers/${row.id}`}>Statistics</MenuLink>
                      </RowMenu>
                    ),
                  },
                ]}
              />
            </Card>
          </>
        )}
      </Loaded>
    </>
  );
}

export function useAdvertiserTabs() {
  const { features } = useSession();
  const can = useCan();
  return (id: number) => [
    { title: "Properties", to: `/advertisers/${id}` },
    { title: "Campaigns", to: `/advertisers/${id}/campaigns` },
    features.conversions && { title: "Trackers", to: `/advertisers/${id}/trackers` },
    can("super_account") && { title: "User access", to: `/advertisers/${id}/users` },
  ];
}

function AdvertiserFields() {
  const { watch } = useFormContext<AdvertiserForm>();
  const getsEmails = watch("report") || watch("report_status_changes");
  return (
    <>
      <Card title="Basic information">
        <TextRow name="name" label="Name" required />
        <TextRow name="contact" label="Contact" />
        <TextRow name="email" label="Email" type="email" required={getsEmails} />
      </Card>
      <Card title="Advertiser report">
        <CheckRow name="report_status_changes" label="Email when a campaign is activated or deactivated" />
        <CheckRow name="report" label="Email campaign delivery reports" />
        <NumberRow name="report_interval" label="Number of days between reports" min={1} max={365} />
      </Card>
      <Card title="Miscellaneous">
        <CheckRow
          name="one_campaign_per_page"
          label="Show only one campaign of this advertiser on a web page"
        />
        <AreaRow name="comments" label="Comments" />
      </Card>
    </>
  );
}

const NEW_ADVERTISER: AdvertiserForm = {
  name: "",
  contact: "",
  email: "",
  report: false,
  report_interval: 7,
  report_status_changes: false,
  one_campaign_per_page: false,
  comments: "",
};

export function NewAdvertiser() {
  const navigate = useNavigate();
  return (
    <>
      <PageHead title="Add advertiser" kind="advertiser" />
      <ApiForm
        values={NEW_ADVERTISER}
        save={(form) => api.post<Created>("/advertisers", form)}
        onSaved={({ id }) => void navigate(`/advertisers/${id}/campaigns`)}
      >
        <AdvertiserFields />
      </ApiForm>
    </>
  );
}

export function Advertiser() {
  const id = Number(useParams().id);
  const navigate = useNavigate();
  const tabs = useAdvertiserTabs();
  const can = useCan();
  const query = useObject<AdvertiserView>("advertiser", id, `/advertisers/${id}`);
  const remove = useRemove("advertiser", () => void navigate("/advertisers"));
  return (
    <Loaded isPage query={query}>
      {({ id, account_id: _account, report_last_date: _date, ...form }) => (
        <>
          <PageHead
            title={form.name}
            kind="advertiser"
            id={id}
            tabs={tabs(id)}
            actions={
              can("manager_delete") && (
                <Button onClick={() => void remove([id], form.name)}>
                  <Trash2 />
                  Delete
                </Button>
              )
            }
          />
          <ApiForm key={id} values={form} save={(form) => api.put(`/advertisers/${id}`, form)}>
            <AdvertiserFields />
          </ApiForm>
        </>
      )}
    </Loaded>
  );
}

export function AdvertiserUsers() {
  const id = Number(useParams().id);
  const tabs = useAdvertiserTabs();
  const query = useObject<AdvertiserView>("advertiser", id, `/advertisers/${id}`);
  return (
    <Loaded isPage query={query}>
      {({ name, account_id }) => (
        <Users
          account={account_id}
          head={(actions) => (
            <PageHead title={name} kind="advertiser" id={id} tabs={tabs(id)} actions={actions} />
          )}
        />
      )}
    </Loaded>
  );
}

export function Websites() {
  const { preferences } = useSession();
  const can = useCan();
  const query = useApi<WebsiteItem[]>("/websites");
  const [selected, setSelected] = useState<number[]>([]);
  const filter = useListFilter<WebsiteItem>("website");
  const remove = useRemove("website", () => setSelected([]));
  return (
    <>
      <PageHead title="Websites" actions={<AddLink kind="website" to="/websites/new" />} />
      <Loaded query={query}>
        {(websites) => (
          <>
            {filter.toolbar(websites)}
            <Card>
              <DataTable
                label="Websites"
                kind="website"
                rows={filter.apply(websites)}
                id={(row) => row.id}
                name={(row) => row.name}
                selection={
                  can("manager_delete")
                    ? {
                        ids: selected,
                        onChange: setSelected,
                        actions: (ids) => <DeleteButton onClick={() => void remove(ids)} />,
                      }
                    : undefined
                }
                initialSort={{ key: "name", descending: false }}
                empty={websites.length > 0 ? "No matching websites" : "No websites"}
                columns={[
                  {
                    key: "name",
                    title: "Website",
                    width: 16,
                    grow: true,
                    sort: (row) => row.name,
                    cell: (row) => (
                      <NameCell id={row.id} name={row.name} to={`/websites/${row.id}`} />
                    ),
                  },
                  countColumn<WebsiteItem>({
                    title: "Zones",
                    width: 5.5,
                    of: (row) => row.zones,
                    units: ["zone", "zones"],
                    to: (row) => `/websites/${row.id}/zones`,
                  }),
                  {
                    key: "url",
                    title: "Address",
                    width: 18,
                    sort: (row) => row.url,
                    cell: (row) => (
                      <div title={row.url} className="truncate">
                        {row.url}
                      </div>
                    ),
                  },
                  {
                    key: "updated",
                    title: "Updated",
                    isOptional: true,
                    width: 10.25,
                    sort: (row) => row.updated_at,
                    cell: (row) => formatDateTime(row.updated_at, preferences.timezone),
                  },
                  {
                    key: "actions",
                    title: "Actions",
                    isTitleHidden: true,
                    width: 3.5,
                    end: true,
                    cell: (row) => (
                      <RowMenu name={row.name}>
                        <MenuLink to={`/websites/${row.id}/zones`}>Zones</MenuLink>
                        <MenuLink to={`/zones/new?website=${row.id}`}>Add zone</MenuLink>
                        <MenuLink to={`/websites/${row.id}/tags`}>Invocation codes</MenuLink>
                        <MenuLink to={`/statistics/websites/${row.id}`}>Statistics</MenuLink>
                      </RowMenu>
                    ),
                  },
                ]}
              />
            </Card>
          </>
        )}
      </Loaded>
    </>
  );
}

export function useWebsiteTabs() {
  const can = useCan();
  return (id: number) => [
    { title: "Properties", to: `/websites/${id}` },
    { title: "Zones", to: `/websites/${id}/zones` },
    { title: "Invocation codes", to: `/websites/${id}/tags` },
    can("super_account") && { title: "User access", to: `/websites/${id}/users` },
  ];
}

function WebsiteFields() {
  return (
    <Card title="Basic information">
      <TextRow name="url" label="Website URL" required />
      <TextRow name="name" label="Name" required />
      <TextRow name="contact" label="Contact" />
      <TextRow name="email" label="Email" type="email" />
      <AreaRow name="comments" label="Comments" />
    </Card>
  );
}

const NEW_WEBSITE: WebsiteForm = { url: "", name: "", contact: "", email: "", comments: "" };

export function NewWebsite() {
  const navigate = useNavigate();
  return (
    <>
      <PageHead title="Add website" kind="website" />
      <ApiForm
        values={NEW_WEBSITE}
        save={(form) => api.post<Created>("/websites", form)}
        onSaved={({ id }) => void navigate(`/websites/${id}/zones`)}
      >
        <WebsiteFields />
      </ApiForm>
    </>
  );
}

export function Website() {
  const id = Number(useParams().id);
  const navigate = useNavigate();
  const tabs = useWebsiteTabs();
  const can = useCan();
  const query = useObject<WebsiteView>("website", id, `/websites/${id}`);
  const remove = useRemove("website", () => void navigate("/websites"));
  const copy = useChange(() => api.post<Created>(`/websites/${id}/copies`), {
    done: "Duplicated",
    onSuccess: ({ id }) => void navigate(`/websites/${id}`),
  });
  return (
    <Loaded isPage query={query}>
      {({ id, account_id: _, ...form }) => (
        <>
          <PageHead
            title={form.name}
            kind="website"
            id={id}
            tabs={tabs(id)}
            actions={
              <>
                <Button asChild>
                  <Link to={withQuery("/rule-sets", { website: id })}>Delivery rule sets</Link>
                </Button>
                <Button busy={copy.isPending} onClick={() => copy.mutate(undefined)}>
                  <Copy />
                  Duplicate
                </Button>
                {can("manager_delete") && (
                  <Button onClick={() => void remove([id], form.name)}>
                    <Trash2 />
                    Delete
                  </Button>
                )}
              </>
            }
          />
          <ApiForm key={id} values={form} save={(form) => api.put(`/websites/${id}`, form)}>
            <WebsiteFields />
          </ApiForm>
        </>
      )}
    </Loaded>
  );
}

export function WebsiteUsers() {
  const id = Number(useParams().id);
  const tabs = useWebsiteTabs();
  const query = useObject<WebsiteView>("website", id, `/websites/${id}`);
  return (
    <Loaded isPage query={query}>
      {({ name, account_id }) => (
        <Users
          account={account_id}
          head={(actions) => (
            <PageHead title={name} kind="website" id={id} tabs={tabs(id)} actions={actions} />
          )}
        />
      )}
    </Loaded>
  );
}
