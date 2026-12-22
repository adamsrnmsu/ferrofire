//! `<opcua-server>` (docs/opc-gateway-spec.md sections 5, 6 and 9) in a whole field device with its scan cycle, against the
//! crate's own client over None: namespace index 2, quality, the write path into the store and its ledger, and what a subscriber
//! sees after a write. The server binds 0.0.0.0 and the client comes in through 127.0.0.1, as on the range.

use crate::common;
use common::clients::until;
use common::opcua::{bye, connect, gateway, node, read, until_shows, write};
use common::ports::free_port;

use ferrofire::model::Value::{Analog, Binary};
use opcua::client::{
    DataChangeCallback, MonitoredItemMap, OnSubscriptionNotificationCore, Session,
};
use opcua::types::{
    DataChangeNotification, NotificationMessage, StatusCode, TimestampsToReturn, VariableId,
    Variant,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::timeout;

const T: Duration = Duration::from_secs(5);

/// Read `id` until it shows `want` (value, status).
async fn shows(session: &Session, id: &str, want: (Option<Variant>, StatusCode)) {
    until_shows(session, id, |dv| (dv.value.clone(), dv.status()) == want).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nodes_show_tags_with_quality_and_writes_reach_the_store_and_its_ledger() {
    let port = free_port();
    let gw = gateway(port);
    let (session, handle) = connect(port).await;
    let ns = read(&session, VariableId::Server_NamespaceArray.into()).await;
    let Some(Variant::Array(a)) = ns.value else {
        panic!("{ns:?}")
    };
    assert_eq!(
        a.values[2],
        Variant::from("urn:waterway:opc"),
        "namespace index 2"
    );

    // before the first answer: no value (decision 3); a node without a status tag is good at once
    let dv = read(&session, node("level")).await;
    assert_eq!(
        (dv.value.clone(), dv.status()),
        (Some(Variant::Empty), StatusCode::BadWaitingForInitialData)
    );
    shows(
        &session,
        "pump",
        (Some(Variant::Double(0.0)), StatusCode::Good),
    )
    .await;
    gw.store.write("level", Analog(250.12345)).unwrap();
    gw.store.write("up", Binary(true)).unwrap();
    shows(
        &session,
        "level",
        (Some(Variant::Double(250.123)), StatusCode::Good),
    )
    .await;
    // the RTU is lost: the last value stays, the status says so
    gw.store.write("up", Binary(false)).unwrap();
    let lost = (
        Some(Variant::Double(250.123)),
        StatusCode::BadCommunicationError,
    );
    shows(&session, "level", lost).await;

    // 0.012 over [0, 1000] is 0.786 counts: rounded to 1 count, where the fep client's truncation alone sends 0
    assert_eq!(
        write(&session, "setpoint", Variant::Double(0.012)).await,
        StatusCode::Good
    );
    let one = 1000.0 / 65535.0;
    until("the write lands", T, || {
        gw.store
            .get_f64("setpoint/write")
            .is_some_and(|x| (x - one).abs() < 1e-9)
    })
    .await;
    let log = gw.store.log_since(0);
    assert_eq!(log.len(), 1, "{log:?}");
    let e = &log[0];
    assert_eq!(
        (e.by.as_str(), e.via, e.tag.as_str()),
        ("ferrofire-test", "opcua", "setpoint/write")
    );
    assert_eq!(
        write(&session, "pump", Variant::Double(2.0)).await,
        StatusCode::Good
    );
    until("the coil write lands", T, || {
        gw.store.get_bool("pump") == Some(true)
    })
    .await;

    let refused = [
        (
            "level",
            Variant::Double(1.0),
            StatusCode::BadUserAccessDenied,
        ),
        (
            "setpoint",
            Variant::Double(f64::NAN),
            StatusCode::BadOutOfRange,
        ),
        ("setpoint", Variant::Int32(1), StatusCode::BadTypeMismatch),
    ];
    for (id, v, want) in refused {
        assert_eq!(write(&session, id, v.clone()).await, want, "{id} {v:?}");
    }
    assert_eq!(
        gw.store.log_since(0).len(),
        2,
        "a refused write has no entry"
    );
    bye(session, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subscriber_sees_the_read_tag_not_the_written_value() {
    let port = free_port();
    let gw = gateway(port);
    gw.store.write("level", Analog(7.0)).unwrap();
    gw.store.write("up", Binary(true)).unwrap();
    let (session, handle) = connect(port).await;
    shows(
        &session,
        "setpoint",
        (Some(Variant::Double(0.0)), StatusCode::Good),
    )
    .await;
    let seen = Arc::new(Mutex::new(vec![]));
    let s2 = seen.clone();
    let callback = DataChangeCallback::new(move |dv, _| s2.lock().unwrap().push(dv.value));
    let sub = session.create_subscription(Duration::from_millis(50), 100, 10, 0, 0, true, callback);
    let sub = timeout(T, sub).await.unwrap().unwrap();
    let items = vec![node("setpoint").into()];
    let made = session.create_monitored_items(sub, TimestampsToReturn::Both, items);
    timeout(T, made).await.unwrap().unwrap();
    until("the initial value", T, || seen.lock().unwrap().len() == 1).await;

    assert_eq!(
        write(&session, "setpoint", Variant::Double(500.0)).await,
        StatusCode::Good
    );
    until("the write lands", T, || {
        gw.store
            .get_f64("setpoint/write")
            .is_some_and(|x| (x - 500.0).abs() < 0.01)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        *seen.lock().unwrap(),
        [Some(Variant::Double(0.0))],
        "no blip of the written value"
    );
    // the subscription works: a change of the read tag arrives
    gw.store.write("setpoint", Analog(42.0)).unwrap();
    until("the read tag's change", T, || {
        seen.lock().unwrap().last() == Some(&Some(Variant::Double(42.0)))
    })
    .await;
    bye(session, handle).await;
}

/// What a subscriber of node `level` gets, as (value, status), with a `DataChangeFilter` of trigger StatusValue or with none.
async fn subscribe_level(
    session: &Session,
    filtered: bool,
) -> Arc<Mutex<Vec<(Option<Variant>, StatusCode)>>> {
    use opcua::types::{
        DataChangeFilter, DataChangeTrigger, ExtensionObject, MonitoredItemCreateRequest,
    };
    let seen = Arc::new(Mutex::new(vec![]));
    let s2 = seen.clone();
    let callback = DataChangeCallback::new(move |dv, _| {
        s2.lock().unwrap().push((dv.value.clone(), dv.status()))
    });
    let sub = session.create_subscription(Duration::from_millis(50), 100, 10, 0, 0, true, callback);
    let sub = timeout(T, sub).await.unwrap().unwrap();
    let mut item: MonitoredItemCreateRequest = node("level").into();
    if filtered {
        item.requested_parameters.filter = ExtensionObject::from_message(DataChangeFilter {
            trigger: DataChangeTrigger::StatusValue,
            deadband_type: 0,
            deadband_value: 0.0,
        });
    }
    let made = session.create_monitored_items(sub, TimestampsToReturn::Both, vec![item]);
    let made = timeout(T, made).await.unwrap().unwrap();
    assert!(made[0].result.status_code.is_good(), "{made:?}");
    seen
}

/// An outage changes the status only (the value stays). Both a subscriber with a StatusValue filter and one with no filter
/// see it: OPC UA Part 4 says no filter means StatusValue. Stock async-opcua 0.19 compared the value alone, so the no-filter
/// case needs the patch in third_party/async-opcua-server (bead ferrofire-isnb).
#[tokio::test(flavor = "multi_thread")]
async fn a_subscriber_with_or_without_a_status_filter_sees_an_outage() {
    let port = free_port();
    let gw = gateway(port);
    gw.store.write("level", Analog(7.0)).unwrap();
    gw.store.write("up", Binary(true)).unwrap();
    let (session, handle) = connect(port).await;
    shows(
        &session,
        "level",
        (Some(Variant::Double(7.0)), StatusCode::Good),
    )
    .await;
    let filtered = subscribe_level(&session, true).await;
    let plain = subscribe_level(&session, false).await;
    let good = (Some(Variant::Double(7.0)), StatusCode::Good);
    until("both initial values", T, || {
        filtered.lock().unwrap().len() == 1 && plain.lock().unwrap().len() == 1
    })
    .await;
    gw.store.write("up", Binary(false)).unwrap();
    let lost = (
        Some(Variant::Double(7.0)),
        StatusCode::BadCommunicationError,
    );
    // no filter means StatusValue (OPC UA Part 4): third_party/async-opcua-server/PATCHES.md
    until("both subscribers see the outage", T, || {
        filtered.lock().unwrap().last() == Some(&lost)
            && plain.lock().unwrap().last() == Some(&lost)
    })
    .await;
    assert_eq!(*plain.lock().unwrap(), [good, lost.clone()]);
    bye(session, handle).await;
}

/// A change that comes sooner than the sampling interval after the last one is held and sent at the next sample. When it is
/// the last change (the value then stays), it must still come. Stock async-opcua 0.19 dropped the item from the notified set
/// at the publish tick and sent the value only with the next change, so FUXA (sampling 1000 ms) showed an old lock level
/// while the level stood still
/// (bead ferrofire-z9mh.28, third_party/async-opcua-server/PATCHES.md section 2).
#[tokio::test(flavor = "multi_thread")]
async fn a_last_change_inside_the_sampling_interval_still_comes() {
    let port = free_port();
    let gw = gateway(port);
    gw.store.write("level", Analog(1.0)).unwrap();
    gw.store.write("up", Binary(true)).unwrap();
    let (session, handle) = connect(port).await;
    let seen = Arc::new(Mutex::new(vec![]));
    let s2 = seen.clone();
    let callback = DataChangeCallback::new(move |dv, _| s2.lock().unwrap().push(dv.value));
    let sub = session.create_subscription(Duration::from_millis(50), 100, 10, 0, 0, true, callback);
    let sub = timeout(T, sub).await.unwrap().unwrap();
    let mut item: opcua::types::MonitoredItemCreateRequest = node("level").into();
    item.requested_parameters.sampling_interval = 1000.0; // FUXA's value
    let made = session.create_monitored_items(sub, TimestampsToReturn::Both, vec![item]);
    let made = timeout(T, made).await.unwrap().unwrap();
    assert_eq!(made[0].result.revised_sampling_interval, 1000.0);
    until("the initial value", T, || seen.lock().unwrap().len() == 1).await;
    // one sampling interval after the initial value, so the first change goes out at once
    tokio::time::sleep(Duration::from_millis(1100)).await;
    gw.store.write("level", Analog(2.0)).unwrap();
    until("the first change", T, || {
        seen.lock().unwrap().last() == Some(&Some(Variant::Double(2.0)))
    })
    .await;
    // the last change, well inside the 1000 ms after the first one: it is held, then it must come
    gw.store.write("level", Analog(3.0)).unwrap();
    until("the last change", T, || {
        seen.lock().unwrap().last() == Some(&Some(Variant::Double(3.0)))
    })
    .await;
    bye(session, handle).await;
}

/// The messages of one subscription, in order: the values of a data change, or no value for a keep-alive.
struct Messages(Arc<Mutex<Vec<Vec<Variant>>>>);

impl OnSubscriptionNotificationCore for Messages {
    fn on_subscription_notification(&mut self, m: NotificationMessage, _: MonitoredItemMap<'_>) {
        let data = m.notification_data.unwrap_or_default();
        let changes = data
            .iter()
            .filter_map(|o| o.inner_as::<DataChangeNotification>());
        let items = changes.flat_map(|c| c.monitored_items.iter().flatten());
        let values = items.filter_map(|i| i.value.value.clone()).collect();
        self.0.lock().unwrap().push(values);
    }
}

/// While a value is held for the sampling interval, the subscription still sends keep-alive messages. A client that samples
/// slower than its keep-alive time sees no gap (bead ferrofire-z9mh.31, third_party/async-opcua-server/PATCHES.md section 2).
#[tokio::test(flavor = "multi_thread")]
async fn a_held_value_does_not_stop_keep_alives() {
    let port = free_port();
    let gw = gateway(port);
    gw.store.write("level", Analog(1.0)).unwrap();
    gw.store.write("up", Binary(true)).unwrap();
    let (session, handle) = connect(port).await;
    let is_one = |dv: &opcua::types::DataValue| dv.value == Some(Variant::Double(1.0));
    until_shows(&session, "level", is_one).await;
    let seen = Arc::new(Mutex::new(vec![]));
    let callback = Messages(seen.clone());
    // The server publishes every 100 to 200 ms (its minimum and its timer), so a keep-alive count of 2 gives one about every
    // 400 ms. The item samples at 2500 ms.
    let sub = session.create_subscription(Duration::from_millis(50), 100, 2, 0, 0, true, callback);
    let sub = timeout(T, sub).await.unwrap().unwrap();
    let mut item: opcua::types::MonitoredItemCreateRequest = node("level").into();
    item.requested_parameters.sampling_interval = 2500.0;
    let made = session.create_monitored_items(sub, TimestampsToReturn::Both, vec![item]);
    timeout(T, made).await.unwrap().unwrap();
    let at = |v: f64| {
        let want = vec![Variant::Double(v)];
        seen.lock().unwrap().iter().position(|m| *m == want)
    };
    until("the initial value", T, || at(1.0).is_some()).await;
    gw.store.write("level", Analog(2.0)).unwrap();
    until("the held value", T, || at(2.0).is_some()).await;
    let quiet = at(2.0).unwrap() - at(1.0).unwrap() - 1;
    assert!(
        quiet >= 2,
        "keep-alive messages while the value was held: {quiet}"
    );
    bye(session, handle).await;
}
