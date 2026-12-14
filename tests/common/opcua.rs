//! An OPC UA client for the tests: `ferrofire::opc::client`, with the application name `ferrofire-test`.
#![allow(dead_code)]

use super::clients::{device, Device};
use ferrofire::opc::client;
use opcua::client::Session;
use opcua::types::{
    AttributeId, DataValue, NodeId, NumericRange, ReadValueId, StatusCode, TimestampsToReturn,
    Variant, WriteValue,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// A field device serving three nodes: `level` (read only, status tag `up`), `setpoint` (writable, 0 to 1000) and `pump` (writable).
pub fn gateway(port: u16) -> Device {
    device(&format!(
        r#"<SCEPTRE><field-device><name>gw</name><cycle-time>20</cycle-time>
<tags>
 <internal-tag><name>level</name><value>0</value></internal-tag>
 <internal-tag><name>setpoint</name><value>0</value></internal-tag>
 <internal-tag><name>setpoint/write</name><value>0</value></internal-tag>
 <internal-tag><name>pump</name><status>false</status></internal-tag>
 <internal-tag><name>up</name><status>false</status></internal-tag>
</tags>
<comms><opcua-server><endpoint>tcp://0.0.0.0:{port}</endpoint>
 <node><tag>level</tag><status-tag>up</status-tag></node>
 <node><tag>setpoint</tag><write-tag>setpoint/write</write-tag><min-value>0</min-value><max-value>1000</max-value><status-tag>up</status-tag></node>
 <node><tag>pump</tag><write-tag>pump</write-tag></node>
</opcua-server></comms></field-device></SCEPTRE>"#
    ))
}

const T: Duration = Duration::from_secs(5);

/// The gateway node `ns=2;s=<s>`.
pub fn node(s: &str) -> NodeId {
    NodeId::new(2, s)
}

/// A session to the server on 127.0.0.1:`port`, retried while it starts; end it with `bye`.
pub async fn connect(port: u16) -> (Arc<Session>, JoinHandle<StatusCode>) {
    let url = format!("opc.tcp://127.0.0.1:{port}/");
    for _ in 0..100 {
        if let Ok(link) = client::connect(&url, "ferrofire-test", T).await {
            return link;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no OPC UA server on {url}");
}

pub async fn bye(session: Arc<Session>, handle: JoinHandle<StatusCode>) {
    let _ = timeout(T, session.disconnect()).await;
    let _ = timeout(T, handle).await;
}

pub async fn read(session: &Session, id: NodeId) -> DataValue {
    let ids = [ReadValueId::new_value(id)];
    let r = timeout(T, session.read(&ids, TimestampsToReturn::Both, 0.0));
    r.await.unwrap().unwrap().remove(0)
}

pub async fn write(session: &Session, id: &str, v: Variant) -> StatusCode {
    let dv = DataValue {
        value: Some(v),
        ..Default::default()
    };
    let w = WriteValue::new(node(id), AttributeId::Value, NumericRange::None, dv);
    timeout(T, session.write(&[w])).await.unwrap().unwrap()[0]
}

/// Read node `id` until `ok` holds for what it shows; panics after 9 s (3 s idle, tripled for the llvm-cov build of `make crap`).
pub async fn until_shows(session: &Session, id: &str, ok: impl Fn(&DataValue) -> bool) {
    for _ in 0..450 {
        if ok(&read(session, node(id)).await) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{id} never showed it: {:?}", read(session, node(id)).await);
}
