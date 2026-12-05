<script lang="ts" module>
  // Platform icon families: Fluent UI System Icons on Windows (Microsoft's own, MIT),
  // Lucide on macOS and Linux (ISC; close to SF Symbols / Adwaita symbolic outlines).
  import { platform } from "../lib/format";
  import fPhotos from "@fluentui/svg-icons/icons/image_multiple_20_regular.svg?raw";
  import fVideos from "@fluentui/svg-icons/icons/video_clip_20_regular.svg?raw";
  import fCard from "@fluentui/svg-icons/icons/camera_20_regular.svg?raw";
  import fTidy from "@fluentui/svg-icons/icons/broom_20_regular.svg?raw";
  import fSettings from "@fluentui/svg-icons/icons/settings_20_regular.svg?raw";
  import fBack from "@fluentui/svg-icons/icons/arrow_left_20_regular.svg?raw";
  import fClose from "@fluentui/svg-icons/icons/dismiss_20_regular.svg?raw";
  import fFilm from "@fluentui/svg-icons/icons/filmstrip_20_regular.svg?raw";
  import fFolder from "@fluentui/svg-icons/icons/folder_20_regular.svg?raw";
  import fCalendar from "@fluentui/svg-icons/icons/calendar_20_regular.svg?raw";
  import fSync from "@fluentui/svg-icons/icons/arrow_sync_20_regular.svg?raw";
  import lPhotos from "lucide-static/icons/images.svg?raw";
  import lVideos from "lucide-static/icons/clapperboard.svg?raw";
  import lCard from "lucide-static/icons/camera.svg?raw";
  import lTidy from "lucide-static/icons/brush-cleaning.svg?raw";
  import lSettings from "lucide-static/icons/settings.svg?raw";
  import lBack from "lucide-static/icons/arrow-left.svg?raw";
  import lClose from "lucide-static/icons/x.svg?raw";
  import lFilm from "lucide-static/icons/film.svg?raw";
  import lFolder from "lucide-static/icons/folder.svg?raw";
  import lCalendar from "lucide-static/icons/calendar.svg?raw";
  import lSync from "lucide-static/icons/refresh-cw.svg?raw";
  import fPeople from "@fluentui/svg-icons/icons/people_20_regular.svg?raw"; // stream PEOPLE
  import lPeople from "lucide-static/icons/users.svg?raw";
  import fCollections from "@fluentui/svg-icons/icons/collections_20_regular.svg?raw"; // stream G
  import lCollections from "lucide-static/icons/library-big.svg?raw";
  import fDrive from "@fluentui/svg-icons/icons/hard_drive_20_regular.svg?raw";
  import lDrive from "lucide-static/icons/hard-drive.svg?raw";
  import fMap from "@fluentui/svg-icons/icons/map_20_regular.svg?raw"; // stream MAP
  import lMap from "lucide-static/icons/map.svg?raw";
  import fPhone from "@fluentui/svg-icons/icons/phone_20_regular.svg?raw"; // stream DESKUI: the phone library's badge
  import lPhone from "lucide-static/icons/smartphone.svg?raw";
  import fGlobe from "@fluentui/svg-icons/icons/globe_20_regular.svg?raw";
  import lGlobe from "lucide-static/icons/globe.svg?raw";
  import fBook from "@fluentui/svg-icons/icons/book_open_20_regular.svg?raw"; // Settings' categories
  import lBook from "lucide-static/icons/book-image.svg?raw";
  import fSliders from "@fluentui/svg-icons/icons/options_20_regular.svg?raw";
  import lSliders from "lucide-static/icons/sliders-horizontal.svg?raw";
  import fSignature from "@fluentui/svg-icons/icons/signature_20_regular.svg?raw";
  import lSignature from "lucide-static/icons/signature.svg?raw";
  import fSparkle from "@fluentui/svg-icons/icons/sparkle_20_regular.svg?raw";
  import lSparkle from "lucide-static/icons/sparkles.svg?raw";
  import fDownload from "@fluentui/svg-icons/icons/arrow_download_20_regular.svg?raw";
  import lDownload from "lucide-static/icons/download.svg?raw";
  import fWrench from "@fluentui/svg-icons/icons/wrench_20_regular.svg?raw";
  import lWrench from "lucide-static/icons/wrench.svg?raw";
  import fSearch from "@fluentui/svg-icons/icons/search_20_regular.svg?raw";
  import lSearch from "lucide-static/icons/search.svg?raw";

  const SETS = {
    photos: [fPhotos, lPhotos], videos: [fVideos, lVideos], card: [fCard, lCard], tidy: [fTidy, lTidy],
    settings: [fSettings, lSettings], back: [fBack, lBack], close: [fClose, lClose], film: [fFilm, lFilm],
    folder: [fFolder, lFolder], calendar: [fCalendar, lCalendar], sync: [fSync, lSync],
    people: [fPeople, lPeople], collections: [fCollections, lCollections], drive: [fDrive, lDrive],
    map: [fMap, lMap], phone: [fPhone, lPhone], globe: [fGlobe, lGlobe],
    book: [fBook, lBook], sliders: [fSliders, lSliders], signature: [fSignature, lSignature], sparkle: [fSparkle, lSparkle],
    download: [fDownload, lDownload], wrench: [fWrench, lWrench], search: [fSearch, lSearch],
  } as const;
  export type IconName = keyof typeof SETS;
  const pick = platform === "windows" ? 0 : 1;
</script>

<script lang="ts">
  let { name, size = 16 }: { name: IconName; size?: number } = $props();
</script>

<span class="icon" class:lucide={pick === 1} style:--s={`${size}px`} aria-hidden="true">{@html SETS[name][pick]}</span>

<style>
  .icon { display: inline-grid; place-items: center; width: var(--s); height: var(--s); flex: none; color: inherit; }
  .icon :global(svg) { width: 100%; height: 100%; fill: currentColor; }
  .icon.lucide :global(svg) { fill: none; stroke: currentColor; stroke-width: 1.75; }
</style>
