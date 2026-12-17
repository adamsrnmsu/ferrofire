# firstscan fixtures

These files compare ferrofire ladder with [firstscan](https://github.com/Crossthread-ca/firstscan) (MIT, TwinCAT dialect).
firstscan runs ST programs in simulated time. The test in `tests/firstscan.rs` does not run firstscan. It only reads these files.

## What is here

- `st/<BLOCK>.st`: the ST program for each block. Each scan calls the block once and logs Q and ET (or CV).
- `<block>.json`: the inputs `a` and `b` (one character for each 10 ms scan), `pt` or `pv`, the Q and V values firstscan gave for each scan, and `known_diff`.
- `known_diff.json` and `make.py`: the script and the data that build the compact files.

`v` is ET in ms for timers and CV for counters. It is 0 for R_TRIG and F_TRIG, and the test does not compare it.

## How the files were made

firstscan commit `6ca736c`. Each run used 46 scans.

1. Build firstscan in a throwaway container:
   `docker run --rm -v <clone>:/w -w /w node:22 sh -c 'npm ci --ignore-scripts && npm run build:cli'`
2. Run one block:
   `docker run --rm -v <clone>:/w:ro -v <st dir>:/in:ro -w /w node:22 node bin/firstscan.mjs run /in/TON.st --cycles 46 --json`
3. Save the output as `out/TON.json` and the inputs as `cases_TON.json` in one folder.
4. Run `python3 make.py <that folder> known` in this directory.

Run the ferrofire side with `make test-one T=firstscan`.

## Known differences

A `known_diff` entry names one scan and one field. It holds both values and the reason.
The test expects the ferrofire value there. It fails if the two values become equal, so the list cannot go stale.

- TON and TOF: ferrofire counts the scan where the input changes as one scan of time. OpenPLC and TwinCAT add time from the next scan. ET is one scan ahead in ferrofire and Q changes one scan earlier. This is a ferrofire difference, tracked in ferrofire-l14j.
- CTU: ferrofire stops CV at PV, as OpenPLC does. TwinCAT keeps counting.
- TP, CTD, R_TRIG and F_TRIG match on every scan.

## Not covered

ferrofire ladder has no CTUD, so there is no fixture for it.
