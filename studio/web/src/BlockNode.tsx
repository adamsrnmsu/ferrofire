import { Handle, Position, useUpdateNodeInternals, type NodeProps } from "@xyflow/react";
import { useContext, useEffect, useRef } from "react";
import { OpenContext } from "./BlockMenu";
import { groupColor, type BlockNode as BlockNodeT } from "./graph";
import { useBlockLabel, useFaultBadge } from "./LivePanel";
import { rippleOf, useStore } from "./store";

const SIDE = { In: Position.Left, Out: Position.Right, Terminal: Position.Top } as const;

export function BlockNode({ id, data, selected }: NodeProps<BlockNodeT>) {
  const { state } = useStore();
  const update = useUpdateNodeInternals();
  const group = state.registry.find((b) => b.name === data.type)?.group ?? "";
  const by = (dir: keyof typeof SIDE) => data.ports.filter((p) => p.dir === dir);
  // a variadic block gains handles without changing size, so tell React Flow to measure again; it measures a new block by itself
  const shape = data.ports.map((p) => p.name + p.dir).join();
  const measured = useRef(shape);
  useEffect(() => {
    if (measured.current !== shape) update(id);
    measured.current = shape;
  }, [id, shape, update]);
  const label = useBlockLabel(id);
  const fault = useFaultBadge(id);
  const openInside = useContext(OpenContext);
  const off = data.disabled ? " off" : "";
  const offTitle = data.disabled ? " · disabled" : "";
  const hit = rippleOf(state, id);
  const ring = hit ? ` ${hit}` : "";
  const spot = state.paint?.blocks[id];
  const paint = spot ? ` paint${spot.hue ? ` ${spot.hue}${spot.step}` : ""}${spot.mark ? " alert" : ""}` : "";
  const chip = (
    <>
      {hit && <span className="hitword">{hit}</span>}
      {spot?.mark && <span className="spotmark">{spot.mark}</span>}
      {spot && <span className="spot">{spot.text}</span>}
    </>
  );
  if (data.bar !== undefined) {
    // a bus: a bar with its one terminal on both faces, so a wire leaves toward whichever side the other end is on
    const handle = (suffix: string, position: Position) => (
      <Handle key={suffix} id={"t" + suffix} type="source" position={position} title="t · terminal" className={`h-terminal${data.badPorts.includes("t") ? " bad" : ""}`} />
    );
    return (
      <div className={`node bar${off}${ring}${paint}${selected ? " picked" : ""}${data.messages.length ? " bad" : ""}${data.mark ? ` mark-${data.mark}` : ""}`} style={{ "--c": groupColor(group), width: data.bar } as React.CSSProperties} title={`${id} · ${data.type}${offTitle}`}>
        <span className="id">
          {id}
          {data.disabled && " (disabled)"}
        </span>
        {chip}
        {handle("", Position.Top)}
        {handle("#b", Position.Bottom)}
        {/* the bus's other ports (voltage, angle) leave by the ends of the bar */}
        {data.ports
          .filter((p) => p.name !== "t")
          .map((p, i, all) => (
            <Handle key={p.name} id={p.name} type={p.dir === "In" ? "target" : "source"} position={p.dir === "In" ? Position.Left : Position.Right} title={`${p.name} · ${p.dir.toLowerCase()}`} className={`h-${p.dir.toLowerCase()}${data.badPorts.includes(p.name) ? " bad" : ""}`} style={{ top: `${((i + 1) / (all.length + 1)) * 100}%` }} />
          ))}
        {data.messages.map((m, i) => (
          <div key={i} className="msg">
            ⚠ {m}
          </div>
        ))}
      </div>
    );
  }
  return (
    <div
      className={`node${off}${ring}${paint}${selected ? " picked" : ""}${data.messages.length ? " bad" : ""}${data.mark ? ` mark-${data.mark}` : ""}`}
      style={{ "--c": groupColor(group), height: 64 } as React.CSSProperties}
      title={data.disabled ? `${id} · disabled` : undefined}
    >
      <div className="id">{id}</div>
      {chip}
      <div className="ty">
        {data.type.replaceAll("_", " ")}
        {offTitle}
      </div>
      {fault && (
        <div className="fault" title={`${id}.fault`}>
          ⚠ {fault}
        </div>
      )}
      {data.type === "plc" && (
        <button className="btn nodrag nodeladder" aria-label={`Edit ladder ${id}`} title="Open the ladder editor" onClick={() => openInside(id)}>
          ladder
        </button>
      )}
      {data.type === "feeder" && (
        <button className="btn nodrag nodeladder" aria-label={`Look inside ${id}`} title="See the buses, lines and loads that are inside" onClick={() => openInside(id)}>
          Open
        </button>
      )}
      {(["In", "Out", "Terminal"] as const).flatMap((dir) =>
        by(dir).map((p, i, all) => {
          const at = `${((i + 1) / (all.length + 1)) * 100}%`;
          return (
            <Handle
              key={p.name}
              id={p.name}
              type={dir === "In" ? "target" : "source"}
              position={SIDE[dir]}
              title={`${p.name} · ${dir.toLowerCase()}${p.optional ? " · optional" : ""}`}
              className={`h-${dir.toLowerCase()}${p.kind === "Fluid" ? " fluid" : ""}${data.badPorts.includes(p.name) ? " bad" : ""}`}
              style={dir === "Terminal" ? { left: at } : { top: at }}
            />
          );
        }),
      )}
      {label.length > 0 && (
        <div className="vals">
          {label.map((l) => (
            <div key={l}>{l}</div>
          ))}
        </div>
      )}
      {data.messages.map((m, i) => (
        <div key={i} className="msg">
          ⚠ {m}
        </div>
      ))}
    </div>
  );
}
