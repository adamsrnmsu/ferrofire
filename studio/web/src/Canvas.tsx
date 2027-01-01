import "@xyflow/react/dist/style.css";
import {
  applyEdgeChanges,
  applyNodeChanges,
  Background,
  ConnectionMode,
  Controls,
  MiniMap,
  Panel,
  ReactFlow,
  ReactFlowProvider,
  useNodesInitialized,
  useReactFlow,
  useStore as useFlow,
  ViewportPortal,
  type Edge,
  type EdgeChange,
  type NodeChange,
} from "@xyflow/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { BlockMenu, clipboard, copyClip, duplicateOps, pasteOps, RenameDialog, shortcut } from "./BlockMenu";
import { BlockNode } from "./BlockNode";
import { addOp, canConnect, connectOp, groupColor, moveOp, portName, removeOps, size, toFlow, withBars, type BlockNode as BlockNodeT } from "./graph";
import type { Op } from "./api";
import { DRAG_TYPE } from "./Palette";
import { rippleOf, say, useStore, type Open } from "./store";

const changedBy = (n: number) => (n === 0 ? "nothing else changed" : `changed because of it: ${n} block${n === 1 ? "" : "s"}`);
const nodeTypes = { block: BlockNode };
/** The colours of a block on the map, as on the canvas. */
const HIT = { switched: "light-dark(#dc2626, #f87171)", changed: "light-dark(#eab308, #facc15)", none: "var(--wire)" };
const DELETE = ["Backspace", "Delete"];
const MULTI = ["Shift", "Meta", "Control"];

interface Props {
  open: Open;
  selected?: string;
  onSelect(id: string | undefined): void;
  /** a wire is being dragged from this port, or no longer */
  onDragFrom?(end: { block: string; port: string } | undefined): void;
  /** every selected id, for Arrange selection */
  onPick(ids: string[]): void;
  /** double-click or Enter on a block: go to its parameters */
  onEditParameters(id: string): void;
  /** open the ladder of this plc */
  onLadder(id: string): void;
  /** show what is inside this feeder */
  onInside(id: string): void;
  /** draw a labelled box round each subsystem (a view; nothing is stored) */
  subsystems: boolean;
}

const PAD = 30;
const FIT = { padding: 0.15, maxZoom: 1 };
/** below this zoom a block's name is hard to read, so a big diagram opens on its middle; the fit button shows all of it */
const READABLE = 0.7;
/** a result is read by its colours, so it may be smaller */
const PAINT_ZOOM = 0.45;
/** below this zoom the marks of a switch are drawn wider, to be seen at all */
const FAR = 0.35;
/** what was switched has to be in sight, however far apart: the words on the map and in the bar say the rest */
const HIT_ZOOM = 0.1;
/** the key of the colours, and the words of a switch, are above the blocks */
const PAINT_PAD = { top: "72px", right: "30px", bottom: "30px", left: "30px" } as const;
/** a diagram this big gets a map */
const MAP_FROM = 20;
/** a duplicate sits this far right and down: about a block, so the copy does not hide the original */
const DUP = 160;

const on = (ids: string[]) => ({ nodes: ids.map((id) => ({ id })), padding: PAINT_PAD, maxZoom: 1 });
/** Whether a block is wholly outside the canvas. */
function hidden(id: string): boolean {
  const el = document.querySelector(`.react-flow__node[data-id="${CSS.escape(id)}"]`);
  const [n, v] = [el?.getBoundingClientRect(), el?.closest(".react-flow")?.getBoundingClientRect()];
  return !!n && !!v && (n.right < v.left || n.left > v.right || n.bottom < v.top || n.top > v.bottom);
}

function Flow({ open, selected, onSelect, onDragFrom, onPick, onEditParameters, onLadder, onInside, subsystems }: Props) {
  const { state, edit, dispatch } = useStore();
  const rf = useReactFlow();
  const [nodes, setNodes] = useState<BlockNodeT[]>(() => toFlow(open.diagram, open.ports, open.issues, selected, state.registry, state.marks).nodes);
  const [edges, setEdges] = useState<Edge[]>(() => toFlow(open.diagram, open.ports, open.issues, selected, state.registry, state.marks).edges);
  // fit once the blocks have been measured (the fitView prop ran too early with this many handles)
  const measured = useNodesInitialized();
  useEffect(() => {
    if (measured) void rf.fitView({ ...FIT, minZoom: READABLE });
  }, [measured, rf]);
  // the plots of a run and the panels of a result take a part of the canvas: fit to what is left, unless the user has moved the view.
  // A result on the blocks shows all of them at once, with the buses that they hang on
  const moved = useRef(false);
  useEffect(() => void (moved.current = false), [open.name]);
  const live = state.run !== undefined;
  const room = useFlow((s) => `${s.width} ${s.height}`);
  const painted = withBars(Object.keys(state.paint?.blocks ?? {}), nodes, edges).join();
  useEffect(() => {
    if ((!live && !painted) || moved.current) return;
    const h = setTimeout(() => void rf.fitView(painted ? { ...on(painted.split(",")), minZoom: PAINT_ZOOM } : { ...FIT, minZoom: READABLE }), 50);
    return () => clearTimeout(h);
  }, [live, room, painted, rf]);
  // what a write switched: bring it in when it is out of sight, with what changed because of it when all of that fits
  const ripple = state.run?.ripple;
  const showHit = useCallback(() => {
    if (!ripple) return;
    const all = [...ripple.cause, ...ripple.effect];
    const [b, v] = [rf.getNodesBounds(all), document.querySelector(".react-flow")!.getBoundingClientRect()];
    const fits = b.width * PAINT_ZOOM < v.width - 60 && b.height * PAINT_ZOOM < v.height - 102;
    void rf.fitView({ ...on(fits ? all : ripple.cause), minZoom: HIT_ZOOM });
  }, [ripple, rf]);
  const far = useFlow((s) => s.transform[2] < FAR);
  const switched = ripple?.cause.join();
  useEffect(() => {
    if (switched && !moved.current && switched.split(",").some(hidden)) showHit();
  }, [switched]); // eslint-disable-line react-hooks/exhaustive-deps
  const sel = useRef(selected);
  sel.current = selected;
  // the diagram (or its issues) is the truth; selection alone must not reset a drag in progress
  const shown = useRef(open);
  const shownReg = useRef(state.registry);
  const shownMarks = useRef(state.marks);
  const dragging = useRef(false);
  useEffect(() => {
    // a drag in progress keeps its block; the move's own reply redraws afterwards
    if ((shown.current === open && shownReg.current === state.registry && shownMarks.current === state.marks) || dragging.current) return;
    shownMarks.current = state.marks;
    shownReg.current = state.registry; // the initial state is this already, and re-setting it would lose the measured sizes
    shown.current = open;
    const f = toFlow(open.diagram, open.ports, open.issues, sel.current, state.registry, state.marks);
    // keep each block's measured size: React Flow hides a block with none until its observer fires, and it never fires when the size did not change
    setNodes((ns) => f.nodes.map((n) => ({ ...n, measured: ns.find((o) => o.id === n.id)?.measured })));
    setEdges(f.edges);
  }, [open, state.registry, state.marks]);
  // an arrange moved everything: fit once the new positions are drawn
  const fit = useRef(state.fit);
  useEffect(() => {
    if (fit.current === state.fit) return;
    fit.current = state.fit;
    const h = setTimeout(() => void rf.fitView(FIT), 50);
    return () => clearTimeout(h);
  }, [state.fit, rf]);
  // the issue pill selects a block from outside; a click already did this, so it is then a no-op
  useEffect(() => {
    if (selected === undefined) return;
    setNodes((ns) => ns.map((n) => (n.selected === (n.id === selected) ? n : { ...n, selected: n.id === selected })));
    // the pill may name a block outside the view: bring it in at the same zoom
    if (hidden(selected)) void rf.fitView({ nodes: [{ id: selected }], minZoom: rf.getZoom(), maxZoom: rf.getZoom() });
  }, [selected, rf]);

  const onNodesChange = useCallback((c: NodeChange<BlockNodeT>[]) => setNodes((ns) => applyNodeChanges(c, ns)), []);
  const onEdgesChange = useCallback((c: EdgeChange[]) => setEdges((es) => applyEdgeChanges(c, es)), []);
  const onSelectionChange = useCallback(
    ({ nodes: ns }: { nodes: { id: string }[] }) => {
      onSelect(ns.length === 1 ? ns[0]!.id : undefined);
      onPick(ns.map((n) => n.id));
    },
    [onSelect, onPick],
  );

  // the right-click menu: where it opened, and which blocks it acts on
  const [menu, setMenu] = useState<{ x: number; y: number; ids: string[] }>();
  const openMenu = (x: number, y: number, id: string) => {
    const picked = nodes.filter((n) => n.selected).map((n) => n.id);
    // right-click on a block outside the selection selects just that block
    const ids = picked.includes(id) ? picked : [id];
    if (!picked.includes(id)) {
      setNodes((ns) => ns.map((n) => (n.selected === (n.id === id) ? n : { ...n, selected: n.id === id })));
      onSelect(id);
      onPick([id]);
    }
    setMenu({ x, y, ids });
  };
  const closeMenu = useCallback((restore: boolean) => {
    setMenu((m) => {
      if (restore && m) setTimeout(() => document.querySelector<HTMLElement>(`.react-flow__node[data-id="${CSS.escape(m.ids[0]!)}"]`)?.focus());
      return undefined;
    });
  }, []);
  const at = (id: string): [number, number] => {
    const p = nodes.find((n) => n.id === id)?.position;
    return p ? [Math.round(p.x), Math.round(p.y)] : [0, 0];
  };
  // one request, so one undo step
  const add = (ops: Op[]) => {
    const copy = ops.flatMap((o) => (o.op === "add_block" ? [o.id] : [])).pop();
    // the new block is the one to work on next
    void edit(ops, { done: () => copy && (onSelect(copy), onPick([copy])) });
  };
  const duplicate = (ids: string[]) => add(duplicateOps(open.diagram.blocks, ids, at, DUP, open.diagram.programs));
  const copy = (ids: string[]) => {
    if (ids.length) clipboard.current = copyClip(open.diagram, ids, at);
  };
  /** `point` is on the screen; without one the paste lands where the pointer is, or in the middle of the canvas */
  const paste = (point = pointer.current) => {
    if (!clipboard.current) return;
    const r = document.querySelector(".react-flow")!.getBoundingClientRect();
    const p = rf.screenToFlowPosition(point ?? { x: r.left + r.width / 2, y: r.top + r.height / 2 });
    add(pasteOps(clipboard.current, open.diagram, [Math.round(p.x), Math.round(p.y)]));
  };
  const pointer = useRef<{ x: number; y: number }>(undefined);
  const keys = useRef<(e: KeyboardEvent) => void>(() => {});
  keys.current = (e) => {
    const what = shortcut(e);
    const ids = nodes.filter((n) => n.selected).map((n) => n.id);
    if (!what || (what === "copy" ? !ids.length : !clipboard.current)) return;
    e.preventDefault();
    if (what === "copy") copy(ids);
    else paste();
  };
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => keys.current(e);
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);
  const [renaming, setRenaming] = useState<string>();
  const rename = (id: string, to: string, refuse: (why: string) => void) =>
    void edit([{ op: "rename_block", id, to }], {
      done: () => {
        setRenaming(undefined);
        onSelect(to);
        onPick([to]);
      },
      onError: (e) => refuse(say(e)),
    });
  const disabled = (ids: string[]) => ids.every((id) => open.diagram.blocks.find((b) => b.id === id)?.disabled);
  const toggle = (ids: string[]) => {
    const to = !disabled(ids);
    void edit(ids.map((id) => ({ op: "set_disabled", id, disabled: to })));
  };
  const remove = (ids: string[]) => void edit(removeOps(ids.map((id) => ({ id })), edges.filter((e) => e.selected)));

  // one box per group present, from where the blocks are now
  const boxes = useMemo(() => {
    if (!subsystems) return [];
    const at = new Map(nodes.map((n) => [n.id, n.position]));
    const by = new Map<string, [number, number, number, number]>();
    for (const b of open.diagram.blocks) {
      const group = state.registry.find((t) => t.name === b.type)?.group ?? "";
      const p = at.get(b.id);
      if (!group || !p) continue;
      const [w, h] = size(open.diagram, b, state.registry);
      const r = by.get(group) ?? [Infinity, Infinity, -Infinity, -Infinity];
      by.set(group, [Math.min(r[0], p.x), Math.min(r[1], p.y), Math.max(r[2], p.x + w), Math.max(r[3], p.y + h)]);
    }
    return [...by].map(([group, r]) => ({ group, x: r[0] - PAD, y: r[1] - PAD, w: r[2] - r[0] + 2 * PAD, h: r[3] - r[1] + 2 * PAD }));
  }, [subsystems, nodes, open.diagram, state.registry]);

  const typeOf = (id: string) => open.diagram.blocks.find((b) => b.id === id)?.type ?? "";
  // double-click or Enter: into a block that has an inside, else to its parameters
  const enter = (id: string) => (typeOf(id) === "feeder" ? onInside(id) : onEditParameters(id));
  const types = menu?.ids.map(typeOf) ?? [];
  return (
    <>
    <ReactFlow
      key={open.name}
      nodes={nodes}
      edges={edges}
      nodeTypes={nodeTypes}
      className={`${state.paint ? "painted" : ""}${far ? " far" : ""}`}
      colorMode={state.theme}
      connectionMode={ConnectionMode.Loose}
      deleteKeyCode={DELETE}
      multiSelectionKeyCode={MULTI}
      zoomOnDoubleClick={false}
      onNodeDoubleClick={(_, n) => enter(n.id)}
      onKeyDown={(e) => {
        // Enter on the focused node itself (not on a field inside it)
        const el = (e.target as HTMLElement).closest<HTMLElement>(".react-flow__node");
        if (e.key === "Enter" && el && el === e.target) {
          e.preventDefault(); // or the same key press also presses the button that gets the focus
          enter(el.dataset.id!);
        }
        if (el && el === e.target && (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey))) {
          e.preventDefault();
          const r = el.getBoundingClientRect();
          openMenu(r.left + r.width / 2, r.top + r.height / 2, el.dataset.id!);
        }
      }}
      onNodeContextMenu={(e, n) => {
        e.preventDefault();
        openMenu(e.clientX, e.clientY, n.id);
      }}
      onPaneClick={() => setMenu(undefined)}
      onPaneContextMenu={(e) => {
        e.preventDefault();
        setMenu(clipboard.current && { x: e.clientX, y: e.clientY, ids: [] });
      }}
      onMouseMove={(e) => (pointer.current = { x: e.clientX, y: e.clientY })}
      onMouseLeave={() => (pointer.current = undefined)}
      onMoveStart={(e) => {
        if (e) moved.current = true; // without an event it is a fit
        setMenu(undefined);
      }}
      onNodesChange={onNodesChange}
      onEdgesChange={onEdgesChange}
      onSelectionChange={onSelectionChange}
      onConnectStart={(_, p) => p.nodeId && p.handleId && onDragFrom?.({ block: p.nodeId, port: portName(p.handleId) })}
      onConnectEnd={() => onDragFrom?.(undefined)}
      onConnect={(c) =>
        canConnect(c, open.ports)
          ? void edit([connectOp(c, open.ports)])
          : dispatch({ type: "toast", text: `${c.source}.${c.sourceHandle} and ${c.target}.${c.targetHandle} carry different kinds of signal` })
      }
      onNodeDragStart={() => (dragging.current = true)}
      onNodeDragStop={(_, __, dragged) => {
        dragging.current = false;
        void edit(dragged.map((n) => moveOp(n.id, [Math.round(n.position.x), Math.round(n.position.y)])));
      }}
      onDelete={({ nodes: ns, edges: es }) => void edit(removeOps(ns, es))}
      onDragOver={(e) => {
        e.preventDefault();
        e.dataTransfer.dropEffect = "copy";
      }}
      onDrop={(e) => {
        const type = e.dataTransfer.getData(DRAG_TYPE);
        if (!type) return;
        e.preventDefault();
        const p = rf.screenToFlowPosition({ x: e.clientX, y: e.clientY });
        void edit([addOp(open.diagram, type, [Math.round(p.x), Math.round(p.y)])]);
      }}
      minZoom={0.1}
      proOptions={{ hideAttribution: true }}
    >
      <Background color="var(--dot)" gap={20} size={1} />
      <Controls showInteractive={false} fitViewOptions={FIT} onZoomIn={() => (moved.current = true)} onZoomOut={() => (moved.current = true)} />
      {nodes.length >= MAP_FROM && <MiniMap style={{ width: 150, height: 110 }} pannable zoomable nodeColor={(n) => HIT[rippleOf(state, n.id) ?? "none"]} />}
      {state.run?.ripple && (
        <Panel position="top-center" className="ripple" role="status">
          <span className="switched">switched: {state.run.ripple.tags.slice(0, 3).join(", ")}{state.run.ripple.tags.length > 3 && ` and ${state.run.ripple.tags.length - 3} more`}</span>
          <span className="changed">{changedBy(state.run.ripple.effect.length)}</span>
          {state.run.ripple.cause.length > 0 && <button className="btn" onClick={showHit}>Show</button>}
        </Panel>
      )}
      {state.paint && state.paint.scales.length > 0 && (
        <Panel position="top-left" className="scale" aria-label="Colours of the result">
          {state.paint.scales.map((s) => (
            <div key={s.title}>
              <b>{s.title}</b>
              {s.lo === s.hi ? (
                <><i className={`${s.hue}1`} /> {s.lo} everywhere</>
              ) : (
                <>{s.lo} {[0, 1, 2, 3, 4].map((n) => <i key={n} className={`${s.hue}${n}`} />)} {s.hi}</>
              )}
            </div>
          ))}
        </Panel>
      )}
      {boxes.length > 0 && (
        <ViewportPortal>
          {boxes.map((b) => (
            <div
              key={b.group}
              className="subsystem"
              data-group={b.group}
              style={{ transform: `translate(${b.x}px, ${b.y}px)`, width: b.w, height: b.h, "--c": groupColor(b.group) } as React.CSSProperties}
            >
              <span>{b.group}</span>
            </div>
          ))}
        </ViewportPortal>
      )}
    </ReactFlow>
    {menu && (
      <BlockMenu
        x={menu.x}
        y={menu.y}
        ids={menu.ids}
        types={types}
        onClose={closeMenu}
        onEdit={() => onEditParameters(menu.ids[0]!)}
        onLadder={() => onLadder(menu.ids[0]!)}
        onInside={() => onInside(menu.ids[0]!)}
        onDuplicate={() => duplicate(menu.ids)}
        onDelete={() => remove(menu.ids)}
        onRename={() => setRenaming(menu.ids[0])}
        onCopy={() => copy(menu.ids)}
        onPaste={() => paste({ x: menu.x, y: menu.y })}
        off={disabled(menu.ids)}
        onDisable={() => toggle(menu.ids)}
      />
    )}
    {renaming && <RenameDialog id={renaming} onClose={() => setRenaming(undefined)} onRename={(to, refuse) => rename(renaming, to, refuse)} />}
    </>
  );
}

export function Canvas(props: Props) {
  return (
    <ReactFlowProvider>
      <Flow {...props} />
    </ReactFlowProvider>
  );
}
