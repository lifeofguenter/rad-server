import { Copy, Trash2 } from "lucide-react";
import { useState } from "react";
import { useNavigate, useParams, useSearchParams } from "react-router";

import type { Created } from "@/api/types/Created";
import type { NewRuleSet as NewForm } from "@/api/types/NewRuleSet";
import type { RuleSetView } from "@/api/types/RuleSetView";
import type { WebsiteItem } from "@/api/types/WebsiteItem";
import { DataTable } from "@/components/data-table";
import { ApiForm, AreaRow, SelectRow, TextRow } from "@/components/form";
import { AddLink, countColumn, DeleteButton, NameCell, useListFilter, useRemove } from "@/components/list";
import { Loaded, PageHead } from "@/components/page";
import { RuleEditor } from "@/components/rule-editor";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Filter, Select } from "@/components/ui/controls";
import { api, useApi, useChange, withQuery } from "@/lib/api";
import { useObject } from "@/lib/object";

export function RuleSets() {
  const query = useApi<RuleSetView[]>("/rule-sets");
  const { data: websites = [] } = useApi<WebsiteItem[]>("/websites");
  const [params, setParams] = useSearchParams();
  const website = Number(params.get("website")) || undefined;
  const [selected, setSelected] = useState<number[]>([]);
  const filter = useListFilter<RuleSetView>("rule_set");
  const remove = useRemove("rule_set", () => setSelected([]));
  return (
    <>
      <PageHead
        title="Delivery rule sets"
        actions={<AddLink kind="rule_set" to={withQuery("/rule-sets/new", { website })} />}
      />
      <Loaded query={query}>
        {(sets) => (
          <>
            {filter.toolbar(
              sets,
              <Filter label="Website">
                <Select
                  className="min-w-60"
                  value={website ?? ""}
                  onChange={(event) =>
                    setParams(event.target.value ? { website: event.target.value } : {}, { replace: true })
                  }
                >
                  <option value="">All websites</option>
                  {websites.map(({ id, name }) => (
                    <option key={id} value={id}>
                      {name}
                    </option>
                  ))}
                </Select>
              </Filter>,
            )}
          <Card>
            <DataTable
              label="Delivery rule sets"
              kind="rule_set"
              // Sets of all websites can be used on each of them.
              rows={filter
                .apply(sets)
                .filter(({ website_id }) => !website || website_id === null || website_id === website)}
              id={(row) => row.id}
              name={(row) => row.name}
              selection={{
                ids: selected,
                onChange: setSelected,
                actions: (ids) => <DeleteButton onClick={() => void remove(ids)} />,
              }}
              initialSort={{ key: "name", descending: false }}
              empty={sets.length > 0 ? "No matching delivery rule sets" : "No delivery rule sets"}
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
                      to={`/rule-sets/${row.id}`}
                      notes={[
                        row.description,
                      ]}
                    />
                  ),
                },
                {
                  key: "website",
                  title: "Website",
                  width: 13,
                  sort: (row) => row.website ?? "",
                  cell: (row) => <div className="truncate">{row.website ?? "All websites"}</div>,
                },
                countColumn<RuleSetView>({
                  title: "Rules",
                  width: 5.5,
                  of: (row) => row.rules.length,
                  units: ["rule", "rules"],
                  to: (row) => `/rule-sets/${row.id}/rules`,
                }),
                {
                  key: "used",
                  title: "Banners",
                  width: 7,
                  end: true,
                  sort: (row) => row.used_by,
                  cell: (row) => row.used_by,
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

export function NewRuleSet() {
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const query = useApi<WebsiteItem[]>("/websites");
  return (
    <>
      <PageHead title="Add delivery rule set" kind="rule_set" />
      <Loaded query={query}>
        {(websites) => (
          <ApiForm
            values={{
              website_id: params.get("website") ?? "",
              name: "",
              description: "",
              comments: "",
            }}
            submit="Add delivery rule set"
            save={({ website_id, ...form }) => {
              const sent: NewForm = { ...form, website_id: Number(website_id) || null };
              return api.post<Created>("/rule-sets", sent);
            }}
            onSaved={({ id }) => void navigate(`/rule-sets/${id}/rules`)}
          >
            <Card title="Basic information">
              <TextRow name="name" label="Name" required />
              <SelectRow
                name="website_id"
                label="Website"
                options={[
                  ["", "All websites"],
                  ...websites.map(({ id, name }): [string, string] => [String(id), name]),
                ]}
              />
              <TextRow name="description" label="Description" />
              <AreaRow name="comments" label="Comments" />
            </Card>
          </ApiForm>
        )}
      </Loaded>
    </>
  );
}

const tabs = (id: number) => [
  { title: "Properties", to: `/rule-sets/${id}` },
  { title: "Delivery rules", to: `/rule-sets/${id}/rules` },
];

function Head({ set }: { set: RuleSetView }) {
  const navigate = useNavigate();
  const remove = useRemove("rule_set", () => void navigate("/rule-sets"));
  const copy = useChange(() => api.post<Created>(`/rule-sets/${set.id}/copies`), {
    done: "Duplicated",
    onSuccess: ({ id }) => void navigate(`/rule-sets/${id}`),
  });
  return (
    <PageHead
      title={set.name}
      kind="rule_set"
      id={set.id}
      tabs={tabs(set.id)}
      actions={
        <>
          <Button busy={copy.isPending} onClick={() => copy.mutate(undefined)}>
            <Copy />
            Duplicate
          </Button>
          <Button onClick={() => void remove([set.id], set.name)}>
            <Trash2 />
            Delete
          </Button>
        </>
      }
    />
  );
}

export function RuleSet() {
  const id = Number(useParams().id);
  const query = useObject<RuleSetView>("rule_set", id, `/rule-sets/${id}`);
  return (
    <Loaded isPage query={query}>
      {(set) => (
        <>
          <Head set={set} />
          <ApiForm
            key={set.id}
            values={{ name: set.name, description: set.description, comments: set.comments }}
            save={(form) => api.put(`/rule-sets/${set.id}`, form)}
          >
            <Card title="Basic information">
              <TextRow name="name" label="Name" required />
              <TextRow name="description" label="Description" />
              <AreaRow name="comments" label="Comments" />
            </Card>
          </ApiForm>
        </>
      )}
    </Loaded>
  );
}

export function RuleSetRules() {
  const id = Number(useParams().id);
  const query = useObject<RuleSetView>("rule_set", id, `/rule-sets/${id}`);
  return (
    <Loaded isPage query={query}>
      {(set) => (
        <>
          <Head set={set} />
          <ApiForm
            key={set.id}
            values={{ rules: set.rules }}
            save={(form) => api.put(`/rule-sets/${set.id}/rules`, form)}
          >
            {(form) => (
              <RuleEditor
                withRuleSets={false}
                rules={form.watch("rules")}
                onChange={(rules) => form.setValue("rules", rules, { shouldDirty: true })}
              />
            )}
          </ApiForm>
        </>
      )}
    </Loaded>
  );
}
