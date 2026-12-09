/** 即時篩選：一般文字為「包含」比對；含 * 或 ? 時視為萬用字元，比對整個名稱。不分大小寫。 */
export function makeMatcher(text: string): ((name: string) => boolean) | null {
  const query = text.trim();
  if (!query) return null;
  if (/[*?]/.test(query)) {
    const pattern = query
      .split("")
      .map((c) => (c === "*" ? ".*" : c === "?" ? "." : c.replace(/[.+^${}()|[\]\\]/g, "\\$&")))
      .join("");
    const regex = new RegExp(`^${pattern}$`, "i");
    return (name) => regex.test(name);
  }
  const lower = query.toLowerCase();
  return (name) => name.toLowerCase().includes(lower);
}

export function filterByName<T extends { name: string }>(items: T[], text: string): T[] {
  const match = makeMatcher(text);
  return match ? items.filter((i) => match(i.name)) : items;
}
