//! A viewer that attaches late to a spread full set sees every tag in its first frame (own file: the flag is per process).
use ferrofire::bennu::*;
use ferrofire::model::{Model, Value};
use std::sync::{Arc, Mutex};

struct Sink(Arc<Mutex<Vec<String>>>);
impl ferrofire::transport::Publisher for Sink {
    fn publish(&self, msg: &str) {
        self.0.lock().unwrap().push(msg.to_string());
    }
    fn describe(&self) -> String {
        "sink".into()
    }
}

#[test]
fn late_viewer_gets_all_tags_then_only_what_is_sent() {
    let outs: String = (0..10)
        .map(|i| format!("  fsc.a{i}: {{type: analog, expr: \"{i}\"}}\n"))
        .collect();
    let mut m = Model::load(&format!("version: 1\ndt: 0.1\noutputs:\n{outs}")).unwrap();
    let sh = Mutex::new(Shared::default());
    let log = Arc::new(Mutex::new(vec![]));
    let spread = Target::all_spread(Box::new(Sink(log.clone())), 5);
    let mut snap: Vec<(String, Value)> = vec![];
    let count = || {
        ferrofire::top::tags(std::time::Instant::now())
            .iter()
            .filter(|(t, _, _)| t.starts_with("fsc."))
            .count()
    };
    for k in 0..2 {
        tick_and_publish(&mut m, &sh, std::slice::from_ref(&spread), &mut snap, k, 1);
    }
    assert_eq!(count(), 0, "nothing kept before a viewer");
    ferrofire::top::watch();
    tick_and_publish(&mut m, &sh, std::slice::from_ref(&spread), &mut snap, 2, 1);
    assert_eq!(count(), 10, "first publish after watch holds every tag");
    assert!(
        !ferrofire::top::take_fill(),
        "the full publish happens once"
    );
    assert_eq!(
        log.lock().unwrap().len(),
        3,
        "the target still sends one chunk a tick"
    );
}
