import { Plus } from "lucide-react";
import { useState } from "react";

import type { AppSetUp } from "@/api/types/AppSetUp";
import type { OwnPasskey } from "@/api/types/OwnPasskey";
import type { RecoveryCodes } from "@/api/types/RecoveryCodes";
import type { SecondFactor } from "@/api/types/SecondFactor";
import { DataTable } from "@/components/data-table";
import { ApiForm, Row, TextRow } from "@/components/form";
import { Loaded, PageHead } from "@/components/page";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog } from "@/components/ui/overlay";
import { api, useApi } from "@/lib/api";
import { formatMoment } from "@/lib/format";
import { canUsePasskeys, createPasskey, type CreationOptions } from "@/lib/passkeys";
import { AppKey, Codes } from "@/pages/login-parts";

const PATH = "/me/second-factor";

type Change =
  | { kind: "add" | "app" | "remove-app" | "codes" }
  | { kind: "rename" | "remove"; passkey: OwnPasskey };

const TITLES: Record<Change["kind"], string> = {
  add: "Add passkey",
  rename: "Rename passkey",
  remove: "Remove passkey",
  app: "Set up authenticator app",
  "remove-app": "Remove authenticator app",
  codes: "New recovery codes",
};

function Password() {
  return (
    <TextRow
      name="current_password"
      label="Current password"
      type="password"
      required
      autoComplete="current-password"
    />
  );
}

/** Each of these needs the password, as somebody else may sit at the computer. */
function ChangeForm({ change, onDone }: { change: Change; onDone: () => void }) {
  const [app, setApp] = useState<AppSetUp>();
  const [codes, setCodes] = useState<string[]>();
  const password = { current_password: "" };
  const { kind } = change;
  if (codes) {
    return (
      <>
        <Codes codes={codes} />
        <Button variant="primary" className="self-end" onClick={onDone}>
          Close
        </Button>
      </>
    );
  }
  if (app) {
    return (
      <>
        <AppKey app={app} />
        <ApiForm
          key="code"
          values={{ code: "" }}
          save={(form) => api.put("/me/app", form)}
          onSaved={onDone}
          submit="Set up"
        >
          <TextRow name="code" label="Code of the app" required autoComplete="one-time-code" autoFocus />
        </ApiForm>
      </>
    );
  }
  if (kind === "add") {
    return (
      <ApiForm
        values={{ name: "", ...password }}
        save={async ({ name, ...form }) => {
          const asked = await api.post<CreationOptions>("/me/passkeys/options", form);
          await api.post("/me/passkeys", { name, credential: await createPasskey(asked) });
        }}
        onSaved={onDone}
        submit="Add passkey"
        done="Passkey added"
      >
        <TextRow name="name" label="Name" autoComplete="off" autoFocus />
        <Password />
      </ApiForm>
    );
  }
  if (kind === "rename") {
    return (
      <ApiForm
        values={{ name: change.passkey.name, ...password }}
        save={(form) => api.put(`/me/passkeys/${change.passkey.id}`, form)}
        onSaved={onDone}
        submit="Save"
      >
        <TextRow name="name" label="Name" required autoComplete="off" autoFocus />
        <Password />
      </ApiForm>
    );
  }
  const save = async (form: typeof password) => {
    if (kind === "app") setApp(await api.post<AppSetUp>("/me/app", form));
    else if (kind === "codes") setCodes((await api.post<RecoveryCodes>("/me/recovery-codes", form)).codes);
    else await api.delete(kind === "remove" ? `/me/passkeys/${change.passkey.id}` : "/me/app", form);
  };
  const isRemoval = kind === "remove" || kind === "remove-app";
  return (
    <ApiForm
      key="password"
      values={password}
      save={save}
      onSaved={() => isRemoval && onDone()}
      submit={isRemoval ? "Remove" : "Continue"}
      done={isRemoval ? "Removed" : ""}
    >
      {kind === "remove" && (
        <Row label="Name">
          <p className="md:py-3">{change.passkey.name}</p>
        </Row>
      )}
      <Password />
    </ApiForm>
  );
}

export function OwnSecondFactor() {
  const query = useApi<SecondFactor>(PATH);
  const [change, setChange] = useState<Change>();
  const close = () => setChange(undefined);
  return (
    <>
      <PageHead title="Second factor" />
      <Loaded query={query}>
        {({ passkeys, app_since, recovery_codes, passkey_host }) => {
          const isLast = passkeys.length + (app_since ? 1 : 0) === 1;
          return (
            <>
              {(passkeys.length > 0 || passkey_host) && (
                <Card
                  title="Passkeys"
                  actions={
                    canUsePasskeys(passkey_host) && (
                      <Button size="sm" onClick={() => setChange({ kind: "add" })}>
                        <Plus />
                        Add passkey
                      </Button>
                    )
                  }
                >
                  <DataTable
                    label="Passkeys"
                    rows={passkeys}
                    id={(row) => row.id}
                    initialSort={{ key: "name", descending: false }}
                    empty="No passkeys"
                    columns={[
                      {
                        key: "name",
                        title: "Name",
                        width: 12,
                        grow: true,
                        sort: (row) => row.name,
                        cell: (row) => (
                          <div title={row.name} className="truncate font-semibold">
                            {row.name}
                          </div>
                        ),
                      },
                      {
                        key: "created",
                        title: "Added",
                        width: 10,
                        sort: (row) => row.created_at,
                        cell: (row) => formatMoment(row.created_at),
                      },
                      {
                        key: "used",
                        title: "Last used",
                        width: 10,
                        sort: (row) => row.last_used_at ?? "",
                        cell: (row) => formatMoment(row.last_used_at),
                      },
                      {
                        key: "actions",
                        title: "Actions",
                        isTitleHidden: true,
                        width: 13,
                        end: true,
                        cell: (row) => (
                          <div className="flex justify-end gap-1.5">
                            <Button size="sm" onClick={() => setChange({ kind: "rename", passkey: row })}>
                              Rename
                            </Button>
                            <Button
                              size="sm"
                              disabled={isLast}
                              onClick={() => setChange({ kind: "remove", passkey: row })}
                            >
                              Remove
                            </Button>
                          </div>
                        ),
                      },
                    ]}
                  />
                </Card>
              )}
              <Card title="Authenticator app">
                <Row label="Set up">
                  <div className="flex min-h-11 flex-wrap items-center gap-2">
                    <span className="min-w-36">{app_since ? formatMoment(app_since) : "No"}</span>
                    <Button size="sm" onClick={() => setChange({ kind: "app" })}>
                      {app_since ? "Replace" : "Set up"}
                    </Button>
                    {app_since && (
                      <Button size="sm" disabled={isLast} onClick={() => setChange({ kind: "remove-app" })}>
                        Remove
                      </Button>
                    )}
                  </div>
                </Row>
              </Card>
              <Card title="Recovery codes">
                <Row label="Unused">
                  <div className="flex min-h-11 flex-wrap items-center gap-2">
                    <span className="min-w-36 tabular-nums">{recovery_codes}</span>
                    <Button size="sm" onClick={() => setChange({ kind: "codes" })}>
                      New recovery codes
                    </Button>
                  </div>
                </Row>
              </Card>
            </>
          );
        }}
      </Loaded>
      <Dialog title={change ? TITLES[change.kind] : ""} open={!!change} onOpenChange={close}>
        {change && <ChangeForm change={change} onDone={close} />}
      </Dialog>
    </>
  );
}
