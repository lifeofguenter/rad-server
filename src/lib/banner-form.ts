import type { BannerForm } from "@/api/types/BannerForm";
import type { BannerKind } from "@/api/types/BannerKind";
import type { Overlay } from "@/api/types/Overlay";
import type { Video } from "@/api/types/Video";

/** Value of `ad_server` that leaves the links of HTML banners alone. */
const KEEP_LINKS = "none";

type VideoValues = Omit<Video, "companion_id" | "overlay"> & {
  companion: string;
  overlay: Overlay["format"];
  title: string;
  description: string;
  call: string;
};

export type BannerValues = Omit<BannerForm, "ad_server" | "width" | "height" | "video"> & {
  track_clicks: boolean;
  width: number | null;
  height: number | null;
  file: File | null;
  video_file: File | null;
  video: VideoValues;
};

const NEW_VIDEO: Video = {
  source: "upload",
  wrapped_url: "",
  file_url: "",
  media_type: "video/mp4",
  alternatives: [],
  duration_seconds: 0,
  bitrate: 400,
  width: 640,
  height: 480,
  click_url: "",
  skip_after_seconds: null,
  impression_urls: [],
  companion_id: null,
  overlay: null,
};

export const isVideo = (kind: BannerKind) => kind === "video_inline" || kind === "video_overlay";

export function toValues({ ad_server, video, width, height, ...form }: BannerForm): BannerValues {
  const { companion_id, overlay, ...rest } = video ?? NEW_VIDEO;
  const text = overlay?.format === "text" ? overlay : { title: "", description: "", call: "" };
  return {
    ...form,
    track_clicks: ad_server !== KEEP_LINKS,
    width: width || null,
    height: height || null,
    file: null,
    video_file: null,
    video: {
      ...rest,
      companion: String(companion_id ?? ""),
      overlay: overlay?.format ?? "text",
      title: text.title,
      description: text.description,
      call: text.call,
    },
  };
}

/** The server drops what does not go with the source. */
function toVideo(values: VideoValues, kind: BannerKind): Video {
  const { companion, overlay: format, title, description, call, ...video } = values;
  const overlay: Overlay = format === "text" ? { format, title, description, call } : { format };
  return {
    ...video,
    companion_id: Number(companion) || null,
    overlay: kind === "video_overlay" ? overlay : null,
  };
}

export function toForm(values: BannerValues, kind: BannerKind): BannerForm {
  const { track_clicks, width, height, file: _, video_file: _video, video, ...form } = values;
  return {
    ...form,
    ad_server: track_clicks ? "" : KEEP_LINKS,
    width: width ?? 0,
    height: height ?? 0,
    video: isVideo(kind) ? toVideo(video, kind) : null,
  };
}

type Files = Pick<BannerValues, "file" | "video_file">;

/** Files go next to the form, as JSON cannot hold them. */
export function toParts(form: object, { file, video_file }: Files): FormData {
  const parts = new FormData();
  parts.set("form", JSON.stringify(form));
  if (file) parts.set("file", file);
  if (video_file) parts.set("video_file", video_file);
  return parts;
}
