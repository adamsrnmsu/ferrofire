import { useState, type FormEvent } from "react";
import { ApiError } from "./api";
import { RangeArmDialog } from "./RangeArmDialog";
import { Tag } from "./rangeCards";
import { rangeApi, type Range, type RNode, type Takes } from "./rangeApi";
import type { ArmCtl, RangeState } from "./rangeStore";
import { say } from "./store";

const fmt = (v: number | undefined) => (v === undefined ? "–" : String(+v.toFixed(4)));

/** The values that a tag takes, in words. */
export function limits({ yes_no, min, max, from }: Takes): string {
  if (yes_no) return "0 or 1";
  const range = min !== null && max !== null ? `${min} to ${max}` : min !== null ? `${min} or more` : max !== null ? `${max} or less` : "any number";
  return range + { model: "", device: ", the range of its register", "": ", the range files give no limit" }[from];
}

/** Why `text` cannot go to a tag, or its number. The server checks it again. */
export function valueOf(text: string, t: Takes): number | string {
  const v = Number(text);
  const ok = text.trim() !== "" && Number.isFinite(v) && (t.yes_no ? v === 0 || v === 1 : v >= (t.min ?? -Infinity) && v <= (t.max ?? Infinity));
  return ok ? v : t.yes_no ? "choose 0 or 1 first" : `type a value first: ${limits(t)}`;
}

/** The value of a tag as `n` has it. Studio reads the tags of the first provider only, and another one can have the same names.
 *  The hub keys gateway values `<host>:<tag>`, so a gateway tag never meets a provider tag. */
function now(state: RangeState, n: RNode, tag: string): string {
  if (n.role === "opc-gateway") return fmt(state.values[`${n.host}:${tag}`]);
  return n.endpoints.rep === read(state.range!)?.endpoints.rep ? fmt(state.values[tag]) : "–";
}
const read = (r: Range) => r.nodes.find((n) => n.role === "provider" && n.endpoints.rep);

/** The devices whose points a node shows: itself, or for a provider all that write to it. */
const devices = (range: Range, n: RNode) => range.nodes.filter((d) => d.host === n.host || (n.role === "provider" && d.role !== "opc-gateway" && d.endpoints.rep === n.endpoints.rep));

interface Props {
  n: RNode;
  state: RangeState;
  arm: ArmCtl | undefined;
  onConnect?(on: boolean): void;
  onSelect?(host: string): void;
}

/** One line for each tag that takes a value: its limits, the value now, a new value and Send. Not armed, Send asks to arm here. */
function Writable({ n, state, arm, onConnect }: Props) {
  const range = state.range!;
  const tags = Object.entries(range.writable[n.host] ?? {});
  const [typed, setTyped] = useState<Record<string, string>>({});
  const [ask, setAsk] = useState<{ tag: string; value: number }>();
  const [busy, setBusy] = useState(false);
  const [out, setOut] = useState<{ text: string; bad: boolean }>();
  if (!tags.length) return null;
  const armed = arm?.armed?.hosts ?? [];
  const logic = devices(range, n).filter((d) => d.config?.control_logic && d.config.outputs.some((o) => tags.some(([t]) => t === o)));
  const post = async (tag: string, value: number) => {
    setBusy(true);
    setOut({ text: `Sending ${tag} = ${value}.`, bad: false });
    await rangeApi.send(n.host, tag, value).then(
      (r) => setOut({ text: `Sent ${tag} = ${value}: ${r.said}.`, bad: !r.ok }),
      (e: unknown) => {
        // the server ran out of time before the bar did
        if (e instanceof ApiError && e.status === 403) arm?.lost();
        setOut({ text: `${tag} = ${value} failed: ${say(e)}`, bad: true });
      },
    );
    setBusy(false);
  };
  const send = (e: FormEvent, tag: string, t: Takes) => {
    e.preventDefault();
    const value = valueOf(typed[tag] ?? "", t);
    if (typeof value === "string") return setOut({ text: `${tag}: ${value}.`, bad: true });
    if (armed.includes(n.host)) return void post(tag, value);
    setOut(undefined);
    setAsk({ tag, value });
  };
  return (
    <section className="sends" aria-label="Tags you can write">
      <h3>Tags you can write</h3>
      {!state.connected && (
        <p>
          Studio is not connected: it cannot send, and a value here can be old.{" "}
          <button className="btn" onClick={() => onConnect?.(true)}>
            Connect
          </button>
        </p>
      )}
      {tags.map(([tag, t]) => {
        const box = { "aria-label": `New value of ${tag}`, value: typed[tag] ?? "", onChange: (e: { target: { value: string } }) => setTyped({ ...typed, [tag]: e.target.value }) };
        return (
          <form key={tag} className="send" onSubmit={(e) => send(e, tag, t)} noValidate>
            <span className="what">
              <Tag name={tag} /> <span className="sub">can write: {limits(t)}</span>
            </span>
            <span className="now">
              now <b className="mono">{now(state, n, tag)}</b>
            </span>
            {t.yes_no ? (
              <select className="sel" {...box}>
                <option value="">new value</option>
                <option value="0">0 (no)</option>
                <option value="1">1 (yes)</option>
              </select>
            ) : (
              <input className="in" type="number" step="any" placeholder="new value" {...box} />
            )}
            <button className="btn" aria-label={`Send ${tag}`} disabled={!state.connected || busy}>
              Send
            </button>
          </form>
        );
      })}
      <p role="status" className={out?.bad ? "said bad" : "said"}>
        {out?.text}
      </p>
      <p className="sub">
        {armed.includes(n.host) ? "Armed: Send writes at once." : `Not armed for ${n.host}: Send asks you to arm first.`} The value goes straight to the provider ({n.endpoints.rep}),{" "}
        {n.role === "provider" ? "the place that the RTUs write to. It does not go through an RTU or the HMI, so those can still show the old value." : `the same place that ${n.host} writes to. It does not go through ${n.host} or the HMI, so those can still show the old value.`}
        {logic.length > 0 && ` The logic of ${logic.map((d) => d.host).join(" and ")} sets these tags too, so a value can go back after about a second. A write from the HMI goes back the same way.`}
      </p>
      {ask && arm && (
        <RangeArmDialog
          // another range is another dialog: its hosts and its check start again
          key={range.id}
          range={range.name}
          hosts={range.nodes.map((x) => x.host)}
          // an arm takes the place of the one before: keep its hosts
          initial={[...armed, n.host]}
          push={range.push_hosts}
          then={{ host: n.host, ...ask }}
          onCancel={() => setAsk(undefined)}
          onArm={async (m, h, ack) => {
            await arm.arm(m, h, ack, range.id);
            setAsk(undefined);
            if (h.includes(n.host)) void post(ask.tag, ask.value);
          }}
        />
      )}
    </section>
  );
}

/** Each write tag of a gateway, and the RTU that its writes end in: Studio does not write to a gateway. */
function GatewayTags({ n, state, onSelect }: Props) {
  const ways = state.range!.routes.filter((w) => w.gateway === n.host);
  if (!ways.length) return null;
  return (
    <section className="sends" aria-label="Tags an operator can write">
      <h3>Tags an operator can write</h3>
      <p className="sub">An operator writes these tags on the HMI, and the gateway hands each write to an RTU. Studio does not write to a gateway: open the RTU and send the value there.</p>
      {ways.map((w) => (
        <div key={`${w.tag} ${w.host} ${w.to}`} className="send">
          <span className="what">
            <Tag name={w.tag} />{" "}
            <span className="sub">
              ends in {w.host} as {w.to}
            </span>
          </span>
          <span className="now">
            now <b className="mono">{now(state, n, w.tag)}</b>
          </span>
          <button className="btn" onClick={() => onSelect?.(w.host)}>
            Open {w.host}
          </button>
        </div>
      ))}
    </section>
  );
}

const SHOWN = 60;

/** The tags of a node: the ones that take a value first, with Send, then the ones that are read only. */
export function RangePoints(p: Props) {
  const { n, state } = p;
  const [all, setAll] = useState(false);
  const range = state.range!;
  const gateway = n.role === "opc-gateway";
  const can = gateway ? new Set(range.routes.filter((w) => w.gateway === n.host).map((w) => w.tag)) : new Set(Object.keys(range.writable[n.host] ?? {}));
  const tags = new Set(devices(range, n).flatMap((d) => (d.config ? [...d.config.tags, ...d.config.outputs] : [])));
  const rest = [...tags].filter((t) => !can.has(t));
  if (!tags.size) return <p className="sub">This host has no {gateway ? "opc_gateway.json" : "config.xml"}, so it has no points.</p>;
  return (
    <>
      {!gateway && n.endpoints.rep !== read(range)?.endpoints.rep && <p className="sub">This host has another provider. Studio reads live values from {read(range)?.host} only, so it shows none here.</p>}
      {gateway ? <GatewayTags {...p} /> : <Writable {...p} />}
      {rest.length > 0 && (
        <>
          <h3>Read only tags</h3>
          <table aria-label="Points">
            <thead>
              <tr>
                <th scope="col">Tag</th>
                <th scope="col">Now</th>
              </tr>
            </thead>
            <tbody>
              {(all ? rest : rest.slice(0, SHOWN)).map((t) => (
                <tr key={t}>
                  <td>
                    <Tag name={t} />
                  </td>
                  <td className="mono">{now(state, n, t)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {rest.length > SHOWN && !all && (
            <button className="btn" onClick={() => setAll(true)}>
              Show all ({rest.length})
            </button>
          )}
        </>
      )}
    </>
  );
}
