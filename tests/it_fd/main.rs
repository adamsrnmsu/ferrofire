//! Field device protocol and monitor tests, in one binary that links once. A test that needs Linux is ignored on macOS.
//! `make test-one T=<file>` runs one of them.

#[path = "../common/mod.rs"]
mod common;

mod ams;
mod fd_break;
mod fd_control;
mod fd_fault;
mod fd_ladder;
mod fd_reopen;
mod fd_rewind;
mod modbus_client;
mod opc_gateway;
mod opcua_server;
mod serial_clients;
mod serial_rtu;
mod serial_servers;

#[path = "../dnp3_master.rs"]
mod dnp3_master;
#[path = "../external.rs"]
mod external;
#[path = "../fd_fep.rs"]
mod fd_fep;
#[path = "../firstscan.rs"]
mod firstscan;
#[path = "../hw_codec.rs"]
mod hw_codec;
#[path = "../iec104_fep.rs"]
mod iec104_fep;
#[path = "../mqtt_net.rs"]
mod mqtt_net;
#[path = "../probe.rs"]
mod probe;
#[path = "../top.rs"]
mod top;
#[path = "../top_fd.rs"]
mod top_fd;
#[path = "../top_idle.rs"]
mod top_idle;
#[path = "../watch.rs"]
mod watch;
