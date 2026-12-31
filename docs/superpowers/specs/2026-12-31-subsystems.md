# Subsystems: many blocks in one block

Status: for Ryan to approve. Nothing here is built. The feeder block already opens (see [the last part](#how-the-feeder-and-the-templates-fit)).

## The question

"In other programs i know you can nest subsystems into single blocks is that what we are going for here?"

The answer that this page proposes is yes. A big plant should fit on one screen as a few boxes, such as *pump house*, *lock 1*
and *town feeder*. You go into a box to see and change what is in it.

## What you do

1. **Make one.** Pick some blocks (Shift and drag), right-click, **Make a subsystem**, give it a name. The blocks go into one box. No wire
   is lost: each wire that went from inside to outside is now on the edge of the box, at a port with the name of the block and port it
   goes to, such as `pump.flow`.
2. **Go in.** Double-click the box, press **Open** on it, or right-click and choose **Look inside**. This is what the feeder block does now.
   At the top you see where you are: `river plant › pump house`. In there you add, move and wire blocks as on any canvas.
3. **Go out.** Press **← Back** or a name in that line.
4. **Wire into it.** Drag a wire to the box. A list of the free ports inside opens, and you pick one.
5. **Copy it.** Copy and paste makes a second pump house. Its blocks get new names, as a paste does today (`pump` and then `pump_2`).
6. **Undo it.** Right-click, **Take the box away**. The blocks are back on the outer canvas. Each of these is one step of Undo.

A box can be in a box. In a run, the box shows the worst state of what is inside it: a fault, a tripped breaker or a forced value.

## The file

A box is a label on its blocks, and nothing more. The blocks and the wires stay in one flat list, as they are now:

```yaml
subsystems:                                            # new, only in a diagram that has a box
  - {id: pump_house, title: Pump house, at: [400, 120]}
blocks:
  - {id: pump, type: pump, in: pump_house, at: [0, 0]}   # new: "in". "at" is now the place inside the box
  - {id: tank, type: tank, at: [120, 80]}
wires:
  - {from: pump.b, to: tank.w}                           # not changed. It goes over the edge, so the box shows a port
```

- The ports are not in the file. They are worked out from the wires that go over the edge.
- `in` on a subsystem puts a box in a box.
- A diagram with no box is written byte for byte as today. An older ferrofire refuses a file with a box, and names the field it does not know.

## What changes for the rest

| Part | Change |
|---|---|
| Model and solver | None. They ignore the label, as they ignore `at`. The numbers are the same to the last bit, and a test holds that |
| Tags | None. `pump.flow` is `pump.flow` in the box and out of it |
| RTU maps, scenarios, safety rules, lessons | None, because the tags do not change. You can put a plant that already runs in a range into boxes |
| Plots and Live controls | One more filter: only what is in this box |
| Validate, Explain | A message says where the block is: `pump house › pump` |
| Arrange | Works on the canvas you see. A box counts as one block |
| Analyze | None |

The path is for people to read. It is not part of a tag.

## How the feeder and the templates fit

- **The feeder block** is a box with a file in it in place of blocks. Going in, going out and the line at the top are the same. It is for looking only,
  because the file comes from another program. It has no ports today: no block can read or drive the feeder.
- **A template** makes a new diagram today. With boxes there is a second way: **Insert here**, which puts the template in your diagram as one box.

## First small version

1. The two new fields, and a check of them: the box is there, the names are unique, and no box is in itself.
2. Two new edits, *make a subsystem* and *take it away*, for the page and for an AI helper alike.
3. The box with its ports, going in and out, copy, delete and rename.
4. Tests: the model with boxes and the model without them give the same tags and the same numbers. The file goes in and out with no change.

Not in it: Insert here, the filter by box, ports on a feeder, linked copies, and a box with its own settings.

## Choices for you

1. **Does the name of the box go into the tags?** With `pump_house.pump.flow` a tag says where it comes from, and two pump houses can both have a `pump`.
   But then each tag changes when you make a box, and every RTU map, plot and rule that uses it breaks.
   *Recommended: no.*
2. **Are copies linked?** With linked copies you change one pump house and all of them change. It is good for ten equal feeders. It needs a
   definition in the file, a path in each tag (choice 1) and a way to say what differs in one copy.
   *Recommended: not now. A label does not block it: a later version can add definitions next to it.*
3. **Can a feeder have ports?** You would pick some buses, and wire their voltage or load to a tank, a PLC or a breaker. This is the step
   that joins a town feeder to a water plant in one diagram. It changes how the feeder is solved in each step.
   *Recommended: yes, next, with a spec of its own.*
4. **The word.** Studio already has **Show subsystems** and **By subsystem**, which put colours round the kinds of blocks (grid, water, controls).
   *Recommended: call those **Show kinds** and **By kind**, and keep "subsystem" for the box.*

If you say yes to all four, the first small version is the next thing to build.
