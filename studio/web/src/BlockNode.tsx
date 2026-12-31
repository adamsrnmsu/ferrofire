import { Handle, Position, useUpdateNodeInternals, type NodeProps } from "@xyflow/react";
import { useContext, useEffect, useRef } from "react";
import type { PortInfo } from "./api";
import { OpenContext } from "./BlockMenu";
import { ANY, insideOf } from "./boxes";
import { boxSize, groupColor, OTHER, type BlockNode as BlockNodeT } from "./graph";
import { useBlockLabel, useBoxBadge, useFaultBadge } from "./LivePanel";
import { rippleOf, useStore } from "./store";

const SIDE = { In: Position.Left, Out: Position.Right, Terminal: Position.Top } as const;

/** A variadic block gains handles without changing size, so tell React Flow to measure again when `shape` changes; it measures a new block by itself. */
function useMeasure(id: string, shape: string) {
  const update = useUpdateNodeInternals();
  const measured = useRef(shape);
  useEffect(() => {
    if (measured.current !== shape) update(id);
    measured.current = shape;
  }, [id, shape, update]);
}

const handleClass = (p: PortInfo, bad: string[]) => `h-${p.dir.toLowerCase()}${p.kind === "Fluid" ? " fluid" : ""}${bad.includes(p.name) ? " bad" : ""}`;

/** A subsystem: one box for the blocks that it holds, with a port for each wire over its edge. */
export function BoxNode({ id, data, selected }: NodeProps<BlockNodeT>) {
  const { state } = useStore();
  const { title, count, left, right, both } = data.box!;
  useMeasure(id, [left, right, both].map((ps) => ps.map((p) => p.name + p.dir).join()).join("|"));
  const badge = useBoxBadge(id);
  const openInside = useContext(OpenContext);
  const hit = rippleOf(state, id);
  const marked = state.paint && state.open ? insideOf(state.open.diagram, id).find((b) => state.paint!.blocks[b]?.mark) : undefined;
  return (
    <div
      className={`node box${data.disabled ? " off" : ""}${hit ? ` ${hit}` : ""}${marked ? " paint alert" : ""}${selected ? " picked" : ""}${data.messages.length ? " bad" : ""}${data.mark ? ` mark-${data.mark}` : ""}`}
      style={{ width: 200, height: boxSize(data.box!)[1] }}
      title={`${title} · subsystem ${id}`}
    >
      {hit && <span className="hitword">{hit}</span>}
      {marked && <span className="spotmark">{`${marked}: ${state.paint!.blocks[marked]!.mark}`}</span>}
      <div className="id">{title}</div>
      <div className="ty">{count} {count === 1 ? "block" : "blocks"}{data.disabled ? " · disabled" : ""}</div>
      <button className="btn nodrag nodeladder" aria-label={`Look inside ${title}`} title="See the blocks that are inside" onClick={() => openInside(id)}>
        Open
      </button>
      {badge && <div className="fault">⚠ {badge}</div>}
      {([["left", left], ["right", right]] as const).flatMap(([side, ports]) =>
        ports.map((p, i) => (
          <div key={p.name} className={`boxport ${side}${i >= (side === "left" ? right : left).length ? " wide" : ""}`} style={{ top: 44 + 20 * i }}>
            <span title={p.name}>{p.name}</span>
            <Handle id={p.name} type={side === "left" ? "target" : "source"} position={side === "left" ? Position.Left : Position.Right} title={`${p.name} · ${p.dir.toLowerCase()}`} className={handleClass(p, data.badPorts)} />
          </div>
        )),
      )}
      {both.map((p, i) => (
        <div key={p.name} className="boxport wide both" style={{ top: 44 + 20 * (Math.max(left.length, right.length) + i) }}>
          <span title={p.name}>{p.name}</span>
          {([["", Position.Left], [OTHER, Position.Right]] as const).map(([suffix, side]) => (
            <Handle key={side} id={p.name + suffix} type="source" position={side} title={`${p.name} · terminal`} className={handleClass(p, data.badPorts)} />
          ))}
        </div>
      ))}
      <Handle id={ANY} type="source" position={Position.Bottom} className="more" title="Drag from here to wire a port that is inside" />
      {data.messages.length > 0 && (
        <div className="msg">
          ⚠ {data.messages[0]}
          {data.messages.length > 1 && ` (and ${data.messages.length - 1} more)`}
        </div>
      )}
    </div>
  );
}

/** A port outside the box on show that a block in it is wired to. */
export function OutsideNode({ data }: NodeProps<BlockNodeT>) {
  const p = data.ports[0]!;
  const left = data.side === "left";
  return (
    <div className={`outside ${data.side}`} title={`${p.name} is outside this subsystem`}>
      {p.name}
      <Handle id={p.name} type={left ? "source" : "target"} position={left ? Position.Right : Position.Left} className={handleClass(p, [])} />
    </div>
  );
}

export function BlockNode({ id, data, selected }: NodeProps<BlockNodeT>) {
  const { state } = useStore();
  const group = state.registry.find((b) => b.name === data.type)?.group ?? "";
  const by = (dir: keyof typeof SIDE) => data.ports.filter((p) => p.dir === dir);
  useMeasure(id, data.ports.map((p) => p.name + p.dir).join());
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
              className={handleClass(p, data.badPorts)}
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
