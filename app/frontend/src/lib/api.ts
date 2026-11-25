// Commands and events are generated from Rust (./bindings: `commands`, `events`); this adds what isn't a command.
import { convertFileSrc } from "@tauri-apps/api/core";

export const thumbUrl = (path: string, w = 480) => `${convertFileSrc(path, "thumb")}?w=${w}`;
