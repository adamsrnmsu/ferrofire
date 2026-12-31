import { useRef, useState } from "react";
import type { Clock } from "./api";
import { goBack, lookAt, setClock, sig } from "./live";
import { say, useStore } from "./store";

/** The stops of the speed slider, in seconds of the run per second. */
export const SPEEDS = [0.1, 0.2, 0.5, 1, 2, 5, 10, 20, 50];
/** The stop nearest to a speed (an agent can ask for one between two). */
export const stop = (speed: number) => SPEEDS.reduce((best, s, i) => (Math.abs(Math.log(s / speed)) < Math.abs(Math.log(SPEEDS[best]! / speed)) ? i : best), 0);

/** A speed in words. `scale` is how much faster than the real plant the model is built to run. */
export function words(speed: number, scale = 1): string {
  const x = speed * scale;
  if (x === 1) return "real time";
  return x > 1 ? `${scale === 1 ? "" : `${sig(x)} times `}faster than real time` : `${scale === 1 ? "" : `${sig(1 / x)} times `}slower than real time`;
}

const UNITS: [string, number][] = [["1 second", 1], ["1 minute", 60], ["1 hour", 3600], ["1 day", 86400], ["1 year", 31_536_000]];
/** How long the shortest unit of the model's own clock that can be watched takes: "1 hour in 10 s". */
export function modelClock(speed: number, scale: number): string {
  const [unit, s] = UNITS.find(([, s]) => s / (speed * scale) >= 1) ?? UNITS[UNITS.length - 1]!;
  return `${unit} in ${sig(s / (speed * scale), 2)} s`;
}

/** What to say when the computer does not reach the speed that was asked for. */
export const behind = (c: Clock) => (!c.paused && c.reached < 0.9 * c.speed ? `This computer reaches only ${sig(c.reached, 2)}x` : undefined);

const Turtle = () => (
  <svg viewBox="0 0 24 24" aria-hidden="true">
    <path d="M3 15a7.5 7 0 0 1 15 0zM5.5 15.8h3V19h-3zM13 15.8h3V19h-3zM3.4 14.2 1 16.6l3 .1z" />
    <ellipse cx="20.3" cy="13.2" rx="2.7" ry="2.2" />
  </svg>
);
const Rabbit = () => (
  <svg viewBox="0 0 24 24" aria-hidden="true">
    <ellipse cx="9.5" cy="15" rx="6.6" ry="4.6" />
    <circle cx="17.2" cy="11.6" r="3.2" />
    <circle cx="2.8" cy="13.4" r="1.7" />
    <path d="M15.4 10C12.8 6 12.4 2.4 13.8 2c1.5-.4 3 3.300 3.300 7zM17.600 9c-.2-3.600.8-6.700 2.200-6.500 1.500.3.9 4.300-.6 7.300zM5 17.500h5.500V20H5zM13 17h4.500v3H13z" />
  </svg>
);

/** The time of a run: stand still, one step, the past as a slider, and how fast it goes. */
export function TimeBar() {
  const { state, dispatch } = useStore();
  const run = state.run;
  const live = state.live ?? run;
  const clock = live?.clock;
  // where the pointer is while a moment is on its way
  const [drag, setDrag] = useState<number>();
  const want = useRef<number>(undefined);
  const busy = useRef(false);
  // whether the run went on before the past was looked at
  const went = useRef(false);
  if (!state.open || !run || !live || !clock) return null;
  const name = state.open.name;
  const toast = (e: unknown) => dispatch({ type: "toast", text: say(e) });
  const set = (c: Parameters<typeof setClock>[1]) => void setClock(name, c).catch(toast);
  const looking = state.live !== undefined;

  const now = Math.ceil(live.t);
  const from = Math.min(now, Math.ceil(clock.from ?? now));
  const at = drag ?? (looking ? Math.round(run.t) : now);

  // one question at a time, and only the answer to the last one counts
  const look = async (t: number) => {
    setDrag(t);
    want.current = t;
    if (busy.current) return;
    busy.current = true;
    if (!looking) went.current = !clock.paused;
    try {
      while (want.current !== undefined) {
        const asked: number = want.current;
        const e = await lookAt(name, asked);
        if (want.current === asked) {
          want.current = undefined;
          dispatch({ type: "look", run: e });
        }
      }
    } catch (e) {
      want.current = undefined;
      toast(e);
    }
    busy.current = false;
    setDrag(undefined);
  };
  const leave = () => {
    want.current = undefined;
    setDrag(undefined);
    dispatch({ type: "look", run: undefined });
  };
  const toNow = () => {
    leave();
    if (went.current) set({ paused: false });
  };
  // the way back shows as an event of the run itself, which ends the look
  const goOn = () => void goBack(name, run.t).catch(toast);

  const i = stop(clock.speed);
  const slip = behind(clock);
  const scale = state.open.diagram.time_scale;
  return (
    <section className="timebar" aria-label="Time of the run">
      {clock.locked ? (
        <span className="sub">{clock.locked}</span>
      ) : (
        <div className="past">
          <span className="act">
            {looking ? (
              <button className="btn pri" disabled={!!clock.no_back} onClick={goOn}>
                Go on from here
              </button>
            ) : (
              <>
                <button className="btn" onClick={() => set({ paused: !clock.paused })}>
                  {clock.paused ? "▶ Go on" : "❚❚ Pause"}
                </button>
                <button className="btn" title={`Stand still and take one step of ${sig(state.open.diagram.dt)} s`} onClick={() => set({ step: true })}>
                  One step
                </button>
              </>
            )}
          </span>
          <span className="mono from" title="The oldest moment that is kept">
            {from} s
          </span>
          <input
            type="range"
            aria-label="Moment of the run"
            aria-valuetext={at < now ? `${at} s, ${now - at} s before now` : `${now} s, now`}
            min={from}
            max={now}
            step={1}
            value={at}
            disabled={from >= now}
            style={{ "--at": `${(100 * (at - from)) / Math.max(1, now - from)}%` } as React.CSSProperties}
            onChange={(e) => (Number(e.target.value) >= now ? toNow() : void look(Number(e.target.value)))}
          />
          <button className={looking ? "btn now" : "btn now on"} disabled={!looking} onClick={toNow}>
            {looking ? "Back to now" : "● Now"}
          </button>
          <span className="mono">{at < now ? `t=${at} s, ${now - at} s ago` : `t=${live.t.toFixed(1)} s`}</span>
        </div>
      )}
      <div className="speed">
        <button className="btn icon" aria-label="Slower" title="Slower" disabled={!!clock.locked || i === 0} onClick={() => set({ speed: SPEEDS[i - 1]! })}>
          <Turtle />
        </button>
        <span className="stops">
          <input
            type="range"
            aria-label="Speed"
            aria-valuetext={`${sig(clock.speed)}x, ${words(clock.speed, scale)}`}
            min={0}
            max={SPEEDS.length - 1}
            step={1}
            value={i}
            disabled={!!clock.locked}
            onChange={(e) => set({ speed: SPEEDS[Number(e.target.value)]! })}
          />
          <span aria-hidden="true">
            {SPEEDS.map((s) => (
              <span key={s} className={s === clock.speed ? "on" : ""}>
                {s}
              </span>
            ))}
          </span>
        </span>
        <button className="btn icon" aria-label="Faster" title="Faster" disabled={!!clock.locked || i === SPEEDS.length - 1} onClick={() => set({ speed: SPEEDS[i + 1]! })}>
          <Rabbit />
        </button>
        <span role="status">
          {looking ? (
            <>
              <b>You are looking at the past.</b>{" "}
              {clock.no_back ? `The run cannot go on from here: ${clock.no_back}.` : "Go on from here forgets what came after."}
            </>
          ) : (
            <>
              <b>{sig(clock.speed)}x:</b> {words(clock.speed, scale)}
              {clock.paused && ", when it goes on"}
            </>
          )}
        </span>
        {slip && <span className="slip">{slip}</span>}
        {scale !== undefined && (
          <span className="sub">
            Model clock: {modelClock(clock.speed, scale)}. The diagram is built that way. A clock block only counts the hours, it does not set the speed.
          </span>
        )}
      </div>
    </section>
  );
}
