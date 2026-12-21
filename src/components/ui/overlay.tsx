import { Ellipsis, X } from "lucide-react";
import { AlertDialog, Dialog as DialogPrimitive, DropdownMenu, Popover } from "radix-ui";
import { type ComponentProps, createContext, type ReactNode, use, useCallback, useState } from "react";
import { Link } from "react-router";

import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

const BACKDROP = "fixed inset-0 z-40 bg-overlay";
const WINDOW =
  "fixed top-1/2 left-1/2 z-50 flex max-h-[90dvh] w-[calc(100vw-2rem)] -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-sm border border-input bg-card p-6";
const FLOATING = "z-50 rounded-sm border border-input bg-card p-1.5";

/** What has the focus, or what opened the menu around it, because menus are gone afterwards. */
function focusOrigin(): HTMLElement | null {
  const active = document.activeElement as HTMLElement | null;
  const opener = active?.closest("[role=menu]")?.getAttribute("aria-labelledby");
  return (opener && document.getElementById(opener)) || active;
}

/** Gives the focus back when a window without a trigger of its own closes. */
function useFocusReturn(open: boolean) {
  const [state, setState] = useState(() => ({ open, origin: open ? focusOrigin() : null }));
  if (state.open !== open) setState({ open, origin: open ? focusOrigin() : state.origin });
  return (event: Event) => {
    event.preventDefault();
    if (state.origin?.isConnected) state.origin.focus();
  };
}

type DialogProps = {
  title: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  className?: string;
  children: ReactNode;
};

export function Dialog({ title, open, onOpenChange, className, children }: DialogProps) {
  const returnFocus = useFocusReturn(open);
  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className={BACKDROP} />
        <DialogPrimitive.Content
          className={cn(WINDOW, "max-w-lg", className)}
          aria-describedby={undefined}
          onCloseAutoFocus={returnFocus}
        >
          <div className="flex items-center justify-between gap-4">
            <DialogPrimitive.Title className="font-display text-lg leading-6 font-bold">{title}</DialogPrimitive.Title>
            <DialogPrimitive.Close asChild>
              <Button variant="ghost" size="icon" className="-me-3" aria-label="Close">
                <X />
              </Button>
            </DialogPrimitive.Close>
          </div>
          {children}
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

export function DialogButtons({ children }: { children: ReactNode }) {
  return <div className="flex flex-wrap justify-end gap-2">{children}</div>;
}

type Question = { title: string; detail?: ReactNode; action: string };
type Ask = (question: Question) => Promise<boolean>;

const Confirm = createContext<Ask | null>(null);

/** Asks before something that cannot be undone. */
export function useConfirm(): Ask {
  const ask = use(Confirm);
  if (!ask) throw new Error("ConfirmProvider is missing");
  return ask;
}

export function ConfirmProvider({ children }: { children: ReactNode }) {
  const [open, setOpen] = useState<{ question: Question; answer: (yes: boolean) => void }>();
  const ask = useCallback<Ask>(
    (question) => new Promise((answer) => setOpen({ question, answer })),
    [],
  );
  const returnFocus = useFocusReturn(open !== undefined);
  const answer = (yes: boolean) => {
    open?.answer(yes);
    setOpen(undefined);
  };
  const detail = open?.question.detail;
  return (
    <Confirm value={ask}>
      {children}
      <AlertDialog.Root open={open !== undefined} onOpenChange={(next) => next || answer(false)}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className={BACKDROP} />
          <AlertDialog.Content
            className={cn(WINDOW, "max-w-md")}
            // The detail is read out with the title, as it may be a warning.
            {...(!detail && { "aria-describedby": undefined })}
            onCloseAutoFocus={returnFocus}
          >
            <AlertDialog.Title className="font-display text-lg leading-6 font-bold">
              {open?.question.title}
            </AlertDialog.Title>
            {detail && (
              <AlertDialog.Description asChild>
                <div className="text-sm">{detail}</div>
              </AlertDialog.Description>
            )}
            <DialogButtons>
              <AlertDialog.Cancel asChild>
                <Button>Cancel</Button>
              </AlertDialog.Cancel>
              <Button variant="destructive" onClick={() => answer(true)}>
                {open?.question.action}
              </Button>
            </DialogButtons>
          </AlertDialog.Content>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </Confirm>
  );
}

type MenuProps = { trigger: ReactNode; children: ReactNode; align?: "start" | "end" };

export function Menu({ trigger, children, align = "end" }: MenuProps) {
  return (
    <DropdownMenu.Root>
      <DropdownMenu.Trigger asChild>{trigger}</DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          align={align}
          sideOffset={4}
          className={cn(FLOATING, "max-h-[70dvh] min-w-56 overflow-y-auto")}
        >
          {children}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

export function MenuItem({
  className,
  danger,
  ...props
}: ComponentProps<typeof DropdownMenu.Item> & { danger?: boolean }) {
  return (
    <DropdownMenu.Item
      {...props}
      className={cn(
        "flex cursor-pointer items-center gap-2 rounded-sm px-3 py-2 outline-none data-[disabled]:opacity-50 data-[highlighted]:bg-foreground/8 [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:opacity-70",
        danger && "text-destructive",
        className,
      )}
    />
  );
}

/** What can be done with a row of a list. */
export function RowMenu({ name, children }: { name: string; children: ReactNode }) {
  return (
    <Menu
      trigger={
        <Button
          variant="ghost"
          size="icon"
          className="text-secondary-foreground"
          aria-label={`More actions for ${name}`}
        >
          <Ellipsis />
        </Button>
      }
    >
      {children}
    </Menu>
  );
}

export function MenuLink({ to, children }: { to: string; children: ReactNode }) {
  return (
    <MenuItem asChild>
      <Link to={to}>{children}</Link>
    </MenuItem>
  );
}

export function MenuLine() {
  return <DropdownMenu.Separator className="my-1 h-px bg-border" />;
}

type PanelProps = MenuProps & {
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  className?: string;
};

export function Panel({ trigger, children, align = "start", open, onOpenChange, className }: PanelProps) {
  return (
    <Popover.Root open={open} onOpenChange={onOpenChange}>
      <Popover.Trigger asChild>{trigger}</Popover.Trigger>
      <Popover.Portal>
        <Popover.Content align={align} sideOffset={4} className={cn(FLOATING, className)}>
          {children}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
