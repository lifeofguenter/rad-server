import { Dialog } from "@/components/ui/overlay";
import { withQuery } from "@/lib/api";

type PreviewProps = { id: number; name: string; width: number; height: number; version?: number };

/** Shows the ad in a page of its own, which cannot touch this one. */
export function Preview({ id, name, width, height, version = 0 }: PreviewProps) {
  return (
    <iframe
      title={`Preview of ${name}`}
      src={withQuery(`/api/banners/${id}/preview`, { version: version || undefined })}
      // Even without the server's header. Links of the ad open in a window of their own.
      sandbox="allow-scripts allow-popups allow-popups-to-escape-sandbox"
      style={{ width: width || "100%", height: height || 250 }}
      className="block max-w-full border bg-canvas"
    />
  );
}

type DialogProps = { banner?: PreviewProps; onClose: () => void };

export function PreviewDialog({ banner, onClose }: DialogProps) {
  return (
    <Dialog
      title={banner?.name ?? ""}
      open={!!banner}
      onOpenChange={onClose}
      className="w-auto max-w-[calc(100vw-2rem)] min-w-72"
    >
      {banner && <Preview {...banner} />}
    </Dialog>
  );
}
