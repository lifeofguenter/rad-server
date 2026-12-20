import { Plus } from "lucide-react";
import { type ReactNode, useState } from "react";
import { toast } from "sonner";

import type { AccountUser } from "@/api/types/AccountUser";
import type { AccountUsers } from "@/api/types/AccountUsers";
import type { AddedUser } from "@/api/types/AddedUser";
import type { FoundUser } from "@/api/types/FoundUser";
import type { NewUser } from "@/api/types/NewUser";
import type { Permission } from "@/api/types/Permission";
import type { SentPasswordLink } from "@/api/types/SentPasswordLink";
import { CopyBox } from "@/components/copy";
import { DataTable } from "@/components/data-table";
import { ApiForm, Row, TextRow } from "@/components/form";
import { NameCell } from "@/components/list";
import { Loaded, PageHead } from "@/components/page";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/controls";
import { Dialog, MenuItem, MenuLine, RowMenu, useConfirm } from "@/components/ui/overlay";
import { api, useApi, useChange, withQuery } from "@/lib/api";
import { formatMoment } from "@/lib/format";
import { PERMISSIONS } from "@/lib/labels";
import { useSession } from "@/lib/session";

type PermissionsProps = {
  grantable: Permission[];
  chosen: Permission[];
  onChange: (permissions: Permission[]) => void;
};

function Permissions({ grantable, chosen, onChange }: PermissionsProps) {
  if (grantable.length === 0) return null;
  return (
    <Row label="Permissions">
      <div className="flex flex-col gap-3 py-1 md:py-3">
        {grantable.map((permission) => (
          <label key={permission} className="flex items-center gap-2">
            <Checkbox
              checked={chosen.includes(permission)}
              onChange={(event) =>
                onChange(
                  event.target.checked
                    ? [...chosen, permission]
                    : chosen.filter((other) => other !== permission),
                )
              }
            />
            {PERMISSIONS[permission]}
          </label>
        ))}
      </div>
    </Row>
  );
}

type AddProps = { path: string; grantable: Permission[]; onAdded: (link: string | null) => void };

function AddUser({ path, grantable, onAdded }: AddProps) {
  const values: NewUser = { username: "", name: "", email: "", permissions: [] };
  const [search, setSearch] = useState("");
  const query = search.trim().length > 1 ? withQuery("/users", { query: search.trim() }) : null;
  const { data: found = [] } = useApi<FoundUser[]>(query);
  const known = found.find(({ username }) => username === search.trim());
  return (
    <ApiForm
      values={values}
      save={(form) => api.post<AddedUser>(path, form)}
      onSaved={({ password_link }) => onAdded(password_link)}
      submit="Add user"
      done="User added"
    >
      {(form) => (
        <div
          onInput={({ target }) => {
            // The form itself learns about it later.
            if (target instanceof HTMLInputElement && target.name === "username") setSearch(target.value);
          }}
        >
          <TextRow name="username" label="Username" required autoComplete="off" autoFocus />
          {found.length > 0 && !known && (
            <Row label="Existing users">
              <ul className="flex flex-wrap gap-1.5 pt-1">
                {found.map(({ id, username, name }) => (
                  <li key={id}>
                    <Button
                      size="sm"
                      onClick={() => {
                        form.setValue("username", username);
                        setSearch(username);
                      }}
                    >
                      {name ? `${username} (${name})` : username}
                    </Button>
                  </li>
                ))}
              </ul>
            </Row>
          )}
          {known ? (
            <Row label="Name">
              <p className="md:py-3">{known.name || known.username}</p>
            </Row>
          ) : (
            <>
              <TextRow name="name" label="Name" required autoComplete="off" />
              <TextRow name="email" label="Email" type="email" required autoComplete="off" />
            </>
          )}
          <Permissions
            grantable={grantable}
            chosen={form.watch("permissions")}
            onChange={(permissions) => form.setValue("permissions", permissions)}
          />
        </div>
      )}
    </ApiForm>
  );
}

type UsersProps = { account: number; head: (actions: ReactNode) => ReactNode };

/** Who can work as an account, and what they may do there. */
export function Users({ account, head }: UsersProps) {
  const { user: self, is_admin } = useSession();
  const path = `/accounts/${account}/users`;
  const query = useApi<AccountUsers>(path);
  const confirm = useConfirm();
  const [isAdding, setAdding] = useState(false);
  const [edited, setEdited] = useState<AccountUser>();
  const [chosen, setChosen] = useState<Permission[]>([]);
  const [link, setLink] = useState<string | null>(null);
  const change = useChange(
    ({ id, permissions }: { id: number; permissions: Permission[] }) =>
      api.put(`${path}/${id}`, { permissions }),
    { done: "Saved", onSuccess: () => setEdited(undefined) },
  );
  const remove = useChange((id: number) => api.delete(`${path}/${id}`), { done: "User removed" });
  const reset = useChange((id: number) => api.delete(`${path}/${id}/second-factor`), {
    done: "Second factor reset",
  });
  const send = useChange((id: number) => api.post<SentPasswordLink>(`${path}/${id}/password-links`), {
    onSuccess: ({ password_link }) => {
      if (password_link) setLink(password_link);
      else toast.success("Email sent");
    },
  });
  return (
    <>
      {head(
        <Button variant="primary" onClick={() => setAdding(true)}>
          <Plus />
          Add user
        </Button>,
      )}
      <Loaded query={query}>
        {({ users, grantable }) => (
          <Card>
            <DataTable
              label="Users"
              kind="user"
              rows={users}
              id={(row) => row.id}
              initialSort={{ key: "username", descending: false }}
              empty="No users"
              columns={[
                {
                  key: "username",
                  title: "Username",
                  width: 14,
                  grow: true,
                  sort: (row) => row.username,
                  cell: (row) => (
                    <NameCell id={row.id} name={row.username} notes={[row.name]} />
                  ),
                },
                {
                  key: "email",
                  title: "Email",
                  width: 13,
                  sort: (row) => row.email,
                  cell: (row) => (
                    <div title={row.email} className="truncate">
                      {row.email}
                    </div>
                  ),
                },
                {
                  key: "login",
                  title: "Last logged in",
                  width: 10,
                  sort: (row) => row.last_login_at ?? "",
                  cell: (row) => formatMoment(row.last_login_at),
                },
                {
                  key: "actions",
                  title: "Actions",
                  isTitleHidden: true,
                  width: 3.5,
                  end: true,
                  cell: (row) => {
                    const isSelf = row.id === self.id;
                    return (
                      <RowMenu name={row.username}>
                        {grantable.length > 0 && (
                          <MenuItem
                            onSelect={() => {
                              setChosen(row.permissions);
                              setEdited(row);
                            }}
                          >
                            Permissions
                          </MenuItem>
                        )}
                        {!isSelf && (
                          <MenuItem disabled={send.isPending} onSelect={() => send.mutate(row.id)}>
                            Password link
                          </MenuItem>
                        )}
                        {is_admin && (
                          <MenuItem
                            disabled={isSelf || !row.has_second_factor}
                            onSelect={async () => {
                              const title = `Reset the second factor of ${row.username}?`;
                              if (await confirm({ title, action: "Reset" })) reset.mutate(row.id);
                            }}
                          >
                            Reset second factor
                          </MenuItem>
                        )}
                        <MenuLine />
                        <MenuItem
                          danger
                          onSelect={async () => {
                            const title = `Remove ${row.username} from this account?`;
                            if (await confirm({ title, action: "Remove" })) remove.mutate(row.id);
                          }}
                        >
                          Remove
                        </MenuItem>
                      </RowMenu>
                    );
                  },
                },
              ]}
            />
            <Dialog title="Add user" open={isAdding} onOpenChange={setAdding} className="max-w-2xl">
              <AddUser
                path={path}
                grantable={grantable}
                onAdded={(link) => {
                  setAdding(false);
                  setLink(link);
                }}
              />
            </Dialog>
            <Dialog
              title={`Permissions of ${edited?.username ?? ""}`}
              open={!!edited}
              onOpenChange={() => setEdited(undefined)}
            >
              <Permissions grantable={grantable} chosen={chosen} onChange={setChosen} />
              <Button
                variant="primary"
                className="self-end"
                busy={change.isPending}
                onClick={() => edited && change.mutate({ id: edited.id, permissions: chosen })}
              >
                Save
              </Button>
            </Dialog>
            <Dialog title="Link to set a password" open={!!link} onOpenChange={() => setLink(null)}>
              <CopyBox label="Link" text={link ?? ""} rows={3} />
            </Dialog>
          </Card>
        )}
      </Loaded>
    </>
  );
}

export function OwnUsers() {
  const { account } = useSession();
  return (
    <Users
      account={account.id}
      head={(actions) => (
        <PageHead
          title={account.kind === "admin" ? "Administrator access" : "User access"}
          actions={actions}
        />
      )}
    />
  );
}
