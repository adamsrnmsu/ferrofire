//! A field device in the process of a model, with no socket and no sleep: its real datastore, logic, ladder and scan cycle on the
//! clock of the caller. The caller keeps the order of a running range: the provider takes the queued writes and publishes, then
//! the devices scan, and what they send waits for the next tick of the provider.

use super::config::{Config, Opts};
use super::proto::Start;
use super::scan::{self, Output};
use crate::bennu::{handle, Meta, Shared};
use crate::hint::lock;
use crate::model::{Model, Value};
use crate::top::number;
use crate::transport::Requester;
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The provider that the devices of a run write to: it judges a request as the real one does.
#[derive(Clone)]
pub struct Provider {
    pub meta: Arc<Meta>,
    asked: Arc<Mutex<Shared>>,
}

impl Provider {
    pub fn of(m: &Model) -> Provider {
        Provider {
            meta: Arc::new(Meta::of(m)),
            asked: Arc::default(),
        }
    }

    /// The writes that came since the last call, for `Model::apply_writes` on the next tick.
    pub fn take(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut lock(&self.asked).queue)
    }
}

impl Requester for Provider {
    fn call(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
        Ok(handle(req, &self.meta, &self.asked))
    }
}

pub struct Device {
    pub cfg: Config,
    outputs: Vec<Output>,
    /// The provider tags that its `<input>` elements subscribe to: it hears no others.
    heard: HashSet<String>,
    /// Ticks of the model in one scan cycle.
    pub every: usize,
    /// The tick of its first scan, below `every`. The devices of a running range start at different moments.
    pub phase: usize,
}

impl Device {
    /// The device of `xml` without its protocols: they open files and sockets. A ladder program needs `dir`, the directory of
    /// the config.
    pub fn load(
        xml: &str,
        dir: Option<&Path>,
        dt: f64,
        provider: &Provider,
    ) -> Result<Device, String> {
        let none: Start = |_, _, _| Ok(Box::new(|_, _| Box::pin(async {})));
        let xml = &super::config::normalise(xml);
        let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
        let comms = doc.descendants().filter(|n| n.has_tag_name("comms"));
        let registry: Vec<(&str, Start)> = comms
            .flat_map(|c| c.children())
            .map(|m| (m.tag_name().name(), none))
            .collect();
        let opts = Opts::default();
        let cfg = match dir {
            Some(d) => Config::parse_in(xml, d, &registry, &opts),
            None => Config::parse(xml, &registry, &opts),
        };
        let cfg = cfg.map_err(|e| e.to_string())?;
        if cfg.ladder_spec.is_some() && cfg.ladder.is_none() {
            return Err("it runs a ladder program".into());
        }
        let output = |_| Output::new(Box::new(provider.clone()));
        let heard = cfg.inputs.iter().flat_map(|i| i.points.iter().cloned());
        Ok(Device {
            every: ((cfg.cycle_ms as f64 / 1000.0 / dt).round() as usize).max(1),
            outputs: cfg.outputs.iter().map(output).collect(),
            heard: heard.collect(),
            phase: 0,
            cfg,
        })
    }

    /// The device hears a publish of the provider at `at`. The values get the date 0: only the protocols look at it.
    pub fn hear<'a>(&self, snap: impl IntoIterator<Item = (&'a str, Value)>, at: Instant) {
        for (tag, v) in snap.into_iter().filter(|p| self.heard.contains(p.0)) {
            self.cfg.store.publish_at(tag, number(v), 0, at);
        }
    }

    /// Whether it scans on tick `k`.
    pub fn due(&self, k: usize) -> bool {
        k % self.every == self.phase
    }

    /// One scan cycle at `at`.
    pub fn scan(&mut self, at: Instant) {
        for o in &mut self.outputs {
            o.at = Some(at);
        }
        let c = &mut self.cfg;
        let ladder = c.ladder.as_mut();
        scan::cycle(
            &mut c.logic,
            ladder,
            &mut self.outputs,
            &c.store,
            c.cycle_ms,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const XML: &str = "<SCEPTRE><field-device><name>rtu</name><cycle-time>200</cycle-time><tags>\
        <external-tag><name>valve</name><io>O0</io><type>analog</type></external-tag>\
        <external-tag><name>level</name><io>I0</io><type>analog</type></external-tag></tags>\
        <comms><modbus-server><endpoint>tcp://127.0.0.1:502</endpoint></modbus-server></comms>\
        <input><endpoint>udp://*;239.0.0.1:40000</endpoint><analog><id>I0</id><name>tank.level</name></analog>\
        <analog><id>O0</id><name>valve.open</name></analog></input>\
        <output><endpoint>tcp://127.0.0.1:5555</endpoint><analog><id>O0</id><name>valve.open</name></analog></output>\
        MORE</field-device></SCEPTRE>";

    fn plant() -> Model {
        let text = "version: 1\ndt: 0.05\ninputs:\n  valve.open: {type: analog, default: 0, max: 5}\n  other: {type: analog, default: 7}\n\
            states:\n  tank.level: {ode: valve.open, init: 3}\n\
            outputs:\n  valve.open: {type: analog}\n  other: {type: analog}\n  tank.level: {type: analog}\n";
        Model::load(text).unwrap()
    }

    fn get(d: &Device, tag: &str) -> f64 {
        let all = d.cfg.store.snapshot();
        number(all.iter().find(|p| p.0 == tag).unwrap().1)
    }

    #[test]
    fn a_write_goes_to_the_provider_at_the_scan_and_not_before() {
        let p = Provider::of(&plant());
        let mut d = Device::load(&XML.replace("MORE", ""), None, 0.05, &p).unwrap();
        d.cfg
            .store
            .write_via("valve", Value::Analog(2.0), "t", "t")
            .unwrap();
        assert_eq!(p.take(), []);
        d.scan(Instant::now());
        assert_eq!(p.take(), [("valve.open".to_string(), Value::Analog(2.0))]);
        assert_eq!(p.take(), [], "taken once");
        d.cfg
            .store
            .write_via("valve", Value::Analog(6.0), "t", "t")
            .unwrap();
        d.scan(Instant::now());
        assert_eq!(p.take(), [], "over the limit of the model");
    }

    #[test]
    fn a_device_hears_only_what_it_subscribes_to() {
        let m = plant();
        let d = Device::load(&XML.replace("MORE", ""), None, 0.05, &Provider::of(&m)).unwrap();
        d.hear(m.snapshot(), Instant::now());
        assert_eq!(get(&d, "level"), 3.0);
        assert_eq!(d.cfg.store.timestamp("level"), Some(0), "no date");
        assert_eq!(
            d.heard,
            ["tank.level", "valve.open"].map(String::from).into()
        );
    }

    /// The store keeps an ACKed value for 2 s, until the stream shows it. A run of an hour takes a second, so that must be plant time.
    #[test]
    fn the_hold_after_an_ack_is_on_the_clock_of_the_plant() {
        let m = plant();
        let mut d = Device::load(&XML.replace("MORE", ""), None, 0.05, &Provider::of(&m)).unwrap();
        let at = Instant::now() + Duration::from_secs(100);
        d.cfg
            .store
            .write_via("valve", Value::Analog(2.0), "t", "t")
            .unwrap();
        d.scan(at);
        d.hear(m.snapshot(), at + Duration::from_millis(1900));
        assert_eq!(get(&d, "valve"), 2.0, "the old value of the stream");
        d.hear(m.snapshot(), at + Duration::from_millis(2100));
        assert_eq!(get(&d, "valve"), 0.0);
    }

    #[test]
    fn scans_are_as_far_apart_as_the_cycle_time() {
        let p = Provider::of(&plant());
        let load = |ms: &str, dt| {
            let xml = XML.replace("MORE", "").replace(">200<", &format!(">{ms}<"));
            Device::load(&xml, None, dt, &p).unwrap()
        };
        let mut d = load("200", 0.05);
        let due = |d: &Device| (0..9).filter(|k| d.due(*k)).collect::<Vec<_>>();
        assert_eq!(due(&d), [0, 4, 8]);
        d.phase = 3;
        assert_eq!(due(&d), [3, 7]);
        assert_eq!(load("10", 0.05).every, 1, "faster than the model");
    }

    #[test]
    fn a_ladder_needs_the_directory_of_the_config() {
        let xml = XML.replace("MORE", "<ladder><file>no-such.yaml</file></ladder>");
        let p = Provider::of(&plant());
        let load = |dir| Device::load(&xml, dir, 0.05, &p).err().unwrap();
        assert_eq!(load(None), "it runs a ladder program");
        assert!(load(Some(Path::new("/"))).contains("no-such.yaml"));
    }
}
