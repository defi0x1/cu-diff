//! Runs real programs and checks the causes the diff reports.

use {
    cu_diff::{Diff, Frame, Harness, Kind, Profile, Row, Scenario, markdown, text},
    std::path::PathBuf,
};

fn path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative)
}

/// Runs every case of a scenario: `(name, before, after, diff)`.
fn compare(scenario: &str, before: &str, after: &str) -> Vec<(String, Profile, Profile, Diff)> {
    let scenario = Scenario::load(&path(&format!("examples/{scenario}.json"))).unwrap();
    let harness = |so: &str| Harness::new(&scenario, &path(&format!("fixtures/{so}.so"))).unwrap();
    let (before, after) = (harness(before), harness(after));
    scenario
        .cases
        .iter()
        .map(|case| {
            let (before, after) = (before.run(case).unwrap(), after.run(case).unwrap());
            let diff = Diff::new(&before, &after);
            (case.name.clone(), before, after, diff)
        })
        .collect()
}

fn row<'a>(diff: &'a Diff, name: &str) -> Option<&'a Row> {
    diff.rows.iter().find(|row| row.name == name)
}

/// Totals measured without this crate, see `fixtures/README.md`.
#[test]
fn totals_match_an_independent_measurement() {
    let totals = |scenario, before, after| {
        compare(scenario, before, after)
            .into_iter()
            .map(|(name, before, after, _)| (name, before.compute_units, after.compute_units))
            .collect::<Vec<_>>()
    };
    let expected = |rows: &[(&str, u64, u64)]| {
        rows.iter()
            .map(|&(name, before, after)| (name.to_owned(), before, after))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        totals("regress", "regress_v1", "regress_v2"),
        expected(&[
            ("short", 1813, 1844),
            ("long", 3180, 4616),
            ("empty", 194, 194)
        ])
    );
    assert_eq!(
        totals("token", "spl_token-3.5.0", "pinocchio_token_program")[..4],
        expected(&[
            ("Transfer", 4645, 76),
            ("TransferChecked", 6173, 105),
            ("MintTo", 4492, 119),
            ("CloseAccount", 2916, 120),
        ])
    );
    assert_eq!(
        totals("torture", "torture", "torture"),
        expected(&[
            ("recursion", 250, 250),
            ("callx", 159, 159),
            ("nested-cpi", 4880, 4880),
            ("sibling-cpi", 4551, 4551),
            ("builtin-cpi", 1876, 1876),
            ("cpi-failure", 1512, 1512),
            ("syscall-failure", 130, 130),
            ("panic", 168, 168),
            ("exhaustion", 1_400_000, 1_400_000),
            ("hot-loop", 300_143, 300_143),
            ("crash", 1_400_000, 1_400_000),
            ("cpi-crash", 1_400_000, 1_400_000),
        ])
    );
}

#[test]
fn names_the_planted_causes() {
    let cases = compare("regress", "regress_v1", "regress_v2");
    let (_, before, after, diff) = &cases[1];

    let top: Vec<&str> = diff.rows[..2].iter().map(|row| row.name.as_str()).collect();
    assert_eq!(top, ["regress::checksum", "sol_log_"]);
    assert_eq!(diff.rows[0].kind, Kind::Function);
    assert_eq!(diff.rows[1].kind, Kind::Syscall);
    // Logging is priced per byte above 100, so the 256-byte message costs 256.
    let log = row(diff, "sol_log_").unwrap();
    assert_eq!((log.before.self_cu, log.after.self_cu), (100, 256));

    for same in [
        "regress::notify",
        "regress::unchanged",
        "sol_invoke_signed_rust",
    ] {
        assert!(row(diff, same).is_none(), "{same} did not change");
    }
    assert_eq!(before.outcome.differences(&after.outcome), ["logs"]);
}

#[test]
fn changes_add_up_to_the_total() {
    for (scenario, before, after) in [
        ("regress", "regress_v1", "regress_v2"),
        ("memo", "spl_memo-1.0.0", "spl_memo-4.0.0"),
        ("token", "spl_token-3.5.0", "pinocchio_token_program"),
    ] {
        for (name, before, after, diff) in compare(scenario, before, after) {
            let total = after.compute_units as i64 - before.compute_units as i64;
            assert_eq!(diff.root.delta(), total, "{scenario}/{name}");
            assert_eq!(diff.split().iter().sum::<i64>(), total, "{scenario}/{name}");
            check_totals(&diff.root);
        }
    }
}

fn check_totals(frame: &Frame) {
    for side in [|f: &Frame| f.before, |f: &Frame| f.after] {
        let children: u32 = frame.children.iter().map(|child| side(child).total).sum();
        assert_eq!(
            side(frame).total,
            side(frame).self_cu + children,
            "{}",
            frame.name
        );
    }
    frame.children.iter().for_each(check_totals);
}

#[test]
fn a_build_does_not_differ_from_itself() {
    for (name, before, after, diff) in compare("regress", "regress_v2", "regress_v2") {
        assert!(diff.rows.is_empty(), "{name}");
        assert!(before.outcome == after.outcome, "{name}");
    }
}

/// Finds the only frame with this name and returns its path and own cost.
fn find(frame: &Frame, name: &str) -> Option<(Vec<String>, u32)> {
    if frame.name == name {
        return Some((vec![name.into()], frame.before.self_cu));
    }
    let (mut path, cost) = frame.children.iter().find_map(|child| find(child, name))?;
    path.insert(0, frame.name.clone());
    Some((path, cost))
}

/// Every awkward way to spend compute units. `Harness::run` fails when a single
/// unit is not attributed, so running the cases is most of the test.
#[test]
fn attributes_every_unit_of_the_torture_program() {
    let cases = compare("torture", "torture", "torture");
    assert_eq!(cases.len(), 12);
    let root = |name: &str| {
        let (.., diff) = cases.iter().find(|(case, ..)| case == name).unwrap();
        assert!(diff.rows.is_empty(), "{name} does not differ from itself");
        check_totals(&diff.root);
        &diff.root
    };
    for (name, ..) in &cases {
        root(name);
    }

    let mut depth = 0;
    let mut frame = root("recursion");
    while let Some(child) = frame.children.iter().find(|c| c.name == "torture::recurse") {
        assert_eq!(child.before.calls, 1);
        depth += 1;
        frame = child;
    }
    assert_eq!(depth, 11);

    assert!(find(root("callx"), "torture::triple").is_some());
    // The program, itself twice more, then the memo program.
    let (path, _) = find(root("nested-cpi"), "sol_log_").unwrap();
    let count = |name: &str| path.iter().filter(|frame| *frame == name).count();
    assert_eq!((count("program"), count("sol_invoke_signed_rust")), (3, 3));
}

/// A crash takes all units that are left. They belong to no instruction.
#[test]
fn units_forfeited_by_a_crash_are_separate() {
    const FORFEITED: &str = "[left over, forfeited by the crash]";
    let cases = compare("torture", "torture", "torture");
    let forfeited = |name: &str| {
        let (_, profile, _, diff) = cases.iter().find(|(case, ..)| case == name).unwrap();
        assert_eq!(profile.compute_units, 1_400_000);
        find(&diff.root, FORFEITED)
    };
    // The exact amounts are in the runtime's logs, see `fixtures/README.md`.
    let frame = |cost| Some((vec!["program".to_owned(), FORFEITED.to_owned()], cost));
    assert_eq!(forfeited("crash"), frame(1_399_591));
    assert_eq!(forfeited("cpi-crash"), frame(1_398_135));
    // Running out of units leaves nothing to take.
    assert!(forfeited("exhaustion").is_none());
}

#[test]
fn a_changed_failure_is_reported() {
    let cases = compare("memo", "spl_memo-1.0.0", "spl_memo-4.0.0");
    let (name, before, after, diff) = cases
        .iter()
        .find(|(name, ..)| name == "invalid UTF-8")
        .unwrap();
    let report = text(name, before, after, diff, 3);
    assert!(report.contains("do not behave the same, different result, logs"));
    assert!(report.contains("before failed") && report.contains("after failed"));
    assert!(report.contains("more frames"));
}

/// `docs/report.md` is linked from the README, so it must stay true.
#[test]
fn markdown_report_matches_the_documented_one() {
    let names = ["short", "long", "empty"];
    let cases: Vec<_> = compare("regress", "regress_v1", "regress_v2")
        .into_iter()
        .zip(names)
        .map(|((_, before, after, diff), name)| (name, before, after, diff))
        .collect();
    let documented = std::fs::read_to_string(path("docs/report.md")).unwrap();
    assert_eq!(markdown(&cases), documented);
}
