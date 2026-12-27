# Water coefficients

Every constant in `src/model/diagram/fluid.rs` that a water block publishes, with its source and head convention.
Verification claim: the code computes these equations; plant fidelity is not claimed.

| Constant | Value | Unit | Source | Head convention | Validity |
|---|---|---|---|---|---|
| `G` | 9.81 | m/s2 | standard gravity (rounded) | n/a | assumption: rounded standard value |
| `RHO` | 1000 | kg/m3 | fresh water near 4-20 C | n/a | assumption: temperature effect under 0.2% |
| `H_LIN` | 0.01 | m | numerical device, no source | head difference below which flow is linear in head | assumption: keeps explicit integration from chattering at equal levels; the 1 cm segment bounds the stability check |
| weir `cw` | `CD_BROAD * (2/3) * sqrt(2g/3)` = 1.6197 (SI) | m^0.5/s | USBR Water Measurement Manual, ch. 2, eq. 2-38/2-39: `Q = Cd (2/3) sqrt(2g/3) L H1^1.5`, so `cw = 1.705 * Cd` | total head `H1` above the crest, approach velocity neglected (ferrofire's pools have no velocity head) | broad crest. Two lengths: `L_w` is the crest width across the flow (ferrofire's `length`); `L_c` is the crest length along the flow, used only in `H1/L_c`. Assumed operating point `H1/L_c` = 0.2 |
| `CD_BROAD` | 0.95 | - | Bos, M.G. (ed.), *Discharge Measurement Structures*, ILRI Pub. 20, 3rd ed., 1989 (edepot.wur.nl/64285), sec. 4.1.2, eq. 4-2, p. 122: `Cd = 0.93 + 0.10 H1/L` (the page cites Bos 1985), here at the assumed `H1/L_c = 0.2`. `H1` is the energy head above the crest and the book's `L` (`L_c` here) is the crest length in the direction of flow. Eq. 1-36, p. 30, gives the form of `Q` that `cw` uses | as weir | round-nose horizontal broad-crested weir, `0.08 <= H1/L_c <= 0.7` (sec. 4.1.4, p. 128), so 0.2 is inside. The same section puts the lower limit of the measured head `h1` at 0.06 m or `0.05 L_c`, whichever is greater. Eq. 4-3, p. 122, gives the error in `Cd`: `+/-(3 abs(H1/L_c - 0.55)^1.5 + 4)` percent, about 4.6% at 0.2. ferrofire holds `Cd` at 0.95 for every head: eq. 4-2 gives 0.938 at 0.08 and 1.00 at 0.7 |
| spillway `cd` | 0.61 | - | USBR Water Measurement Manual, ch. 9, eq. 9-1b/9-2: free flow under a gate, full contraction, about +/-2-3% (verified from the chapter text: ch. 9 sec. 5 gives `Cd = 0.61, as determined experimentally` for eq. 9-1b; sec. 8 gives eq. 9-2 `Q = 0.61 (1+0.15r) a sqrt(2gh)` for suppressed contraction, about +/-3.0 percent, and says it can be used for sluice gates; sec. 4 item 13 gives the free-flow head as upstream surface to the centre of the opening. The `+/-2-3%` earlier quoted was loose: the chapter states +/-3.0 percent) | head from the upstream water surface to the centre of the opening: `ha - crest - opening/2`, held at `opening/2` while `ha - crest <= opening` | gate lip under water, `ha - crest > opening`. At low water the flow is free over the sill: ferrofire takes the smaller of this law and the weir law (see Spillway free flow below) |
| turbine `eta` | 0.9 | - | assumption: typical large Francis/Kaplan peak efficiency, no source cited | `dh = ha - hb` | assumption |
| pump `eta` | 0.8 | - | assumption: the figure the `pump-station` template assumes, no source cited | `H = hb - ha`, the head between its two nodes | assumption |
| pump curve | user (`shutoff_head`, `rated_head`, `rated_flow`) | m, m, m3/s | parabola `H = shutoff_head n^2 - k Q^2` through the two points; the `n^2` term is the pump affinity law, textbook form, no source read here | as pump `eta` | not verified |
| valve `cv` | user (required) | m3/s per sqrt(m) | `cv = Cd * A * sqrt(2g)`; not a US Cv or Kv | `dh = ha - hb` | no default |
| miter gate `cv_open` | user (required) | m3/s per sqrt(m) | as valve | `dh = ha - hb` | no default |

## Spillway free flow

With `h = ha - crest` and `x = opening`, the spillway gate publishes the smaller of two flows:

- weir: `cw * width * h^1.5`, with the default `cw` of the weir block
- orifice: `cd * width * x * sqrt(2g * max(h - x/2, x/2))`

With the default `cd`, the weir law governs up to `h` = 1.31 `x`. Above that the orifice law governs.
The flow is continuous and never falls as the water rises.

Limit: the free-flow range uses the weir coefficient of the weir block. It is not a cited gate calibration.
A real gate leaves free flow near `h/x` of 1.25 to 1.5. This figure is not from a source read here.
The `cw` parameter of the weir block does not apply to the spillway.

Ogee spillways (C about 2.15 SI at design head, EM 1110-2-1603) are not a ferrofire block; not read.
