//! `ferrofire opc ls|read|write`: an OPC UA client for the gateway nodes (`ns=2`), in place of the Python `uals`, `uaread` and
//! `uawrite`. Anonymous, SecurityPolicy None, the application name `ferrofire-opc` (the `by` of a ledger entry of a write).

use opcua::client::{ClientBuilder, IdentityToken, Session};
use opcua::crypto::SecurityPolicy;
use opcua::types::{
    AttributeId, BrowseDescription, BrowseDirection, DataValue, MessageSecurityMode, NodeId,
    NumericRange, ObjectId, ReadValueId, ReferenceTypeId, StatusCode, TimestampsToReturn,
    UserTokenPolicy, Variant, WriteValue,
};
use std::future::Future;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// The gateway's namespace index, and how long any one step may take.
const NS: u16 = 2;
pub const WAIT: Duration = Duration::from_secs(5);
/// Node class `Variable`, as a browse mask.
const VARIABLE: u32 = 2;

type Link = (Arc<Session>, JoinHandle<StatusCode>);

/// A session to `url` as application `app`. It fails, within `wait`, when no server answers.
pub async fn connect(url: &str, app: &str, wait: Duration) -> Result<Link, String> {
    let uri = format!("urn:ferrofire:{app}");
    let mut client = ClientBuilder::new()
        .application_name(app)
        .application_uri(&uri)
        .product_uri(&uri)
        .session_retry_limit(0)
        .client()
        .map_err(|e| e.join("; "))?;
    let endpoint = (
        url,
        SecurityPolicy::None.to_str(),
        MessageSecurityMode::None,
        UserTokenPolicy::anonymous(),
    );
    let (session, event_loop) = within(
        wait,
        url,
        client.connect_to_matching_endpoint(endpoint, IdentityToken::Anonymous),
    )
    .await?
    .map_err(|e| format!("{url}: {e}"))?;
    let handle = event_loop.spawn();
    within(wait, url, session.wait_for_connection()).await?;
    Ok((session, handle))
}

async fn within<T>(wait: Duration, url: &str, f: impl Future<Output = T>) -> Result<T, String> {
    let secs = wait.as_secs_f64();
    let expired = || format!("{url}: no answer in {secs} s");
    timeout(wait, f).await.map_err(|_| expired())
}

pub async fn bye(session: Arc<Session>, handle: JoinHandle<StatusCode>) {
    let _ = timeout(WAIT, session.disconnect()).await;
    let _ = timeout(WAIT, handle).await;
}

/// `ns=2;s=<name>` for a bare name, else the node id as written (`ns=3;i=7`).
pub fn parse_node(s: &str) -> Result<NodeId, String> {
    if s.contains('=') {
        NodeId::from_str(s).map_err(|e| format!("{s}: not a node id ({e})"))
    } else {
        Ok(NodeId::new(NS, s))
    }
}

/// The variable nodes of namespace 2 under Objects, sorted by node id.
pub async fn ls(session: &Session) -> Result<Vec<NodeId>, String> {
    let from = BrowseDescription {
        node_id: ObjectId::ObjectsFolder.into(),
        browse_direction: BrowseDirection::Forward,
        reference_type_id: ReferenceTypeId::HierarchicalReferences.into(),
        include_subtypes: true,
        node_class_mask: VARIABLE,
        result_mask: 0,
    };
    let found = within(WAIT, "browse", session.browse(&[from], 0, None)).await?;
    let found = found.map_err(|e| format!("browse: {e}"))?.remove(0);
    let refs = found.references.unwrap_or_default();
    let mut ids: Vec<_> = (refs.into_iter())
        .map(|r| r.node_id.node_id)
        .filter(|id| id.namespace == NS)
        .collect();
    ids.sort_by_key(ToString::to_string);
    Ok(ids)
}

pub async fn read(session: &Session, ids: &[NodeId]) -> Result<Vec<DataValue>, String> {
    let ids: Vec<_> = ids.iter().cloned().map(ReadValueId::new_value).collect();
    let r = session.read(&ids, TimestampsToReturn::Neither, 0.0);
    within(WAIT, "read", r)
        .await?
        .map_err(|e| format!("read: {e}"))
}

/// Write `v` as a `Double`; the status the server answers.
pub async fn write(session: &Session, id: &NodeId, v: f64) -> Result<StatusCode, String> {
    let dv = DataValue {
        value: Some(Variant::Double(v)),
        ..Default::default()
    };
    let w = WriteValue::new(id.clone(), AttributeId::Value, NumericRange::None, dv);
    let r = within(WAIT, "write", session.write(&[w])).await?;
    Ok(r.map_err(|e| format!("write: {e}"))?[0])
}

/// One output line: node id, value (`-` for none), status.
pub fn line(id: &NodeId, dv: &DataValue) -> String {
    let value = dv.value.as_ref().map_or("-".into(), |v| v.to_string());
    format!("{id}\t{value}\t{}", dv.status.unwrap_or(StatusCode::Good))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_name_is_in_the_gateway_namespace() {
        assert_eq!(parse_node("level"), Ok(NodeId::new(2, "level")));
        assert_eq!(parse_node("ns=3;i=7"), Ok(NodeId::new(3, 7u32)));
        assert!(parse_node("ns=x;s=a")
            .unwrap_err()
            .starts_with("ns=x;s=a: "));
    }

    #[test]
    fn a_line_shows_id_value_and_status() {
        let id = NodeId::new(2, "a");
        let dv = DataValue::new_now(1.5);
        assert_eq!(line(&id, &dv), "ns=2;s=a\t1.5\tGood");
        let none = DataValue {
            status: Some(StatusCode::BadWaitingForInitialData),
            ..Default::default()
        };
        assert_eq!(line(&id, &none), "ns=2;s=a\t-\tBadWaitingForInitialData");
    }
}
