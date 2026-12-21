import { render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import { type ReactNode, useState } from "react";
import { createMemoryRouter, RouterProvider } from "react-router";
import { describe, expect, test, vi } from "vitest";

import { Button } from "@/components/ui/button";
import { ConfirmProvider, Dialog, MenuItem, MenuLine, MenuLink, RowMenu, useConfirm } from "@/components/ui/overlay";

/** Asks before it deletes, and shows the answer. */
function Deleting({ detail }: { detail?: ReactNode }) {
  const confirm = useConfirm();
  const [answer, setAnswer] = useState("");
  return (
    <>
      <Button
        onClick={() =>
          void confirm({ title: "Delete zone?", detail, action: "Delete" }).then((yes) => setAnswer(yes ? "yes" : "no"))
        }
      >
        Delete zone
      </Button>
      <output aria-label="Answer">{answer}</output>
    </>
  );
}

const answer = () => screen.getByRole("status", { name: "Answer" });

describe("asking before something is done", () => {
  test("needs a place to ask", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    expect(() => renderHook(() => useConfirm())).toThrow("ConfirmProvider is missing");
  });

  test("is a yes only for the action itself, and the focus goes back afterwards", async () => {
    const user = userEvent.setup();
    render(
      <ConfirmProvider>
        <Deleting detail="Campaigns that have not ended and are linked: 2" />
      </ConfirmProvider>,
    );
    const button = screen.getByRole("button", { name: "Delete zone" });
    await user.click(button);
    const dialog = await screen.findByRole("alertdialog", { name: "Delete zone?" });
    // Read out together with the title.
    expect(dialog).toHaveAccessibleDescription("Campaigns that have not ended and are linked: 2");
    await user.click(within(dialog).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(answer()).toHaveTextContent("yes"));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
    expect(button).toHaveFocus();

    await user.click(button);
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(answer()).toHaveTextContent("no"));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
  });

  test("is a no when somebody leaves it with the keyboard", async () => {
    const user = userEvent.setup();
    render(
      <ConfirmProvider>
        <Deleting />
      </ConfirmProvider>,
    );
    await user.click(screen.getByRole("button", { name: "Delete zone" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Delete zone?" });
    expect(dialog).not.toHaveAttribute("aria-describedby");
    expect(within(dialog).getAllByRole("button").map(({ textContent }) => textContent)).toEqual(["Cancel", "Delete"]);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(answer()).toHaveTextContent("no"));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
  });
});

describe("a dialog", () => {
  test("that is open from the start gives the focus back to what had it before", async () => {
    const user = userEvent.setup();
    function Rename() {
      const [open, setOpen] = useState(true);
      return (
        <Dialog title="Rename" open={open} onOpenChange={setOpen}>
          <p>New name</p>
        </Dialog>
      );
    }
    const page = (isShown: boolean) => (
      <>
        <input aria-label="Name" />
        {isShown && <Rename />}
      </>
    );
    const { rerender } = render(page(false));
    screen.getByRole("textbox", { name: "Name" }).focus();
    rerender(page(true));
    expect(await screen.findByRole("dialog", { name: "Rename" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveFocus();
  });

  test("whose opener is gone leaves the focus alone", async () => {
    const user = userEvent.setup();
    function Page() {
      const [open, setOpen] = useState(false);
      return (
        <>
          {!open && <Button onClick={() => setOpen(true)}>Rename</Button>}
          <Dialog title="Rename zone" open={open} onOpenChange={setOpen}>
            <p>New name</p>
          </Dialog>
        </>
      );
    }
    render(<Page />);
    await user.click(screen.getByRole("button", { name: "Rename" }));
    await user.click(await screen.findByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByRole("button", { name: "Rename" })).not.toHaveFocus();
  });

  test("opened from a menu gives the focus to the button of the menu", async () => {
    const user = userEvent.setup();
    function Row() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <RowMenu name="Top">
            <MenuItem onSelect={() => setOpen(true)}>Rename</MenuItem>
            <MenuLine />
            <MenuItem danger>Delete</MenuItem>
          </RowMenu>
          <Dialog title="Rename zone" open={open} onOpenChange={setOpen}>
            <p>New name</p>
          </Dialog>
        </>
      );
    }
    render(<Row />);
    await user.click(screen.getByRole("button", { name: "More actions for Top" }));
    expect(screen.getByRole("separator")).toBeInTheDocument();
    await user.click(await screen.findByRole("menuitem", { name: "Rename" }));
    expect(await screen.findByRole("dialog", { name: "Rename zone" })).toBeVisible();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByRole("button", { name: "More actions for Top" })).toHaveFocus();
  });
});

describe("a menu", () => {
  test("leads to other pages", async () => {
    const user = userEvent.setup();
    const router = createMemoryRouter([
      {
        path: "*",
        element: (
          <RowMenu name="Top">
            <MenuLink to="/zones/1/links">Linked banners</MenuLink>
          </RowMenu>
        ),
      },
    ]);
    render(<RouterProvider router={router} />);
    await user.click(screen.getByRole("button", { name: "More actions for Top" }));
    await user.click(await screen.findByRole("menuitem", { name: "Linked banners" }));
    expect(router.state.location.pathname).toBe("/zones/1/links");
  });
});
