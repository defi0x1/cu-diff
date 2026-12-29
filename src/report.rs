//! The terminal report.

use {
    crate::{diff::Diff, profile::Profile, tree::Kind},
    std::fmt::Write,
};

/// Shown when only the call tree differs.
pub const MOVED: &str = "The same work moved to other callers, at the same cost.";

/// Describes one case. Shows at most `limit` changed frames.
pub fn text(name: &str, before: &Profile, after: &Profile, diff: &Diff, limit: usize) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "{name}: {} -> {} CU ({})",
        before.compute_units,
        after.compute_units,
        change(before.compute_units, after.compute_units)
    )
    .unwrap();
    writeln!(out, "  {}", causes(diff)).unwrap();
    for warning in warnings(before, after) {
        writeln!(out, "  warning: {warning}").unwrap();
    }
    if diff.rows.is_empty() {
        if diff.root.changed() {
            writeln!(out, "  {MOVED}").unwrap();
        }
        return out;
    }

    writeln!(
        out,
        "\n  {:>9}  {:>17}  {:>13}  frame",
        "change", "own CU", "calls"
    )
    .unwrap();
    for row in diff.rows.iter().take(limit) {
        writeln!(
            out,
            "  {:>+9}  {:>17}  {:>13}  {}{}",
            row.delta(),
            format!("{} -> {}", row.before.cu, row.after.cu),
            format!("{} -> {}", row.before.calls, row.after.calls),
            row.name,
            if row.kind == Kind::Syscall {
                " (syscall)"
            } else {
                ""
            },
        )
        .unwrap();
    }
    if let Some(rest) = diff.rows.get(limit..).filter(|rest| !rest.is_empty()) {
        let sum: i64 = rest.iter().map(|row| row.delta()).sum();
        writeln!(out, "  {sum:>+9}  in {} more frames", rest.len()).unwrap();
    }
    out
}

pub fn causes(diff: &Diff) -> String {
    let [instructions, syscalls, forfeited] = diff.split();
    let mut out = format!("instructions {instructions:+}, syscalls {syscalls:+}");
    if forfeited != 0 {
        write!(out, ", forfeited {forfeited:+}").unwrap();
    }
    out
}

/// Reasons not to read the change as a plain optimization or regression.
pub fn warnings(before: &Profile, after: &Profile) -> Vec<String> {
    let mut out = Vec::new();
    let differences = before.outcome.differences(&after.outcome);
    if !differences.is_empty() {
        out.push(format!(
            "the builds do not behave the same, different {}",
            differences.join(", ")
        ));
    }
    for (label, profile) in [("before", before), ("after", after)] {
        if let Some(error) = &profile.outcome.error {
            out.push(format!("{label} failed: {error}"));
        }
    }
    out
}

/// `+12.3%`, or `no change`.
pub fn change(before: u64, after: u64) -> String {
    if before == after {
        return "no change".into();
    }
    let percent = (after as f64 - before as f64) / before as f64 * 100.0;
    format!("{percent:+.1}%")
}
