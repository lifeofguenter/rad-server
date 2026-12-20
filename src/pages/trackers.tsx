import { ArrowDown, ArrowUp, Copy, MoveRight, Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { useFormContext } from "react-hook-form";
import { Navigate, useNavigate, useParams, useSearchParams } from "react-router";

import type { AdvertiserView } from "@/api/types/AdvertiserView";
import type { AppendCodes } from "@/api/types/AppendCodes";
import type { Created } from "@/api/types/Created";
import type { NewTracker as NewForm } from "@/api/types/NewTracker";
import type { Tag } from "@/api/types/Tag";
import type { TrackerForm } from "@/api/types/TrackerForm";
import type { TrackerLink } from "@/api/types/TrackerLink";
import type { TrackerTagKind } from "@/api/types/TrackerTagKind";
import type { TrackerVariables } from "@/api/types/TrackerVariables";
import type { TrackerView } from "@/api/types/TrackerView";
import type { VariableForm } from "@/api/types/VariableForm";
import type { VariableMethod } from "@/api/types/VariableMethod";
import type { VariablePurpose } from "@/api/types/VariablePurpose";
import type { VariableType } from "@/api/types/VariableType";
import type { WebsiteItem } from "@/api/types/WebsiteItem";
import { CopyBox } from "@/components/copy";
import { DataTable } from "@/components/data-table";
import {
  ApiForm,
  AreaRow,
  CheckRow,
  DurationRow,
  Row,
  SelectRow,
  TextRow,
} from "@/components/form";
import { AddLink, DeleteButton, NameCell, useRemove } from "@/components/list";
import { MoveToAdvertiser } from "@/components/move";
import { Loaded, PageHead } from "@/components/page";
import { TrackerLinks } from "@/components/tracker-links";
import { Button } from "@/components/ui/button";
import { Card, Empty, Notice } from "@/components/ui/card";
import { MultiCombobox } from "@/components/ui/combobox";
import { Checkbox, Select } from "@/components/ui/controls";
import { MenuLink, RowMenu } from "@/components/ui/overlay";
import { api, useApi, useChange, withQuery } from "@/lib/api";
import { CONVERSION_STATUSES, options, TRACKER_KINDS } from "@/lib/labels";
import { useObject } from "@/lib/object";
import { moveItem } from "@/lib/rules";
import { useCan, useSession } from "@/lib/session";
import { useAdvertiserTabs } from "@/pages/accounts";

export function AdvertiserTrackers() {
  const id = Number(useParams().id);
  const can = useCan();
  const tabs = useAdvertiserTabs();
  const advertiser = useObject<AdvertiserView>("advertiser", id, `/advertisers/${id}`);
  const query = useApi<TrackerView[]>(
    advertiser.data ? withQuery("/trackers", { advertiser_id: id }) : null,
  );
  const [selected, setSelected] = useState<number[]>([]);
  const remove = useRemove("tracker", () => setSelected([]));
  return (
    <Loaded isPage query={advertiser}>
      {({ name }) => (
        <>
          <PageHead
            title={name}
            kind="advertiser"
            id={id}
            tabs={tabs(id)}
            actions={<AddLink kind="tracker" to={`/trackers/new?advertiser=${id}`} />}
          />
          <Loaded query={query}>
            {(trackers) => (
              <Card>
                <DataTable
                  label="Trackers"
                  kind="tracker"
                  rows={trackers}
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
                  empty="No trackers"
                  columns={[
                    {
                      key: "name",
                      title: "Name",
                      width: 16,
                      grow: true,
                      sort: (row) => row.name,
                      cell: (row) => (
                        <NameCell
                          id={row.id}
                          name={row.name}
                          to={`/trackers/${row.id}`}
                          notes={[row.description]}
                        />
                      ),
                    },
                    {
                      key: "kind",
                      title: "Type",
                      width: 6,
                      sort: (row) => row.kind,
                      cell: (row) => TRACKER_KINDS[row.kind],
                    },
                    {
                      key: "status",
                      title: "Default status",
                      width: 9,
                      sort: (row) => row.status,
                      cell: (row) => CONVERSION_STATUSES[row.status],
                    },
                    {
                      key: "actions",
                      title: "Actions",
                      isTitleHidden: true,
                      width: 3.5,
                      end: true,
                      cell: (row) => (
                        <RowMenu name={row.name}>
                          <MenuLink to={`/trackers/${row.id}/campaigns`}>Linked campaigns</MenuLink>
                          <MenuLink to={`/trackers/${row.id}/tags`}>Invocation code</MenuLink>
                        </RowMenu>
                      ),
                    },
                  ]}
                />
              </Card>
            )}
          </Loaded>
        </>
      )}
    </Loaded>
  );
}

const DEFAULT_STATUSES = options(CONVERSION_STATUSES).filter(([status]) =>
  ["ignored", "pending", "approved"].includes(status),
);

function TrackerFields() {
  return (
    <Card title="Basic information">
      <TextRow name="name" label="Name" required />
      <TextRow name="description" label="Description" />
      <SelectRow name="kind" label="Conversion type" options={options(TRACKER_KINDS)} />
      <SelectRow name="status" label="Default status" options={DEFAULT_STATUSES} />
      <DurationRow name="view_window" label="Count views as a conversion within" />
      <DurationRow name="click_window" label="Count clicks as a conversion within" />
      <CheckRow name="link_campaigns" label="Link new campaigns to this tracker" />
    </Card>
  );
}

export function NewTracker() {
  const { preferences } = useSession();
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const advertiser_id = Number(params.get("advertiser"));
  if (!advertiser_id) return <Navigate to="/advertisers" replace />;
  const values: TrackerForm = {
    name: "",
    description: "",
    status: preferences.tracker_default_status,
    kind: preferences.tracker_default_kind,
    // Revive starts with three days.
    view_window: 259_200,
    click_window: 259_200,
    link_campaigns: preferences.tracker_link_campaigns,
  };
  return (
    <>
      <PageHead title="Add tracker" kind="tracker" />
      <ApiForm
        values={values}
        submit="Add tracker"
        save={(form) => api.post<Created>("/trackers", { advertiser_id, ...form } satisfies NewForm)}
        onSaved={({ id }) => void navigate(`/trackers/${id}/campaigns`)}
      >
        <TrackerFields />
      </ApiForm>
    </>
  );
}

function TrackerHead({ tracker }: { tracker: TrackerView }) {
  const can = useCan();
  const navigate = useNavigate();
  const { id, name, advertiser_id } = tracker;
  const { data: advertiser } = useApi<AdvertiserView>(`/advertisers/${advertiser_id}`);
  const { data: siblings = [] } = useApi<TrackerView[]>(withQuery("/trackers", { advertiser_id }));
  const [isMoving, setMoving] = useState(false);
  const remove = useRemove("tracker", () => void navigate(`/advertisers/${advertiser_id}/trackers`));
  const copy = useChange(() => api.post<Created>(`/trackers/${id}/copies`), {
    done: "Duplicated",
    onSuccess: ({ id }) => void navigate(`/trackers/${id}`),
  });
  return (
    <PageHead
      title={name}
      kind="tracker"
      id={id}
      tabs={[
        { title: "Properties", to: `/trackers/${id}` },
        { title: "Linked campaigns", to: `/trackers/${id}/campaigns` },
        { title: "Variables", to: `/trackers/${id}/variables` },
        { title: "Append code", to: `/trackers/${id}/codes` },
        { title: "Invocation code", to: `/trackers/${id}/tags` },
      ]}
      crumbs={[
        {
          kind: "advertiser",
          name: advertiser?.name ?? "",
          to: `/advertisers/${advertiser_id}/trackers`,
        },
        {
          kind: "tracker",
          name,
          siblings: siblings.map(({ id, name }) => ({ name, to: `/trackers/${id}` })),
        },
      ]}
      actions={
        <>
          <Button busy={copy.isPending} onClick={() => copy.mutate(undefined)}>
            <Copy />
            Duplicate
          </Button>
          <Button onClick={() => setMoving(true)}>
            <MoveRight />
            Move to another advertiser
          </Button>
          {can("manager_delete") && (
            <Button onClick={() => void remove([id], name)}>
              <Trash2 />
              Delete
            </Button>
          )}
          <MoveToAdvertiser
            path={`/trackers/${id}/advertiser`}
            current={advertiser_id}
            open={isMoving}
            onClose={() => setMoving(false)}
          />
        </>
      }
    />
  );
}

function useTracker() {
  const id = Number(useParams().id);
  return useObject<TrackerView>("tracker", id, `/trackers/${id}`);
}

export function Tracker() {
  const query = useTracker();
  return (
    <Loaded isPage query={query}>
      {(tracker) => {
        const { id, advertiser_id: _advertiser, variable_method: _method, ...form } = tracker;
        return (
          <>
            <TrackerHead tracker={tracker} />
            <ApiForm key={id} values={form} save={(form) => api.put(`/trackers/${id}`, form)}>
              <TrackerFields />
            </ApiForm>
          </>
        );
      }}
    </Loaded>
  );
}

export function TrackerCampaigns() {
  const query = useTracker();
  const path = query.data ? `/trackers/${query.data.id}/campaigns` : null;
  const campaigns = useApi<TrackerLink[]>(path);
  return (
    <Loaded isPage query={query}>
      {(tracker) => (
        <>
          <TrackerHead tracker={tracker} />
          <Loaded query={campaigns}>
            {(campaigns) => (
              <ApiForm
                key={tracker.id}
                values={{
                  links: campaigns
                    .filter(({ linked }) => linked)
                    .map(({ id, status }) => ({ id, status })),
                }}
                save={(form) => api.put(path ?? "", form)}
              >
                <Card title="Linked campaigns">
                  <TrackerLinks all={campaigns} kind="campaign" empty="No campaigns" />
                </Card>
              </ApiForm>
            )}
          </Loaded>
        </>
      )}
    </Loaded>
  );
}

const METHODS: Record<VariableMethod, string> = {
  default: "Same as JavaScript variables",
  js: "JavaScript variables",
  dom: "HTML elements by id",
  custom: "Own JavaScript",
};

const TYPES: Record<VariableType, string> = { numeric: "Number", string: "Text", date: "Date" };

const PURPOSES: Record<VariablePurpose, string> = {
  basket_value: "Basket value",
  num_items: "Number of items",
  post_code: "Postal code",
};

type VariableValues = {
  variable_method: VariableMethod;
  variables: (Omit<VariableForm, "purpose"> & { purpose: VariablePurpose | "" })[];
};

const NEW_VARIABLE: VariableValues["variables"][number] = {
  id: null,
  name: "",
  description: "",
  data_type: "numeric",
  purpose: "",
  reject_if_empty: false,
  is_unique: false,
  unique_window: 0,
  code: "",
  hidden: false,
  websites: [],
};

function VariableFields() {
  const { watch, setValue } = useFormContext<VariableValues>();
  const { data: websites = [] } = useApi<WebsiteItem[]>("/websites");
  const variables = watch("variables");
  const change = (variables: VariableValues["variables"]) =>
    setValue("variables", variables, { shouldDirty: true });
  return (
    <>
      <Card title="Tracking method">
        <SelectRow name="variable_method" label="Values come from" options={options(METHODS)} />
      </Card>
      {variables.map((variable, index) => {
        const field = (name: string) => `variables.${index}.${name}`;
        return (
          <Card
            key={variable.id ?? `new ${index}`}
            title={variable.name || `Variable ${index + 1}`}
            actions={
              <Button size="sm" onClick={() => change(variables.filter((_, other) => other !== index))}>
                <Trash2 />
                Remove
              </Button>
            }
          >
            <TextRow name={field("name")} label="Name" required className="font-mono" />
            <TextRow name={field("description")} label="Description" />
            <SelectRow name={field("data_type")} label="Type" options={options(TYPES)} />
            <SelectRow
              name={field("purpose")}
              label="Purpose"
              options={[["", "Generic"], ...options(PURPOSES)]}
            />
            <CheckRow name={field("reject_if_empty")} label="Ignore conversions without a value" />
            <CheckRow name={field("is_unique")} label="Conversions with the same value are duplicates" />
            {variable.is_unique && (
              <DurationRow name={field("unique_window")} label="Duplicates within" />
            )}
            {watch("variable_method") === "custom" && (
              <AreaRow name={field("code")} label="JavaScript" code />
            )}
            <CheckRow name={field("hidden")} label="Hide the values from websites" />
            <Row label="Websites with the opposite">
              <MultiCombobox
                label="Websites"
                choices={websites.map(({ id, name }) => ({ value: id, label: name }))}
                values={variable.websites}
                onChange={(websites) =>
                  setValue(`variables.${index}.websites`, websites, { shouldDirty: true })
                }
              />
            </Row>
          </Card>
        );
      })}
      {variables.length === 0 && (
        <Card>
          <Empty>No variables</Empty>
        </Card>
      )}
      <Button onClick={() => change([...variables, NEW_VARIABLE])}>
        <Plus />
        Add variable
      </Button>
    </>
  );
}

export function TrackerVariablesPage() {
  const query = useTracker();
  const path = query.data ? `/trackers/${query.data.id}/variables` : null;
  const variables = useApi<TrackerVariables>(path);
  const [saves, setSaves] = useState(0);
  return (
    <Loaded isPage query={query}>
      {(tracker) => (
        <>
          <TrackerHead tracker={tracker} />
          <Loaded query={variables}>
            {({ variable_method, variables }) => (
              <ApiForm<VariableValues, unknown>
                // New variables have ids once they are saved.
                key={`${tracker.id} ${saves}`}
                values={{
                  variable_method,
                  variables: variables.map((row) => ({ ...row, purpose: row.purpose ?? "" })),
                }}
                save={({ variable_method, variables }) => {
                  const sent: TrackerVariables = {
                    variable_method,
                    variables: variables.map((row) => ({ ...row, purpose: row.purpose || null })),
                  };
                  return api.put(path ?? "", sent);
                }}
                onSaved={() => setSaves(saves + 1)}
              >
                <VariableFields />
              </ApiForm>
            )}
          </Loaded>
        </>
      )}
    </Loaded>
  );
}

function CodeFields() {
  const { watch, setValue } = useFormContext<AppendCodes>();
  const codes = watch("codes");
  const change = (codes: AppendCodes["codes"]) => setValue("codes", codes, { shouldDirty: true });
  return (
    <>
      {codes.map((_, index) => (
        <Card
          key={index}
          title={`Code ${index + 1}`}
          actions={
            <div className="flex gap-1">
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Move code ${index + 1} up`}
                disabled={index === 0}
                onClick={() => change(moveItem(codes, index, index - 1))}
              >
                <ArrowUp />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Move code ${index + 1} down`}
                disabled={index === codes.length - 1}
                onClick={() => change(moveItem(codes, index, index + 1))}
              >
                <ArrowDown />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Remove code ${index + 1}`}
                onClick={() => change(codes.filter((_, other) => other !== index))}
              >
                <Trash2 />
              </Button>
            </div>
          }
        >
          <AreaRow name={`codes.${index}.code`} label="HTML or JavaScript" code rows={6} />
          <CheckRow name={`codes.${index}.paused`} label="Paused" />
        </Card>
      ))}
      {codes.length === 0 && (
        <Card>
          <Empty>No code</Empty>
        </Card>
      )}
      <Button onClick={() => change([...codes, { code: "", paused: false }])}>
        <Plus />
        Add code
      </Button>
    </>
  );
}

export function TrackerCodes() {
  const query = useTracker();
  const path = query.data ? `/trackers/${query.data.id}/codes` : null;
  const codes = useApi<AppendCodes>(path);
  return (
    <Loaded isPage query={query}>
      {(tracker) => (
        <>
          <TrackerHead tracker={tracker} />
          <Loaded query={codes}>
            {(codes) => (
              <ApiForm key={tracker.id} values={codes} save={(form) => api.put(path ?? "", form)}>
                <CodeFields />
              </ApiForm>
            )}
          </Loaded>
        </>
      )}
    </Loaded>
  );
}

const TAGS: Record<TrackerTagKind, string> = { javascript: "JavaScript", image: "Image" };

export function TrackerTags() {
  const query = useTracker();
  const [kind, setKind] = useState<TrackerTagKind>("javascript");
  const [append, setAppend] = useState(false);
  const path = query.data ? `/trackers/${query.data.id}` : null;
  const codes = useApi<AppendCodes>(path && `${path}/codes`);
  const choice = kind === "javascript" && append ? "?append=1" : "";
  const tag = useApi<Tag>(path && `${path}/tags/${kind}${choice}`);
  const hasCodes = codes.data?.codes.some(({ paused }) => !paused);
  return (
    <Loaded isPage query={query}>
      {(tracker) => (
        <>
          <TrackerHead tracker={tracker} />
          <Card title="Options">
            <Row label="Type" htmlFor="tracker-tag-kind">
              <Select
                id="tracker-tag-kind"
                value={kind}
                onChange={(event) => setKind(event.target.value as TrackerTagKind)}
              >
                {options(TAGS).map(([value, text]) => (
                  <option key={value} value={value}>
                    {text}
                  </option>
                ))}
              </Select>
            </Row>
            {kind === "javascript" && (
              <Row label="Append codes without a conversion too" htmlFor="tracker-tag-append">
                <div className="flex min-h-11 items-center">
                  <Checkbox
                    id="tracker-tag-append"
                    checked={append}
                    onChange={(event) => setAppend(event.target.checked)}
                  />
                </div>
              </Row>
            )}
          </Card>
          {kind === "image" && hasCodes && (
            <Notice kind="warning">Codes are only appended by the JavaScript tag</Notice>
          )}
          <Card title="Code" className="py-3">
            <Loaded query={tag}>{({ code }) => <CopyBox label="Code" text={code} />}</Loaded>
          </Card>
        </>
      )}
    </Loaded>
  );
}
