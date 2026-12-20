import { Download } from "lucide-react";

import { Button } from "@/components/ui/button";
import { download, type Params, useChange, withQuery } from "@/lib/api";

/** Saves what a page shows as an Excel file. */
export function ExportButton({ path, params }: { path: string; params: Params }) {
  const save = useChange(() => download(withQuery(path, params)));
  return (
    <Button busy={save.isPending} onClick={() => save.mutate(undefined)}>
      <Download />
      Export to Excel
    </Button>
  );
}
