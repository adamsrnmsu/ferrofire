# Studio guide

The studio is ferrofire's editor in the browser. It draws a model as blocks and wires, runs it live, edits PLC ladder programs, teaches with
guided lessons, and packs a finished model into a single executable. This page is a short tour. The routes, MCP tools and every option are in
the [Studio reference](studio.md).

## Start it

```sh
./ferrofire studio --dir models
```

```text
ferrofire studio on http://127.0.0.1:7654
```

Open <http://127.0.0.1:7654>. `models` is the folder that holds your models, one `<name>.yaml` each, and every change is saved to it at
once. The studio listens on your own machine only. To reach it from another one, add `--listen 0.0.0.0:7654 --token SECRET`: a token is
required for any address that is not loopback.

## Open a template

![The New from template dialog](img/studio/new-from-template.png)

Choose **New from template…** in the top bar. The dialog lists the [fifteen starter models](templates.md) by category. Pick one to read its
description, its source and licence, and what to try first, give it a name and choose **Create**. The model opens in the editor.

A template is either a *diagram* (blocks and wires you can edit) or a *run-only model* (a YAML file that runs but has no canvas). The dialog
says which. `ieee9` and `lock-and-dam` are diagrams; `waterway` is run-only.

![The studio running the IEEE 9-bus grid live, generator 3 tripped and the frequency recovering](img/studio/ieee9-live-power-diagram.png)

Press **▶ Run live**. The model starts stepping in real time on the server. The right-hand panel turns into live controls, a switch or a
number box for every writable tag, and plots fill in below. Closing the browser does not stop the run; **■ Stop** does. The plots of the
last run stay below until you close them. A page that you reload opens the same diagram again. The run from before
is in the plots, up to 10 minutes back, also when you open the page later.

When something is switched, on this page or from outside, its block gets a red ring and the word "switched" for 8 seconds. Every
block downstream that changed because of it gets a yellow ring and the word "changed", also on the small map of a large diagram. The bar over the canvas names
what was switched. If that block is outside the view, the view moves to it, unless you moved the view yourself. **Show** in the bar goes to it at any time.
Try it on a grid: open a breaker, and see what goes dark.

On a model with many tags, open **Tags** under a plot and type in the filter: `bus 7 v` finds `bus7.v_pu`, and `*.active` finds every tag that ends in `.active` (`*` is any text, `?` is one character). **Select shown** plots the matches, **Clear** unchecks everything and **Picked only** lists just what you ticked. A plot holds 24 number tags and 200 on/off tags. With more than that shown, a note says so and offers a filter that fits.

On/off tags, such as breakers, are drawn in lanes, one under the other. The ones that flipped are at the top. When some that are not in the plot flip, a button over the plots says how many, for example **6 on/off tags flipped: show them**, and adds them. You can also pick **flipped in this plot** or **on/off** in the group list next to the filter.

**Normalize**, next to **Tags**, puts the analog lines on one scale. **Percent of rating** shows each tag as a percent of the rating of its block (`mva_max`, or `mw_max` for a generator). A tag with no rating is not shown, and a note under the plot names it. **Change from start of plot** starts every line at 0. **Scale 0 to 1** stretches each line between its own lowest and highest value. **Absolute value** removes the sign, so a line flow that grows in either direction goes up. The on/off lanes do not change.

Click a block to read what it is, what it connects to, and what each of its parameters changes, in plain words. Double-click a block to go straight to its parameters: the inspector opens on that block with the first field ready to type in. A block with a long list (a sensor has 11) has a **Find a setting** box, and its less used groups start folded: click a group to open it. The settings stand in groups, each with a plain name, its unit and what an empty field means. A red "needed" mark shows a setting you must fill in. While a model is running, parameters cannot be edited: stop the run first. Right-click a block for a menu of Edit parameters, Duplicate, Copy id and Delete (and Edit ladder on a `plc`). A `feeder` block is different: a double-click goes inside it.

### Look inside a feeder

A `feeder` block is one block for a whole town of buses, lines and loads. To see them, double-click the block, press **Open** on it, or
right-click it and choose **Look inside**. A model that is only a feeder and has no canvas has a **Look inside the feeder** button.

![Inside the 13 bus feeder during a run, with its switch open and two buses dark](img/studio/feeder-inside.png)

You see one line per cable, from the supply on the left to the last house on the right. The key at the top says what each sign is. Under a
bus are its loads (kW) and capacitors (kvar).

1. Press **▶ Run live**. Each bus gets a colour and its voltage, for the phase that is furthest from normal. The words `low`, `high` and `dark` say
   what is wrong.
2. In **Live controls**, turn off a switch, for example `branch_671692.active`. The switch says `open`, and the buses behind it say `dark`.
3. Click a bus or a line to see each phase, and which tag opens or closes it.
4. Type a name in **Find a bus** to go to it.
5. Press **← Back**, or the name of the diagram, to go out.

From far away the words are too small to read, so the shape says it: a triangle up is high, a triangle down is low, a hollow box is dark.
Zoom in for the words. The inside is for looking only: the parts come from the feeder file. The places in the picture are worked out from
the lines, they are not places on a map.

A feeder with more than 300 buses is shown in parts, the 300 nearest to the bus you look for. A box such as **812 more** goes on
from there.

### Faster, slower and back in time

The bar under the canvas is the time of the run:

- The turtle, the slider and the rabbit set the speed, from 0.1x to 50x. The words next to them say whether that is real time, slower or
  faster, and how much the computer reaches when it cannot keep up. The steps are the same at any speed, so the results are too.
- **Pause** stops the time. **One step** takes one step. **Go on** starts the time again.
- Drag the long slider to the left to look at an earlier moment. The canvas, the plots and the picture show that moment, and the run waits.
  **Back to now** at the right end returns to the present.
- **Go on from here** takes the plant back to the moment you look at. The run goes on from there and forgets what came after, so you can make another
  choice and see what happens.

Some models are built to run faster than the real plant. `net1` runs one hour in 10 s, and the bar says so: "Model clock: 1 hour in 10 s". This is a
property of the model (its tank and its clock block are scaled for it). The speed slider comes on top.

A run that drives hardware stays at real time, because the devices do. Its bar says why.

`lock-and-dam` and `waterway` also show the lock from the side: the water, the gates, the valves and the boat. Drag the time slider and the boat moves back.
Click the title of the picture to fold it away.

![The lock and dam model running, with live controls](img/studio/lock-and-dam-live.png)

### Ask questions with Analyze

Press **Analyze** next to an open model. Each answer starts with one sentence, then has a picture, and the tables are folded under it. A grid also gets the answer
in colour on its blocks, with a key at the top left. Press a row of a picture to select its block.

**Power** and **Scenarios** need a grid that runs live:

1. Open `ieee9`, press **Run live**, then **Analyze**. The buses have the colour of their voltage.
2. Press **Branches** to see how full each line is, and **N-1** then **Run N-1** to see which part must not fail.
3. Press **OPF**, choose **AC** and press **Run OPF**. You see what the cheapest dispatch costs against now, what each generator should do, and the price at
   each bus.

![The cheapest dispatch of ieee9: prices and line loading on the diagram](img/studio/analyze-opf.png)

**Safety** needs no run. It has two questions about the saved model:

- **Can one write break it?** Give what must never happen, or take the examples, and press **Find the weak moments**. Each rule has a strip, and a red cell is a
  moment at which one false write is enough. More red is easier to attack.
- **How long is there to act?** Give what goes wrong, what must stay true and what a person can do, and press **Find the time left**.

Put the config files of your RTUs (`rtu-1.xml`) beside the model file, and the writes go through them.

![Which gate of the lock is easier to attack](img/studio/analyze-safety.png)

The [Studio reference](studio.md#analyze-power) has every view and the routes behind them.

## Build and run a ladder program

A PLC runs a *ladder program*: rungs of contacts and coils that read inputs and set outputs on a fixed scan. In the studio a `plc` block
holds one, drawn like a textbook ladder. The [ladder reference](ladder.md) gives the scan rules.

The tank example is a seal-in start and stop circuit that fills a tank and raises an alarm. Save
[tank-start-stop.yaml](examples/tank-start-stop.yaml) into your `models` folder (the studio notices new files within a second), then:

1. Choose `tank-start-stop` in the diagram menu at the top left.
2. Click **Ladder** in the header, or the small ladder button on the `plc1` block (right-click the block for Edit ladder works too), or click the block and then **Edit ladder** in the right-hand panel. The dialog shows two rungs. Rung 1 is `(start OR motor) AND NOT stop`
   driving the `motor` coil, so `motor` holds itself on once `start` has been pressed. Rung 2 raises `alarm` when the level has stayed
   above 2 m for 3 seconds. Close the dialog.
3. Press **▶ Run live**. Under Live controls, switch `start` on. `motor` goes on and the tank fills. Switch `start` off again: `motor` stays
   on, because the rung holds itself.
4. Choose **View ladder plc1**. Energized wire is thick, a true contact is heavy, a lit coil is filled, and the timer shows its elapsed
   time. About 20 seconds after the start, the level passes 2 m and, three seconds later, `alarm` comes on.
5. In the same dialog, click the `stop` contact to *force* it on: `motor` drops out, and a small `F` marks the forced contact. Click the
   `F` to release it. You can click a coil to force it too. With the keyboard, Tab to a contact, coil or `F` and press Enter or Space.
   Close the dialog: while a force is on, the live panel shows `1 forced` and **Clear all forces**.

![The ladder editor during a run](img/studio/ladder-editor-live.png)

You can edit the program during the run too. The dialog then shows **Pending changes**, and the run keeps the old logic until
you press **Apply to run**. The tank level, the timers and the forces stay (see [Online edit](ladder.md#online-edit)).

The toolbar offers NO and NC contacts, coils, timers, counters, compare, move and
math, **Branch**, **Add leg**, **Add rung**, **Delete**, **Undo** and **Redo**, **Import** and **Export** (PLCopen TC6 XML). Select a gap
between two elements, or an empty rung, and click a tool to put the element there. A tool that names a variable opens a picker, with **New
tag…** to create one. Every gesture is stored at once.

## Start a lesson

![The lessons panel](img/studio/lessons-panel.png)

Choose **Lessons** in the top bar. There are six lessons, from one tank to the quadruple-tank process, a navigation lock, and tripping a
generator on the IEEE 9-bus grid. Pick one and choose **Start**: it makes a diagram called `lesson-<name>` for you to build in. Each
step says what to do and why, and:

- **Check** runs the step's tests on your diagram. Green rows pass; red rows say what is missing, and the blocks they name are outlined on
  the canvas.
- **Hint** gives three levels in turn: a nudge, where to look, the exact thing.
- **Show me** applies the step's solution, after you confirm. **Undo** takes it back, and **Reset to step start** goes back to where the step began.
- **Next step** unlocks when every check is green. After the last step, **Score** compares your model with the reference and with the
  published figure.

An optional Tutor panel can answer questions with your own Anthropic API key; it is off until you set one. See the
[Studio reference](studio.md#tutor) for what it sends.

## Export a bundle

A *bundle* is your model packed into a copy of ferrofire, one file that is a provider. With a diagram open, choose **Bundle ▾**, pick
`x86_64` or `aarch64`, then **Download**. The file is also kept in `models/bundles/<name>-<arch>`. Copy it to a Linux machine and run it
there; nothing else needs installing. [Bundles](bundles.md) explains what it holds and how to run it.

Bundling needs a Linux base executable. On a Mac, start the studio with `--base-aarch64` and `--base-x86-64` pointing at binaries from a Linux
[release archive](install.md#which-archive).

## Generate RTU and FEP configs

1. Press **Devices…** and then **+ RTU**.
2. Pick its tags, or press **Add all published**.
3. For a FEP, press **+ FEP** and tick the RTUs it polls.
4. Press **Save**, then **Download all**.

Start the provider, then each device with `ferrofire field-device --file <name>.xml`. The addresses in the files are for
one machine, where each device needs its own **Listen** port. The dialog gives a new device a free one. For several
machines, set **Listen**, **Address a FEP uses** and the two provider addresses. See
[Devices](studio.md#devices).

## Field devices and faults

The **industrial** palette group has a `sensor`, an `actuator` and a `belt`. Each publishes a writable fault tag
`<id>.fault` whose value is the index of a named mode (`ok` is 0): a sensor can be `stuck`, `fail_high`, `fail_low`,
`drift` or `no_reading`, an actuator `stuck`, `fail_min` or `fail_max`, a belt `jam`, `slip` or `overload`. Write the tag from the live
panel, a PLC or a probe to see how a controller copes. `docs/examples/industrial-line.yaml` is a setpoint, PID,
actuator, belt and sensor loop with a photo-eye and item counters; try `--write belt1.fault=jam@40` to jam the belt. The
belt carries items one at a time, and an item can leave up to one step late. `exit` and `blocked` last one step, so a
`plc` that counts items must scan every step (`scan` 1), or count with `count_out`, which never misses one.

To repair a sensor as in a plant, set `sens.fault` to `drift`, then `no_reading` (it is switched off or taken out), then `ok`.
The plot shows the reading move away, a gap, and a good reading again. In the gap the controller sees the lowest value and
pushes the belt to full speed: in a plant, you put the loop in manual first.

## Range

The Range view shows a SCEPTRE range and checks it. Try it with the Docker demo, which needs no real range:

```sh
make web dut
docker compose -f infra/deploy/range-demo/docker-compose.yml up -d
```

1. Open `http://127.0.0.1:7654/?token=dev` and press `Range` in the header. The providers and field devices appear as nodes. Other hosts of the topology are not drawn: a line under the graph counts them. Each node shows `not connected`.
2. Press `Connect`. Studio now polls the provider. A node that answers shows `ok`. A host that Studio cannot reach shows `unreachable from Studio`.
3. Click a node. The Sync tab lists what differs between the field device config and the provider. Drift counts also show on the node.
4. Open the Test tab and press `Run test`. Studio connects, queries, reads every tag and asks the device for its status. It writes nothing. On a device with DNP3 or BACnet it also polls those ports as a master, which can cost a one-master device its other session. IEC 104 ports are polled only when you tick `Also poll IEC 104`, because the other master then stops getting reports: see [the master poll](studio.md#the-master-poll).
5. Write a tag from a terminal on a field device:

   ```sh
   docker exec -it rtu-2 ferrofire top --fd tcp://127.0.0.1:1340 --write
   ```

   Select a tag, press `w`, type a value and press `y`. Studio shows the write in the feed in about one second. It then lists the tags that moved.

To write a tag from Studio itself:

1. Press `Send a value` in the empty feed, or click a field device. The Node tab lists "Tags you can write", with what each tag can take and its value now.
2. Choose a new value and press `Send`. Studio asks you to arm first. It checks the host by itself. When it says `check passed`, press the red button (`Arm ... and send`).
3. Studio sends the value and says what the tag read before and what it reads now. The feed shows the write as `sent by Studio`, and the tags that moved after it.

A red bar counts down the arming time. While it is there, `Send` writes at once. Arming ends with `Disarm`, or after 15 minutes at most.
If the value goes back, the logic of the field device sets that tag, and the answer says so.

To see if a write from Studio reaches the provider without a change to the process, open the Arm tab and press `Test the path`. It reads one tag and writes the same value back.

A range can have a decoy: a field device that nobody has a reason to talk to. When a host contacts it, its node and the feed show an alert with the address of that host. See [Decoys](studio.md#decoys).

Stop the demo with `docker compose -f infra/deploy/range-demo/docker-compose.yml down`.

To push a changed config to a field device, the range directory must name the file that `ferrofire watch` watches
(`push:` in `range.yaml`, see [Push a config](studio.md#push-a-config); the demo names none):

1. Edit the config file of the device in the range directory: `<host>/config.xml` if the host has one, else
   `injects/override/<host>_config.xml`.
2. Press `Connect` and arm the host.
3. Open the Sync tab of the host. The `Running config` card says that the device runs another config.
4. Press `Push config`, read the confirm and press `Push to <host>`. The device restarts and the card shows the new hash.
5. If the device does not come back, press `Undo last push`.

An `acked` write means that the provider took it into its queue. The feed shows `applied` only when another tag moved after it.
For the rules and the routes, see [Range](studio.md#range) in the reference.

## Where next

- [Studio reference](studio.md): the JSON API, live events, MCP server for AI agents, block parameters.
- [Model format](model-format.md): the YAML behind a diagram.
- [Quick start](quickstart.md): run a model as a provider with a field device in front of it.
