# Architecture

How a model reaches a SCEPTRE range.

```mermaid
flowchart LR
  subgraph model["Model (YAML)"]
    M["data/models/*.yaml<br/>inputs, states, bodies,<br/>outputs, power"]
    C["power case<br/>PYPOWER .py / MATPOWER .m / inline"]
  end
  subgraph core["ferrofire engine core"]
    E["expression parser"]
    S["states: ode (RK4) / toward"]
    B["bodies: 1-D movers,<br/>barriers, bounce"]
    P["AC Newton-Raphson /<br/>DC power flow"]
  end
  subgraph fe["Frontends (pick one)"]
    N["ferrofire run<br/>native provider: REP requests (pure-Rust zeromq)<br/>+ UDP RADIO datagrams"]
    SL["simulinksolver<br/>Simulink shm adapter"]
    PY["pybennu-power-solver<br/>PyPower drop-in"]
    HE["HELICS federate<br/>(helics: section)"]
  end
  subgraph range["phēnix / SCEPTRE range"]
    BP["stock bennu-simulink-provider"]
    FD["field devices (RTUs)<br/>ferrofire field-device or stock bennu<br/>Modbus / DNP3 / IEC 61850 / ..."]
    PB["ferrofire pull-bridge<br/>(where multicast is not available)"]
    SC["OPC / SCADA / HMI / historian"]
  end
  GT["ferrofire groundtruth<br/>Elasticsearch / OpenSearch"]
  M --> E
  C --> P
  E --> S & B & P
  core --> N & SL & PY
  N --- HE
  SL -- "shm + semaphores" --> BP
  BP -- "ZMQ" --> FD
  N -- "UDP multicast (datagram v1)" --> FD
  PY -- "UDP multicast (datagram v1)" --> FD
  N -- "READ requests" --> PB
  PB -- "UDP, local" --> FD
  N -- "UDP datagrams" --> GT
  FD -- "Modbus / DNP3 / ..." --> SC
  SC -. "writes: gates, valves, breakers" .-> FD
```

The three layers of a range (provider, field devices, SCADA) are described on the [home page](index.md). The frontends are in [Frontends](frontends.md); the update wire between the provider and the field devices is [datagram v1](datagram-v1.md); the [pull-bridge](pull-bridge.md) and the [ground-truth monitor](ground-truth-elastic.md) have their own pages.
