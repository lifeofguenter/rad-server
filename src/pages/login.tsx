import { useMutation } from "@tanstack/react-query";
import { KeyRound } from "lucide-react";
import { useState } from "react";
import { Navigate, useNavigate, useParams } from "react-router";
import { toast } from "sonner";

import type { Current } from "@/api/types/Current";
import type { PasswordLink } from "@/api/types/PasswordLink";
import type { SecondHalf } from "@/api/types/SecondHalf";
import type { Start } from "@/api/types/Start";
import { Loading } from "@/components/page";
import { Button } from "@/components/ui/button";
import { Notice } from "@/components/ui/card";
import { api, type ApiError, SESSION, useApi } from "@/lib/api";
import { askForPasskey, canUsePasskeys, type RequestOptions } from "@/lib/passkeys";
import { useSessionChange } from "@/lib/session";
import { Frame, LabeledInput, PasswordInput, problemOf, SecondStep } from "@/pages/login-parts";

export function Login() {
  const [isForgotten, setForgotten] = useState(false);
  const { data: start } = useApi<Start>("/start");
  const login = useMutation<SecondHalf, ApiError, FormData>({
    mutationFn: (form) => api.post(SESSION, Object.fromEntries(form)),
  });
  const passkey = useSessionChange(
    async () => {
      const asked = await api.post<RequestOptions>("/session/passkey");
      const credential = await askForPasskey(asked);
      return api.put<Current>("/session/passkey", { credential });
    },
    { silent: true },
  );
  if (start?.needs_setup) return <Navigate to="/setup" replace />;
  if (isForgotten) return <ForgottenPassword onBack={() => setForgotten(false)} />;
  if (login.data) return <SecondStep half={login.data} onBack={login.reset} />;
  const problem = problemOf(login.error ?? passkey.error, "username", "password");
  return (
    <Frame title="Log in">
      {problem && <Notice kind="error">{problem}</Notice>}
      <form
        onSubmit={(event) => {
          event.preventDefault();
          passkey.reset();
          login.mutate(new FormData(event.currentTarget));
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
        <PasswordInput label="Password" name="password" autoComplete="current-password" />
        <Button type="submit" variant="primary" className="w-full" busy={login.isPending}>
          Log in
        </Button>
      </form>
      {canUsePasskeys(start?.passkey_host) && (
        <Button
          className="mt-2 w-full"
          busy={passkey.isPending}
          onClick={() => {
            login.reset();
            passkey.mutate();
          }}
        >
          <KeyRound />
          Log in with a passkey
        </Button>
      )}
      <Button variant="ghost" className="mt-2 w-full" onClick={() => setForgotten(true)}>
        Forgot password
      </Button>
    </Frame>
  );
}

function ForgottenPassword({ onBack }: { onBack: () => void }) {
  const forgot = useMutation<void, ApiError, FormData>({
    mutationFn: (form) => api.post("/password-links", Object.fromEntries(form)),
  });
  const problem = problemOf(forgot.error, "email");
  return (
    <Frame title="Forgot password">
      {problem && <Notice kind="error">{problem}</Notice>}
      {forgot.isSuccess ? (
        <Notice kind="success">If there is a user with this address, an email is on its way.</Notice>
      ) : (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            forgot.mutate(new FormData(event.currentTarget));
          }}
        >
          <LabeledInput label="Email address" type="email" name="email" autoComplete="email" autoFocus />
          <Button type="submit" variant="primary" className="w-full" busy={forgot.isPending}>
            Send
          </Button>
        </form>
      )}
      <Button variant="ghost" className="mt-2 w-full" onClick={onBack}>
        Back
      </Button>
    </Frame>
  );
}

/** Where the links in emails lead to set a password. */
export function NewPassword() {
  const { token = "" } = useParams();
  const navigate = useNavigate();
  const path = `/password-links/${encodeURIComponent(token)}`;
  const link = useApi<PasswordLink>(path);
  const [mismatch, setMismatch] = useState(false);
  const save = useMutation<SecondHalf, ApiError, string>({
    mutationFn: (password) => api.put(path, { password }),
    onSuccess: () => void toast.success("The password is set"),
  });
  const leave = () => void navigate("/", { replace: true });
  if (save.data) return <SecondStep half={save.data} to="/" onBack={leave} />;
  if (link.error) {
    return (
      <Frame title="Password">
        <Notice kind="error">This link is no longer valid.</Notice>
        <Button className="w-full" onClick={leave}>
          Log in
        </Button>
      </Frame>
    );
  }
  if (!link.data) return <Loading />;
  const problem = mismatch ? "The passwords do not match" : problemOf(save.error, "password");
  return (
    <Frame title={link.data.is_new ? "Set a password" : "Change the password"}>
      <p className="mb-4 text-center font-semibold">{link.data.username}</p>
      {problem && <Notice kind="error">{problem}</Notice>}
      <form
        onSubmit={(event) => {
          event.preventDefault();
          const form = new FormData(event.currentTarget);
          const isSame = form.get("password") === form.get("repeated");
          setMismatch(!isSame);
          if (isSame) save.mutate(String(form.get("password")));
        }}
      >
        <input type="hidden" name="username" autoComplete="username" value={link.data.username} />
        <PasswordInput
          label={`New password (at least ${link.data.min_length} characters)`}
          name="password"
          autoComplete="new-password"
          autoFocus
        />
        <PasswordInput label="Repeat password" name="repeated" autoComplete="new-password" />
        <Button type="submit" variant="primary" className="w-full" busy={save.isPending}>
          Save
        </Button>
      </form>
    </Frame>
  );
}
