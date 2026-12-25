import { useId, useState } from "react";
import type { LadderVar, Program } from "./api";
import { proposeAddress, suggest } from "./ladderEdit";

const NEW = "New tag…";
type Kind = "in" | "out" | "mem";

/** A combobox over the program's variables (and timer and counter members, for reads) with a "New tag" form. */
export function TagPicker({ program, role, onPick, onNew, onCancel }: {
  program: Program;
  role: "contact" | "coil" | "dest";
  onPick(name: string): void;
  /** returns why the tag was refused, or nothing when it was taken */
  onNew(v: LadderVar): string | undefined;
  onCancel(): void;
}) {
  const id = useId();
  const [q, setQ] = useState("");
  const [active, setActive] = useState(0);
  const [form, setForm] = useState(false);
  const found = suggest(program, role, q);
  const items = [...found.map((s) => ({ name: s.name, label: s.label })), { name: "", label: NEW }];
  const choose = (i: number) => {
    const it = items[i];
    if (it === undefined) return;
    if (it.label === NEW) setForm(true);
    else onPick(it.name);
  };
  if (form) return <NewTag program={program} role={role} name={q} onNew={onNew} onCancel={onCancel} />;
  return (
    <div className="tagpicker">
      <input
        className="in wide"
        role="combobox"
        aria-label="Tag"
        aria-expanded="true"
        aria-controls={`${id}-list`}
        aria-activedescendant={`${id}-${Math.min(active, items.length - 1)}`}
        // eslint-disable-next-line jsx-a11y/no-autofocus
        autoFocus
        value={q}
        placeholder="name, address or description"
        onChange={(e) => (setQ(e.target.value), setActive(0))}
        onKeyDown={(e) => {
          if (e.key === "Escape") return (e.preventDefault(), e.stopPropagation(), onCancel()); // not the dialog's Escape
          if (e.key === "Enter") return (e.preventDefault(), choose(Math.min(active, items.length - 1)));
          if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            setActive((a) => Math.min(Math.max(a + (e.key === "ArrowDown" ? 1 : -1), 0), items.length - 1));
          }
        }}
      />
      <ul id={`${id}-list`} role="listbox" aria-label="Tags">
        {items.map((it, i) => (
          <li key={it.label} id={`${id}-${i}`} role="option" aria-selected={i === Math.min(active, items.length - 1)} onMouseDown={(e) => e.preventDefault()} onClick={() => choose(i)}>
            {it.label}
          </li>
        ))}
      </ul>
      <button className="btn" onClick={onCancel}>
        Cancel
      </button>
    </div>
  );
}

function NewTag({ program, role, name, onNew, onCancel }: { program: Program; role: string; name: string; onNew(v: LadderVar): string | undefined; onCancel(): void }) {
  const [n, setN] = useState(name);
  const [ty, setTy] = useState<LadderVar["type"]>("BOOL");
  const [kind, setKind] = useState<Kind>(role === "contact" ? "in" : "out");
  const [desc, setDesc] = useState("");
  const [edited, setEdited] = useState<string>();
  const proposed = kind === "mem" ? "" : proposeAddress(program, ty, kind);
  const address = edited ?? proposed;
  const submit = () => onNew({ name: n, type: ty, ...(address ? { address } : {}), ...(desc ? { desc } : {}) });
  return (
    <form
      className="tagpicker newtag"
      onSubmit={(e) => (e.preventDefault(), submit())}
      onKeyDown={(e) => e.key === "Escape" && (e.preventDefault(), e.stopPropagation(), onCancel())}
    >
      <label>
        Name <input aria-label="Name" className="in" value={n} onChange={(e) => setN(e.target.value)} />
      </label>
      <label>
        Type{" "}
        <select aria-label="Type" className="in" value={ty} onChange={(e) => (setTy(e.target.value as LadderVar["type"]), setEdited(undefined))}>
          <option>BOOL</option>
          <option>INT</option>
          <option>REAL</option>
          <option>TIME</option>
        </select>
      </label>
      <label>
        Kind{" "}
        <select aria-label="Kind" className="in" value={kind} onChange={(e) => (setKind(e.target.value as Kind), setEdited(undefined))}>
          <option value="in">Input (%I)</option>
          <option value="out">Output (%Q)</option>
          <option value="mem">Internal</option>
        </select>
      </label>
      <label>
        Address <input aria-label="Address" className="in" value={address} onChange={(e) => setEdited(e.target.value)} />
      </label>
      <label>
        Description <input aria-label="Description" className="in wide" value={desc} onChange={(e) => setDesc(e.target.value)} />
      </label>
      <button type="button" className="btn pri" aria-label="Create tag" onClick={submit}>
        Create tag
      </button>
      <button type="button" className="btn" onClick={onCancel}>
        Cancel
      </button>
    </form>
  );
}
