import { ApiForm, Row, TextRow } from "@/components/form";
import { PageHead } from "@/components/page";
import { Card } from "@/components/ui/card";
import { api, ApiError } from "@/lib/api";
import { useSession } from "@/lib/session";

export function OwnName() {
  const { user } = useSession();
  return (
    <>
      <PageHead title="Name" />
      <ApiForm values={{ name: user.name }} save={(form) => api.put("/me/name", form)}>
        <Card title="User details">
          <Row label="Username">
            <p className="md:py-3">{user.username}</p>
          </Row>
          <TextRow name="name" label="Full name" required autoComplete="name" />
        </Card>
      </ApiForm>
    </>
  );
}

export function OwnEmail() {
  const { user } = useSession();
  return (
    <>
      <PageHead title="Email address" />
      <ApiForm
        values={{ email: user.email, current_password: "" }}
        save={(form) => api.put("/me/email", form)}
      >
        <Card title="Email address">
          <TextRow
            name="current_password"
            label="Current password"
            type="password"
            required
            autoComplete="current-password"
          />
          <TextRow name="email" label="Email" type="email" required autoComplete="email" />
        </Card>
      </ApiForm>
    </>
  );
}

export function OwnPassword() {
  const { user, features } = useSession();
  const values = { current_password: "", password: "", repeated: "" };
  return (
    <>
      <PageHead title="Password" />
      <ApiForm
        values={values}
        save={async ({ repeated, ...form }) => {
          if (repeated !== form.password) {
            const fields = { repeated: "The passwords do not match" };
            throw new ApiError(422, { message: "Please check the marked fields", fields });
          }
          await api.put("/me/password", form);
        }}
      >
        <Card title="Password">
          <input type="hidden" name="username" autoComplete="username" value={user.username} />
          <TextRow
            name="current_password"
            label="Current password"
            type="password"
            required
            autoComplete="current-password"
          />
          <TextRow
            name="password"
            label={`New password (at least ${features.password_min_length} characters)`}
            type="password"
            required
            autoComplete="new-password"
          />
          <TextRow
            name="repeated"
            label="Repeat password"
            type="password"
            required
            autoComplete="new-password"
          />
        </Card>
      </ApiForm>
    </>
  );
}
