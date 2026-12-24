import { useEffect, useState } from "react";
import { api, saveText, type Device, type DevicePoint, type TagInfo } from "./api";
import { Modal } from "./Modal";
import { say, useStore } from "./store";

/** The provider and server addresses a device has when the diagram names none (src/studio/devices.rs). */
const DEFAULTS = { listen: { dnp3: "tcp://0.0.0.0:20000", modbus: "tcp://0.0.0.0:502" }, server: "tcp://127.0.0.1:5555", publish: "udp://*;239.0.0.1:40000", host: "127.0.0.1" };

/** `devices` with `change` made to device `i`; a rename follows into the FEPs that poll it. */
export function changed(devices: Device[], i: number, change: Partial<Device>): Device[] {
  const was = devices[i]!.name;
  return devices.map((d, j) => {
    if (j === i) return { ...d, ...change };
    if (change.name === undefined || !d.polls?.includes(was)) return d;
    return { ...d, polls: d.polls.map((p) => (p === was ? change.name! : p)) };
  });
}

/** `devices` without device `i`, and without it in what any FEP polls. */
export function removed(devices: Device[], i: number): Device[] {
  const was = devices[i]!.name;
  return devices.filter((_, j) => j !== i).map((d) => (d.polls?.includes(was) ? { ...d, polls: d.polls.filter((p) => p !== was) } : d));
}

/** A `listen` for a new server of `protocol` on a port none of `devices` has; undefined when the default port is free. */
export function freeListen(devices: Device[], protocol: string): string | undefined {
  const base = protocol === "dnp3" ? 20000 : 502;
  const used = new Set(devices.map((d) => Number((d.listen ?? DEFAULTS.listen[d.protocol === "dnp3" ? "dnp3" : "modbus"]).split(":").pop())));
  let port = base;
  while (used.has(port)) port++;
  return port === base ? undefined : `tcp://0.0.0.0:${port}`;
}

/** A device name is also a file name, and some filesystems take `r` and `R` as one. */
const sameName = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

/** The first of `rtu1`, `rtu2`, ... no device has. */
export function freeName(devices: Device[], kind: Device["kind"]): string {
  let n = 1;
  while (devices.some((d) => sameName(d.name, `${kind}${n}`))) n++;
  return `${kind}${n}`;
}

/** The RTUs and FEPs of the open diagram, and their config.xml. Edits are kept here until Save, one `set_devices`. */
export function DevicesDialog({ onClose }: { onClose(): void }) {
  const { state, edit } = useStore();
  const open = state.open;
  const stored = open!.diagram.devices ?? [];
  const [devices, setDevices] = useState(stored);
  // what the local list was made from
  const [base, setBase] = useState(stored);
  const [at, setAt] = useState(0);
  const [tags, setTags] = useState<TagInfo[]>([]);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const path = `/api/diagrams/${encodeURIComponent(open!.name)}/devices`;
  const differs = (a: Device[], b: Device[]) => JSON.stringify(a) !== JSON.stringify(b);
  // the diagram changed (a save, an undo, another editor): show what it holds now, numbers and all, unless there are edits
  const rev = open!.rev;
  useEffect(() => {
    if (!differs(devices, base)) {
      setDevices(stored);
      setBase(stored);
    }
    void api<{ tags: TagInfo[] }>("GET", `${path}/tags`)
      .then((r) => setTags(r.tags))
      .catch((e) => setError(say(e)));
  }, [rev]); // eslint-disable-line react-hooks/exhaustive-deps
  const dirty = differs(devices, stored);
  const stale = dirty && differs(stored, base);
  const i = Math.min(at, devices.length - 1);
  const dev = devices[i];
  const set = (change: Partial<Device>) => setDevices(changed(devices, i, change));
  const add = (kind: Device["kind"]) => {
    const protocol = kind === "rtu" ? "modbus" : "dnp3";
    setDevices([...devices, { name: freeName(devices, kind), kind, protocol, listen: freeListen(devices, protocol) }]);
    setAt(devices.length);
  };
  const save = async () => {
    setError(undefined);
    setBusy(true);
    setBase(devices); // saved: take what the diagram then holds
    await edit([{ op: "set_devices", devices }], { onError: (e) => (setBase(base), setError(say(e))) });
    setBusy(false);
  };
  const download = async (only?: string) => {
    setError(undefined);
    try {
      const r = await api<{ configs: Record<string, string> }>("POST", `${path}/configs`);
      for (const [name, xml] of Object.entries(r.configs)) if (only === undefined || only === name) saveText(xml, `${name}.xml`, "application/xml");
    } catch (e) {
      setError(say(e));
    }
  };
  const warnings = open!.issues.filter((x) => x.severity === "warning" && /^(two devices|device)\b/.test(x.message));
  return (
    <Modal label="Devices" className="devices" onClose={onClose} outside={!dirty}>
      <h2>Devices</h2>
      <p className="sub">The RTUs and FEPs of this diagram. Studio writes a config.xml for each.</p>
      {stale && (
        <p className="warn" role="status">
          The devices of the diagram changed. Save replaces them with this list. Cancel drops your edits.
        </p>
      )}
      {warnings.length > 0 && (
        <ul className="warn" aria-label="Device warnings">
          {warnings.map((w) => (
            <li key={w.message}>{w.message}</li>
          ))}
        </ul>
      )}
      <div className="devlist" role="group" aria-label="Device list">
        {devices.map((d, j) => (
          <button key={j} className="btn" aria-pressed={j === i} onClick={() => setAt(j)}>
            {d.name || "(no name)"} <span className="sub">{d.kind.toUpperCase()}</span>
          </button>
        ))}
        <button className="btn" onClick={() => add("rtu")}>
          + RTU
        </button>
        <button className="btn" onClick={() => add("fep")}>
          + FEP
        </button>
      </div>
      {dev && <Form key={i} dev={dev} devices={devices} tags={tags} set={set} />}
      {dev && (
        <button className="btn" onClick={() => (setDevices(removed(devices, i)), setAt(Math.max(i - 1, 0)))}>
          Remove {dev.name}
        </button>
      )}
      {error && (
        <div className="err" role="alert">
          {error}
        </div>
      )}
      <div className="acts">
        <button className="btn" onClick={onClose}>
          {dirty ? "Cancel" : "Close"}
        </button>
        <button className="btn" disabled={dirty || !dev} onClick={() => void download(dev!.name)}>
          Download {dev?.name ?? "config"}.xml
        </button>
        <button className="btn" disabled={dirty || devices.length === 0} onClick={() => void download()}>
          Download all
        </button>
        <button className="btn pri" disabled={!dirty || busy} onClick={() => void save()}>
          Save
        </button>
      </div>
    </Modal>
  );
}

interface FormProps {
  dev: Device;
  devices: Device[];
  tags: TagInfo[];
  set(change: Partial<Device>): void;
}

function Form({ dev, devices, tags, set }: FormProps) {
  const text = (label: string, key: "listen" | "host" | "server" | "publish", hint: string) => (
    <label className="fld">
      {label}
      <input className="in wide" placeholder={hint} value={dev[key] ?? ""} onChange={(e) => set({ [key]: e.target.value || undefined })} />
    </label>
  );
  const protocol = dev.protocol === "dnp3" ? "dnp3" : "modbus";
  // a name another device has is not taken over: what polls this one would follow to that one
  const [typed, setTyped] = useState<{ text: string; of: string }>();
  const taken = typed?.of === dev.name;
  const rename = (name: string) => {
    const other = devices.some((d) => d !== dev && sameName(d.name, name));
    setTyped(other ? { text: name, of: dev.name } : undefined);
    if (!other) set({ name });
  };
  const others = devices.filter((d) => d !== dev);
  return (
    <>
      <label className="fld">
        Name
        <input className="in wide" value={taken ? typed!.text : dev.name} aria-invalid={taken} onChange={(e) => rename(e.target.value)} />
      </label>
      {taken && (
        <div className="err" role="alert">
          Another device has this name. This one is still {dev.name || "without a name"}.
        </div>
      )}
      <label className="fld">
        Protocol
        <select className="pick" value={dev.protocol} onChange={(e) => set({ protocol: e.target.value, listen: dev.listen ?? freeListen(others, e.target.value) })}>
          <option value="modbus">Modbus/TCP</option>
          <option value="dnp3">DNP3</option>
        </select>
      </label>
      {text("Listen", "listen", DEFAULTS.listen[protocol])}
      {dev.protocol === "dnp3" && (
        <label className="fld">
          DNP3 address
          <input className="in wide" type="number" min={0} max={65535} placeholder="10" value={dev.address ?? ""} onChange={(e) => set({ address: e.target.value === "" ? undefined : Number(e.target.value) })} />
        </label>
      )}
      {dev.kind === "rtu" ? (
        <>
          {text("Address a FEP uses", "host", DEFAULTS.host)}
          {text("Provider requests", "server", DEFAULTS.server)}
          {text("Provider publishes", "publish", DEFAULTS.publish)}
          <Tags dev={dev} tags={tags} set={set} />
        </>
      ) : (
        <fieldset>
          <legend>Polls these RTUs</legend>
          {devices.filter((d) => d.kind === "rtu").length === 0 && <p className="sub">Add an RTU first.</p>}
          {devices
            .filter((d) => d.kind === "rtu")
            .map((d) => (
              <label key={d.name} className="devtag">
                <input type="checkbox" checked={dev.polls?.includes(d.name) ?? false} onChange={(e) => set({ polls: e.target.checked ? [...(dev.polls ?? []), d.name] : dev.polls!.filter((p) => p !== d.name) })} />
                {d.name}
              </label>
            ))}
        </fieldset>
      )}
    </>
  );
}

/** The tags of an RTU: a filtered list of what the provider offers, plus what the RTU names that it no longer does. */
function Tags({ dev, tags, set }: { dev: Device; tags: TagInfo[]; set(change: Partial<Device>): void }) {
  const [filter, setFilter] = useState("");
  const points = dev.points ?? [];
  const gone = points.filter((p) => tags.length > 0 && !tags.some((t) => t.tag === p.tag));
  const all = [...gone.map((p) => ({ tag: p.tag, note: "not published", analog: false })), ...tags.map((t) => ({ tag: t.tag, note: `${t.writable ? "output" : "input"}, ${t.kind}`, analog: t.kind === "analog" }))];
  const shown = all.filter((t) => t.tag.toLowerCase().includes(filter.toLowerCase()));
  const toggle = (tag: string, on: boolean) => set({ points: on ? [...points, { tag }] : points.filter((p) => p.tag !== tag) });
  const range = (tag: string, key: "min" | "max", v: string) => set({ points: points.map((p): DevicePoint => (p.tag === tag ? { ...p, [key]: v === "" ? undefined : Number(v) } : p)) });
  return (
    <fieldset>
      <legend>Tags ({points.length})</legend>
      <div className="devlist">
        <input className="in wide" aria-label="Filter tags" placeholder="filter" value={filter} onChange={(e) => setFilter(e.target.value)} />
        <button className="btn" onClick={() => set({ points: [...points, ...tags.filter((t) => !points.some((p) => p.tag === t.tag)).map((t) => ({ tag: t.tag }))] })}>
          Add all published
        </button>
      </div>
      <ul className="devtags" aria-label="Tags" tabIndex={0}>
        {shown.map((t) => {
          const p = points.find((x) => x.tag === t.tag);
          return (
            <li key={t.tag}>
              <label className="devtag">
                <input type="checkbox" checked={p !== undefined} onChange={(e) => toggle(t.tag, e.target.checked)} />
                <span className="mono">{t.tag}</span>
                <span className="sub">{t.note}</span>
              </label>
              {p && t.analog && dev.protocol === "modbus" && (
                <span className="devrange">
                  <input className="in" type="number" aria-label={`Minimum of ${t.tag}`} placeholder="min" value={p.min ?? ""} onChange={(e) => range(t.tag, "min", e.target.value)} />
                  <input className="in" type="number" aria-label={`Maximum of ${t.tag}`} placeholder="max" value={p.max ?? ""} onChange={(e) => range(t.tag, "max", e.target.value)} />
                </span>
              )}
            </li>
          );
        })}
      </ul>
      {dev.protocol === "modbus" && <p className="sub">An analog tag without min and max uses its own write limits, or -1000 to 2000.</p>}
    </fieldset>
  );
}
