# IEEE 8500 feeder against its published solutions, 2026-12-26

**Result: with the published regulator taps, ferrofire is within 1.04e-4 pu (balanced) and 1.32e-4 pu (unbalanced) of every published node voltage it has. Currents of 1 A or more are within 0.05%.**

- **ferrofire's model is the unbalanced secondary case** (`Master-unbal.dss`, `data/models/ieee8500.yaml`). The balanced network was exported from `Master.dss` for this check only.
- Data: `8500node.zip` from https://cmte.ieee.org/pes-testfeeders/resources/ (R. C. Dugan and R. F. Arritt, "The IEEE 8500-Node Test Feeder", 2010; `Solutions.zip` inside). No licence is stated, so it is never committed. Its SHA-256 is in `tests/golden/gen_ieee8500_published.py`.
- The solutions are an OpenDSS run of 2010. This is not a check independent of OpenDSS.
- Network: today's case from dss-extensions/electricdss-tst through `tools/dss-export`. Regulators are set to the solution's Taps sheet. Controls are not run. Capacitors are all on.
- Test: `tests/verify_ieee8500_published.rs`. Its limits are 1.2 to 1.6 times the gaps below. They pin this record and are not an accuracy claim.

## Differences

Each value is the absolute difference from the published solution.

| case | quantity | values | median | 99th percentile | worst | worst at |
|---|---|---|---|---|---|---|
| balanced | voltage (pu) | 8531 | 4.19e-5 | 1.01e-4 | 1.04e-4 | `SX2673320B.1` |
| balanced | voltage angle (deg) | 8531 | 2.49e-2 | 5.11e-2 | 5.37e-2 | `X2785531A.1` |
| balanced | current (A) | 22997 | 1.66e-3 | 5.37e-2 | 7.58e-2 | `line.ln5805761-1 2.2` |
| balanced | current, of 1 A or more (%) | 19797 | 7.99e-3 | 1.91e-2 | 4.75e-2 | `transformer.hvmv_sub 2.4` |
| balanced | current angle, of 1 A or more (deg) | 19797 | 2.79e-3 | 8.89e-3 | 1.30e-1 | `transformer.hvmv_sub 2.4` |
| balanced | terminal power (kW) | 12152 | 2.39e-2 | 6.59e-2 | 4.42e-1 | `line.cap_1b 1` |
| balanced | terminal power (kvar) | 12152 | 3.14e-2 | 6.11e-2 | 4.63e-1 | `transformer.feeder_regb 2` |
| balanced | feeder input, kW and kvar | 1 | 8.40e-2 | 8.40e-2 | 8.40e-2 | `line.hvmv_sub_connector` |
| balanced | losses (kW) | 1 | 1.85e0 | 1.85e0 | 1.85e0 | `total` |
| unbalanced | voltage (pu) | 8531 | 5.37e-5 | 1.26e-4 | 1.32e-4 | `SX3048209B.1` |
| unbalanced | voltage angle (deg) | 8531 | 2.39e-2 | 5.18e-2 | 5.47e-2 | `M1047713.1` |
| unbalanced | current (A) | 24174 | 1.63e-3 | 6.48e-2 | 9.21e-2 | `line.ln5896833-1 1.2` |
| unbalanced | current, of 1 A or more (%) | 21923 | 1.02e-2 | 2.28e-2 | 4.74e-2 | `transformer.hvmv_sub 2.4` |
| unbalanced | current angle, of 1 A or more (deg) | 21923 | 3.25e-3 | 1.05e-2 | 1.55e-1 | `transformer.hvmv_sub 2.4` |
| unbalanced | terminal power (kW) | 13329 | 2.56e-2 | 6.16e-2 | 5.94e-1 | `transformer.feeder_regb 2` |
| unbalanced | terminal power (kvar) | 13329 | 2.81e-2 | 5.85e-2 | 5.85e-1 | `transformer.feeder_regb 1` |
| unbalanced | feeder input, kW and kvar | 1 | 1.09e-1 | 1.09e-1 | 1.09e-1 | `line.hvmv_sub_connector` |
| unbalanced | losses (kW) | 1 | 1.62e-1 | 1.62e-1 | 1.62e-1 | `total` |

The check can fail. One regulator tap one step off gives 7.2e-3 pu (balanced) and 7.3e-3 pu (unbalanced). The other case's solution gives 3.74e-2 pu.

## Where the gaps come from

**Not ferrofire's solver (shown).** Today's OpenDSS (in `ff-physics:22.04`), at the same taps and tolerance 1e-8, was compared with the same solutions in a one-off run that is not part of the test:

| case | OpenDSS tolerance 1e-8 | OpenDSS tolerance 1e-4 (its default) | 1e-4 against 1e-8 |
|---|---|---|---|
| balanced | 1.04e-4 | 7.0e-5 | 2.0e-4 |
| unbalanced | 1.32e-4 | 1.21e-4 | 2.7e-4 |

Values are the worst node voltage difference in pu. At 1e-8 OpenDSS has the same worst gap as ferrofire.

**Why today's case differs from the 2010 run (guess).** The gap is smaller than what the solve tolerance alone moves. The 2010 stop tolerance and program version are likely causes. Neither is proven. The published angles are printed to 0.1 degree, which accounts for up to 0.05 degree of the voltage angle gap.

**One-phase switches (read from the solution's nodes and currents).** The 2010 run has 30 nodes that today's case does not have. Its one-phase switches have three conductors, and two of them sit on the same node and share the current. The test adds those two currents. Without that, a switch current looks wrong by 100%. ferrofire has 3 nodes the solution lacks. They are the floating ends of open switches.

**Taps.** The 2010 solution and today's control solution differ by one step on 3 of 12 regulators (unbalanced) and 2 of 12 (balanced). This is why the test sets the published taps.

**Powers and losses.** Powers are printed to 0.1 kW and 0.1 kvar. The losses row is the feeder input less the sum of 1,177 printed load powers, so rounding alone can move it by about 1 kW. That the balanced 1.85 kW comes from rounding is a guess.

## PNNL-33471

The report (A. Anderson and others, "Introducing the 9500 Node Distribution Test System to Support Advanced Power Applications", PNNL-33471, 2022, SHA-256 `fc15a529...`) was read on 2026-12-26. No licence is stated, so its numbers are not copied here.

- **Appendix C is not usable.** Four of its sample points (S1-1, S2-1, S1-2, S3-2) are at places from the 8500 paper, but the values are for the 9500-node model. That model has three substations and about 11 MW of local generation.
- **Table 11 gives base-case currents of the original 8500** on two lines, three phases each. This was compared by hand with the published unbalanced solution, which ferrofire follows within 0.1 A. Five of the six currents agree within 0.3%.
- **The sixth does not agree.** For phase C of `line.ln5742828-1` the report is 4.6% higher than the published solution. A typing error in the report is a guess. It is not proven.

## Not checked

- Regulator and capacitor controls finding the published state from neutral taps.
