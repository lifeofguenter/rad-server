import { useMutation, useQueryClient } from "@tanstack/react-query";
import { CircleAlert, CircleCheck } from "lucide-react";
import { Navigate, useNavigate, useParams } from "react-router";

import type { FirstAdministrator } from "@/api/types/FirstAdministrator";
import type { SecondHalf } from "@/api/types/SecondHalf";
import type { Start } from "@/api/types/Start";
import type { SystemCheck } from "@/api/types/SystemCheck";
import { Loading } from "@/components/page";
import { Button } from "@/components/ui/button";
import { Notice } from "@/components/ui/card";
import { Select } from "@/components/ui/controls";
import { api, type ApiError, useApi } from "@/lib/api";
import { browserTimezone } from "@/lib/format";
import { Frame, Labeled, LabeledInput, PasswordInput, problemOf, SecondStep } from "@/pages/login-parts";

/** The first start. Only the link in the log of the server leads further. */
export function Setup() {
  const { code } = useParams();
  const navigate = useNavigate();
  const client = useQueryClient();
  const path = `/setup/${encodeURIComponent(code ?? "")}`;
  const start = useApi<Start>("/start");
  const check = useApi<SystemCheck>(code ? path : null);
  const create = useMutation<SecondHalf, ApiError, FirstAdministrator>({
    mutationFn: (form) => api.post(path, form),
  });
  if (create.data) {
    const leave = () => {
      // There is an administrator now, which the login has to ask about again.
      client.removeQueries({ queryKey: ["/start"] });
      void navigate("/", { replace: true });
    };
    return <SecondStep half={create.data} to="/" onBack={leave} />;
  }
  if (start.data && !start.data.needs_setup) return <Navigate to="/" replace />;
  const error = start.error ?? check.error;
  if (!code || error) {
    return (
      <Frame title="Setup">
        {error && <Notice kind="error">{error.message}</Notice>}
        <Notice kind="info">Open the link in the log of the server</Notice>
      </Frame>
    );
  }
  if (!start.data || !check.data) return <Loading />;
  const { postgres, redis, storage, timezones, password_min_length } = check.data;
  const parts = { Postgres: postgres, Redis: redis, "File storage": storage };
  const problem = problemOf(create.error, "username", "email", "password", "timezone");
  const isWorking = Object.values(parts).every((part) => part === null);
  return (
    <Frame title="Setup">
      <ul aria-label="System check" className="mb-6 divide-y border-y">
        {Object.entries(parts).map(([name, broken]) => (
          <li key={name} className="flex items-start gap-2 py-2.5">
            {broken === null ? (
              <CircleCheck className="mt-0.5 size-4 shrink-0 text-success" aria-hidden />
            ) : (
              <CircleAlert className="mt-0.5 size-4 shrink-0 text-destructive" aria-hidden />
            )}
            <div className="min-w-0">
              <span className="font-semibold">{name}</span>
              <p className={broken === null ? "sr-only" : "text-[0.8125rem] break-words text-destructive"}>
                {broken ?? "Works"}
              </p>
            </div>
          </li>
        ))}
      </ul>
      {!isWorking && (
        <Button className="mb-6 w-full" busy={check.isFetching} onClick={() => void check.refetch()}>
          Check again
        </Button>
      )}
      {problem && <Notice kind="error">{problem}</Notice>}
      <form
        onSubmit={(event) => {
          event.preventDefault();
          const form = new FormData(event.currentTarget);
          create.mutate(Object.fromEntries(form) as FirstAdministrator);
        }}
      >
        <LabeledInput
          label="Username"
          name="username"
          autoComplete="username"
          autoCapitalize="none"
          spellCheck={false}
          autoFocus
        />
        <LabeledInput label="Email address" type="email" name="email" autoComplete="email" />
        <PasswordInput
          label={`Password (at least ${password_min_length} characters)`}
          name="password"
          autoComplete="new-password"
        />
        <Labeled label="Timezone">
          {(id) => (
            <Select id={id} name="timezone" className="w-full" defaultValue={browserTimezone()}>
              {timezones.map((name) => (
                <option key={name}>{name}</option>
              ))}
            </Select>
          )}
        </Labeled>
        <Button type="submit" variant="primary" className="w-full" busy={create.isPending}>
          Create administrator
        </Button>
      </form>
    </Frame>
  );
}
