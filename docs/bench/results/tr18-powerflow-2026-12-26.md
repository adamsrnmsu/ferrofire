# IEEE PES TR-18 small-signal benchmarks: power flow against the published solutions, 2026-12-26

This checks the power flow only. The dynamics are not checked: they need exciters and stabilizers.

Sources, from the IEEE PES Task Force on Benchmark Systems for Stability Controls (report PES-TR18, 2015):

- 39-bus, 10 machines: I. Hiskens, report of 19 November 2013, with the initial values file `y0.csv`.
- 68-bus, 16 machines: A. K. Singh and B. C. Pal, report version 3.3 of 3 December 2013, with its MATLAB files.

No licence is stated, so the files are never committed (SHA-256 in `tests/golden/gen_tr18.py`). The cases are built from the
published input data at run time. Test: `tests/verify_tr18.rs` (`make tr18`). ferrofire solves from a flat start at
tolerance 1e-10. Q limits are not enforced: the 39-bus report gives none, and the 68-bus limits are too wide to act.

Worst difference of each column, and the bus it sits at. Pg and Qg are compared at unit buses only.

| network and source | \|V\| (pu) | angle (deg) | Pg (MW) | Qg (MVAr) |
|---|---|---|---|---|
| 39-bus, inputs of Tables 7 and 8, vs Table 9 | 5.66e-5 (bus 17) | 5.10e-3 (bus 34) | 1.67e-3 (bus 31) | 5.40e-2 (bus 35) |
| 39-bus, inputs of Tables 7 and 8, vs y0.csv | 2.44e-5 (bus 24) | 2.55e-4 (bus 36) | 6.01e-4 (bus 31) | 5.18e-2 (bus 35) |
| 39-bus, loads of Table 9, vs Table 9 | 4.94e-5 (bus 10) | 4.99e-3 (bus 34) | 1.06e-3 (bus 31) | 4.90e-3 (bus 36) |
| 39-bus, loads of Table 9, vs y0.csv | 4.73e-8 (bus 34) | 5.38e-7 (bus 9) | 2.97e-5 (bus 38) | 6.36e-6 (bus 38) |
| 68-bus, data16m_benchmark.m, vs Table 1 | 4.95e-5 (bus 61) | 4.97e-5 (bus 58) | 1.68e-3 (bus 16) | 4.84e-3 (bus 8) |

The test's gates. For Table 9 and Table 1: half the last printed digit. For y0.csv: about 2 to 3 times half its 8th digit.

| source | \|V\| (pu) | angle (deg) | Pg (MW) | Qg (MVAr) |
|---|---|---|---|---|
| 39-bus Table 9 | 5e-5 | 5e-3 | 5e-3 | 5e-3 |
| 39-bus y0.csv (8 digits) | 1e-7 | 1e-5 | 1e-4 | 1e-4 |
| 68-bus Table 1 | 5e-5 | 5e-5 | 5e-3 | 5e-3 |

## Results

- The 68-bus power flow matches the published one to its printed precision in every column.
- The 39-bus power flow does not match to print precision from the report's own input tables. The reactive load of bus 24
  in Tables 6 and 8 differs by 0.2 MVAr from the load in Table 9, the solved result. The `39bus.out` listing in the
  appendix agrees with Table 9.
- With the loads of Table 9 the 39-bus flow matches both Table 9 and `y0.csv` to their precision.

The cause is proven. The published `y0.csv` voltages were put into the network of Table 7. The power balance closes within
0.002 MVA at every bus except bus 24, where the reactive power is off by 0.2 MVAr. The same substitution then removes the
gap. So the simulation used the Table 9 load, and the input tables print another value. Why they differ is not known.
The likely reason is that Tables 6 and 8 were rounded or typed separately (a guess).

No tolerance was widened. The two runs from Tables 7 and 8 have no gate. The test only requires that their Qg gap is
still there.
