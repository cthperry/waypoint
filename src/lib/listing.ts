import type { CompactListing, FileEntry, Listing } from "../api.ts";

/** 把 Rust 端 list_dir 的精簡格式（各欄位分開的陣列）還原成逐列的項目。 */
export function expandListing(c: CompactListing): Listing {
  const prefix = c.path.endsWith(c.sep) || (c.sep === "\\" && c.path.endsWith("/")) ? c.path : c.path + c.sep;
  const n = c.names.length;
  const entries: FileEntry[] = new Array(n);
  for (let i = 0; i < n; i++) {
    const name = c.names[i];
    const flags = c.flags[i];
    entries[i] = {
      name,
      path: c.paths ? c.paths[i] : prefix + name,
      isDir: (flags & 1) !== 0,
      isLink: (flags & 2) !== 0,
      hidden: (flags & 4) !== 0,
      size: c.sizes[i],
      modified: c.modified[i],
    };
  }
  return { path: c.path, parent: c.parent, crumbs: c.crumbs, entries, archive: c.archive };
}
