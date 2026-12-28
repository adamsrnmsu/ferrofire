# Verification report

This page lists what each part of ferrofire is checked against. `make test` runs every check on it except those marked manual. The 71 calculations of the inventory, in six areas, and three that came later each have a row in a table below; how the rest of the test suite is organised is in [Testing](testing.md).

## In short

- Power flow matches PYPOWER 5.1.19, pandapower 3.5.6 and MATPOWER's own case9 solution.
- Dynamics and hydraulics match closed forms and an independent ODE solve.
- The IEEE 13, 34 and 123 node feeders match the solutions IEEE PES published (manual, `make ieee-pes`) and OpenDSS (`make test`).
- The 8500-node feeder was compared with OpenDSS by hand; that comparison is not part of `make test`.
- This is verification, not validation: there is no measured plant data, so nothing here says a model matches a real plant.
- `make test` runs every check below except those marked manual.

## The claim

ferrofire matches PYPOWER, pandapower and MATPOWER's own case9 solution; matches OpenDSS on the 8500 feeder (the 8500 feeder is in the tree; its OpenDSS comparisons were run by hand and are not part of `make test`, see below); its dynamics and
hydraulics match closed forms and an independent ODE solve; physical validity is not claimed.

This is verification, not validation. It says the code computes its stated equations. It does not say the models match a real
plant: there is no measured data, and no table below makes that claim. Tolerances follow one rule (a measured
spread times about 10, never looser than a floor of VM 1e-6 pu and flows 1e-4 MW) for the reference comparisons. Some
rows differ. For the closed-form checks of `tests/verify_*.rs`, the gate is under 100x the measured error. Where it is not,
a floor sets it: about 1e-12 relative (or an older, tighter gate) for a round-off error, or the solver stop. Closed forms in
the other test files were not measured. The case300 LU check is 22x; the RoCoF gate is 1e-4 (3x measured); the coupling pin
is measured x 1.1. The hand cases of the optimal power flow keep 1e-6, the solver stop.

## Kinds of proof

| Kind | What it can and cannot catch |
|---|---|
| independent reference | another program solves the same input; catches slips of any size down to the tolerance. Two references from different code bases (PYPOWER, pandapower) so the core does not rest on one lineage |
| published result | a number printed in a paper, report or release, matched at the precision printed; catches a wrong case, a wrong convention or a modelling difference, not a slip below the print precision |
| closed form | a hand-derived solution of a reduced model; settles signs and units that a golden can hide |
| invariant | a conserved quantity or a range property the test computes itself |
| convergence order | the error shrinks at the order the method claims as the step shrinks |
| metamorphic | two inputs that must give one answer (renumbering, splitting, reversing a branch) |
| bennu parity | stock bennu's own output or bytes, replayed or compared |
| regression pin | ferrofire's own earlier output; proves stability, not correctness. A reference produced by ferrofire never counts as proof |

References and how they are produced (versions are written into each golden by its generator and asserted by the test, so a
tool's minor release fails loudly instead of moving a gate):

- PYPOWER 5.1.19 and pandapower 3.5.6, run at their tightest stop by `make golden` into `target/golden` (generated, never
  committed; `tests/golden/gen_pypower.py`, `tests/golden/gen_pandapower.py`). A small set (case9, case14, MATPOWER's case9
  solution, Kundur) is committed under `tests/golden/committed/` so `make check` runs offline.
- MATPOWER 8.1 `lib/t/soln9_pf.mat` at commit 1a828c7af590, SHA-256 `ffa8e28c...126d` (`tests/golden/gen_matpower.py`).
- MATPOWER 8.1 `runcpf` (legacy core) and a power flow sweep, run in GNU Octave from Debian trixie. `make golden-cpf-committed` makes `tests/golden/committed/cpf_case*.json` (case9 to case300) again (`tests/golden/gen_cpf.m`, `tools/golden-cpf.sh`, `infra/docker/octave`). From case30 up they keep Vm at every 25th point and at the nose. They are committed, and `tests/verify_cpf.rs` reads them. The case files of case30 to case300 come from PYPOWER through `make golden`.
- MATPOWER 8.1 `rundcopf` (legacy core, MIPS solver) on case9, case14, a congested case9, a case9 with an angle limit, and case30 to case300 as PYPOWER ships them, and the `mips` and `qps_mips` test problems, run in GNU Octave from Debian trixie. `make golden-opf-committed` makes `tests/golden/committed/opf_*.json` again (`tests/golden/gen_opf.m`, `tools/golden-opf.sh`, `infra/docker/octave`). They are committed, and `tests/verify_opf.rs` and `tests/verify_mips.rs` read them. The same target writes `acopf_*.json` from `runopf` (AC, MIPS) on case9, case14, case30 to case300 and six edits of case9: a branch limit, a voltage limit, an angle limit, Q and lower voltage limits, and a dispatchable load with a cost for Qg. On arm64 Octave the branch flow constraint of MATPOWER keeps a rounding imaginary part and `runopf` stops with a numerical failure, so `gen_opf.m` takes its real part.
- scipy 1.15.3 `solve_ivp` (DOP853) and python-control 0.10.2 (`tests/golden/gen_ode.py`, `tests/golden/ode/`).
- EPANET 2.2.0 through wntr 1.5.0 (`tests/golden/gen_epanet.py`, `tests/golden/epanet/`).
- scipy 1.13.1 `splu` with PYPOWER 5.1.19 (`tests/golden/gen_lu.py`, `tests/golden/lu/case300.json`).

## Power flow

Solver agreement is measured at the tightest stop (ferrofire and both references at 1e-12). The gates are in
`tests/verify_power.rs` (`GATES`): VM 2.5e-11 pu, VA 1.2e-9 deg, PG, QG and flows 2e-9 (MW or MVAr). The largest measured
spread over case9, 14, 30, 57, 118 and 300 and the three pairs (ferrofire-PYPOWER, ferrofire-pandapower, PYPOWER-pandapower) is
VM 2.2e-12, VA 1.2e-10, PG 1.8e-10, QG and flows 1.7e-10, all on pandapower against the others (case57 and case300; its MVA mismatch stop stalls
there, cause not investigated). Every gate is 10x to 12x the spread and about 5 orders of magnitude inside the floor.
The pre-existing gates of `tests/power.rs` (VM 1e-6, others 1e-4, PYPOWER at its default stop) remain and are the floor.

| Calculation | Kind of proof | Reference and who produced it | Tolerance and reason | Test |
|---|---|---|---|---|
| Newton AC power flow, six IEEE cases | independent reference (twice) | PYPOWER 5.1.19 and pandapower 3.5.6, tight stop | the `GATES` above, 10x to 12x the measured spread | `tests/verify_power.rs::references_agree_at_tight_stop` |
| the same, at the default stop | independent reference | PYPOWER 5.1.19 at its default stop | VM 1e-6, rest 1e-4: the floor, kept | `tests/power.rs::ac_matches_pypower_goldens` |
| reference versions pinned | invariant | the goldens' `tool` field | exact string | `tests/verify_power.rs::references_record_their_pinned_versions` |
| case9 against MATPOWER's own solution | published result (full doubles) | MATPOWER 8.1 `soln9_pf.mat` | VM 1e-14, VA 3e-13, PG 5e-13, PF and PT 2e-12, QG, QF and QT 1e-11: 12x to 18x the measured spreads (VM 5.6e-16, VA 2.3e-14, PG 4.3e-14, PF and PT 1.4e-13 to 1.6e-13, QG, QF and QT 7.2e-13 to 7.5e-13) | `tests/verify_power.rs::case9_matches_matpowers_published_solution` |
| offline set (case9, case14) | independent reference | committed PYPOWER default-stop goldens | as `tests/power.rs` | `tests/verify_power.rs::committed_goldens_match_without_make_golden` |
| Bus typing, first PV bus promoted to slack | closed form | the promoted bus holds its generator set point | 1e-9 | `tests/power.rs::a_case_without_a_reference_bus_promotes_its_first_pv_bus` |
| PV to PQ at a reactive limit, slack handoff | independent reference | PYPOWER 5.1.19 `ENFORCE_Q_LIMS=1`, **source-patched** (stock PYPOWER raises `IndexError` on the first violation; `gen_pypower.py` repairs those lines and asserts each exists). Not covered: `ENFORCE_Q_LIMS=2` | VM 1e-6, rest 1e-4 | `tests/power.rs::enforce_q_lims_matches_pypower_goldens` |
| PV bus past its limit holds Q at the limit | closed form | two-bus case, limit reached by hand | 1e-13 (measured 0) | `tests/verify_power.rs::a_pv_bus_past_its_q_limit_becomes_pq_at_the_limit` |
| Ybus: pi model, charging, taps | independent reference | PYPOWER and pandapower on case14, 57, 118, 300 (3, 15, 9, 62 off-nominal tap branches) | the `GATES` | `tests/verify_power.rs::references_agree_at_tight_stop` |
| Ybus: phase shift | independent reference, closed form, metamorphic | case9 and case14 with shifters patched in, AC and DC, against PYPOWER and pandapower; lossless two-bus form from the MATPOWER manual branch model (eq. 3.2-3.4) | the `GATES`, with the case9 widening below; closed forms: lossless and DC flows 5e-11 MW (measured 7e-15 to 3e-14), the 50 MW load 1e-10 MW, the solver stop (measured 1.2e-12), DC angle 2e-11 deg (1.3e-15); reversed branch VM 1e-12 (4.4e-16), VA 2e-11 deg (2.7e-14), PF 2e-10 MW (1.7e-13), QF 2e-11 MVAr (1.6e-13) | `tests/verify_power.rs::shifter_cases_match_pypower_and_pandapower`, `tests/verify_power.rs::lossless_shifter_matches_matpowers_branch_model`, `tests/verify_power.rs::dc_shifter_injection_matches_the_closed_form`, `tests/verify_power.rs::reversed_shifter_branch_gives_the_same_solution` |
| Branch flows and losses | independent reference, invariant | PYPOWER, pandapower; loss balance Pg - Pd - Gs = sum of branch losses | gates above; balance 1e-11 MW (measured 9.5e-13 on case9, 14, 30) | `tests/verify_power.rs::system_losses_equal_the_sum_of_branch_losses`, `tests/power.rs::power_balance_holds_on_goldens` |
| IEC 60909 short circuit (3-phase and line-to-ground, maximum case) | independent reference, invariant | pandapower 3.5.6 `calc_sc(case="max")` on case9 to case300, four variants (default, all `Dyn`, all `YNd`, custom data); `BASE_KV` changes only the kA values. A branch with no tap between two base voltages (case118, case300) is a transformer in both: `gen_sc.py` changes the impedance element of pandapower into one | relative: 1e-9 for Ik3, Ik1 and Z1 (measured 2.4e-14, 3.7e-10, 2.4e-14), 1.3e-9 for Z0 (measured 5.1e-10) | `tests/verify_sc.rs::sc_matches_pandapower`, `tests/verify_sc.rs::per_unit_does_not_depend_on_base_kv` |
| two-bus lossless angle and loaded voltage | closed form | angle = asin of the transfer; V2 from the quadratic in V^2 | 1e-13 (measured 7.1e-15 deg, 4.4e-16 pu) | `tests/verify_power.rs::two_bus_lossless_line_angle_is_asin_of_the_transfer`, `tests/verify_power.rs::two_bus_constant_pq_load_solves_the_quadratic` |
| Bus numbering and indexing | metamorphic | 25 random renumberings of a 5-bus case give the same solution | 1e-11 (measured 9.1e-13) | `tests/verify_power.rs::renumbering_buses_does_not_move_the_solution` |
| Two islands equal one | metamorphic | two copies of a case solved as two islands | 1e-11 (measured 0) | `tests/verify_power.rs::two_copies_of_a_case_solve_as_two_islands_equal_to_one` |
| DC power flow, `dc_fallback` | independent reference | PYPOWER `PF_DC=1`, case9 and case30, and case9 with shifters against both tools | as AC; fallback alert is behavioural | `tests/power.rs::dc_matches_pypower_goldens`, `tests/power.rs::dc_fallback_publishes_dc_and_raises_alert` |
| AC optimal power flow (P, Q, voltages, cost, prices of the limits) | independent reference, invariant | MATPOWER 8.1 `runopf` (MIPS) on twelve cases (case9, case14, six edits of case9, case30, case57, case118, case300); the power flow of the OPF dispatch gives the OPF state | MW and MVAr 6.1e-10, Vm and Va 3.8e-11, prices 4.0e-10, voltage `mu` 6.3e-7: 10x the measured differences. From case30 up: MW and MVAr 3.4e-8, Vm and Va 5.2e-9, prices 5.6e-9 (10x the measured differences). Power flow check 6.9e-5 p.u. and degrees, 1.6e-3 MW: the two solvers stop at different mismatches | `tests/verify_opf.rs::ac_opf_matches_matpower_case9` and eleven more, `runpf_of_the_ac_dispatch_gives_the_same_state` |
| DC optimal power flow (Pg, flows, angles, prices of the limits) | independent reference | MATPOWER 8.1 `rundcopf` (MIPS) on case9, case14, case30, case57, case118, case300 and two edits of case9. In case118, 35 generators at PMIN have one cost and one `mu`, so their order in the binding list is not compared | Pg and Pf 1.2e-12 MW, Va 8.9e-14 deg, prices 8.6e-13. From case30 up 2.5e-9, 2.8e-10, 1.4e-11. All 10x the measured differences | `tests/verify_opf.rs::opf_matches_matpower_case9` and seven more |
| DC sensitivity factors (PTDF, LODF) | independent reference | PYPOWER 5.1.19 `makePTDF` and `makeLODF` on case9 to case300 | 1e-9 (measured 2.4e-13 and 1.1e-13) | `tests/verify_ptdf.rs::ptdf_matches_pypower`, `tests/verify_ptdf.rs::lodf_matches_pypower` |
| PV and QV curves | independent reference | MATPOWER 8.1 `runcpf` and a power flow sweep on case9 to case300 | PV lambda and Vm 1e-6 (measured 1.5e-13), QV MVAr 2.7e-11 (measured 4.0e-12) | `tests/verify_cpf.rs::pv_matches_matpower_case9`, `qv_matches_matpower_case9` and five more of each |
| Branch outage | independent reference | PYPOWER with branch 4-5 out | as `tests/power.rs` | `tests/power.rs::branch_write_matches_golden_with_that_row_out_of_service` |
| Sparse LU (balanced case) | independent reference, invariant | scipy 1.13.1 `splu` on the case300 Newton Jacobian (530 x 530, 3736 nonzeros, cond 1.16e5); residual checks on random systems | 1e-13 relative; measured 4.5e-15, the backward-stable ceiling is cond x 1e-15 = 1.2e-10 and is asserted | `tests/verify_power.rs::lu_matches_scipy_splu_on_the_case300_jacobian`, `tests/lu.rs::solves_random_sparse_systems` |
| Sparse LU on the real expansion of the feeder admittance matrix | independent reference | scipy 1.13.1 `splu` on the IEEE 13 and 123 fixtures' Y (82 and 556 unknowns, cond (1-norm estimate) 3.1e8 and 9.5e12), right-hand side fixed (`tests/golden/gen_lu.py --feeder`, `tests/golden/lu/ieee13.json`, `ieee123.json`) | 4e-8 and 7e-8 relative, about 20x the measured 2.1e-9 and 3.4e-9, under the cond x eps ceiling. The 8500 comparison was run by hand on 2026-12-25: 4.0e-12 | `tests/feeder.rs::lu_matches_scipy_splu_on_the_13_and_123_feeder_matrices`, `tests/feeder.rs::lu_matches_scipy_splu_on_the_8500_matrix` (`#[ignore]`) |
| Case construction from file (.py, .m, inline YAML) | published result, invariant | PYPOWER's case300 row counts (300, 69, 411); the .m and inline forms agree | exact | `tests/power.rs::case300_parses_to_300_69_411_rows`, `tests/power.rs::matpower_m_and_inline_yaml_agree` |
| Generator ramp, slack pick-up | closed form | rate x dt arithmetic on round numbers | exact | `tests/power_ramp.rs::the_solver_keeps_the_ramped_pg_and_the_slack_picks_up_the_difference` |
| Published tag layer (vocabulary, units, noise, wire forms) | bennu parity (our reading of pybennu's provider) | pybennu's documented interface; 208 tags for case9 | noise within 1.01% of clean, 0.1 absolute at zero | `tests/pypower.rs::published_message_has_pybennu_noise`, `tests/pypower.rs::query_read_write_match_pybennu_forms` |
| Island handling | see the islands table | | | |
| Block-diagram frequency and angle coupling | see the dynamics table | | | |

### Power-flow studies reproduced from the literature

| Study | Kind | Reference | Result | Test |
|---|---|---|---|---|
| Kundur two-area system, load flow (Kundur 1994, Example 12.6) | published result | values as tabulated at https://colib.net/testCases/kundur_two_area_system/ (colib.net Tables 9 and 10: a Dynawo run beside Kundur's printed values; the page gives no book table or page numbers, **book table and page unverified**), with a Dynawo run printed beside them | voltages, unit powers and the 400 MW transfer match the book at the printed precision (half a printed unit), except the G2..G4 angles, gated at 0.1 deg (see Known differences 6); the Dynawo run matches to its 3 printed decimals (0.5e-3) | `tests/verify_power.rs::kundur_two_area_load_flow_matches_the_book`, `tests/templates.rs::kundur_two_area_template_matches_the_book` |
| TAMU ACTIVSg200, manual | independent reference (PowerWorld's stored solve) | MATPOWER 8.1 `data/case_ACTIVSg200.m` (CC BY 4.0, SHA-256 in `qa/bench/tamu/fetch.sh`); origin Birchfield et al., IEEE Trans. Power Syst. 32(4), 2017, doi 10.1109/TPWRS.2016.2616385. The TAMU page sits behind a personal-details form, so `qa/bench/tamu/fetch.sh` takes the file from the MATPOWER release. Never committed | gates (Q limits enforced) VM 1.4e-4, VA 1e-2 deg, PG 0.3, QG 0.07, each 10x to 11x the measured gap (VM 1.4e-5, VA 9.3e-4, PG 2.9e-2, QG 6.2e-3); results in [the dated file](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/bench/results/tamu-activsg200-2026-12-25.md) | `tests/verify_tamu.rs::activsg200_matches_its_stored_powerworld_state` (`#[ignore]`, `make tamu`), `tests/verify_tamu.rs::parse_m_skips_the_fields_activsg_files_carry` |
| IEEE 13, 34 and 123 node feeders, manual | published result | IEEE PES test feeder documents, power-flow results of 24 June 2004, https://cmte.ieee.org/pes-testfeeders/resources/ (SHA-256 in `tests/golden/gen_ieee_pes.py`). IEEE states no licence for them that we found, so they are never committed. Every printed voltage, branch current and tap, and the input and loss totals | worst voltage gap 2.9e-4, 1.6e-4 and 3.3e-4 pu, gates 3.5e-4, 2e-4 and 4e-4; the 123 is at 6.0e-5 pu, gate 1e-4, with a fitted switch reactance. The networks are OpenDSS's, repaired where they differ from IEEE's run: see Known differences 12. All columns in [the dated file](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/bench/results/ieee-pes-2026-12-24.md) | `tests/verify_ieee_pes.rs::the_feeders_match_the_solutions_ieee_published` (`#[ignore]`, `make ieee-pes`), `tests/verify_ieee_pes.rs::the_load_regions_stand_for_constant_power_current_and_impedance` |
| IEEE PES TR-18 39- and 68-bus power flow, manual | published result | IEEE PES TR-18 (2015): Hiskens, 39-bus report, 2013; Singh and Pal, 68-bus report v3.3, 2013. No licence stated, never committed (SHA-256 in `tests/golden/gen_tr18.py`). Power flow only, not the dynamics | gates are half the last printed digit (for the 8-digit solution file about 2 to 3 times that). The 68-bus case meets them. The 39-bus case meets them only with the bus 24 reactive load of its solution table, which differs by 0.2 MVAr from its input tables. Results in [the dated file](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/bench/results/tr18-powerflow-2026-12-26.md) | `tests/verify_tr18.rs::tr18_power_flows_match_the_published_solutions` (`#[ignore]`, `make tr18`) |
| IEEE 34 node feeder at constant power | independent reference | OpenDSS 0.7.0 on `ieee34Mod2.dss` (`make ieee34-fixture`) | 1e-6 pu (measured 3.3e-9) | `tests/verify_ieee_pes.rs::ieee34_matches_opendss` |

The ACTIVSg200 gap is 4 to 5 digits short of the file's print precision (Vm to 1e-7, Va to 1e-6 deg) and is consistent with the two-decimal rounding, not
hidden: see known differences (a), (b), (c) under Task 14 below.

## Islands

The island rules are written as a spec in [Studio](studio.md) ("Power ports and islands"): an island is a set of in-service
buses joined by closed branches; an island with a unit stays energized and is solved on its own; a dead bus reads zero;
island 1 is the reference island and stays island 1 while it keeps a unit; each island's reference is its REF bus with a unit,
else the bus of its largest unit.

| Calculation | Kind of proof | Reference and who produced it | Tolerance and reason | Test |
|---|---|---|---|---|
| Island rules: numbering, reference bus, dead-bus convention, per-island solve | metamorphic against a brute-force reimplementation (breadth-first search on an adjacency matrix) over seeded random splits of case14 and case30 | the rules, reimplemented independently of the solver's reachability lists; both sides run the same Newton, so this checks the rules, not solver accuracy | VM 1e-10, VA 1e-8 deg (measured spread 0) | `tests/verify_islands.rs::islands_follow_the_documented_rules_over_random_splits` |
| Island 1 stays first while energized | closed form of the rule | a named island swaps places, a dead or type-4 bus changes nothing | exact | `tests/verify_islands.rs::the_reference_island_stays_first_while_it_is_energized`, `tests/islands.rs::a_preferred_island_stays_first_while_it_is_energized` |
| Each island's solved values | independent reference | PYPOWER 5.1.19 solving each energized island as its own case (`case14_split_*`, `case30_split_*`, `make golden`). Single-bus islands have no reference (PYPOWER's `runpf` raises on them) | the Task 2 gates: VM 2.5e-11, VA 1.2e-9, PG and flows 2e-9 | `tests/verify_islands.rs::each_island_matches_pypower_solving_it_alone` |
| Island handling, ranking, dead buses (earlier tests) | metamorphic (ferrofire against ferrofire) | each island equals the same island solved alone | 1e-12 | `tests/islands.rs::each_island_solves_as_if_alone`, `tests/islands.rs::an_island_without_a_unit_is_dead` |
| Island reference choice: largest unit | closed form of the rule | hand-picked cases | exact | `tests/islands.rs::reference_is_the_largest_unit`, `tests/islands.rs::a_lone_energized_island_without_the_slack_takes_the_largest_unit_as_reference` |
| Reference island as load moves | invariant | island numbering is sticky | exact | `tests/islands.rs::the_reference_island_stays_island_one_as_the_load_moves` |
| Island angle state, TAU coupling, merge | closed form | the gap decays as exp(-t/TAU); hand-derived inertia-weighted mean at the close | 5 TAU leaves under 0.68%, 11 TAU under 1e-6 pu | `tests/islands.rs::reclose_records_the_angle_and_merges`, `tests/islands.rs::split_islands_drift_apart` |
| sync angle, slip, close angle | invariant | range (-180, 180] with wrapping seen; zero toward a dead island; slip is the gap of the two island frequencies. Regression-pin-level for the values | range | `tests/islands.rs::sync_angle_wraps_and_sync_raw_stays_internal`, `tests/islands.rs::slip_is_the_frequency_gap_of_the_two_islands` |
| Unsplit models unchanged | regression pin | ferrofire's own earlier output, bit-exact | exact | `tests/islands.rs::unsplit_models_publish_as_before` |

Known limit: the split goldens cover case14 and case30 only, with islands of two buses or more.

## Dynamics

The swing equation is RK4, but the network is solved once per step, so the power-flow coupling is first order in dt. This is
documented and measured, not hidden: the test reports the error as dt shrinks, so the error at dt 0.1 s is a known number.
Convergence runs change the model's `dt` (ZOH and TAU read the file's dt) and assert every fitted error is above 1e-11 so the
fit is not noise.

| Calculation | Kind of proof | Reference and who produced it | Tolerance and reason | Test |
|---|---|---|---|---|
| RK4 integrator | convergence order | damped oscillator x'' + 0.2 x' + x = 0 with its closed form, dt 0.4 to 0.05; substeps 2 and 4 equal the same run at dt/2, dt/4 | fitted order in [3.8, 4.2]; substep equality 1e-9 relative | `tests/verify_dynamics.rs::rk4_is_fourth_order_on_a_damped_oscillator` |
| `toward` (rate-limited) states, frozen inside RK stages | convergence order | closed form of a ramped target | fitted order in [0.8, 1.3]: first order, as designed | `tests/verify_dynamics.rs::toward_states_frozen_in_rk_stages_are_first_order` |
| Power-flow coupling (once per step) | convergence order, regression pin of the error | ieee9 unit-3 trip against its own run at dt 0.003125; errors 3.93e-4, 1.90e-4, 8.85e-5, 3.79e-5 Hz at dt 0.1, 0.05, 0.025, 0.0125 | fitted order in [0.8, 1.3] (measured 1.12); error at dt 0.1 under 4.33e-4 Hz (measured 3.93e-4 Hz, nadir error 3.81e-4 Hz, gate = measured x 1.1) | `tests/verify_dynamics.rs::power_flow_coupling_is_first_order_and_its_dt_0_1_error_is_pinned` |
| Swing equation: RoCoF at t = 0+ | closed form | dw/dt = -dP / (2 H) | 1e-4 relative (the chosen gate); measured 3.1e-5 is the one-step discretisation | `tests/verify_dynamics.rs::rocof_at_0_plus_is_dp_over_2h` |
| WSCC 9-bus: RoCoF at t = 0+ after a 10 MW load step | closed form with inertia from a published source | -dP f0 / (2 x 3305 MW.s). Anderson and Fouad, Power System Control and Stability, nine-bus generator data: stored energy at rated speed 2364, 640, 301 MW.s; Example 2.6 takes a 100 MVA system base, so H = 23.64, 6.40, 3.01 s are system-base values (read from an OCR copy) | 1.13e-5 relative (1.5 x the one-step damping error d dt / 4H at dt 1 ms); measured 8.4e-6. H on the machine ratings misses by 56% | `tests/verify_ieee9_rocof.rs::ieee9_rocof_at_0_plus_is_dp_f0_over_twice_the_stored_energy`, `tests/verify_ieee9_rocof.rs::ieee9_rocof_check_rejects_h_on_the_machine_base` |
| Swing equation, ungoverned, with damping | closed form | first-order response dw = -(dP / D)(1 - exp(-D t / 2H)) | 2e-13 pu over 60 s (measured 9.4e-16) | `tests/verify_dynamics.rs::ungoverned_frequency_follows_the_first_order_closed_form` |
| Governor droop, first-order lag | closed form | 63.2% of the step at t = Tg | 1e-7 MW (measured 1.0e-8) | `tests/verify_dynamics.rs::governor_lag_reaches_63_percent_at_tg` |
| Governor limits | closed form | saturates at `p_max`, recovers to the set point | 1e-6 MW | `tests/verify_dynamics.rs::governor_saturates_at_p_max_and_recovers` |
| Droop base against swing base | closed form | steady dw = -(dP/base) / (rating / (base R)) when rating differs from base | 1e-12 relative (measured 3e-17 pu on dw, 9.2e-14 MW on dP) | `tests/verify_dynamics.rs::droop_and_swing_bases_differ_when_rating_differs_from_base` |
| Signal blocks: lag, lead_lag, pid (filtered derivative), integrator | independent reference | python-control 0.10.2 `forced_response`, unit step and ramp, every 0.01 s to 10 s | 4e-7: 10x the measured 4.0e-8 (pid step, the derivative jump at t = 0); the others 2.6e-10 or less | `tests/verify_dynamics.rs::signal_blocks_match_python_control` |
| Swing plus governor, lowered | independent reference | scipy 1.15.3 DOP853, rtol 1e-12 | dw 1.1e-10 pu and pm 4e-7 MW: 10x to 11x the measured 1.1e-11 and 3.7e-8 | `tests/verify_dynamics.rs::swing_governor_matches_scipy_dop853` |
| WSCC 9-bus, unit 3 trip: settling frequency | published result (teaching slide), closed form | A. Birchfield, Texas A&M ECEN667 governors lecture, case `wscc_9bus_IsoGov`: 85 MW lost, droop governors on 500 and 250 MVA at 5%, 59.66 Hz. **The slide number and URL were not located: the printed figures are unverified against the source** | 59.66 +- 0.005 Hz; against the solved case's own closed form (including the change in losses) 6e-11 Hz (measured 0) | `tests/verify_dynamics.rs::wscc9_unit_3_trip_settles_near_59_66_hz` |
| Load step settles at droop (steady state) | closed form | dw = -dP / (sum of rating / R + D) | 2% of steady state (earlier test) | `tests/diagram.rs::load_step_settles_at_droop` |
| AGC integrator | closed form of the steady state | frequency returns to 60 Hz, z equals the 20 MW disturbance | 0.01 Hz, 0.5 MW; qualitative transient | `tests/diagram.rs::agc_restores_nominal` |
| Governor and unit per island | invariant | direction only: the governor in the load's island rises, the other falls | 1 MW | `tests/islands.rs::governors_follow_their_own_island` |
| Generator ramp | closed form | 40 MW at 10 MW/s reads 30, 5, 0 | exact | `tests/power_ramp.rs::spin_down_ramps_pg_to_zero_then_drops_status`, `tests/power_ramp.rs::spin_up_turns_status_on_then_raises_pg_to_the_setpoint` |
| Unit trip and restore (inertia drop, return) | closed form, regression pin | H drops from 8 to 3; the ieee9 trip is a regression pin | 1e-9 on H | `tests/diagram.rs::offline_generator_drops_inertia`, `tests/ieee9.rs::ieee9_gen3_trip` |
| Closed-form per-unit and physical constants | closed form | hz = f0 (1 + dw) | 1e-9 | `tests/diagram.rs::load_step_settles_at_droop` |
| `Model::step` interleave: power flow, RK4, bounds, resets, angle feed | convergence order (the interleave's one visible effect), invariant | order tests above; no NaN with every generator tripped | see the coupling row | `tests/ieee9.rs::tripping_every_generator_leaves_no_nan`, `tests/ieee9.rs::ieee9_steady_state_matches_case9` |

## Water

Coefficients are the cited ones in [Water coefficients](water-coefficients.md) (assumptions register: every constant, its
value, source, head convention and validity). That change moved published flows: the weir default `cw` went from 1.7 to
1.6197 and the spillway from head over the crest to the centreline form, so existing water models publish different numbers.
The spillway also has a free-flow range now: low water runs over the sill as over a weir. With the default `cd`, gates open
more than `(ha - crest) / 1.31` publish different numbers from the centreline form alone, which gave zero below `opening / 2`.
Closed forms run on reduced models (reservoir-fed, instant valve, no pool dynamics, heads well above `H_LIN` = 0.01 m); the
full lock-and-dam model gets a stated deviation.

| Calculation | Kind of proof | Reference and who produced it | Tolerance and reason | Test |
|---|---|---|---|---|
| Spillway gate flow | closed form with a cited coefficient | USBR Water Measurement Manual ch. 9, eq. 9-1b/9-2: Q = 0.61 a sqrt(2 g h), h from the upstream surface to the centre of the opening (Cd 0.61 stated in the chapter text, about +-3% there) | 1e-12 relative (measured 0) | `tests/verify_water.rs::spillway_uses_centreline_head_and_cited_cd` |
| Spillway in free flow (water clear of the gate) | closed form, the weir block's formula and coefficient | the smaller of the weir law and the orifice law; **the weir coefficient is the broad-crested one of the weir block, not a cited gate calibration** | 1e-12 relative (measured 1.5e-16 or less) | `tests/verify_water.rs::spillway_is_a_weir_while_the_water_is_clear_of_the_gate`, `tests/verify_water.rs::spillway_is_the_orifice_law_above_the_change_over` |
| Spillway continuity across the lip and the change-over | invariant | flow zero at and below the crest, non-decreasing, no jump over 5% of full flow, swept in 1 mm steps | exact zero | `tests/verify_water.rs::spillway_flow_is_continuous_at_the_gate_lip` |
| Weir overflow | closed form with a cited coefficient | USBR WMM ch. 2 eq. 2-38/2-39 with Cd 0.95 from Bos (1985), 0.93 + 0.10 H1/L at H1/L = 0.2. **The Bos formula is quoted from a web summary; its stated range has not been checked: unverified** | 1e-12 relative, measured 0 (the code reproduces the formula; the coefficient is not backed by a source we have read: ILRI Pub. 20, 1976 ed., gives basic Cd 0.848 on the same form for 0.08 <= h1/L <= 0.33, 11% below 0.95; the 1985 thesis is still to be read) | `tests/verify_water.rs::weir_default_is_the_cited_coefficient`, `tests/verify_water.rs::weir_is_dry_at_and_below_the_crest` |
| Weir steady level | closed form | level = 16 + (Q / (cw L))^(2/3) | measured 4e-14 m, gate 2e-11 m | `tests/verify_water.rs::weir_holds_the_closed_form_steady_level` |
| Valve flow, signed orifice law; tank level ODE | closed form | Torricelli drain, l(t) = (sqrt(l0) - cv t / 2A)^2, to l = 0.1 m (10x `H_LIN`) | measured 1.7e-13 m, gate 1e-11 m | `tests/verify_water.rs::torricelli_drain_through_a_valve` |
| Lock fill time from a constant head | closed form | t = 2A (sqrt(H - l0) - sqrt(H - l)) / cv, A 6130, cv 65, 5 to 14.9 m | one step (0.1 s) | `tests/verify_water.rs::lock_fill_time_from_a_constant_head` |
| Lock chamber fill, full lock-and-dam model | closed form with a stated deviation | the reduced form above; the full model is later by 1.49 s (upper pool falling) and 31.09 s in all (the 60 s valve stroke) | gate +-0.01 s (measured 1.2e-3 s from the two-decimal values; one 0.1 s step of change fails, so this is a regression pin of the deviation) | `tests/verify_water.rs::full_lock_fill_time_is_within_its_stated_deviation` |
| Tank and valve against hydraulics software | independent reference | EPANET 2.2.0 via wntr 1.5.0: two tanks joined by a throttle control valve, 1 h, sampled every 60 s | 1e-4 m (6x the measured gap 1.6e-5 m; the gap is EPANET's explicit Euler at its 1 s minimum step, an Euler emulation of the same ODE lands within 1.4e-6 m of it). A 0.1% error in cv gives 1.1e-3 m, so the gate sees it | `tests/verify_water.rs::two_tanks_and_a_tcv_match_epanet` |
| Mass balance and the clamp | invariant (bookkeeping, not proof of the flow laws) | RK4 keeps linear invariants for any flow law; volume minus the integral of net inflow stays constant while no tank clamps; a clamped tank discards exactly the overflow | volume balance 1e-11 of the volume moved (measured 3e-13); no loss before the clamp 1e-10 m3 (measured 7.9e-13); clamp-leak rate 2e-3 relative (measured 2.2e-4 at dt 0.1, 2.2e-5 at 0.01: first order in dt) | `tests/verify_water.rs::lock_and_dam_volume_balance_is_bookkeeping`, `tests/verify_water.rs::a_clamped_tank_leaks_exactly_the_overflow` |
| Tank mass balance (earlier tests) | invariant, closed form | 100 l1 + 50 l2 conserved; 1 m3/s for 10 s into 10 m2 is 2.0 m; closed form of a linear tank | 1e-9 | `tests/water.rs::two_tanks_conserve_volume`, `tests/water.rs::full_flag_and_inflow`, `tests/waterway.rs::tank_matches_analytic_solution_and_clamps` |
| Turbine flow and hydropower | regression pin (an author-written copy of rho g Q h eta) | none independent | 1e-9 relative | `tests/water.rs::turbine_power_is_rho_g_q_h_eta` |
| Pump operating point, affinity, check valve, dry source | closed form, invariant | `Q = sqrt((h0 n^2 - H) / k)`; against a static head and a valve `Q = sqrt((h0 - Hs) / (k + 1 / cv^2))`; `p_mw * 1e6 / Q = 1000 * 9.81 * H / eta`; `P` goes with `n^3`. **The parabola is the model's own choice, not a measured curve** | 1e-9 (energy 1e-6 J/m3; after the tank empties, one step of flow) | `tests/pump.rs::operating_point_against_static_head_and_a_valve`, `rated_point_and_affinity_at_half_and_point_eight_speed`, `check_valve_blocks_reverse_flow`, `volume_is_conserved_and_a_dry_tank_stops_the_pump`, `energy_per_cubic_metre_includes_both_efficiencies` |
| Pipe network (`junction`, `pipe`): Hazen-Williams flows and heads, tank on a pipe | closed form, invariant | series pipes `q = (dH / (r1 + r2))^(1/1.852)`; parallel pipes split by resistance; two loops balance at each junction and round each loop; a tank against a hand Euler loop; a tank run dry delivers no more than it took in. The constant in `r` is EPANET 2.2's 4.727 (ft, cfs) in SI units (see Water blocks in the studio document) | 1e-8 (tank 1e-9) | `tests/pipes.rs::series_pipes_match_the_closed_form`, `parallel_pipes_split_by_resistance`, `a_two_loop_network_balances_at_every_junction_and_round_each_loop`, `a_tank_on_a_pipe_is_explicit_euler_and_settles_at_the_reservoir_head`, `a_tank_run_dry_never_delivers_more_than_it_took_in` |
| Pipe network (`pump`, `valve` on a junction) | closed form, invariant | a pump operating point meets the pump curve and the pipe law together; an open valve follows `q = cv * position * sqrt(dh)`; a nearly closed valve with a demand has the head of its law | 1e-6 (curve 1e-8) | `tests/pipes.rs::a_pump_on_a_junction_meets_its_curve_and_the_pipe`, `an_open_valve_on_a_junction_follows_its_cv`, `a_nearly_closed_valve_with_a_demand_behind_it_converges` |
| EPANET Net1 (`net1` template): heads at 11 nodes and flows in 13 links, hourly over 24 h, pump off and on | independent reference | EPANET's own binary results `net1.out` from the OpenWaterAnalytics/EPANET repository (file format 20012; the engine version that wrote it is not recorded there, unverified). The test runs the template in EPANET's time: real tank area, 1 h steps, a step cut where the tank reaches 110 or 140 ft. The test switches 0.005 ft inside each level, because a cut time is a whole second, as in EPANET, so a step can end just short of the level and must still switch the pump. Hydraulics only | 0.002 ft and 0.03 gpm, from float32 print precision, the pump curve exponent and whole-second control times. Measured 3.0e-4 ft (node 32, hour 10) and 3.4e-3 gpm (link 110, hour 0). The Hazen-Williams constant is EPANET's own, so it is not part of the gap. What makes up the gap is not traced | `tests/verify_net1.rs::net1_heads_and_flows_match_epanet_over_24_hours` |
| Net1 in 4 minutes (tank area over 360) | metamorphic | the same network with the real area and a real-time clock at the same 36 s of the day per step: same levels and pump times. Against EPANET's 1 h steps the level differs by up to 0.52 ft (hour 24) and the pump switches at hours 12.62 and 22.8, not 12.54 and 22.69; this gap is EPANET's step size and is not gated | 1e-6 m | `tests/verify_net1.rs::net1_in_four_minutes_has_the_tank_curve_of_a_real_day` |
| Chlorine decay, dose over flow, washout of a full tank | closed form | `m = (r / k)(1 - e^(-k t))`, then `e^(-k t)`; at steady flow `c = dose / q`; spill washout `e^(-q t / V)`. **Well mixed tanks and first-order decay are model choices, not measured** | 1e-9 | `tests/chlorine.rs::decay_is_exponential_and_enable_stops_the_dose`, `a_flow_through_tank_settles_at_dose_over_flow`, `water_drawn_or_spilled_takes_its_chlorine` |
| Chlorine mass balance, three tanks, both flow directions; near dry tank | invariant | change of mass equals the dose fed | 1e-9 relative (no reservoir flow); 1e-3 g with the reservoir source | `tests/chlorine.rs::mass_balances_over_three_tanks_in_both_directions`, `a_tank_drained_dry_stays_finite`, `a_tank_never_gives_more_chlorine_than_it_holds_in_a_substep`, `a_spill_never_takes_more_chlorine_than_the_tank_holds` |
| Motor ramp, drive limits, undervoltage trip and restart | closed form, regression pin | hand-set behaviour | 1e-9 | `tests/pump.rs::motor_ramps_up_and_down`, `drive_clamps_its_set_point`, `undervoltage_trips_until_run_is_cycled` |
| Pump and motor blocks against the `pump-station` template | self-regression | the hand-written model with the same feeder, tank and drain | flow and load 1e-4, level 2e-3 m, voltage 1e-6 pu | `tests/pump.rs::matches_the_pump_station_template` |
| Miter gate: flow, position, interlock | regression pin, invariant | hand-set behaviour: interlock, blocked, no overshoot | exact | `tests/water.rs::miter_gate_interlock`, `tests/water.rs::open_gate_settles_without_overshoot` |
| Lock chamber fill and empty, integrated | regression pin (smoke) | scripted lockage | 1% of head | `tests/water.rs::upbound_lockage` |
| Vessel position and barrier logic | closed form, invariant | 250 m at 5 m/s is 50 s; seeded random schedule: the boat never crosses a closed barrier | 1e-9 | `tests/water.rs::vessel_waits_at_a_closed_barrier`, `tests/waterway.rs::barriers_and_sensors_property`, `tests/waterway.rs::the_boat_waits_mid_chamber_while_the_lock_fills_or_drains` |
| v1 waterway lock height | regression pin | the golden trace was captured from ferrofire's own earlier hand-written `physics.rs`, so it proves the YAML model reproduces that code, not that the physics is right | 1e-8 | `tests/waterway.rs::golden_trace_from_original_physics` |
| v1 pump station | regression pin (invariant behaviour) | trip on a dead feeder | level above 2.2 | `tests/power.rs::pump_station_trips_when_the_feeder_opens` |
| Stability guard and `H_LIN` | regression pin | the author's own formula (n = 101) | exact string | `tests/water.rs::stability_guard_names_tank_and_substeps`, `tests/water.rs::each_link_bounds_its_tank_step` |
| Units and conversions (SI constants, head against level, cv, G, RHO) | regression pin plus the cited-constants register | `docs/water-coefficients.md`; head = elev + level | 1e-9 | `tests/water.rs::reservoir_head_from_input` |

Limits stated, not hidden: the clamp discards volume without publishing a loss tag; EPANET's gravity is its rounded constant
(g = 9.81572 m/s2 from 0.02517 = 8 / (pi^2 g) in ft and s), 9.81 in ferrofire, and with ferrofire's own g the gap is 3.3e-4 m
(known difference, not gated); EPANET has no weirs or gates, so only the pipe, tank and valve laws have an independent
reference; the weir and spillway coefficients are cited, and the weir's `H1/L` range is unverified. The spillway's free-flow
range borrows the weir block's coefficient; no gate calibration for it is cited. Ogee spillways are not a
block. A lock-filling benchmark with full geometry and printed results was not found (the USACE manuals EM 1110-2-1604 and
1610 are the leads, not opened).

## Engine

| Calculation | Kind of proof | Reference and who produced it | Tolerance and reason | Test |
|---|---|---|---|---|
| Expression evaluator corners (NaN, division by zero, `%`, `clamp`, `^` of a negative) | closed form (stated rules) | the rules in [Studio](studio.md) "Expressions", checked word for word by a second test so doc and code cannot part | exact | `tests/verify_engine.rs::expression_corners_follow_their_stated_rules`, `tests/verify_engine.rs::studio_doc_states_the_expression_corners` |
| Every shipped model stays finite | invariant | seeded random writes within each tag's declared limits (an unbounded side cut to +-100) | no NaN or inf in any published value | `tests/verify_engine.rs::shipped_models_stay_finite_under_random_writes` |
| NaN and inf never reach the wire | invariant | the rule in [Datagram v1](datagram-v1.md) ("the last finite value of that tag is sent in its place"), including READ replies and shared memory | exact string | `tests/verify_engine.rs::a_value_that_is_not_finite_publishes_the_last_finite_one`, `tests/simulink.rs::solver_holds_the_last_finite_value_in_shared_memory` |
| Wire number formatting | invariant | 10,000 values (random bit patterns plus corners) print, parse and print back bit for bit; `-3e-7` prints as `-0.0000003` (the datagram doc had `-3e-7`, fixed) | bit-exact | `tests/verify_engine.rs::display_round_trips_every_published_value` |
| Published value formatting, datagram framing | bennu parity | pybennu datagram bytes; hash vector checked in Rust and in Python | exact bytes | `tests/bennu.rs::the_spec_test_vector_matches_the_code`, `tests/bennu.rs::framing_and_chunking` |
| Transport line (`lines:`): exit time, FIFO, bounds | closed form, independent oracle | constant speed exit at L/v, ramp exit at sqrt(2L/a) or vmax/2a + L/vmax (kinematics), a stop of S s delays by S, doubling speed halves the remaining time; a plain-`Vec` oracle over 5000 random steps (8 items, random puts and speeds) | exit never early and within 1 to 2 steps late (the speed state lags one step); oracle counters exact | `tests/line.rs::exit_time_constant_speed`, `tests/line.rs::exit_time_ramp`, `tests/line.rs::stop_delays_exit_by_stop_time`, `tests/line.rs::speed_doubling_halves_remaining_time`, `tests/line.rs::fifo_matches_oracle` |
| Sensor block: scale, lag, quantising, range, jitter, gaussian noise, fault modes | closed form, self-regression | `gain * in + offset`; lag 63.2% at `t`; `floor(x / step + 0.5) * step`; jitter `amplitude * 0.5 * (sin(7.3 c + seed) + sin(11.9 c + 1.7 seed))`; gaussian `amplitude * gauss(seed, k)` at step k, checked through k = 1,000,000; each fault mode by index; a write of 5 refused, 2.4 acts as mode 2 | 1e-9 (lag 1e-3); noise within 1e-9 | `tests/industrial.rs::sensor_scale`, `sensor_lag_632`, `sensor_quantise`, `sensor_jitter_formula_and_seed`, `sensor_gaussian_equals_gauss_of_step`, `sensor_fault_drift_moves_and_snaps_back`, `sensor_fault_write_5_refused_fractional_acts_nearest` |
| Belt block: speed ramp and travel, item exit time, stop delay, jam, slip, overload trip, photo-eye, full belt, counters | closed form, self-regression | `travel = max_speed / (2 accel_s) t^2`; lone item leaves at `accel_s / 2 + length / max_speed` (or the ramp root); a stop of S s delays exit by S + accel_s; `count_in - count_out = on_belt` every step over 800 random steps; feed held high is one item; slip runs at `(1 - slip) * max_speed`; overload holds speed 0 until reset | exit within one step (never early); travel within `max_speed * dt / 2`; stop delay within 2 steps | `tests/industrial.rs::belt_speed_and_travel_closed_form`, `belt_item_exit_time`, `belt_stop_and_restart`, `belt_jam_stops_and_resumes_in_order`, `belt_slip_loses_a_share_of_the_demand`, `belt_overload_trips_until_reset`, `belt_counter_identity`, `example_diagram_validates_and_runs` |
| RK4 integrator, substeps, `toward`, bounds | convergence order | see the dynamics table | | `tests/verify_dynamics.rs::rk4_is_fourth_order_on_a_damped_oscillator` |
| State bounds, integrator resets, init and seed expressions | closed form | hand-derived saturation and reset values | 1e-9 | `tests/diagram.rs::integrator_clamps_and_resets`, `tests/diagram.rs::init_and_reset_value_take_expressions` |
| Expression evaluator operators and precedence | closed form (hand values) | hand-computed values | mostly exact | `tests/diagram.rs::product_expression_and_binary_input`, `tests/diagram.rs::negative_and_parameterised_numbers` |
| v1 YAML parser and loader | regression pin, smoke (fuzz target `fuzz/fuzz_targets/model.rs`, no-panic only) | expected error strings and one dependency order | exact | `tests/diagram.rs::v1_models_unchanged` |
| v2 signal blocks: gain, sum, product, constant, saturation, deadband, switch, compare, and/or/not, lookup | closed form | hand-computed expected values | mostly exact, 1e-12 on lookup | `tests/diagram.rs::v2_gain_sum_runs`, `tests/diagram.rs::shaping_blocks_saturation_and_deadband`, `tests/diagram.rs::switch_and_logic`, `tests/diagram.rs::compare_ops`, `tests/diagram.rs::lookup1d_interpolates_and_holds` |
| v2 dynamic blocks: lag, lead_lag, rate_limiter, integrator, pid, unit_delay, zoh | independent reference, closed form | python-control (above); hand closed forms (e^-1, lead ratio) | see the dynamics table | `tests/verify_dynamics.rs::signal_blocks_match_python_control`, `tests/diagram.rs::lag_reaches_63pct_at_t`, `tests/diagram.rs::pid_no_windup`, `tests/diagram.rs::zoh_holds_for_period` |
| System frequency, governor, AGC | closed form, independent reference | see the dynamics table | | `tests/verify_dynamics.rs::swing_governor_matches_scipy_dop853` |
| Water blocks | closed form, independent reference | see the water table | | `tests/verify_water.rs::torricelli_drain_through_a_valve` |
| Power-flow output expressions of the diagram power blocks | invariant | the from-end flow at the slack balances the solver's generator P and Q for a line with b and for transformers with tap 0.98 / shift 5 and tap 1.05 / shift -7. The diagram's branch-flow expressions are a second copy of the equations; no independent value | 1e-6 MW and MVAr | `tests/diagram.rs::branch_flows_balance_the_slack` |
| Simulink-contract frontend (`simulinksolver`) | regression pin, bennu parity (ipc script on the range, not in the Rust suite) | real SysV shm, semaphores and FIFO; encoding written from the contract's reading of the stock `modelHooks.c` | exact string | `tests/simulink.rs::solver_publishes_points_applies_updates_and_cleans_up` |
| Time and dt handling | regression pin | configuration accepted or rejected; stability inequality by hand | exact | `tests/diagram.rs::publish_order_and_substeps` |
| Eval golden hash traces | regression pin | captured from ferrofire itself before the incremental-evaluation rewrite; proves the rewrite changed nothing, not that the numbers are right | bit-exact | `tests/eval_golden.rs::traces_are_bit_identical_to_the_evaluate_everything_code` |

## bennu parity and hardware-facing scaling

| Calculation | Kind of proof | Reference and who produced it | Tolerance and reason | Test |
|---|---|---|---|---|
| RADIO/DISH group hash (libstdc++ `std::hash<string>`) | bennu parity, regression pin | three hard-coded vectors; the 239.0.0.1:40000 one is corroborated by a stock capture and an independent Python implementation | exact | `tests/bennu.rs::group_hash_matches_libstdcxx` |
| Datagram framing, chunking, trailer | bennu parity | a real stock pybennu capture (`tests/golden/pybennu-datagram.bin`) read by the ferrofire receiver; the doc's test vector is written by ferrofire (circular, so labelled) | exact bytes | `tests/bennu.rs::the_spec_test_vector_matches_the_code`, `tests/robust.rs::a_real_pybennu_datagram_without_a_nul_is_accepted` |
| REP QUERY/READ/WRITE | bennu parity | hand-written expected replies from the protocol docs; live probes against stock bennu in `tests/conformance.sh` | exact string | `tests/bennu.rs::requests`, `tests/bennu.rs::rep_round_trip` |
| `pybennu-power-solver` drop-in | bennu parity | stock pybennu `PyPower` on case9 and the soap case300, by `tests/pypower-conformance.sh` (manual, Lima VM) | published values within the pybennu noise | `tests/pypower.rs::published_message_has_pybennu_noise` |
| AC, DC, outage and Q-limit numbers pybennu-power-solver publishes | independent reference | see the power-flow table | | `tests/power.rs::ac_matches_pypower_goldens` |
| Modbus analog register scaling (field device) | bennu parity | stock bennu field device, reply bytes recorded and replayed (about 24-row differential) | byte for byte | `tests/modbus_golden.rs::matches_stock_on_scaling_bit_packing_address_corners_and_writes` |
| Waterway and lock-and-dam physics through the provider | regression pin; live smoke against stock RTUs | ferrofire's own earlier `physics.rs`; `tests/conformance.sh` | per test | `tests/waterway.rs::golden_trace_from_original_physics` |
| Modbus client scaling (fep mode), 32-bit points | regression pin (client against a fake T4 written by the same author) | LabJack's published map | exact | `tests/hil_fd.rs` |
| `hw::decode` / `hw::encode`, float32 and integer registers, both word orders | independent reference | a Python `struct` codec (`tests/golden/gen_hw.py`, `make golden-hw`) writes 2146 cases: -0.0, subnormals, f32 max and its rounding boundary, ties to even, NaN, infinity, integer halves and range ends | exact bits (NaN: any NaN) | `tests/hw_codec.rs` |
| Hardware scaling by expression, siren latency, physics providers bench | regression pin | hand-computed IEEE 754 constants (author-calculated, not tool output); latency is wall-clock smoke on one host | exact bits | on the `hil` branch; |

## IEEE 8500 feeder

The 8500 feeder is in the tree (`data/models/ieee8500.yaml`, `tests/feeder.rs`), but its data cannot be committed, so the OpenDSS
comparisons below were run by hand on the 8500 branch and are not re-run by `make test`. `make ieee8500-published` (manual) compares ferrofire with the published `Solutions.zip`, an OpenDSS run of 2010, at its regulator taps: node voltages within 1.04e-4 pu (balanced) and 1.32e-4 pu (unbalanced). Today's OpenDSS has the same worst gaps (results: `docs/bench/results/ieee8500-published-2026-12-26.md`). The PNNL-33471 sample points are for the 9500-node model, so they cannot be compared. The fixture is taken with controls off after control-chosen taps. `make ieee8500-states` sets it beside OpenDSS with
its stock controls on and ferrofire with controls on (results: `docs/bench/results/ieee8500-states-2026-12-24.md`).

| Calculation | Kind of proof | Evidence on the 8500 branch (inventory) | Status here |
|---|---|---|---|
| Primitive admittances, Yprim, system Y | independent reference | OpenDSS 0.7.0 system Y (13, 123, 8500) | 8500 run by hand; 13 and 123 in `make test` (`tests/feeder.rs::assembled_y_matches_opendss`) |
| Load model 1 current | regression pin | none independent | run by hand |
| Fixed-point current-injection solve | independent reference | node voltages against OpenDSS (1e-3 pu) | 8500 run by hand; 13 and 123 in `make test` (`tests/feeder.rs::base_matches_opendss_13_123`) and against IEEE's published solutions (`make ieee-pes`) |
| Sparse LU on the real expansion | independent reference (scipy `splu`, IEEE 13 and 123 matrices; see the power-flow table) | `tests/feeder.rs::lu_matches_scipy_splu_on_the_13_and_123_feeder_matrices`; the 8500 test is `#[ignore]` (max relative error 4.0e-12 when run by hand) | 13 and 123 here; 8500 run by hand |
| Voltage-source Norton, dead sections, topology changes | independent reference | events against OpenDSS (1e-3 pu; island 5.3e-10 pu) | run by hand |
| Regulator tap restamp | independent reference | every tap step against OpenDSS (worst 2.40e-4 pu) | run by hand |
| Capacitor and switch restamps | independent reference | every event against OpenDSS (worst 2.35e-4 pu) | run by hand |
| Published tag derivation | independent reference | base: 367,792 tags against OpenDSS COM calls, 0 off. Per event: every tag on the 13 and 123 (but two angle gaps on the 123, within 0.03 degree: see Known differences 13), a fixed sample of 5,000 tags on the 8500, 0 off. A switched-off line or capacitor is held to the export rule for a disabled element (zeros), not to an OpenDSS reading | 13 and 123: `events_match_opendss_13_123` (`tests/feeder.rs`); 8500: run by hand |
| Reference solution used as oracle | trusted oracle | OpenDSS 0.7.0 at 1e-8, data pinned at dss-extensions/electricdss-tst 3b20839 | run by hand |
| Base state with controls on | independent reference (OpenDSS with the case's own static controls, tolerance 1e-4). Not a published IEEE result | `make ieee8500-states` (manual; run on 2026-12-24, not on the 8500 branch): all 12 regulator taps and 10 capacitors equal in stock OpenDSS, the fixture and ferrofire after 600 s with controls on. Worst bus voltage gap: stock against ferrofire 2.53e-4 pu, fixture against ferrofire 5.1e-7 pu (6-decimal print). The stock gap is the tolerance: at 1e-8 with controls on it is 4.0e-13 pu against the fixture. ferrofire starts from the taps OpenDSS chose, so this does not show that it finds them from neutral | run by hand |
| Regulator and capacitor controls in time mode | independent reference (OpenDSS `controlmode=time`, one solve per step, line-drop compensation set to 0) | every tap and capacitor change on the same step as OpenDSS. `tests/feeder.rs::controls_follow_opendss_time_mode_13_123`: five load-step schedules of 300 s to 1200 s at 0.1 s, 15 to 663 changes. `controls_follow_opendss_time_mode_8500` (`#[ignore]`): two load-step schedules of 600 s and 800 s at 0.05 s (336 and 557 changes), and four schedules of 600 s with load steps every few seconds (1237, 907, 1318 and 584 changes). Source voltage steps were not run | 13 and 123 here; 8500 run by hand |
| Performance prediction | regression pin | 2026-12-25 (results: `docs/bench/results/ieee8500-anderson-2026-12-25.md`; the solver before it: `docs/bench/results/ieee8500-controls-2026-12-25.md`). With controls, three runs: predicted 12.8 to 13.3 ms against a measured worst class p99 of 10.7 to 11.3 ms, so the prediction is high (1.18 to 1.20x). The bench pass rule (p99 at most 30% of dt, 15 ms, with controls; 25%, 12.5 ms, without; `tests/bench.rs::a_report_with_controls_has_a_longer_p99_limit_and_the_same_max`) is met in all three, and in both runs without controls (9.2 and 9.4 ms). No non-converged tick; longest tick 14.5 ms. Host 1 minute load before each bench run: 1.26 to 2.46 | run by hand |

## Known differences

Each is a stated difference, not an unexplained mismatch; none is hidden in a tolerance.

1. **bennu number formats.** Stock bennu publishes 6 decimals in the C++ providers, Python `repr` in pybennu and, in
   pybennu-power-solver, values rounded to 3 decimals. ferrofire publishes full-precision f64 `Display`
   ([datagram-v1](datagram-v1.md)); a published number round-trips bit for bit.
2. **PV buses after a write.** Stock bennu makes every PV bus a PQ bus after any write, to any tag. In ferrofire a write does
   not change the bus type. On case14, a write of `bus-2.load_mvar=0` (from 12.7) makes stock turn buses 2, 3, 6 and 8 into PQ
   buses. At bus 2, stock holds the generator Q and the voltage rises above the set point. ferrofire holds the voltage and
   moves Q. The stock numbers are a capture of bennu v2026.11.03 (`make golden-pv-committed`). The capture makes one write;
   "any tag" is read from the bennu source (`PyPower._dict_to_pcf`). Test:
   `tests/verify_power.rs::a_written_pv_bus_stays_pv_where_stock_bennu_makes_it_pq`.
3. **Modbus out-of-range write.** Stock bennu's arm64 build wraps `(u32)(slope*v + intercept)` to its low 16 bits (1000.5 over
   0..1000 reads 31, 1e10 reads 0xFFFF); ferrofire clamps to 0..65535 and NaN reads 0 (a deliberate choice); `--compat-wrap` reproduces
   the stock transcript byte for byte. Tests: `tests/modbus_golden.rs::out_of_range_values_differ_from_stock_only_by_the_clamp_of_spec_q4`,
   `tests/modbus_golden.rs::compat_wrap_reproduces_the_stock_q4_transcript_byte_for_byte`.
4. **Phase shifters (power flow).** ferrofire follows MATPOWER's branch model (the case format is MATPOWER's); the closed form
   proves "same convention as MATPOWER", not independent physics. pandapower agrees in AC and DC. On case9 with shifters
   pandapower's MVA mismatch stop leaves up to 7.1e-10 in the flows (about 3x its spread elsewhere; PYPOWER and ferrofire agree
   to 1.1e-12), so that case keeps 10x its own spread: QG, QF, QT 8e-9, PF, PT 4.5e-9 (`WIDER` in `tests/verify_power.rs`),
   still far inside the floor.
5. **WSCC 9-bus settling frequency (dynamics).** The slide's hand calculation loses exactly 85 MW. The solved case also
   loses less in the network once unit 3 is gone (the loads are fixed), so the governors make up 85 MW less the fall in losses;
   the test matches the slide to 0.005 Hz and the solved closed form to 6e-11 Hz. The slide's figures are unverified.
6. **Kundur angles (power flow).** The book prints G2..G4 angles of 10.5, -6.8, -17.0 deg; a converged solution (ferrofire's,
   and Dynawo's, which agree to their 3 printed decimals) gives 10.433, -6.8845, -17.0742 deg, gaps of 0.067, 0.085, 0.074 deg.
   That is under one printed unit (0.1 deg) but over the half unit (0.05 deg) the usual rule allows, so it is a printed-unit
   allowance outside the usual tolerance rule. The cause of the book's gap is not established;
   Dynawo agrees with ferrofire, so no bug is suspected. Voltages, unit powers and the 400 MW transfer meet half a printed unit.
7. **Water (EPANET, lock-and-dam).** EPANET's rounded gravity (3.3e-4 m with ferrofire's 9.81, not gated); the full lock fills
   31.09 s later than the reduced closed form (stroke and falling pool, gated at +-0.01 s); the clamp leak (bookkeeping, not
   a flow-law proof).
8. **ACTIVSg200 (Task 14), against the stored PowerWorld state.**
   (a) PowerWorld enforced generator Q limits; the gated run enforces them (with them off the VM gap is 3.8e-3 and the QG gap 0.89).
   (b) The file stores loads and outputs to two decimals while PowerWorld solved with unrounded values; moving them by up to
   0.005 changes ferrofire's own solve by the same order as the gap (20 fixed seeds; the gap or more in 18 of them for VM, 20 for VA, 13 for PG,
   18 for QG), so the remaining gap is consistent with the rounding, which does not prove it is the cause. The gated run uses the file's values as
   printed. Of the 20 perturbed cases, one (seed 18) is itself 0.0109 deg from the stored VA, above the 1e-2 deg gate; the other columns stay inside theirs.
   (c) Area interchange is not enforced; the worst PG gap (0.029 MW, the slack generator at bus 189) may come from PowerWorld's
   area interchange control, a **likely but unverified** cause (nothing in the run isolates it).
   The case is MATPOWER 8.1 `data/case_ACTIVSg200.m` (CC BY 4.0), origin Birchfield et al., IEEE Trans. Power Syst. 32(4),
   2017; the file is never committed.

9. **Load and shunt writes.** A write to a load or shunt changes the solve in ferrofire; in stock PyPower it does not.
10. **Initial values.** Initial values match stock to 1e-10.
11. **Ground-truth export.** `ferrofire groundtruth` indexes in UTC, keeps the points around an alert/batch point and skips the datagram trailer; the stock monitor does none of these ([list](ground-truth-elastic.md#differences-from-the-stock-script)).

12. **IEEE 13, 34 and 123 node feeders, against the published solutions.** ferrofire solves the network files OpenDSS ships.
    The gaps below come from those files or from IEEE's documents. The voltage gaps are the worst over all nodes.
    (a) 13: OpenDSS puts the distributed load of line 632-671 a third of the way along it (gap 1.3e-3 pu). In the middle, as in
    the 34, the gap is 2.9e-4 pu.
    (b) 123: OpenDSS has line 80-81 at 175 ft and line 89-90 at 250 ft; IEEE's line table has other lengths (gap 1.4e-3 pu).
    With IEEE's lengths alone the gap is 5.0e-4 pu, all of it from line 80-81. EPRI's OpenDSS and dss-extensions still have
    175 and 250 ft (read 2026-12-26).
    (c) 123: IEEE's table gives line 86-87 configuration 6, but the voltage drops and phase losses it prints are those of
    configuration 5. The repaired network uses 5. With (b) and (c) the gap is 3.3e-4 pu.
    (d) 123: IEEE prints a small angle step across each closed switch, and OpenDSS's switches have almost no impedance. A
    reactance of 1.6 milliohm per switch, **fitted and not published**, brings the gap to 6.0e-5 pu, which is print precision.
    (e) What is left of the 13 (2.9e-4 pu) and the 34 (1.6e-4 pu, 0.04 degree) is not traced to one cause. In the 13,
    OpenDSS's regulators and source have a small impedance and its 606 cable is a corrected one.
    (f) Node 610 of the 123 is behind a delta-delta transformer, so it is compared line to line.
    The loads have their published kinds (constant power, current, impedance) only in this test, through the regions of load
    model 1. The exporter still writes every load as constant power, so the `ieee13` and `ieee123` templates are not IEEE's case.

13. **IEEE 123, two per-event angles against OpenDSS** (within 0.03 degree).
    (a) Bus 61s phase 1 with sw6 phase 1 open (0.012 degree): OpenDSS leaves 1e-12 S to ground on each end of an open
    conductor and ferrofire leaves none. The node is held only by the antifloat shunts of the transformer to node 610, so that
    is enough to move its angle. An exact solve of each program's matrix gives that program's value.
    (b) The no-load current into line l60 (1.8 mA, up to 0.023 degree): it follows from a drop of about 60 microvolt on
    2.4 kV, at the limit of double precision. In the base state each program is up to about 0.01 degree from
    an exact solve of its own matrix (OpenDSS 0.012, ferrofire 0.010).

## What is not claimed

!!! warning "Not physical validation"
    Everything here is verification against references and closed forms. No result is compared with measured plant, a rig run or PMU data.

- Physical validity: no comparison with measured plant, a rig run or PMU data.
- The 8500 feeder's OpenDSS comparisons are run by hand, not by `make test`. The hardware decoders are not run against real hardware.
- Commercial tools: no PSS/E, PowerWorld, PowerFactory or PSLF licence; ACTIVSg200 uses the PowerWorld solve stored in the
  public file.
- Items marked unverified above: the Bos (1985) coefficient range, the WSCC 9-bus slide's figures and location, the Kundur
  book's page numbers, the area-interchange cause of the ACTIVSg200 slack gap.
- A reference produced by ferrofire itself is never counted as proof; those rows are labelled regression pin.

## Inventory coverage

Each of the 71 calculations of the inventory, by name, and the report area that covers it (the area tables above
hold the rows, tests and tolerances). `tests/it_studio/verification_doc.rs` fails if one of these names is missing here.
Three rows came after the inventory: the DC sensitivity factors, the transport lines and the industrial blocks.

| Inventory calculation | Report area |
|---|---|
| Tank / chamber / pool mass balance (level ODE) | Water |
| Valve flow: signed orifice law | Water |
| Spillway gate flow (free-orifice under gate) | Water |
| Weir overflow (broad-crested weir) | Water |
| Turbine flow and hydropower | Water |
| Miter gate: flow, position, interlock | Water |
| Lock chamber fill/empty (valve + gate + tank, integrated) | Water |
| Vessel position / barrier logic | Water |
| v1 waterway lock height (toward ramp) | Water |
| v1 pump station (pump flow, orifice drain, pump hydraulic power) | Water |
| Stability guard (per-tank forward-Euler bound) and H_LIN linearisation | Water |
| Units and conversions (SI constants, head vs level, cv, G, RHO) | Water |
| Primitive admittances (line Yprim from impedance matrices, transformer Yprim with winding connections and ratings, capacitor Yprim, source) and system Y assembly | IEEE 8500 feeder (run by hand) |
| Load model 1 current (constant PQ in [Vminpu,Vmaxpu], linear \|I\| between Vlowpu and Vminpu, constant Z below Vlowpu and above Vmaxpu as Yeq/Vmaxpu^2) and Yeq = conj(S)/Vn^2 | IEEE 8500 feeder (run by hand) |
| Fixed-point current-injection network solve: V = Y^-1 (I_src + comp(V)) | IEEE 8500 feeder (run by hand) |
| Sparse LU (Gilbert-Peierls, partial pivoting, min-degree order) on the real expansion [[G,-B],[B,G]] | IEEE 8500 feeder (run by hand) |
| Voltage-source Norton, floating/dead-section handling (identity row, V=0) and topology changes (switch open, phase open, island) | IEEE 8500 feeder (run by hand) |
| Regulator tap restamp (row/column scaling of winding conductors by t_base/t, snapped to base + k*step and clamped to [min,max]) | IEEE 8500 feeder (run by hand) |
| Capacitor switching (open/close) and switch line open/close as element restamps | IEEE 8500 feeder (run by hand) |
| Published tag derivation: bus voltage pu and angle, element currents I = Yprim*V (as currently stamped), per-conductor power S = V conj(I)/1e3, branch/shunt/transformer/load tag mapping including pybennu quirks | IEEE 8500 feeder (run by hand) |
| Reference voltage solution used as oracle (OpenDSS base and events) | IEEE 8500 feeder (run by hand) |
| Time-dependent behaviour: dt, quasi-static stepping, control dynamics | IEEE 8500 feeder (run by hand) |
| Performance prediction (ferrofire check: predicted worst tick) and bench pass rule | IEEE 8500 feeder (run by hand) |
| Swing equation, per island, per unit speed deviation dw | Dynamics |
| Governor droop with first-order lag, limits and AGC participation | Dynamics |
| AGC integrator | Dynamics |
| Island angle state th, TAU coupling and merge | Dynamics |
| Island reference choice and island numbering (feeds every island published value) | Dynamics |
| sync_angle, sync_slip_hz, close_angle (sync-check) | Dynamics |
| Model::step interleave: power flow, RK4, bounds, resets, angle feed | Dynamics |
| Generator ramp (spin-up and spin-down at MW/s) | Dynamics |
| Unit trip and restore (online, inertia drop, return) | Dynamics |
| Closed-form per-unit and physical constants | Dynamics |
| RADIO/DISH group hash (libstdc++ std::hash<string>, 64-bit _Hash_bytes) and group_for | bennu parity and hardware-facing scaling |
| Datagram framing, chunking and trailer (frame/unframe, chunk_message, chunks_nul, trailer) | bennu parity and hardware-facing scaling |
| Value formatting on the wire (fmt_value / snapshot_msg: f64 Display, bool as true/false) and parse_value | bennu parity and hardware-facing scaling |
| REP QUERY/READ/WRITE request handling (handle, reply, refuse) for the native bennu provider | bennu parity and hardware-facing scaling |
| pybennu-power-solver drop-in: published values with pybennu 'noise' and its RNG | bennu parity and hardware-facing scaling |
| AC and DC power flow, branch outage, Q limits (the numbers pybennu-power-solver publishes) | Power flow |
| Modbus analog register scaling (field device serving values to RTU masters): slope = 65535/(max-min), FMA, truncation, clamp; unscale on write | bennu parity and hardware-facing scaling |
| Field-device Modbus CLIENT scaling of 16-bit registers (fep mode) and the new 32-bit f32/u32/i32 points | bennu parity and hardware-facing scaling |
| hw::decode / hw::encode: float32 registers, word order, integer ranges (hardware devices in the model) | bennu parity and hardware-facing scaling |
| Hardware device scaling by expression: 0-100 MW <-> 0-5 V (mw_to_sim = ain0*20, dac0 = mw_from_sim*0.05) and safe values | bennu parity and hardware-facing scaling |
| Siren round-trip and hardware-in-the-loop latency figures (docs/siren.md table, docs/bench/results/hil-fd.md) | bennu parity and hardware-facing scaling |
| Physics providers bench: bennu's OpenDSS and HELICS solvers feeding ferrofire's field device vs stock field device | bennu parity and hardware-facing scaling |
| Waterway / lock-and-dam physics published through the bennu provider (tests/conformance.sh target, waterway.yaml) | Water |
| Newton-Raphson AC power flow (polar, full Newton, tol 1e-8 pu, max 10 iterations) | Power flow |
| Bus typing, PV/PQ/REF selection and promotion of first PV bus to slack | Power flow |
| PV-to-PQ reactive limit enforcement (ENFORCE_Q_LIMS=1) and slack handoff | Power flow |
| Ybus construction: branch pi model, charging, tap ratio and phase shift, bus shunts | Power flow |
| Branch flows (PF/QF/PT/QT) and losses | Power flow |
| DC power flow (makeBdc, dcpf) and the dc_fallback publish | Power flow |
| DC sensitivity factors: PTDF (makePTDF) and LODF (makeLODF) of the reference island | Power flow |
| Island handling: one reference per island, ranking, per-island solve, dead (de-energized) buses | Islands |
| Sparse LU linear solve (Gilbert-Peierls left-looking, partial pivoting, minimum-degree column order, singularity threshold 1e-13) | Power flow |
| Case construction from a model file: parsing .py/.m/inline YAML and per-unit conversion | Power flow |
| Generator ramp and slack pick-up (Pg published, slack absorbs the difference) | Power flow |
| Published-value layer: tag vocabulary, units, noise, wire forms (pybennu PyPower provider replacement) | Power flow |
| Block-diagram frequency/angle coupling to the power case (swing per island) - boundary of this area | Dynamics |
| Expression evaluator: operators, precedence, functions (+ - * / % ^, comparisons, && \|\| !, ?:, if, min max abs sqrt exp ln pow clamp sign step floor sin cos gauss) | Engine |
| RK4 integrator with substeps; toward (rate-limited) states; bodies; frozen-stage approximation | Engine |
| Transport lines (`lines:`): ring of start distances against a never-decreasing coordinate state | Engine |
| v2 industrial blocks: sensor (scale, lag, noise, quantise, range, writable `<id>.fault` tag with named modes) | Engine |
| State bounds (min/max), integrator resets, init and seed expressions | Engine |
| v1 YAML model parser and loader (dt, substeps, params, inputs, states, outputs, dependency order, publish order) | Engine |
| v2 diagram lowering of the general signal blocks: gain, sum, product, constant, expression, saturation, deadband, switch, compare, and/or/not, lookup1d | Engine |
| v2 dynamic blocks: lag, lead_lag, rate_limiter, integrator, pid (filtered derivative, conditional-integration anti-windup), unit_delay, zoh | Engine |
| System frequency, governor and AGC (swing equation per unit, droop, AGC integral, per-island sums via __island_sum, angle states) | Dynamics |
| Water blocks: tank mass balance, valve, spillway gate, weir, turbine, miter gate, reservoir, vessel; H_LIN linearisation and stability guard | Water |
| Power-flow output expressions of the diagram power blocks: branch p_from/q_from (pi model with tap and shift), bus tag mapping, drive expressions | Engine |
| Simulink-contract frontend (simulinksolver): publish encoding of values and writes, step pacing | Engine |
| Time and dt handling: model clock, step size, publish cadence, due-writes | Engine |
| Published value formatting: f64 Display on the wire (datagram v1 and REP ACK) and datagram v1 framing/trailer | Engine |
| Eval golden hash traces (the 'golden data' of tests/eval_golden.rs) as a whole | Engine |

## Keeping this page honest

`tests/it_studio/verification_doc.rs` reads this page and fails if any `tests/<file>.rs::<name>` it names does not exist. Reference
goldens are regenerated by `make golden`; ACTIVSg200 by `make tamu` and the published IEEE feeders by `make ieee-pes` (manual, each writes a dated file under `docs/bench/results/`).
