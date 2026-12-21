//! `top::publish` keeps nothing until a viewer exists, then keeps the newest value (own file: the flag is per process).

use ferrofire::model::Value;
use ferrofire::top;
use std::time::Instant;

#[test]
fn publish_is_a_no_op_until_a_viewer_is_watching() {
    let pts = [("idle.a".to_string(), Value::Analog(1.5))];
    let mine = || {
        top::tags(Instant::now())
            .into_iter()
            .filter(|t| t.0.starts_with("idle."))
            .map(|t| (t.0, t.1))
            .collect::<Vec<_>>()
    };
    top::publish(&pts, Instant::now());
    assert!(mine().is_empty(), "kept a tag with no viewer");
    top::watch();
    top::publish(&pts, Instant::now());
    assert_eq!(mine(), [("idle.a".to_string(), 1.5)]);
}
