import { useState } from "react";

import type { AdvertiserItem } from "@/api/types/AdvertiserItem";
import { Button } from "@/components/ui/button";
import { Combobox } from "@/components/ui/combobox";
import { Dialog, DialogButtons } from "@/components/ui/overlay";
import { api, useApi, useChange } from "@/lib/api";

type Props = { path: string; current: number; open: boolean; onClose: () => void };

/** Moves a campaign or a tracker. */
export function MoveToAdvertiser({ path, current, open, onClose }: Props) {
  const { data = [] } = useApi<AdvertiserItem[]>(open ? "/advertisers" : null);
  const [target, setTarget] = useState<number | null>(null);
  const move = useChange((advertiser_id: number) => api.put(path, { advertiser_id }), {
    done: "Moved",
    onSuccess: onClose,
  });
  return (
    <Dialog title="Move to another advertiser" open={open} onOpenChange={onClose}>
      <Combobox
        label="Advertiser"
        choices={data
          .filter(({ id }) => id !== current)
          .map(({ id, name }) => ({ value: id, label: name }))}
        value={target}
        onChange={setTarget}
      />
      <DialogButtons>
        <Button onClick={onClose}>Cancel</Button>
        <Button
          variant="primary"
          disabled={target === null}
          busy={move.isPending}
          onClick={() => target !== null && move.mutate(target)}
        >
          Move
        </Button>
      </DialogButtons>
    </Dialog>
  );
}
