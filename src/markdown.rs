//! The full report as Markdown, ready to paste into a pull request.

use {
    crate::{
        diff::{Diff, Frame},
        profile::Profile,
        report::{change, warnings},
        tree::Kind,
    },
    std::fmt::Write,
};

/// Renders `(case name, before, after, diff)` for every case.
pub fn markdown(cases: &[(&str, Profile, Profile, Diff)]) -> String {
    let mut out = String::from(
        "# Compute unit diff\n\n| Case | Before | After | Change | Instructions | Syscalls | Forfeited |\n\
         | --- | ---: | ---: | ---: | ---: | ---: | ---: |\n",
    );
    for (name, before, after, diff) in cases {
        let [instructions, syscalls, forfeited] = diff.split();
        writeln!(
            out,
            "| {} | {} | {} | {} | {instructions:+} | {syscalls:+} | {forfeited:+} |",
            escape(name),
            before.compute_units,
            after.compute_units,
            change(before.compute_units, after.compute_units),
        )
        .unwrap();
    }
    for (name, before, after, diff) in cases {
        case(&mut out, name, before, after, diff);
    }
    out
}

fn case(out: &mut String, name: &str, before: &Profile, after: &Profile, diff: &Diff) {
    write!(out, "\n## {}\n", escape(name)).unwrap();
    let warnings = warnings(before, after);
    if !warnings.is_empty() {
        out.push('\n');
    }
    for warning in warnings {
        writeln!(out, "- **Warning:** {}", escape(&warning)).unwrap();
    }
    if diff.rows.is_empty() {
        out.push_str("\nNo frame changed.\n");
        return;
    }

    out.push_str(
        "\n### What changed\n\nUnits spent in the frame itself, without its callees.\n\n\
         | Change | Before | After | Calls | Kind | Frame |\n\
         | ---: | ---: | ---: | ---: | --- | --- |\n",
    );
    for row in &diff.rows {
        let calls = if row.before.calls == row.after.calls {
            row.after.calls.to_string()
        } else {
            format!("{} → {}", row.before.calls, row.after.calls)
        };
        writeln!(
            out,
            "| {:+} | {} | {} | {calls} | {} | `{}` |",
            row.delta(),
            row.before.self_cu,
            row.after.self_cu,
            match row.kind {
                Kind::Program => "program",
                Kind::Function => "function",
                Kind::Syscall => "syscall",
                Kind::Runtime => "runtime",
            },
            row.name.replace('|', "\\|"),
        )
        .unwrap();
    }

    out.push_str(
        "\n### Call tree\n\nUnits including callees. Frames below an unchanged one are left out.\n\n\
         ```text\n   before     after    change  frame\n",
    );
    tree(out, &diff.root, 0);
    out.push_str("```\n");
}

fn tree(out: &mut String, frame: &Frame, level: usize) {
    writeln!(
        out,
        "{:>9} {:>9} {:>+9}  {:indent$}{}",
        frame.before.total,
        frame.after.total,
        frame.delta(),
        "",
        frame.name,
        indent = level * 2,
    )
    .unwrap();
    if changed(frame) {
        for child in &frame.children {
            tree(out, child, level + 1);
        }
    }
}

/// Changes can cancel out, so an equal total does not mean equal callees.
fn changed(frame: &Frame) -> bool {
    frame.before != frame.after || frame.children.iter().any(changed)
}

fn escape(text: &str) -> String {
    text.replace('|', "\\|").replace('<', "&lt;")
}
