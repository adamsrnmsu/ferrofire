# Sun position, turbine wake, weather series and a wind collector template

Bead: `ferrofire-9dp`. Builds on `2026-11-28-ibr-blocks-design.md`, which left these out.

## Goals

1. A `sun` block: latitude, longitude, day and hour in, plane-of-array irradiance out, to wire to `pv.g`.
2. A Jensen (Park) wake factor on `wind_turbine`, for one turbine behind others in a row.
3. Weather as a time series with the blocks that exist (`constant`, `integrator`, `lookup1d`).
4. A template `wind-collector`: turbines in two strings on lines, one collector bus, one step-up transformer.

Existing models and diagrams lower byte for byte as today.

## Non-goals

- Clouds, a measured weather file reader, a CSV input kind, a new time or clock block.
- Atmospheric refraction, horizon shading, row-to-row shading of panels, trackers, anisotropic sky models.
- Sunrise and sunset times, leap years, dates (the input is a day number).
- Wind direction, partial wake overlap, a `Ct` curve, turbulence, wake delay in time.
- Cable data for the collector. The line numbers are chosen.

## Decisions

1. **A new `sun` block in group `ibr`, not params on `pv`.** `pv` does not change. The irradiance is a port that can be
   published and can feed several arrays.
2. **NOAA "General Solar Position Calculations"** (<https://gml.noaa.gov/grad/solcalc/solareqns.PDF>, read
   2026-12-24) for declination, equation of time, hour angle and zenith. It needs only `sin` and `cos`, which the
   expression language has. SPA is more exact and far larger.
3. **Incidence angle** by the closed form in the surface angles (Duffie and Beckman; read at
   <https://courses.ems.psu.edu/eme810/book/export/html/472>). No solar azimuth is needed, so no `acos`.
4. **`hour` is an input**, not a state. A `constant` holds the sun still. A `constant` 1 into an `integrator`
   (`k` = 1/3600, `init` = start hour) moves it in real time, and a larger `k` runs the day faster. The same wire feeds
   the weather tables, so the two cannot drift apart. An hour past 24 works: every term is periodic or continuous.
5. **Clear sky when `dni` is not wired**: `dni = 1353 * 0.7^(AM^0.678)` W/m2, `AM = 1 / cos(zenith)`, whether `dhi`
   is wired or not. An unwired `dhi` is `0.1 *` the `dni` output, wired or clear sky (<https://www.pveducation.org/pvcdrom/properties-of-sunlight/air-mass>, read 2026-12-24). It is a
   rough clear-sky estimate, and the block is useful with no weather data.
6. **Isotropic sky and ground reflection** (formulas as in `pvlib/irradiance.py`, read 2026-12-24). `albedo`
   defaults to 0.25, the pvlib default.
7. **`azimuth` is a compass bearing**, default 180 (faces south). `tilt` defaults to 0 (flat). `utc_offset` defaults
   to 0, so `hour` is then UTC.
8. **The wake is per turbine, not per farm.** `upstream: n` says how many turbines stand in front, one `spacing_m`
   apart. A farm is several blocks, which is also what a collector network needs. A block without `upstream` is as
   today.
9. **Jensen deficit** of one turbine at distance `x`: `d(x) = (1 - sqrt(1 - ct)) / (1 + 2 * wake_k * x / rotor_m)^2`
   (equation 24 of <https://arxiv.org/abs/1702.00166>, read 2026-12-24). Several upstream turbines add as the root of
   the sum of squares (Katic; Table 1 of <https://arxiv.org/abs/2011.00894>, read 2026-12-24).
10. **`wake_k` defaults to 0.075**, the WAsP value for land; WAsP recommends 0.04 as a lower limit offshore
    (<https://wasp.dtu.dk/software/wasp/wake-effect-model>, read 2026-12-24).
11. **CSV means pasting columns into `lookup1d` `x` and `y`.** Ends are held. No new input kind fits better.
12. **The collector is a template made of present blocks**, with one `wind_turbine` and one `inverter` per turbine.

## Format

### `sun`

| Port or param | Kind | Default | Meaning |
|---|---|---|---|
| `hour` | in | required | local standard time, hours |
| `dni`, `dhi` | in, optional | clear sky, `0.1 * dni` | direct normal and diffuse horizontal, W/m2; negative reads as 0 |
| `g` | out | | plane-of-array irradiance, W/m2 |
| `cos_zenith`, `cos_aoi` | out | | cosine of the zenith angle and of the incidence angle on the panel |
| `dni`, `dhi` | out | | the values used (a port name can be both in and out, as `breaker.closed` is) |
| `lat`, `lon` | param | required | degrees, north and east positive |
| `day` | param | required | day of year, 1 to 366 |
| `utc_offset` | param | 0 | hours; MST is -7 |
| `tilt`, `azimuth` | param | 0, 180 | degrees |
| `albedo` | param | 0.25 | ground reflectance |

All params are literal numbers.

```
gamma = 2*pi/365 * (day - 1 + (hour - 12)/24)
eqtime = 229.18*(0.000075 + 0.001868 cos g - 0.032077 sin g - 0.014615 cos 2g - 0.040849 sin 2g)      (minutes)
decl = 0.006918 - 0.399912 cos g + 0.070257 sin g - 0.006758 cos 2g + 0.000907 sin 2g
       - 0.002697 cos 3g + 0.00148 sin 3g                                                             (radians)
tst = hour*60 + eqtime + 4*lon - 60*utc_offset                                                        (minutes)
w = tst/4 - 180                                                                                       (degrees)
cos_zenith = sin lat sin decl + cos lat cos decl cos w
s = azimuth - 180 (west positive), b = tilt
cos_aoi = sin decl sin lat cos b - sin decl cos lat sin b cos s + cos decl cos lat cos b cos w
          + cos decl sin lat sin b cos s cos w + cos decl sin b sin s sin w
ghi = dni * max(cos_zenith, 0) + dhi
g = dni * max(cos_aoi, 0) + dhi*(1 + cos b)/2 + albedo*ghi*(1 - cos b)/2
```

With `cos_zenith <= 0` (night): `g` is 0, wired inputs included (beam, diffuse and ground). The clear-sky `dni` is 0,
and so an unwired `dhi` on it is 0. The `dni` and `dhi` outputs still echo wired values. Guard the air mass so that a `cos_zenith` near 0 makes no `inf` or NaN.

### `wind_turbine` wake params

`upstream` (whole number 1 to 50), `spacing_m`, `rotor_m` (above 0), `ct` (above 0, below 1), `wake_k` (above 0,
default 0.075). All literal. The block then reads `v * (1 - sqrt(sum for j = 1..n of d(j * spacing_m)^2))` in place of
`v`, in the curve or table, and in `status` (cut-in and cut-out act on the speed at that rotor). The factor is a number
computed at lowering time, floored at 0 (a very dense row can push the sum past 1). The turbines all have the
same `rotor_m` and `ct`.

Limit: the factor is constant, so it applies also when the turbines in front are cut out. A waked turbine then keeps
producing above the free-stream cut-out speed (`ct` 0.8, one upstream: `v` = 27 reads as 22.1 m/s, under a `cut_out`
of 25) while an unwaked one has stopped. `docs/studio.md` says this next to the formula.

## Errors

Same shape as today, `block <id>: param <p> ...`:

- `sun`: `hour` not wired; `lat` outside -90 to 90; `lon` outside -180 to 180; `day` not a whole number from 1 to 366;
  `utc_offset` outside -14 to 14; `tilt` outside 0 to 180; `azimuth` outside 0 to 360; `albedo` outside 0 to 1; a
  param that is an expression.
- `wind_turbine`: `upstream` not a whole number from 1 to 50; with `upstream`, `spacing_m`, `rotor_m` or `ct` missing
  or out of range; `spacing_m`, `rotor_m`, `ct` or `wake_k` given without `upstream`.

## Tests

In `tests/ibr.rs` (and `tests/templates.rs`).

- **Sun against NREL SPA**, the published example in `spa_tester.c`
  (<https://midcdmz.nlr.gov/spa/spa_tester.c>, read 2026-12-24): 2003-10-17 12:30:30, UTC-7, lat 39.742476, lon
  -105.1786 (day 290, hour 12.508333), slope 30, surface azimuth -10 from south (`azimuth` 170). SPA gives zenith
  50.111622 and incidence 25.187000 degrees. These formulas give about 49.79 and 24.96. Tolerance 0.5 degrees.
- **Clear sky**, flat panel, same instant: `cos_zenith` 0.64554, `dni` 837.3, `g` = `dni * cos_zenith + 0.1 * dni`
  = 624.2 W/m2.
- Night reads 0, also with `dni` and `dhi` wired. Wired `dni` 800, `dhi` 100 on a tilted panel match the `g` formula.
  A moving clock moves `g`.
- Mixed wiring, flat panel, same instant: only `dni` 800 wired gives `dhi` 80 and `g` 596.4; only `dhi` 100 wired gives
  clear-sky `dni` 837.3 and `g` 640.5.
- **Wake**, closed form, `ct` 0.8, `wake_k` 0.075, 5 rotor diameters: one upstream turbine gives deficit 0.180502;
  two give `sqrt(0.180502^2 + 0.088446^2)` = 0.201006. Check `p_dc` on the cubic at `v` = 10, and a speed where the
  wake pushes a turbine below cut-in. Without `upstream` the lowered text is unchanged.
- **Weather**: `constant` to `integrator` to `lookup1d` to `wind_turbine.v` gives the table value at 0, between two
  points and past the last point.
- **Template**: it loads, solves and steps; each turbine's `p` matches its wake closed form; the power at the grid is
  the sum less a small positive line loss.

## Stages

1. `sun` block.
2. Wake params.
3. `wind-collector` template: the weather table and the wake together, and the docs for both.

## Risks

- The template clock does not wrap and `lookup1d` holds its ends: after one simulated day the wind stays at the last
  value. The template description says so.
- The NOAA formulas are about 0.35 degrees off SPA in declination on the test day. Near sunrise the clear-sky values
  are rough. The docs must say the block is an estimate.
- Each output expands the formulas of the ones before it unless it reads them by output name. Read by name
  (`<id>.cos_zenith`), as the battery `status` does.
- A `lookup1d` chain is one ternary per point. A year of hourly data is too long for it.
- Jensen with no partial overlap and a fixed row direction overstates the loss for most wind directions.
