//! Lessons (plan task 1): every shipped lesson is registered, parses, cites its numbers, passes its own checks on
//! the reference and fails them on each step's start; and the check engine's definitions, tested on hand-made series.
use ferrofire::lessons::{self, Check, CheckKind, Cmp, Lesson, Stat, StepKind, Tol};
use ferrofire::model::diagram;
use ferrofire::studio::lessons::{
    check_lesson, holds, metric, reference_at, reference_source, run_checks, score, stat_value,
    step_start,
};
use std::path::Path;

const DIR: &str = ".";

fn dir() -> &'static Path {
    Path::new(DIR)
}

#[test]
fn every_lesson_directory_is_registered() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/lessons");
    let mut on_disk: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    on_disk.sort();
    let registered: Vec<String> = lessons::all().into_iter().map(|l| l.name).collect();
    assert_eq!(on_disk, registered);
}

#[test]
fn every_lesson_parses_and_matches_its_directory() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/lessons");
    for l in lessons::all() {
        let text = std::fs::read_to_string(root.join(&l.name).join("lesson.yaml")).unwrap();
        let again = Lesson::parse(&text).unwrap();
        assert_eq!(again.name, l.name);
        assert!(lessons::find(&l.name).is_some());
        assert!(!l.steps.is_empty(), "{}: no steps", l.name);
        assert!(lessons::start_source(&l).is_ok(), "{}", l.name);
    }
    assert!(lessons::find("no-such-lesson").is_none());
}

#[test]
fn every_source_is_cited_or_marked_unverified() {
    for l in lessons::all() {
        for (k, s) in &l.sources {
            assert!(
                s.unverified || (!s.cite.trim().is_empty() && !s.locator.trim().is_empty()),
                "{}: source {k} has no citation and is not marked unverified",
                l.name
            );
        }
        for (i, st) in l.steps.iter().enumerate() {
            if st.kind == StepKind::Observe {
                assert!(
                    st.checks.iter().all(|c| c.source.is_some()),
                    "{}: observe step {} has a check with no source",
                    l.name,
                    i + 1
                );
            }
        }
    }
}

#[test]
fn reference_passes_every_check_of_every_step() {
    for l in lessons::all() {
        for (i, step) in l.steps.iter().enumerate() {
            let d = reference_source(&l, i).unwrap();
            for r in run_checks(d, dir(), step, &l) {
                assert!(
                    r.ok,
                    "{} step {}: {} -> {}",
                    l.name,
                    i + 1,
                    r.text,
                    r.detail
                );
            }
        }
    }
}

#[test]
fn step_start_fails_at_least_one_check_unless_observe() {
    for l in lessons::all() {
        for (i, step) in l.steps.iter().enumerate() {
            if step.kind == StepKind::Observe {
                continue;
            }
            let d = step_start(&l, i).unwrap();
            let red = run_checks(&d, dir(), step, &l)
                .iter()
                .filter(|r| !r.ok)
                .count();
            assert!(
                red > 0,
                "{} step {}: every check already passes at its start",
                l.name,
                i + 1
            );
        }
    }
}

/// Check runs its own script, so an observe step that scripts a write needs `learner_writes`, or the learner passes it
/// without acting. The steps left out only ask to read, or to try something of the learner's own.
#[test]
fn observe_steps_that_write_ask_the_learner_to_write() {
    let no_write_asked = [
        "Who made up the 85 MW?",
        "Can you bring it back to 60 Hz?",
        "Can you shorten the lockage?",
    ];
    for l in lessons::all() {
        for s in &l.steps {
            let mut s = s.clone();
            let flagged = std::mem::replace(&mut s.learner_writes, true);
            let need = s.needed_writes();
            let asks = s.kind == StepKind::Observe
                && !need.is_empty()
                && !no_write_asked.contains(&s.title.as_str());
            assert_eq!(flagged, asks, "{}: {}", l.name, s.title);
            for w in need.iter().filter(|_| flagged) {
                assert!(s.say.contains(&w.tag), "{}: say names {}", l.name, w.tag);
            }
        }
    }
    let idle = "name: x\ntitle: t\ngoal: g\nstart: {kind: empty}\nsteps:\n  - {title: t, say: s, learner_writes: true, checks: [{text: a, validates: true}], hints: [a, b, c], learn: l}\n";
    assert!(Lesson::parse(idle).unwrap_err().contains("learner_writes"));
}

#[test]
fn benchmark_is_within_its_stated_tolerance() {
    for l in lessons::all() {
        let Some(sc) = &l.score else { continue };
        if sc.published.is_none() {
            continue;
        }
        let d = reference_at(&l, l.steps.len() - 1).unwrap();
        let r = score(&d, dir(), &l, metric(&d, dir(), sc).unwrap()).unwrap();
        let p = r.published.unwrap();
        assert!(p.within, "{}: {} vs published {}", l.name, r.yours, p.value);
    }
}

#[test]
fn improved_beats_reference_by_more_than_the_margin() {
    for l in lessons::all() {
        let Some(sc) = &l.score else { continue };
        assert!(
            !l.improved.is_empty(),
            "{}: a score needs an improved solution",
            l.name
        );
        let base = reference_at(&l, l.steps.len() - 1).unwrap();
        let mut better = base.clone();
        ferrofire::studio::workspace::apply_ops(&mut better, &l.improved).unwrap();
        let reference = metric(&base, dir(), sc).unwrap();
        let r = score(&better, dir(), &l, reference).unwrap();
        assert!(
            r.beat_reference,
            "{}: {} vs reference {}",
            l.name, r.yours, r.reference
        );
    }
}

// ---- the check engine, on hand-made series and a small diagram -----------------------------------------------------

#[test]
fn stat_settle_s_matches_hand_computed_series() {
    let t = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    // final 10, band 0.05 -> 0.5: the last sample further out than that is t = 2 (9.4 is 0.6 away)
    let x = [0.0, 5.0, 9.4, 10.1, 10.0, 10.0];
    assert_eq!(stat_value(&Stat::SettleS(0.05), &t, &x), 2.0);
    // a wider band of 0.1 -> 1.0 leaves only t = 1
    assert_eq!(stat_value(&Stat::SettleS(0.1), &t, &x), 1.0);
    // never outside the band: 0
    assert_eq!(
        stat_value(
            &Stat::SettleS(0.5),
            &t,
            &[10.0, 10.0, 9.9, 10.1, 10.0, 10.0]
        ),
        0.0
    );
    // final near zero: the band is absolute (0.2 here)
    let z = [3.0, 1.0, 0.3, 0.1, 0.0, 0.0];
    assert_eq!(stat_value(&Stat::SettleS(0.2), &t, &z), 2.0);
}

#[test]
fn stat_mean_last_and_final_min_max() {
    let t = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    let x = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    assert_eq!(stat_value(&Stat::Final, &t, &x), 6.0);
    assert_eq!(stat_value(&Stat::Min, &t, &x), 1.0);
    assert_eq!(stat_value(&Stat::Max, &t, &x), 6.0);
    // the samples with t >= 5 - 2: 4, 5, 6
    assert_eq!(stat_value(&Stat::MeanLast(2.0), &t, &x), 5.0);
    assert!(stat_value(&Stat::Final, &t, &[1.0, f64::NAN]).is_nan());
    assert!(stat_value(&Stat::Final, &[], &[]).is_nan());
}

#[test]
fn approx_uses_absolute_tol_and_percent_tol() {
    let abs = Some(Tol::Abs(0.1));
    assert!(holds(Cmp::Approx, 10.05, 10.0, abs));
    assert!(!holds(Cmp::Approx, 10.2, 10.0, abs));
    let pct = Some(Tol::Pct(1.0));
    assert!(holds(Cmp::Approx, 10.05, 10.0, pct));
    assert!(!holds(Cmp::Approx, 10.2, 10.0, pct));
    assert!(holds(Cmp::Eq, 2.0, 2.0, None));
    assert!(!holds(Cmp::Eq, 2.0, 2.0000001, None));
    assert!(holds(Cmp::Lt, 1.0, 2.0, None) && !holds(Cmp::Lt, 2.0, 2.0, None));
    assert!(holds(Cmp::Le, 2.0, 2.0, None) && holds(Cmp::Ge, 2.0, 2.0, None));
    assert!(holds(Cmp::Gt, 3.0, 2.0, None) && !holds(Cmp::Gt, 2.0, 2.0, None));
    assert!(!holds(Cmp::Approx, f64::NAN, 1.0, abs));
}

const LAG: &str = "
version: 2
dt: 0.1
blocks:
  - {id: u, type: input, params: {tag: u, kind: analog, default: 1}}
  - {id: l, type: lag, params: {k: 2, t: 10}}
  - {id: y, type: output, params: {tag: yy}}
wires:
  - {from: u.out, to: l.in}
  - {from: l.out, to: y.in}
";

/// A one-step lesson whose checks are the given YAML list.
fn one_step(checks: &str) -> Lesson {
    Lesson::parse(&format!(
        "
name: unit
title: Unit
goal: g
start: {{kind: empty}}
sources: {{s: {{cite: c, locator: l}}}}
steps:
  - title: t
    say: s
    show: []
    checks: {checks}
    hints: [a, b, c]
    learn: l
"
    ))
    .unwrap()
}

fn results(checks: &str, d: &diagram::Diagram) -> Vec<(bool, String)> {
    let l = one_step(checks);
    run_checks(d, dir(), &l.steps[0], &l)
        .into_iter()
        .map(|r| (r.ok, r.detail))
        .collect()
}

const FINAL: &str = "simulate: {seconds: 100}, tag: yy, stat: final";

#[test]
fn assert_checks_read_the_simulation() {
    let d = diagram::parse(LAG).unwrap();
    let r = results(
        &format!(
            "[{{text: a, assert: {{{FINAL}, op: approx, value: 2.0, tol: 1%}}}}, \
              {{text: b, assert: {{{FINAL}, op: approx, value: 2.5, tol: 0.1}}}}, \
              {{text: c, assert: {{simulate: {{seconds: 100, writes: [{{t: 0, tag: u, value: 3}}]}}, tag: yy, stat: final, op: approx, value: 6.0, tol: 1%}}}}]"
        ),
        &d,
    );
    assert_eq!(
        r.iter().map(|x| x.0).collect::<Vec<_>>(),
        [true, false, true],
        "{r:?}"
    );
}

#[test]
fn missing_tag_is_red_with_detail_tag_x_not_published() {
    let d = diagram::parse(LAG).unwrap();
    let r = results(
        "[{text: a, assert: {simulate: {seconds: 1}, tag: nope, stat: final, op: lt, value: 1}}]",
        &d,
    );
    assert_eq!(r, [(false, "tag nope not published".to_string())]);
}

#[test]
fn non_validating_diagram_is_red_not_error() {
    // the lag's input is unwired
    let d = diagram::parse(
        "version: 2\ndt: 0.1\nblocks:\n  - {id: l, type: lag, params: {k: 1, t: 1}}\n  - {id: y, type: output, params: {tag: yy}}\nwires:\n  - {from: l.out, to: y.in}\n",
    )
    .unwrap();
    let r = results(
        &format!(
            "[{{text: v, validates: true}}, {{text: a, assert: {{{FINAL}, op: lt, value: 1}}}}]"
        ),
        &d,
    );
    assert!(r.iter().all(|x| !x.0 && !x.1.is_empty()), "{r:?}");
}

#[test]
fn step_cap_exceeded_is_red_not_error() {
    let d = diagram::parse(LAG).unwrap();
    let r = results(
        "[{text: a, assert: {simulate: {seconds: 1.0e9}, tag: yy, stat: final, op: lt, value: 1}}]",
        &d,
    );
    assert!(!r[0].0 && r[0].1.contains("limit"), "{r:?}");
}

#[test]
fn a_loop_that_never_settles_is_red_within_the_cap() {
    // an integrator ramps forever: settle_s is the end of the run, so the bound fails, and nothing hangs
    let d = diagram::parse(
        "version: 2\ndt: 0.1\nblocks:\n  - {id: u, type: input, params: {tag: u, kind: analog, default: 1}}\n  - {id: i, type: integrator, params: {k: 1}}\n  - {id: y, type: output, params: {tag: yy}}\nwires:\n  - {from: u.out, to: i.in}\n  - {from: i.out, to: y.in}\n",
    )
    .unwrap();
    let r = results(
        "[{text: a, assert: {simulate: {seconds: 20000}, tag: yy, stat: settle_s(0.01), op: lt, value: 100}}]",
        &d,
    );
    assert!(!r[0].0, "{r:?}");
}

#[test]
fn has_block_and_wired_ignore_ids() {
    let renamed = LAG
        .replace("id: l,", "id: whatever,")
        .replace("l.", "whatever.");
    let d = diagram::parse(&renamed).unwrap();
    let r = results(
        "[{text: a, has_block: {type: lag}}, {text: b, has_block: {type: lag, min: 2}}, \
          {text: c, wired: {from: input.out, to: lag.in}}, {text: d, wired: {from: lag.out, to: input.in}}]",
        &d,
    );
    assert_eq!(
        r.iter().map(|x| x.0).collect::<Vec<_>>(),
        [true, false, true, false],
        "{r:?}"
    );
}

#[test]
fn a_disabled_block_does_not_pass_a_structural_check() {
    let mut d = diagram::parse(LAG).unwrap();
    let checks =
        "[{text: a, has_block: {type: lag}}, {text: b, wired: {from: input.out, to: lag.in}}]";
    let pass = |d: &_| results(checks, d).iter().map(|x| x.0).collect::<Vec<_>>();
    assert_eq!(pass(&d), [true, true]);
    d.blocks.iter_mut().find(|b| b.id == "l").unwrap().disabled = true;
    assert_eq!(pass(&d), [false, false]);
}

#[test]
fn a_source_marked_unverified_reaches_the_check_result() {
    let mut l = one_step(&format!(
        "[{{text: a, source: s, assert: {{{FINAL}, op: approx, value: 2.0, tol: 1%}}}}]"
    ));
    let d = diagram::parse(LAG).unwrap();
    assert!(!run_checks(&d, dir(), &l.steps[0], &l)[0].unverified);
    l.sources.get_mut("s").unwrap().unverified = true;
    assert!(run_checks(&d, dir(), &l.steps[0], &l)[0].unverified);
}

#[test]
fn bad_lesson_files_are_refused() {
    let base = |extra: &str, check: &str| {
        Lesson::parse(&format!(
            "name: x\ntitle: t\ngoal: g\nstart: {{kind: empty}}\n{extra}sources: {{s: {{cite: c, locator: l}}}}\nsteps:\n  - {{title: t, say: s, show: [], checks: [{check}], hints: [a, b, c], learn: l}}\n"
        ))
    };
    assert!(base("", "{text: a, validates: true}").is_ok());
    assert!(base("bogus: 1\n", "{text: a, validates: true}").is_err());
    assert!(base("", "{text: a}").unwrap_err().contains("exactly one"));
    assert!(base("", "{text: a, validates: true, has_block: {type: lag}}").is_err());
    assert!(base("", "{text: a, validates: true, source: nope}")
        .unwrap_err()
        .contains("nope"));
    assert!(base("", "{text: a, wired: {from: lag, to: lag.in}}").is_err());
    let a = |s: &str| {
        base(
            "",
            &format!("{{text: a, assert: {{simulate: {{seconds: 1}}, tag: yy, {s}}}}}"),
        )
    };
    assert!(a("stat: final, op: approx, value: 1")
        .unwrap_err()
        .contains("tol"));
    assert!(a("stat: mean_last(x), op: lt, value: 1").is_err());
    assert!(a("stat: median, op: lt, value: 1").is_err());
    assert!(a("stat: settle_s(0.1), op: lt, value: 1").is_ok());
    assert!(a("stat: final, op: approx, value: 1, tol: abc").is_err());
    assert!(a("stat: final, op: approx, value: 1, tol: -1").is_err());
    assert!(a("stat: final, op: approx, value: 1, tol: \"5 %\"").is_ok());
    assert!(a("stat: final, op: approx, value: 1, tol: \"0.5\"").is_ok());
    assert!(base("", "{text: a, validates: false}")
        .unwrap_err()
        .contains("exactly one"));
    assert!(base("", "{text: a, has_block: {type: lag, min: 0}}")
        .unwrap_err()
        .contains("min"));
    assert!(base("", "").unwrap_err().contains("no checks"));
    assert!(Lesson::parse("name: Bad Name\n").is_err());
}

#[test]
fn check_lesson_reports_each_step() {
    let l = lessons::all().remove(0);
    let report = check_lesson(&l, dir());
    assert_eq!(report.len(), l.steps.len());
    assert!(report.iter().all(|s| s.results.iter().all(|r| r.ok)));
    // a CheckKind is data; the lesson's first check is one of the four
    let c: &Check = &l.steps[0].checks[0];
    assert!(matches!(
        c.kind,
        CheckKind::Validates
            | CheckKind::HasBlock { .. }
            | CheckKind::Wired { .. }
            | CheckKind::Assert(_)
    ));
}

#[test]
fn score_reports_published_margin_and_unverified() {
    let l = Lesson::parse(
        "
name: unit
title: Unit
goal: g
start: {kind: empty}
sources: {s: {cite: c, locator: l, unverified: true}}
steps:
  - {title: t, say: s, show: [], checks: [{text: a, validates: true}], hints: [a, b, c], learn: l}
score:
  metric: {tag: yy, stat: final, simulate: {seconds: 100}}
  better: higher
  published: {value: 2.0, tol: 1%, source: s}
  margin: 0.05
",
    )
    .unwrap();
    let d = diagram::parse(LAG).unwrap();
    let r = score(&d, dir(), &l, 2.0).unwrap();
    assert!((r.yours - 2.0).abs() < 1e-3);
    assert!(!r.beat_reference, "no better than the reference");
    assert!(r.unverified && r.published.as_ref().unwrap().within);
    // 2.0 against a reference of 1.9 is 5.3 percent better: over the 5 percent margin; against 1.95 it is not
    assert!(score(&d, dir(), &l, 1.9).unwrap().beat_reference);
    assert!(!score(&d, dir(), &l, 1.95).unwrap().beat_reference);
    let mut lower = l.clone();
    lower.score.as_mut().unwrap().better = lessons::Better::Lower;
    assert!(score(&d, dir(), &lower, 2.2).unwrap().beat_reference);
    assert!(score(&d, dir(), &one_step("[{text: a, validates: true}]"), 1.0).is_err());
}

#[test]
fn a_non_finite_sample_is_an_error_not_a_nan_score() {
    let mut l = one_step("[{text: a, validates: true}]");
    l.score = Some(lessons::Score {
        metric: lessons::Metric {
            tag: "yy".into(),
            stat: Stat::Final,
            simulate: lessons::Sim {
                seconds: 1.0,
                writes: vec![],
            },
        },
        better: lessons::Better::Lower,
        published: None,
        margin: 0.01,
    });
    let d = diagram::parse(
        "version: 2\ndt: 0.1\nblocks:\n  - {id: u, type: input, params: {tag: u, kind: analog, default: 1}}\n  - {id: e, type: expression, params: {\"n\": 1, expr: \"sqrt(in1 - 5)\"}}\n  - {id: y, type: output, params: {tag: yy}}\nwires:\n  - {from: u.out, to: e.in1}\n  - {from: e.out, to: y.in}\n",
    )
    .unwrap();
    let e = score(&d, dir(), &l, 1.0).unwrap_err();
    assert!(e.contains("not finite"), "{e}");
}

/// A lesson that starts from a template's diagram with blocks removed.
fn from_template(template: &str, remove: &str) -> Lesson {
    Lesson::parse(&format!(
        "name: t\ntitle: t\ngoal: g\nstart: {{kind: template, template: {template}, remove: {remove}}}\nsteps:\n  - {{title: t, say: s, show: [], checks: [{{text: a, validates: true}}], hints: [a, b, c], learn: l}}\n"
    ))
    .unwrap()
}

#[test]
fn a_template_start_is_the_templates_diagram_less_the_removed_blocks() {
    let whole = lessons::start_diagram(&from_template("quadruple-tank", "[]")).unwrap();
    let less = lessons::start_diagram(&from_template("quadruple-tank", "[pid1, pid2]")).unwrap();
    assert_eq!(less.blocks.len(), whole.blocks.len() - 2);
    // the wires of a removed block go with it
    assert!(whole.wires.iter().any(|w| w.to.starts_with("pid1.")));
    assert!(!less
        .wires
        .iter()
        .any(|w| w.from.starts_with("pid1.") || w.to.starts_with("pid1.")));
    // an id the template does not have, and a run-only template, are errors, not panics
    assert!(lessons::start_diagram(&from_template("quadruple-tank", "[nope]")).is_err());
    let e = lessons::start_diagram(&from_template("ieee13", "[]"))
        .err()
        .unwrap();
    assert!(e.contains("run-only"), "{e}");
    assert!(Lesson::parse(
        "name: t\ntitle: t\ngoal: g\nstart: {kind: template, template: nope}\nsteps: []\n"
    )
    .is_err());
}

/// The tolerance a one-check lesson parses to.
fn tol_of(tol: &str) -> Result<Option<Tol>, String> {
    let l = Lesson::parse(&format!(
        "name: x\ntitle: t\ngoal: g\nstart: {{kind: empty}}\nsteps:\n  - {{title: t, say: s, show: [], checks: [{{text: a, assert: {{simulate: {{seconds: 1}}, tag: yy, stat: final, op: approx, value: 1, tol: {tol}}}}}], hints: [a, b, c], learn: l}}\n"
    ))?;
    match &l.steps[0].checks[0].kind {
        CheckKind::Assert(a) => Ok(a.tol),
        _ => unreachable!(),
    }
}

#[test]
fn tolerances_parse_to_absolute_or_percent() {
    assert_eq!(tol_of("0.5"), Ok(Some(Tol::Abs(0.5))));
    assert_eq!(tol_of("2"), Ok(Some(Tol::Abs(2.0))));
    assert_eq!(tol_of("0"), Ok(Some(Tol::Abs(0.0))));
    assert_eq!(tol_of("\"0.5\""), Ok(Some(Tol::Abs(0.5))));
    assert_eq!(tol_of("5%"), Ok(Some(Tol::Pct(5.0))));
    assert_eq!(tol_of("\"1.5 %\""), Ok(Some(Tol::Pct(1.5))));
    assert!(tol_of("-1").is_err() && tol_of("\"-1%\"").is_err() && tol_of("\"x%\"").is_err());
    assert!(tol_of(".nan").is_err() && tol_of(".inf").is_err());
    assert_eq!(Tol::Pct(1.0).abs_for(200.0), 2.0);
    assert_eq!(Tol::Pct(1.0).abs_for(-200.0), 2.0);
    assert_eq!(Tol::Abs(0.3).abs_for(200.0), 0.3);
}

#[test]
fn stat_arguments_must_be_positive_and_finite() {
    for bad in [
        "settle_s(0)",
        "settle_s(-1)",
        "mean_last(inf)",
        "mean_last(nan)",
        "mean_last()",
        "settle_s 0.1",
        "settle_s(0.1",
    ] {
        assert!(Stat::try_from(bad.to_string()).is_err(), "{bad}");
    }
    assert_eq!(
        Stat::try_from("settle_s(0.1)".to_string()),
        Ok(Stat::SettleS(0.1))
    );
    assert_eq!(
        Stat::try_from(" mean_last( 30 ) ".to_string()),
        Ok(Stat::MeanLast(30.0))
    );
    assert_eq!(Stat::try_from("min".to_string()), Ok(Stat::Min));
    assert_eq!(Stat::try_from("max".to_string()), Ok(Stat::Max));
}

#[test]
fn a_lesson_needs_a_legal_name_and_known_sources() {
    let good = |name: &str, src: &str| {
        Lesson::parse(&format!(
            "name: {name}\ntitle: t\ngoal: g\nstart: {{kind: empty}}\nsources: {{s: {{cite: c, locator: l}}}}\nsteps:\n  - {{title: t, say: s, show: [], checks: [{{text: a, validates: true, source: {src}}}], hints: [a, b, c], learn: l}}\n"
        ))
    };
    assert!(good("ok-name_1", "s").is_ok());
    assert!(good("Bad", "s").unwrap_err().contains("bad lesson name"));
    // `lesson-<name>` is the learner's diagram name, so the lesson name leaves room for the prefix.
    assert!(good(&"a".repeat(57), "s").is_ok());
    assert!(good(&"a".repeat(58), "s")
        .unwrap_err()
        .contains("bad lesson name"));
    assert!(good("ok", "t").unwrap_err().contains("no source `t`"));
    let none = Lesson::parse("name: x\ntitle: t\ngoal: g\nstart: {kind: empty}\nsteps: []\n");
    assert!(none.unwrap_err().contains("no steps"));
}

#[test]
fn has_block_wants_one_by_default() {
    let d = diagram::parse(LAG).unwrap();
    let r = results(
        "[{text: a, has_block: {type: gain}}, {text: b, has_block: {type: lag, min: 1}}]",
        &d,
    );
    assert_eq!(r.iter().map(|x| x.0).collect::<Vec<_>>(), [false, true]);
}

#[test]
fn a_show_that_cannot_apply_is_a_red_reference_not_a_panic() {
    let mut l = one_step("[{text: a, validates: true}]");
    let bad: ferrofire::studio::workspace::Op =
        serde_json::from_str(r#"{"op": "remove_block", "id": "nope"}"#).unwrap();
    l.steps[0].show = vec![bad];
    let r = check_lesson(&l, dir());
    let got = &r[0].results;
    assert_eq!(got.len(), 1);
    assert!(
        !got[0].ok && !got[0].unverified && got[0].detail.contains("nope"),
        "{got:?}"
    );
    assert_eq!(
        (got[0].id.as_str(), got[0].text.as_str()),
        ("ref", "the reference builds")
    );
    assert!(reference_at(&l, 3).unwrap_err().contains("no step 4"));
}

// ---- lesson 2: lock fill and empty ---------------------------------------------------------------------------------

#[test]
fn lock_lesson_cycle_time_is_the_as_built_reference() {
    let l = lessons::find("lock-fill-and-empty").expect("lesson 2 is registered");
    let sc = l.score.as_ref().expect("the lesson scores a cycle time");
    // the lesson starts from a copy of the template with its valves taken out, so the build is real work
    let start = lessons::start_diagram(&l).unwrap();
    assert!(!start.blocks.iter().any(|b| b.ty == "valve"));
    let reference = reference_at(&l, l.steps.len() - 1).unwrap();
    // the unmodified template, run directly
    let t = ferrofire::templates::find("lock-and-dam").unwrap();
    let files = ferrofire::templates::instantiate(&t, "lock").unwrap();
    let as_built = diagram::parse(&files[0].1).unwrap();
    let want = metric(&as_built, dir(), sc).unwrap();
    let got = metric(&reference, dir(), sc).unwrap();
    assert!(want > 100.0, "a cycle takes minutes, not {want} s");
    assert!(
        (got - want).abs() <= 1e-9 * want.abs(),
        "reference {got} s vs as-built {want} s"
    );
}

// ---- lesson 3: IEEE 9-bus generator 3 trip ---------------------------------------------------------------------------

#[test]
fn ieee9_lesson_published_settling_frequency_within_stated_tolerance_or_marked_unverified() {
    let l = lessons::find("ieee9-gen3-trip").expect("lesson 3 is registered");
    let sc = l
        .score
        .as_ref()
        .expect("the lesson scores a settling frequency");
    let p = sc.published.as_ref().expect("the 59.66 Hz benchmark");
    assert!((p.value - 59.66).abs() < 1e-12);
    // the start has no governor and no AGC: the learner builds them
    let start = lessons::start_diagram(&l).unwrap();
    assert!(!start
        .blocks
        .iter()
        .any(|b| b.ty == "governor" || b.ty == "agc"));
    let base = reference_at(&l, l.steps.len() - 1).unwrap();
    let reference = metric(&base, dir(), sc).unwrap();
    let r = score(&base, dir(), &l, reference).unwrap();
    let published = r.published.unwrap();
    // the slide's page was not located, so the source is marked and the panel shows it
    assert!(l.sources[&p.source].unverified && r.unverified && published.unverified);
    assert!(published.within, "{} vs 59.66 Hz", r.yours);
    // AGC takes the frequency back to 60 Hz, a long way past the margin
    let mut better = base.clone();
    ferrofire::studio::workspace::apply_ops(&mut better, &l.improved).unwrap();
    let r = score(&better, dir(), &l, reference).unwrap();
    assert!(
        r.beat_reference && (r.yours - 60.0).abs() < 0.01,
        "{}",
        r.yours
    );
}

// ---- lesson 4: Banshee feeder 1 (observe and compare, on the template's diagram) -------------------------------------

#[test]
fn banshee_lesson_observes_the_unedited_template_against_the_published_numbers() {
    let l = lessons::find("banshee-feeder-1").expect("lesson 4 is registered");
    // no building: the start is the template as shipped and every step only observes and compares
    let start = lessons::start_diagram(&l).unwrap();
    let template = ferrofire::templates::instantiate(
        &ferrofire::templates::find("banshee-feeder1").unwrap(),
        "x",
    )
    .unwrap();
    assert_eq!(
        start.blocks.len(),
        diagram::parse(&template[0].1).unwrap().blocks.len()
    );
    assert!(l.score.is_none() && l.improved.is_empty());
    assert!(l.steps.len() >= 4);
    for (i, s) in l.steps.iter().enumerate() {
        assert_eq!(s.kind, StepKind::Observe, "step {}", i + 1);
        assert!(s.show.is_empty(), "step {} builds", i + 1);
    }
    // the printed MATPOWER numbers are cited and read, not marked unverified
    assert!(!l.sources["matpower"].unverified);
    // the lesson compares bus voltages and angles and the slack and genset power
    let tags: Vec<String> = l
        .steps
        .iter()
        .flat_map(|s| s.checks.iter())
        .filter_map(|c| match &c.kind {
            CheckKind::Assert(a) => Some(a.tag.clone()),
            _ => None,
        })
        .collect();
    for want in [
        "bus-6.voltage",
        "bus-12.angle",
        "generator-1_bus-1.mw",
        "generator-1_bus-16.mw",
    ] {
        assert!(tags.iter().any(|t| t == want), "no check reads {want}");
    }
}

// ---- lesson 5: pump station trip (a run-only model, observe only) --------------------------------

#[test]
fn pump_station_trip_lesson_observes_the_run_only_model() {
    let l = lessons::find("pump-station-trip").expect("lesson 5 is registered");
    assert!(lessons::run_only(&l));
    // the model is the template's text, no canvas, so no diagram start
    assert!(lessons::start_diagram(&l).unwrap_err().contains("run-only"));
    assert!(matches!(
        lessons::start_source(&l).unwrap(),
        ferrofire::studio::actions::Source::Model { .. }
    ));
    assert!(l.score.is_none() && l.improved.is_empty());
    for (i, s) in l.steps.iter().enumerate() {
        assert_eq!(s.kind, StepKind::Observe, "step {}", i + 1);
        assert!(s.show.is_empty(), "step {} builds", i + 1);
    }
    // the only source is this repository's own model, which is read and run, not unverified
    assert!(l.sources.len() == 1 && l.sources.contains_key("model"));
    assert!(!l.sources["model"].unverified);
    let tags: Vec<String> = l
        .steps
        .iter()
        .flat_map(|s| s.checks.iter())
        .filter_map(|c| match &c.kind {
            CheckKind::Assert(a) => Some(a.tag.clone()),
            _ => None,
        })
        .collect();
    for want in ["tank.level", "pump.flow"] {
        assert!(tags.iter().any(|t| t == want), "no check reads {want}");
    }
}

#[test]
fn a_run_only_lesson_refuses_ops_and_structural_checks_are_red_on_a_model() {
    let text = std::fs::read_to_string("data/lessons/pump-station-trip/lesson.yaml").unwrap();
    let with_show = text.replacen("    show: []", "    show: [{op: remove_block, id: x}]", 1);
    assert!(Lesson::parse(&with_show).unwrap_err().contains("run-only"));
    let mut l = lessons::find("pump-station-trip").unwrap();
    l.steps[0].checks =
        vec![serde_saphyr::from_str::<Check>("{text: a, validates: true}").unwrap()];
    let r = check_lesson(&l, dir());
    assert_eq!(r[0].results[0].detail, "a run-only model has no blocks");
    assert!(!r[0].results[0].ok);
}

#[test]
fn six_lessons_ship() {
    let mut names: Vec<String> = lessons::all().iter().map(|l| l.name.clone()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "banshee-feeder-1",
            "ieee9-gen3-trip",
            "kundur-tie-line",
            "lock-fill-and-empty",
            "pump-station-trip",
            "tank-to-quadruple"
        ]
    );
}

#[test]
fn authoring_doc_names_every_schema_key() {
    let doc =
        std::fs::read_to_string("docs/lessons/authoring.md").expect("docs/lessons/authoring.md");
    // The keys must be named in the schema section, not just anywhere in the prose.
    let doc = doc.split("\n## Schema").nth(1).expect("a Schema section");
    for k in [
        "name",
        "title",
        "goal",
        "start",
        "sources",
        "steps",
        "score",
        "improved",
        "licence",
        "unverified", // top level and sources
        "say",
        "kind",
        "show",
        "checks",
        "hints",
        "learn", // step (title shared)
        "blocks",
        "source",
        "validates",
        "has_block",
        "wired",
        "assert",
        "cite",
        "locator",
        "min",
        "remove", // check
    ] {
        assert!(
            doc.contains(&format!("`{k}`")),
            "authoring.md does not name `{k}`"
        );
    }
}

#[test]
fn studio_md_lists_every_lesson() {
    let readme = std::fs::read_to_string("docs/studio.md").expect("docs/studio.md");
    for l in lessons::all() {
        assert!(
            readme.contains(&format!("`{}`", l.name)),
            "docs/studio.md does not list lesson `{}`",
            l.name
        );
    }
}
