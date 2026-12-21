import { defaultScheduler, notifyManager, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { type ReactNode, useState } from "react";
import { createMemoryRouter, MemoryRouter, RouterProvider } from "react-router";
import { Toaster } from "sonner";
import { describe, expect, onTestFinished, test, vi } from "vitest";

import {
  ApiForm,
  AreaRow,
  CapFields,
  CheckRow,
  DateRow,
  FileRow,
  LinesRow,
  NumberField,
  NumberRow,
  RadioRow,
  Row,
  SelectRow,
  TextRow,
} from "@/components/form";
import { Button } from "@/components/ui/button";
import { api, ApiError, createQueryClient, useApi } from "@/lib/api";
import { SessionProvider } from "@/lib/session";
import { answer, MANAGER } from "@/test/app";

function show(ui: ReactNode) {
  const user = userEvent.setup();
  render(
    <QueryClientProvider client={createQueryClient()}>
      <SessionProvider current={MANAGER}>
        <MemoryRouter>{ui}</MemoryRouter>
      </SessionProvider>
      <Toaster />
    </QueryClientProvider>,
  );
  return user;
}

const problem = (fields: Record<string, string>) =>
  new ApiError(422, { message: "Please check the marked fields", fields });

/** A promise that is kept or broken by the test. */
function later<T>() {
  let keep = (_: T) => {};
  const promise = new Promise<T>((resolve) => (keep = resolve));
  return { promise, keep };
}

const VALUES = {
  name: "Top",
  code: "",
  limits: { weight: 1 },
  target: null as number | null,
  kind: "banner",
  delivery: "local",
  active: false,
  ends_on: null as string | null,
  hosts: ["ads.example"],
  image: null as File | null,
  total_cap: 0,
  session_cap: 3,
  block_seconds: null as number | null,
  comments: "",
};

const OPTIONS = [
  ["banner", "Banner"],
  ["text", "Text ad"],
] as const;

function Fields() {
  return (
    <>
      <TextRow name="name" label="Name" required suffix="pixels wide" autoFocus />
      <AreaRow name="code" label="Code" code rows={3} />
      <AreaRow name="comments" label="Comments" />
      <NumberRow name="limits.weight" label="Weight" min={1} />
      <NumberRow name="target" label="Target" optional />
      <SelectRow name="kind" label="Kind" options={OPTIONS} />
      <RadioRow name="delivery" label={<b>Delivery</b>} options={[["local", "Local"], ["remote", "Remote"]]} />
      <CheckRow name="active" label="Active" />
      <DateRow name="ends_on" label="Ends on" />
      <LinesRow name="hosts" label="Hosts" />
      <FileRow name="image" label="Image" accept="image/png" />
      <CapFields>
        <Row label="">
          <p>Counted per viewer</p>
        </Row>
      </CapFields>
    </>
  );
}

describe("a form", () => {
  test("sends every kind of field as the server expects it, and says that it is saved", async () => {
    const save = vi.fn((_: typeof VALUES) => Promise.resolve());
    const onSaved = vi.fn();
    const user = show(
      <ApiForm values={VALUES} save={save} onSaved={onSaved}>
        <Fields />
      </ApiForm>,
    );
    const name = screen.getByRole("textbox", { name: /^Name/ });
    expect(name).toHaveFocus();
    expect(name).toBeRequired();
    expect(screen.getByText("pixels wide")).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Code" })).toHaveAttribute("spellcheck", "false");
    expect(screen.getByRole("textbox", { name: "Comments" })).toHaveAttribute("spellcheck", "true");
    expect(screen.getByRole("radiogroup", { name: "delivery" })).toBeVisible();
    expect(screen.getByText("Counted per viewer")).toBeVisible();

    await user.type(name, " 2");
    await user.type(screen.getByRole("textbox", { name: "Code" }), "<b>ad</b>");
    await user.clear(screen.getByRole("textbox", { name: "Weight" }));
    await user.type(screen.getByRole("textbox", { name: "Target" }), "2,000");
    await user.selectOptions(screen.getByRole("combobox", { name: "Kind" }), "Text ad");
    await user.click(screen.getByRole("radio", { name: "Remote" }));
    await user.click(screen.getByRole("checkbox", { name: "Active" }));
    await user.type(screen.getByRole("textbox", { name: "Ends on" }), "2027-01-31");
    await user.type(screen.getByRole("textbox", { name: "Hosts" }), "{Enter}news.example");
    const image = new File(["png"], "logo.png", { type: "image/png" });
    await user.upload(screen.getByLabelText("Image"), image);
    const reset = within(screen.getByRole("group", { name: "Reset view counters after" }));
    await user.type(reset.getByRole("textbox", { name: "hours" }), "1");
    await user.clear(reset.getByRole("textbox", { name: "minutes" }));
    await user.type(reset.getByRole("textbox", { name: "minutes" }), "2");
    await user.type(reset.getByRole("textbox", { name: "seconds" }), "3");
    await user.click(screen.getByRole("button", { name: "Save changes" }));

    expect(await screen.findByText("Saved")).toBeVisible();
    const expected = {
      ...VALUES,
      name: "Top 2",
      code: "<b>ad</b>",
      limits: { weight: 1 },
      target: 2000,
      kind: "text",
      delivery: "remote",
      active: true,
      ends_on: "2027-01-31",
      hosts: ["ads.example", "news.example"],
      image,
      block_seconds: 3723,
    };
    expect(save).toHaveBeenCalledWith(expected);
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith(undefined, expected));
  });

  test("a file that is taken away again is none", async () => {
    const save = vi.fn((_: typeof VALUES) => Promise.resolve());
    const user = show(
      <ApiForm values={VALUES} save={save} done="">
        <FileRow name="image" label="Image" accept="image/png" required />
      </ApiForm>,
    );
    const input = screen.getByLabelText(/^Image/);
    expect(input).toBeRequired();
    await user.upload(input, new File(["png"], "logo.png", { type: "image/png" }));
    await user.upload(input, []);
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith({ ...VALUES, image: null }));
    expect(screen.queryByText("Saved")).not.toBeInTheDocument();
  });

  test("shows problems at their fields, gives the first the focus, and lists the others above", async () => {
    const save = vi.fn(
      (_: typeof VALUES): Promise<void> =>
        Promise.reject(problem({ weight: "Too heavy", active: "Not now", zone_id: "Not found", name: "Taken" })),
    );
    const user = show(
      <ApiForm values={VALUES} save={save}>
        <Fields />
      </ApiForm>,
    );
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    const alert = await screen.findByRole("alert");
    expect([...alert.querySelectorAll("p")].map(({ textContent }) => textContent)).toEqual([
      "Please check the marked fields",
      "zone id: Not found",
    ]);
    const name = screen.getByRole("textbox", { name: /^Name/ });
    await waitFor(() => expect(name).toHaveFocus());
    expect(name).toHaveAccessibleDescription("Taken");
    expect(screen.getByRole("textbox", { name: "Weight" })).toHaveAccessibleDescription("Too heavy");
    expect(screen.getByRole("checkbox", { name: "Active" })).toHaveAccessibleDescription("Not now");

    save.mockResolvedValue(undefined);
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
  });

  test("shows what the server made of what was saved", async () => {
    let zone = { name: "Top" };
    answer({
      "GET /zones/1": () => zone,
      "PUT /zones/1": ({ body }) => {
        zone = { name: (body as typeof zone).name.trim() };
        return null;
      },
    });
    function ZoneForm() {
      const { data } = useApi<typeof zone>("/zones/1");
      if (!data) return null;
      return (
        <ApiForm values={data} save={(form) => api.put("/zones/1", form)}>
          <TextRow name="name" label="Name" />
        </ApiForm>
      );
    }
    const user = show(<ZoneForm />);
    const name = await screen.findByRole("textbox", { name: "Name" });
    await user.type(name, " 2  ");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(name).toHaveValue("Top 2"));
  });

  test("can be saved again only once it has what the server made of the last save", async () => {
    // TanStack tells React about new answers in a batch of its own, which may come after the save.
    notifyManager.setScheduler((callback) => setTimeout(callback, 30));
    onTestFinished(() => notifyManager.setScheduler(defaultScheduler));
    let zone = { id: null as number | null, name: "Top" };
    const sent = answer({
      "GET /zone": () => zone,
      "PUT /zone": ({ body }) => {
        zone = { ...(body as typeof zone), id: 7 };
        return null;
      },
    });
    function ZoneForm() {
      const { data } = useApi<typeof zone>("/zone");
      if (!data) return null;
      return (
        <ApiForm values={data} save={(form) => api.put("/zone", form)}>
          <TextRow name="name" label="Name" />
        </ApiForm>
      );
    }
    const user = show(<ZoneForm />);
    const save = await screen.findByRole("button", { name: "Save changes" });
    await user.click(save);
    expect(await screen.findByText("Saved")).toBeVisible();
    await waitFor(() => expect(save).toBeEnabled());
    await user.click(save);
    const saves = () => sent.filter(({ method }) => method === "PUT").map(({ body }) => body);
    await waitFor(() => expect(saves()).toHaveLength(2));
    // Without the id a second zone would be made.
    expect(saves()[1]).toEqual({ id: 7, name: "Top" });
  });

  test("keeps what is typed while it saves, as it is still to be saved", async () => {
    const saving = later<void>();
    const save = vi.fn(() => saving.promise);
    const user = show(
      <ApiForm
        values={{ name: "Top", comments: "" }}
        save={save}
        cancel={(isDirty) => (isDirty ? <Button>Discard changes</Button> : <Button>Back</Button>)}
      >
        <TextRow name="name" label="Name" />
        <AreaRow name="comments" label="Comments" />
      </ApiForm>,
    );
    expect(screen.getByRole("button", { name: "Back" })).toBeVisible();
    await user.type(screen.getByRole("textbox", { name: "Name" }), " 2");
    expect(screen.getByRole("button", { name: "Discard changes" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    expect(screen.getByRole("button", { name: "Save changes" })).toBeDisabled();
    await user.type(screen.getByRole("textbox", { name: "Name" }), " and 3");
    saving.keep();
    expect(await screen.findByText("Saved")).toBeVisible();
    expect(save).toHaveBeenCalledWith({ name: "Top 2", comments: "" });
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("Top 2 and 3");
    expect(screen.getByRole("button", { name: "Discard changes" })).toBeVisible();
  });

  test("forgets passwords and files once they are saved, unless they were changed meanwhile", async () => {
    let finish = () => {};
    const values = { name: "Top", password: "", secret: "", image: null as File | null };
    const save = vi.fn((_: typeof values) => new Promise<void>((resolve) => (finish = resolve)));
    const user = show(
      <ApiForm values={values} save={save}>
        <TextRow name="name" label="Name" />
        <TextRow name="password" label="Password" type="password" />
        <TextRow name="secret" label="Secret" type="password" />
        <FileRow name="image" label="Image" accept="image/png" />
      </ApiForm>,
    );
    const image = new File(["png"], "logo.png", { type: "image/png" });
    await user.type(screen.getByLabelText("Password"), "old");
    await user.type(screen.getByLabelText("Secret"), "key");
    await user.upload(screen.getByLabelText("Image"), image);
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(save).toHaveBeenCalledOnce());
    await user.type(screen.getByLabelText("Secret"), " 2");
    finish();
    expect(await screen.findByText("Saved")).toBeVisible();
    expect(save).toHaveBeenCalledWith({ ...values, password: "old", secret: "key", image });
    expect(screen.getByLabelText("Password")).toHaveValue("");
    expect(screen.getByLabelText("Secret")).toHaveValue("key 2");
    expect(screen.getByLabelText<HTMLInputElement>("Image").files).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(save).toHaveBeenCalledTimes(2));
    finish();
    await waitFor(() => expect(save).toHaveBeenLastCalledWith({ ...values, secret: "key 2" }));
  });

  test("takes over what was changed elsewhere, but keeps what was changed here", async () => {
    let zone = { name: "Top", width: 468, limits: { weight: 1 }, hosts: ["ads.example"] };
    answer({ "GET /zones/1": () => zone });
    function ZoneForm() {
      const { data, refetch } = useApi<typeof zone>("/zones/1");
      if (!data) return null;
      return (
        <>
          <Button onClick={() => void refetch()}>Load again</Button>
          <ApiForm values={data} save={() => Promise.resolve()}>
            <TextRow name="name" label="Name" />
            <NumberRow name="width" label="Width" />
            <NumberRow name="limits.weight" label="Weight" />
            <LinesRow name="hosts" label="Hosts" />
          </ApiForm>
        </>
      );
    }
    const user = show(<ZoneForm />);
    await user.type(await screen.findByRole("textbox", { name: "Name" }), " 2");
    await user.type(screen.getByRole("textbox", { name: "Weight" }), "0");
    await user.type(screen.getByRole("textbox", { name: "Hosts" }), "{Enter}news.example");
    zone = { ...zone, name: "Top", width: 300 };
    await user.click(screen.getByRole("button", { name: "Load again" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Width" })).toHaveValue("300"));
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveValue("Top 2");
    expect(screen.getByRole("textbox", { name: "Weight" })).toHaveValue("10");
    expect(screen.getByRole("textbox", { name: "Hosts" })).toHaveValue("ads.example\nnews.example");
  });

  test("shows the error page when the save goes wrong in another way than the server answers", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const bug = new TypeError("Cannot read the form");
    const form = (
      <ApiForm values={{ name: "Top" }} save={() => Promise.reject(bug)}>
        <TextRow name="name" label="Name" />
      </ApiForm>
    );
    const broken = <p>This page could not be shown</p>;
    const router = createMemoryRouter([{ path: "/", element: form, errorElement: broken }]);
    const user = userEvent.setup();
    render(
      <QueryClientProvider client={createQueryClient()}>
        <RouterProvider router={router} />
      </QueryClientProvider>,
    );
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("This page could not be shown")).toBeVisible();
    expect(logged.mock.calls.flat(), "the error is logged").toContain(bug);
  });

  test("goes on after a save only from where it was saved, while it is shown", async () => {
    let finish = () => {};
    const save = vi.fn(() => new Promise<void>((resolve) => (finish = resolve)));
    const onSaved = vi.fn();
    const form = (
      <ApiForm values={{ name: "Top" }} save={save} onSaved={onSaved}>
        <TextRow name="name" label="Name" />
      </ApiForm>
    );
    const router = createMemoryRouter([{ path: "/zones/:id", element: form }], { initialEntries: ["/zones/1"] });
    const user = userEvent.setup();
    render(
      <QueryClientProvider client={createQueryClient()}>
        <RouterProvider router={router} />
        <Toaster />
      </QueryClientProvider>,
    );
    const button = screen.getByRole("button", { name: "Save changes" });
    await user.click(button);
    await waitFor(() => expect(save).toHaveBeenCalledOnce());
    // Another zone, on a page of the same kind.
    await act(() => router.navigate("/zones/2"));
    finish();
    expect(await screen.findByText("Saved")).toBeVisible();
    await waitFor(() => expect(button).not.toHaveAttribute("aria-busy"));
    expect(onSaved).not.toHaveBeenCalled();
    await user.click(button);
    await waitFor(() => expect(save).toHaveBeenCalledTimes(2));
    finish();
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
  });

  test("that cannot be changed has nothing to save", () => {
    show(
      <ApiForm values={{ name: "Top" }} save={() => Promise.resolve()} disabled cancel={<Button>Back</Button>}>
        {(form) => <TextRow name="name" label={`Name of ${form.getValues("name")}`} />}
      </ApiForm>,
    );
    expect(screen.getByRole("textbox", { name: "Name of Top" })).toBeDisabled();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  test("with a cancel button shows it next to the one that saves", () => {
    show(
      <ApiForm
        values={{ name: "Top", position: "top" }}
        save={() => Promise.resolve()}
        submit="Add zone"
        cancel={<Button>Back</Button>}
      >
        <SelectRow name="name" label="Name" options={[["Top", "Top"]]} disabled />
        <RadioRow name="position" label="Position" options={[["top", "Top"]]} />
      </ApiForm>,
    );
    expect(screen.getAllByRole("button").map(({ textContent }) => textContent)).toEqual(["Back", "Add zone"]);
    expect(screen.getByRole("combobox", { name: "Name" })).toBeDisabled();
    expect(within(screen.getByRole("radiogroup", { name: "Position" })).getByRole("radio", { name: "Top" })).toBeChecked();
  });

  test("shows a choice once its option comes, and none where nothing is chosen", async () => {
    function Later() {
      const [isLoaded, setLoaded] = useState(false);
      return (
        <>
          <SelectRow name="kind" label="Kind" options={[["", "None"], ...(isLoaded ? OPTIONS : [])]} />
          <SelectRow name="other" label="Other" options={[["", "None"], ...OPTIONS]} />
          <button type="button" onClick={() => setLoaded(true)}>
            Load
          </button>
        </>
      );
    }
    const user = show(
      <ApiForm values={{ kind: "text", other: null }} save={() => Promise.resolve()}>
        <Later />
      </ApiForm>,
    );
    const kind = screen.getByRole("combobox", { name: "Kind" });
    expect(kind).toHaveDisplayValue("None");
    await user.click(screen.getByRole("button", { name: "Load" }));
    expect(kind).toHaveDisplayValue("Text ad");
    expect(screen.getByRole("combobox", { name: "Other" })).toHaveDisplayValue("None");
  });
});

describe("a number without a row", () => {
  test("is named by its label and shows its problem", async () => {
    const save = vi.fn((_: { share: number | null }) => Promise.reject(problem({ share: "At most 100" })));
    const user = show(
      <ApiForm values={{ share: null }} save={save}>
        <NumberField name="share" label="Share" max={100} decimals={1} />
      </ApiForm>,
    );
    const share = screen.getByRole("textbox", { name: "Share" });
    await user.type(share, "250");
    expect(share).toHaveValue("100");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    expect(save).toHaveBeenCalledWith({ share: 100 });
    await waitFor(() => expect(share).toHaveAccessibleDescription("At most 100"));
  });
});
