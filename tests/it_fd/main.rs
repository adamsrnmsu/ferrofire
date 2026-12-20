//! Field device protocol tests that run on Linux only, folded into one binary (one module per old test file).

#[path = "../common/mod.rs"]
mod common;

mod fd_control;
mod fd_fault;
mod fd_ladder;
mod modbus_client;
mod opc_gateway;
mod opcua_server;
mod serial_clients;
mod serial_rtu;
mod serial_servers;
