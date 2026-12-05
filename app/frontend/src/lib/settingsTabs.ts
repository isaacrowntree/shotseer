// Settings' categories, as a native preferences window shows them (one at a time, a sidebar of names with
// icons). Other parts of the app open Settings at one of these (`app.settingsOpen = "tether"`); "normal"
// opens the one last shown. Groups are drawn with a gap between them in the sidebar.
import type { IconName } from "../components/Icon.svelte";

export const SETTINGS_TABS = [
  { id: "general", label: "General", icon: "settings", group: 0 },
  { id: "library", label: "Library & import", icon: "folder", group: 1 },
  { id: "lightroom", label: "Lightroom Classic", icon: "book", group: 1 },
  { id: "develop", label: "Develop & export", icon: "sliders", group: 1 },
  { id: "watermarks", label: "Watermarks", icon: "signature", group: 1 },
  { id: "culling", label: "Culling", icon: "sparkle", group: 2 },
  { id: "people", label: "People", icon: "people", group: 2 },
  { id: "tether", label: "Tethering", icon: "card", group: 3 },
  { id: "phone", label: "Phone", icon: "phone", group: 3 },
  { id: "sync", label: "Sync", icon: "sync", group: 3 },
  { id: "map", label: "Map", icon: "map", group: 4 },
  { id: "storage", label: "Storage", icon: "drive", group: 4 },
  { id: "updates", label: "Updates & components", icon: "download", group: 4 },
  { id: "advanced", label: "Advanced", icon: "wrench", group: 4 },
] as const satisfies readonly { id: string; label: string; icon: IconName; group: number }[];

export type SettingsTab = (typeof SETTINGS_TABS)[number]["id"];
export const isSettingsTab = (v: unknown): v is SettingsTab => SETTINGS_TABS.some((t) => t.id === v);
