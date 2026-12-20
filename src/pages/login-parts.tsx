import { useMutation } from "@tanstack/react-query";
import { Eye, EyeOff, KeyRound, Smartphone } from "lucide-react";
import { type ComponentProps, type ReactNode, useId, useState } from "react";
import { toast } from "sonner";

import type { AppSetUp } from "@/api/types/AppSetUp";
import type { Current } from "@/api/types/Current";
import type { Proof } from "@/api/types/Proof";
import type { RecoveryCodes } from "@/api/types/RecoveryCodes";
import type { SecondHalf } from "@/api/types/SecondHalf";
import { CopyBox } from "@/components/copy";
import { Logo } from "@/components/logo";
import { Button } from "@/components/ui/button";
import { Notice } from "@/components/ui/card";
import { Input } from "@/components/ui/controls";
import { ThemeSwitch } from "@/layout/shell";
import { api, type ApiError } from "@/lib/api";
import {
  askForPasskey,
  canUsePasskeys,
  createPasskey,
  type CreationOptions,
  type RequestOptions,
} from "@/lib/passkeys";
import { useSessionChange } from "@/lib/session";

/** A page for somebody who is not logged in. */
export function Frame({ title, children }: { title: string; children: ReactNode }) {
  return (
    <main className="relative flex min-h-dvh items-center justify-center px-4 py-12">
      <title>{title}</title>
      <div className="absolute end-4 top-4">
        <ThemeSwitch />
      </div>
      <div className="w-full max-w-sm rounded-sm border border-t-2 border-t-foreground bg-card p-6 sm:p-8">
        <div className="mb-8 flex justify-center">
          <Logo className="h-8" />
        </div>
        <h1 className="sr-only">{title}</h1>
        {children}
      </div>
    </main>
  );
}

export function Labeled({ label, children }: { label: string; children: (id: string) => ReactNode }) {
  const id = useId();
  return (
    <div className="mb-4">
      <label htmlFor={id} className="mb-1 block font-medium">
        {label}
      </label>
      {children(id)}
    </div>
  );
}

export function LabeledInput({ label, children, ...input }: ComponentProps<"input"> & { label: string }) {
  return (
    <Labeled label={label}>
      {(id) => (
        <div className="relative">
          <Input id={id} required {...input} />
          {children}
        </div>
      )}
    </Labeled>
  );
}

export function PasswordInput(props: ComponentProps<"input"> & { label: string }) {
  const [isShown, setShown] = useState(false);
  return (
    <LabeledInput {...props} type={isShown ? "text" : "password"} className="pe-11">
      <Button
        variant="ghost"
        size="icon"
        className="absolute end-0 top-0"
        aria-label="Show password"
        aria-pressed={isShown}
        onClick={() => setShown(!isShown)}
      >
        {isShown ? <EyeOff /> : <Eye />}
      </Button>
    </LabeledInput>
  );
}

/** What is wrong with one of the fields, or with all of it. */
export function problemOf(error: ApiError | null, ...names: string[]): string | null {
  if (!error) return null;
  const { fields } = error.problem;
  return names.map((name) => fields[name]).find((text) => text) ?? error.message;
}

type CodeFormProps = {
  label: string;
  submit: string;
  busy: boolean;
  onSubmit: (code: string) => void;
} & Pick<ComponentProps<"input">, "inputMode" | "autoComplete">;

export function CodeForm({ label, submit, busy, onSubmit, ...input }: CodeFormProps) {
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit(String(new FormData(event.currentTarget).get("code")));
      }}
    >
      <LabeledInput {...input} label={label} name="code" autoCapitalize="none" spellCheck={false} autoFocus />
      <Button type="submit" variant="primary" className="w-full" busy={busy}>
        {submit}
      </Button>
    </form>
  );
}

/** What to scan with the app, or to type into it. */
export function AppKey({ app }: { app: AppSetUp }) {
  return (
    <div className="mb-4 flex flex-col items-center gap-3">
      <img
        src={`data:image/svg+xml;utf8,${encodeURIComponent(app.qr)}`}
        alt="QR code for the authenticator app"
        className="size-48 rounded-sm border bg-white p-2"
      />
      <output aria-label="Key" className="text-center font-mono text-[0.8125rem] select-all">
        {app.key.match(/.{1,4}/g)?.join(" ")}
      </output>
    </div>
  );
}

export function Codes({ codes }: { codes: string[] }) {
  return (
    <>
      <Notice kind="warning">Recovery codes are shown only once</Notice>
      <CopyBox label="Recovery codes" text={codes.join("\n")} rows={codes.length} />
    </>
  );
}

type SecondStepProps = {
  half: SecondHalf;
  /** Page to go to afterwards, if it is not the one at this address. */
  to?: string;
  /** Begins again with the password. */
  onBack: () => void;
};

/** What comes after the password, wherever it was typed. */
export function SecondStep({ half, to, onBack }: SecondStepProps) {
  const options = {
    to: to === undefined ? undefined : () => to,
    replace: true,
    silent: true,
  };
  // The time for the second step is limited.
  const onError = (error: ApiError) => {
    if (error.status !== 401) return;
    toast.error(error.message);
    onBack();
  };
  return half.is_new ? (
    <FirstFactor half={half} options={options} onError={onError} onBack={onBack} />
  ) : (
    <KnownFactor half={half} options={options} onError={onError} onBack={onBack} />
  );
}

type StepProps = {
  half: SecondHalf;
  options: { to: (() => string) | undefined; replace: boolean; silent: boolean };
  onError: (error: ApiError) => void;
  onBack: () => void;
};

function KnownFactor({ half, options, onError, onBack }: StepProps) {
  const hasPasskey = half.has_passkey && canUsePasskeys(half.passkey_host);
  const [isRecovery, setRecovery] = useState(!hasPasskey && !half.has_app);
  const finish = useSessionChange(async (proof: () => Promise<Proof>) => {
    return api.post<Current>("/session/second-factor", await proof());
  }, options);
  const send = (proof: () => Promise<Proof>) => finish.mutate(proof, { onError });
  const problem = problemOf(finish.error, "code");
  return (
    <Frame title="Second factor">
      <p className="mb-4 text-center font-semibold">{half.username}</p>
      {problem && <Notice kind="error">{problem}</Notice>}
      {!isRecovery && hasPasskey && (
        <Button
          variant={half.has_app ? "default" : "primary"}
          className="mb-4 w-full"
          disabled={finish.isPending}
          onClick={() =>
            send(async () => {
              const asked = await api.post<RequestOptions>("/session/second-factor/passkey");
              return { kind: "passkey", credential: await askForPasskey(asked) };
            })
          }
        >
          <KeyRound />
          Use a passkey
        </Button>
      )}
      {!isRecovery && half.has_app && (
        <CodeForm
          key="app"
          label="Code of the authenticator app"
          submit="Log in"
          inputMode="numeric"
          autoComplete="one-time-code"
          busy={finish.isPending}
          onSubmit={(code) => send(async () => ({ kind: "app", code }))}
        />
      )}
      {isRecovery && (
        <CodeForm
          key="recovery"
          label="Recovery code"
          submit="Log in"
          autoComplete="off"
          busy={finish.isPending}
          onSubmit={(code) => send(async () => ({ kind: "recovery_code", code }))}
        />
      )}
      {(hasPasskey || half.has_app) && (
        <Button
          variant="ghost"
          className="mt-2 w-full"
          onClick={() => {
            finish.reset();
            setRecovery(!isRecovery);
          }}
        >
          {isRecovery ? "Use the second factor" : "Use a recovery code"}
        </Button>
      )}
      <Button variant="ghost" className="mt-2 w-full" onClick={onBack}>
        Back
      </Button>
    </Frame>
  );
}

function FirstFactor({ half, options, onError, onBack }: StepProps) {
  const offer = useMutation<AppSetUp, ApiError>({
    mutationFn: () => api.post("/session/new-factor/app"),
    onError,
  });
  const set = useMutation<RecoveryCodes, ApiError, () => Promise<RecoveryCodes>>({
    mutationFn: (work) => work(),
    onError,
  });
  const finish = useSessionChange(() => api.post<Current>("/session/new-factor"), options);
  const problem = problemOf(offer.error ?? set.error ?? finish.error, "code");
  if (set.data) {
    return (
      <Frame title="Recovery codes">
        {problem && <Notice kind="error">{problem}</Notice>}
        <Codes codes={set.data.codes} />
        <Button
          variant="primary"
          className="mt-4 w-full"
          busy={finish.isPending}
          onClick={() => finish.mutate(undefined, { onError })}
        >
          Continue
        </Button>
      </Frame>
    );
  }
  return (
    <Frame title="Set up a second factor">
      <p className="mb-4 text-center font-semibold">Set up a second factor</p>
      {problem && <Notice kind="error">{problem}</Notice>}
      {offer.data ? (
        <>
          <AppKey app={offer.data} />
          <CodeForm
            label="Code of the authenticator app"
            submit="Set up"
            inputMode="numeric"
            autoComplete="one-time-code"
            busy={set.isPending}
            onSubmit={(code) => set.mutate(() => api.put("/session/new-factor/app", { code }))}
          />
        </>
      ) : (
        <div className="flex flex-col gap-2">
          {canUsePasskeys(half.passkey_host) && (
            <Button
              variant="primary"
              className="w-full"
              busy={set.isPending}
              onClick={() =>
                set.mutate(async () => {
                  const asked = await api.post<CreationOptions>("/session/new-factor/passkey");
                  const credential = await createPasskey(asked);
                  return api.put("/session/new-factor/passkey", { name: "", credential });
                })
              }
            >
              <KeyRound />
              Passkey
            </Button>
          )}
          <Button className="w-full" busy={offer.isPending} onClick={() => offer.mutate()}>
            <Smartphone />
            Authenticator app
          </Button>
        </div>
      )}
      <Button
        variant="ghost"
        className="mt-2 w-full"
        onClick={() => {
          set.reset();
          if (offer.data) offer.reset();
          else onBack();
        }}
      >
        Back
      </Button>
    </Frame>
  );
}
