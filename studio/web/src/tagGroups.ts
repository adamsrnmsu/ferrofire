import type { BlockType, TagInfo } from "./api";

export interface TagGroup { label: string; tags: string[] }

/** All on/off tags (breakers, switches, running), then groups by block type, then by registry family (only a family with two or more types). */
export function tagGroups(
  tags: TagInfo[],
  blocks: { id: string; type: string }[],
  registry: Pick<BlockType, "name" | "group">[],
): TagGroup[] {
  const typeOf = new Map(blocks.map((b) => [b.id, b.type]));
  const familyOf = new Map(registry.map((r) => [r.name, r.group]));
  const byType = new Map<string, string[]>();
  for (const { tag } of tags) {
    const id = tag.split(".")[0]!;
    const type = typeOf.get(id) ?? (/^[a-z]+/.exec(id)?.[0] || "other");
    const list = byType.get(type);
    if (list) list.push(tag);
    else byType.set(type, [tag]);
  }
  const cmp = (a: TagGroup, b: TagGroup) => (a.label < b.label ? -1 : a.label > b.label ? 1 : 0);
  const types = [...byType].map(([label, t]) => ({ label, tags: t })).sort(cmp);
  const byFamily = new Map<string, { n: number; tags: Set<string> }>();
  for (const { label, tags: t } of types) {
    const fam = familyOf.get(label);
    if (!fam) continue;
    const f = byFamily.get(fam) ?? { n: 0, tags: new Set<string>() };
    f.n++;
    t.forEach((x) => f.tags.add(x));
    byFamily.set(fam, f);
  }
  const families = [...byFamily]
    .filter(([, f]) => f.n >= 2)
    .map(([fam, f]) => ({ label: `all ${fam}`, tags: tags.map((x) => x.tag).filter((x) => f.tags.has(x)) }))
    .sort(cmp);
  const binary = tags.filter((t) => t.kind === "binary").map((t) => t.tag);
  return [...(binary.length ? [{ label: "on/off", tags: binary }] : []), ...types, ...families];
}
