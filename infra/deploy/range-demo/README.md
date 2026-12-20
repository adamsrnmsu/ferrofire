# Studio range demo

This demo runs a small SCEPTRE range in Docker on a Mac. It uses the soap fixture in `tests/fixtures/range/soap`.

## What runs

- `power-provider` runs `ferrofire run` with the soap model.
- `rtu-1` to `rtu-4` run `ferrofire field-device` with their real `config.xml` files. Each has a control port on tcp port 1340.
- `studio` runs `ferrofire studio --range`. It publishes port 7654 on the Mac only. The token is `dev`.

The compose file uses the host names and IP addresses of the topology. The `config.xml` endpoints work without a change.
Studio reads the tags with `READ=` polling, because multicast may not cross a Docker network.

## Steps

1. Build the binary: `make web dut`. The binary is `target-linux/debug/ferrofire`. Set `FF_BIN` to use another one.
2. Run `infra/deploy/range-demo/demo.sh`. It prints the steps.
3. Open `http://127.0.0.1:7654/?token=dev`, pick Range and press Connect. The nodes turn green.
4. Press Test on rtu-1. The ladder stops at read_all, because the soap model does not serve the bus-alert tags. This is real drift in the fixture.
   The write in step 5 uses rtu-2, because turning off generator 243 moves many tags. A write on rtu-1 moves almost none.
5. Write a tag in the terminal UI: `docker exec -it rtu-2 ferrofire top --fd tcp://127.0.0.1:1340 --write`. Press `/` and type `var_rtu-2_O2` to find the tag. Select it, press `w`, type a value and press `y`.
6. Look at Studio. The write appears in the feed, and the tags that moved appear in about 1 second.

Run `infra/deploy/range-demo/demo.sh proof` to do steps 3 to 6 with no person. It sends the TUI keys through a pty.
It also checks that the provider and all four RTUs are ok, that drift is 0, and that generator 243 is back at 84 MW at the end.
The plain hosts (ignition, siren and the others) are not polled. It passes on every run, so you do not need to restart the range between runs.

## Check the addresses

Run `infra/deploy/range-demo/ip-check.sh`. It fails when an IP address or a host name in the compose file differs from the topology.

## Known limits

- Turning generator 243 off (`var_rtu-2_O2`) makes the solver read its output as 0 MW. Bennu does the same. When you turn it on
  again the output stays 0 MW, because the solver dispatches what it read back. Write `generator-1_bus-243.mw` to restore it:
  `docker exec power-provider ferrofire probe --server tcp://127.0.0.1:5555 write generator-1_bus-243.mw=84 --confirm`.
  `demo.sh proof` does this at the end and waits until the output reads 84 MW again (`MW0` changes the value).
- The soap topology has more hosts than the demo runs. Studio does not draw them: a line under the graph counts them.
- The control port has no authentication. Use it on a private network only.
