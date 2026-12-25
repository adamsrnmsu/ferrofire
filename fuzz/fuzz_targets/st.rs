//! Structured Text: any text is refused with an error or loads, and a loaded program steps without panicking. The text
//! also goes in as the statements of a fixed program, so that short inputs reach the type check and the lowering.
#![no_main]
use ferrofire::model::diagram::ladder::{solo_model, Program};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let body = format!(
        "PROGRAM p VAR a AT %IX0.0 : BOOL; n : INT; r : REAL; d : TIME; t : TON; c : CTU; END_VAR\n{text}\nEND_PROGRAM"
    );
    for source in [text.to_string(), body] {
        if let Ok(mut m) = solo_model(&Program::from_st(source), 0.1) {
            for _ in 0..3 {
                m.step(0.1);
            }
            let _ = m.snapshot();
        }
    }
});
