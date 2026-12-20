import { Check, Copy } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";

import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/controls";

type Props = {
  label: string;
  text: string;
  rows?: number;
  /** The text is about to change. */
  disabled?: boolean;
};

/** Something to copy to the clipboard: a tag or a link. */
export function CopyBox({ label, text, rows, disabled }: Props) {
  const [isCopied, setCopied] = useState(false);
  useEffect(() => {
    if (!isCopied) return;
    const timer = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(timer);
  }, [isCopied]);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
    } catch {
      toast.error("The browser does not allow copying");
    }
  };
  return (
    <div>
      <Textarea
        readOnly
        aria-label={label}
        value={text}
        rows={rows ?? Math.min(16, text.split("\n").length + 2)}
        spellCheck={false}
        className="font-mono text-[0.8125rem]"
        onFocus={(event) => event.target.select()}
      />
      <Button size="sm" className="mt-2" disabled={disabled} onClick={() => void copy()}>
        {isCopied ? <Check /> : <Copy />}
        {isCopied ? "Copied" : "Copy to clipboard"}
      </Button>
    </div>
  );
}
