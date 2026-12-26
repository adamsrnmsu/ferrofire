# WECC-style control mode on the inverter block

Bead: `ferrofire-chz` (names check: `ferrofire-lvi`). Builds on `2026-11-28-ibr-blocks-design.md`.

## Intent

`inverter` gets `mode: wecc`: the parts of REGC_A, REEC_A and REPC_A that a 50 ms step with one power flow per step can
show. Currents instead of powers, a current limit with P or Q priority, voltage dip injection, and a plant voltage and
frequency droop. It is not a validated WECC model, and no result of it is compared with a WECC tool.

## Goals

1. `mode: wecc` on `inverter`. Same ports, same power sources (`p_dc` or `p_set`), same `pq` bus rule, same tags.
2. REGC_A and REEC_A behavior: active and reactive current commands, lags, current limit with priority, voltage dip
   logic, power order lag and ramps.
3. REPC_A behavior, off unless its params are given: plant voltage control with reactive droop, frequency droop.
4. `following` and `forming` lower byte for byte as today.

## Non-goals

- Inner control loops: PLL, current loops, the REEC Q and V PI loops (`VFlag`, `QFlag`), constant power factor.
- REGC_A low-voltage active current management and LVPL (`Lvplsw`, `Zerox`, `Brkpt`, `Lvpl1`, `Lvpnt0`, `Lvpnt1`),
  high-voltage reactive current management (`Volim`, `Iolim`, `Khv`) and `Iqrmax`, `Iqrmin`. The first two act faster
  than the step.
- REEC_A VDL1 and VDL2 tables, `Thld`, `Thld2`, `Iqfrz`.
- REPC_A line drop compensation (`Rc`, `Xc`), plant Q control (`RefFlag` 0), lead-lag (`Tft`, `Tfv`), `emax`, `emin`,
  the active power PI (`Kpg`, `Kig`), a remote regulated bus, several inverters under one controller.
- WTGT and the other wind drive train models. REEC_B, C, D and E.

## Decisions

1. **A third `mode`, not a new block.** Ports, wiring, bus rule and tags are the same.
2. **States are currents** in pu of `mbase`. `p = ip * v * mbase`, `q = iq * v * mbase`, with `v` from the last solve,
   as `following` reads it. `iq` is positive when it injects reactive power.
3. **Every lag is at least `2 * dt`**, as `tg` is now. A time constant of 0.02 s is therefore 0.1 s at `dt` 0.05.
4. **The current limit holds on the delivered pair.** The priority rule (`mva_limit`, with `imax` as the radius) is
   applied to the commands and again to the lagged `ip`, `iq`, so a ramp can never push them past `imax`.
5. **`priority: p|q`** stays (default `p`); it is REEC `PQFLAG` 1 and 0. No second param for the same thing.
6. **Dip logic.** `dip = vf < vdip or vf > vup`, `vf` the voltage behind `trv`. Only while `dip`, the injection
   `clamp(kqv * deadband(vref0 - vf, dbd1, dbd2), iql1, iqh1)` is added to the `iq` command, and the power order is
   frozen. The sources describe this logic in words and a diagram image; this reading is **unverified**.
7. **`vref0` is a param (1.0)**, not taken from the first solve.
8. **`rrpwr` limits rising `ip` only** (the REGC_A recovery ramp), in pu current per second. `rrpwr_dn` is refused.
9. **Plant control sits in the same block**, on its own bus voltage and its own Q. The voltage loop is on when `kp` or
   `ki` is given; the frequency droop when `ddn` or `dup` is given.
10. **The mode has its own grid response.** `vv_v`, `vv_q`, `fw_db_hz`, `fw_k`, `uf_db_hz`, `uf_k` are refused with
    `wecc`; the new params are refused with `following` and `forming`.

## Equations

`Pref` is the existing `p_target` (MW) divided by `mbase`, with its floor and ceiling. `Qx` is `q_set / mbase` (0 when
unwired). `live` is the existing test (bus at 0.01 pu or more and `enable` not 0). `lag(u, T)` is `x' = (u - x) / T`.

Plant (stage 2):

- `e = vref - (lag(v, tfltr) + kc * lag(q / mbase, tfltr))`, then the dead band of half width `dbd`.
- Both dead bands are the offset form: `deadband(x, lo, hi) = max(x - hi, 0) + min(x - lo, 0)`, so 0 inside and the
  distance to the edge outside. The plant one is `deadband(e, -dbd, dbd)`. The sources do not settle this form;
  it is **unverified**.
- `qi' = ki * e`, clamped to `[qmin, qmax]`, frozen while `v < vfrz` or not live (a disabled
  inverter must not wind up). The state exists only when `ki` is above 0.
- `Qref = clamp(Qx + kp * e + qi, qmin, qmax)`. With the loop off, `Qref = clamp(Qx, qmin, qmax)`.
- `ef = (f0 - hz) / f0`; `dP = ddn * min(ef - fdbd1, 0) + dup * max(ef - fdbd2, 0)`;
  `Pplant = clamp(Pref + dP, floor, ceil)`. So a curtailed plant can rise and a full DC source cannot.

Electrical control and converter:

- `vf = lag(v, trv)`, seeded from the initial solve of the case. That solve comes before any diagram drive is applied,
  so a drive that moves the voltage a lot at t = 0 can start as a dip.
- `pord' = 0` while `live and dip`, else `clamp((P - pord) / tpord, dpmin, dpmax)`, `P` = `Pplant` or 0 when not live.
- `ipcmd = pord / max(vf, 0.01)`; `iqcmd = Qref / max(vf, 0.01) + (dip ? iqinj : 0)`.
- limit `(ipcmd, iqcmd)` with `priority` and `imax`; `ip = lag(ipcmd, tg)` with the `rrpwr` ramp, `iq = lag(iqcmd, tg)`;
  0 targets when not live.
- out: limit `(ip, iq)` again, times `v * mbase`; `dc_limit: instant` then cuts `p` to `p_avail` as today. `p`, `q`
  read 0 when not live. `p_avail`, `p_curt`, `status`, `hz`, `v` as today.

## Params

New, all optional. "A" marks a default that ANDES uses (a tool default, not a WECC value); "ours" is our choice.

| Param | Model | Default | From |
|---|---|---|---|
| `imax` (pu current) | REEC_A Imax | 1.0 | ours |
| `trv`, `tpord` (s) | REEC_A Trv, Tpord | 0.02 | A |
| `vdip`, `vup` (pu) | REEC_A Vdip, Vup | 0.8, 1.2 | A |
| `dbd1`, `dbd2` (pu) | REEC_A dbd1, dbd2 | -0.02, 0.02 | A |
| `kqv` | REEC_A Kqv | 1 | A |
| `iqh1`, `iql1` (pu) | REEC_A Iqh1, Iql1 | 999, -999 | A |
| `vref0` (pu) | REEC_A Vref0 | 1.0 | A |
| `dpmax`, `dpmin` (pu/s) | REEC_A dPmax, dPmin | 999, -999 | A |
| `kp`, `ki` | REPC_A Kp, Ki | 0, 0 (loop off) | ours |
| `kc` | REPC_A Kc | 0 | A |
| `vref` (pu) | REPC_A voltage reference | 1.0 | ours; name **unverified** |
| `dbd` (pu) | REPC_A dbd | 0 | ours; symmetric use **unverified** |
| `tfltr` (s), `vfrz` (pu) | REPC_A Tfltr, Vfrz | 0.02, 0.8 | A |
| `ddn`, `dup` (pu P per pu f) | REPC_A Ddn, Dup | 0, 0 (off) | ours |
| `fdbd1`, `fdbd2` (pu f) | REPC_A fdbd1, fdbd2 | 0, 0 | A |

Kept from the block: `mbase`, `pmax`, `pmin`, `qmax`, `qmin`, `tg` (REGC_A Tg, 0.02), `rrpwr` (REGC_A Rrpwr, off),
`priority`, `dc_limit`.

Names checked 2026-12-24 and again for `ferrofire-lvi` on 2026-12-26 (also against EPRI 3002027129) in secondary sources, not in the WECC documents:

- <https://www.powerworld.com/WebHelp/Content/TransientModels_HTML/Machine%20Model%20REGC_A.htm>
- <https://www.powerworld.com/WebHelp/Content/TransientModels_HTML/Exciter%20REEC_A.htm>
- <https://www.powerworld.com/WebHelp/Content/TransientModels_HTML/Plant%20Controller%20REPC_A.htm>
- <https://docs.andes.app/en/v1.9.3/groupdoc/RenExciter.html> (defaults; also `RenPlant.html`, `RenGen.html`)

## Errors

Same shape as today, `block <id>: param <p> ...`: unknown `mode` (now `following | forming | wecc`); a param of another
mode; `imax`, `trv`, `tpord`, `tfltr` not above 0; `kqv`, `kp`, `ki`, `kc`, `dbd`, `ddn`, `dup` negative; `dbd1` or
`fdbd1` above 0, `dbd2` or `fdbd2` below 0; `vdip` above `vup`; `iql1` above `iqh1`; `dpmin` above 0, `dpmax` below 0.
All new params, and `qmin`, `qmax` in this mode, are literal numbers. The new params have the registry kind `Const`
(`opt_const`), so the parameter check refuses text and the studio does the same without a change. `qmin` and `qmax`
stay `Num` and are checked as literals in this mode only.

The new params are refused in `following` and `forming` with `needs mode: wecc`. In `forming`, the params that are also
valid in `wecc` (`priority`, `rrpwr`, `qmax`, `qmin`, `dc_limit`) say `is for mode: following or mode: wecc`; the other
`following` params keep today's message.

## Tests

In `tests/ibr.rs`, on a stiff bus (line reactance near 0), so `v` is 1.

- A `p_set` step follows two equal lags, `P * (1 - (1 + t/T) * exp(-t/T))`, within a step-size tolerance.
- `mbase` 10, `p_set` 9, `q_set` 6: P priority p 9, q 4.359; Q priority q 6, p 8.
- `vdip` 1.05 and `vref0` 1.2 force a dip: `q = kqv * (0.2 - 0.02) * mbase`, and `p` does not follow `p_set`.
- `rrpwr`: `p` rises by at most that rate and falls with the lag only.
- Droop, `ki` 0: `q / mbase = kp * (vref - 1) / (1 + kp * kc)`. With `ki` above 0: `(vref - 1) / kc`.
- Plant with `vref` outside the dead band: `q / mbase = kp * (vref - 1 - dbd) / (1 + kp * kc)` with `ki` 0.
- Frequency droop: `p` equals the formula at the `hz` the block reads, on both sides of the dead band, and is unchanged
  inside it.
- Every refusal above. A `following` diagram lowers to the same document as before.

## Risks

- `v` is one step old. A large `kqv` or `kp` on a weak bus can oscillate. The docs say so; no damping is added.
- At `dt` 0.05 the fast lags are 0.1 s, slower than the real converter.
- A power order frozen by a dip that does not clear stays frozen. This includes a start into a low voltage.
- The dip and plant equations are our reading of secondary sources. The docs must not call this a WECC model.
