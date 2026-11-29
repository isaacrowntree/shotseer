// stream WATERMARK: your saved watermarks as the export path lays them, shared by Settings, Export and Publish.
import type { Corner, Watermark_Serialize as Watermark } from "./bindings";
import type { SavedWatermark } from "./types";

export const CORNERS: [Corner, string][] = [
  ["bottom_right", "Bottom right"], ["bottom_left", "Bottom left"], ["top_right", "Top right"], ["top_left", "Top left"], ["centre", "Centre"],
];
export const cornerText = (c: Corner) => CORNERS.find(([v]) => v === c)?.[1] ?? c;

/** The watermark an export lays for a saved one (text when it has text, else its picture). */
export const markOf = (m: SavedWatermark): Watermark => ({
  image: m.text !== null ? "" : m.image, text: m.text !== null ? m.text : null, corner: m.corner, size: m.size, opacity: m.opacity, shadow: m.shadow,
});
