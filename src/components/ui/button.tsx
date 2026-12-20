import { cva, type VariantProps } from "class-variance-authority";
import { LoaderCircle } from "lucide-react";
import { Slot } from "radix-ui";
import type { ComponentProps } from "react";

import { cn } from "@/lib/utils";

const styles = cva(
  "inline-flex shrink-0 items-center justify-center gap-2 rounded-sm border font-semibold whitespace-nowrap select-none disabled:pointer-events-none disabled:opacity-50 aria-disabled:pointer-events-none aria-disabled:opacity-50 [&_svg]:size-4 [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        default: "border-input hover:border-foreground hover:bg-foreground/8",
        primary:
          "border-transparent bg-primary text-primary-foreground hover:bg-foreground hover:text-background",
        destructive:
          "border-transparent bg-destructive text-destructive-foreground hover:bg-foreground hover:text-background",
        ghost: "border-transparent hover:bg-foreground/8",
        /** Looks like a link, next to other text. */
        link: "border-transparent text-primary hover:text-foreground",
      },
      size: {
        default: "h-11 px-4.5",
        sm: "h-9 px-3",
        icon: "size-11",
        "icon-sm": "size-8",
      },
    },
    defaultVariants: { variant: "default", size: "default" },
  },
);

type Props = ComponentProps<"button"> &
  VariantProps<typeof styles> & { asChild?: boolean; busy?: boolean };

export function Button({ className, variant, size, asChild, busy, children, ...props }: Props) {
  const classes = cn(styles({ variant, size }), className);
  if (asChild) {
    return (
      <Slot.Root className={classes} {...props}>
        {children}
      </Slot.Root>
    );
  }
  return (
    <button
      type="button"
      {...props}
      className={classes}
      disabled={busy || props.disabled}
      aria-busy={busy || undefined}
    >
      {busy && <LoaderCircle className="animate-spin" aria-hidden />}
      {children}
    </button>
  );
}
