// A segment's folder name comes from Rust (`Segment.folder`, from `Segment::folder_name`).

/** Empty text → null (the API's "not set"). */
export const orNull = (v: string) => (v.trim() ? v.trim() : null);
