//! A self-contained page with both flame graphs of every case.

use {
    crate::{
        diff::{Cost, Diff, Frame},
        profile::Profile,
        report::{causes, change, warnings},
        tree::Kind,
    },
    std::fmt::Write,
};

const STYLE: &str = "
:root{color-scheme:light dark;--text:#1c1e21;--muted:#5f6670;--page:#fff;--line:#d9dde2;--same:#e4e7eb}
@media(prefers-color-scheme:dark){:root{--text:#e8eaed;--muted:#a0a7b1;--page:#15171a;--line:#33373d;--same:#363b42}}
body{margin:0 auto;padding:24px 16px;max-width:1200px;background:var(--page);color:var(--text);font:15px/1.5 system-ui,sans-serif}
h1{font-size:22px;margin:0}h2{font-size:18px;margin:40px 0 4px}h3{font-size:14px;margin:16px 0 4px}
p{margin:4px 0;color:var(--muted)}.warn{color:var(--text);font-weight:600}
.graph{position:relative;overflow:hidden}
.graph div{position:absolute;box-sizing:border-box;height:21px;text-indent:4px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis;font:12px/20px ui-monospace,monospace;border:solid var(--page);border-width:0 1px 1px 0;color:#1c1e21}
.graph .same{background:var(--same);color:var(--text)}
.key span{display:inline-block;width:12px;height:12px;margin:0 6px 0 12px;vertical-align:-1px}
.scroll{overflow-x:auto}table{border-collapse:collapse;margin-top:12px;font-variant-numeric:tabular-nums}
th,td{padding:4px 16px 4px 0;text-align:right;border-bottom:1px solid var(--line);white-space:nowrap}
th{color:var(--muted);font-weight:500}th:last-child,td:last-child{text-align:left;font-family:ui-monospace,monospace;font-size:13px}
";
/// Picks one build's cost of a frame.
type Side = fn(&Frame) -> Cost;
const ROW_HEIGHT: usize = 21;

/// Renders `(case name, before, after, diff)` for every case.
pub fn html(cases: &[(&str, Profile, Profile, Diff)]) -> String {
    let mut out = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>cu-diff report</title><style>{STYLE}</style>\
         <h1>Compute unit diff</h1>\
         <p class=\"key\">Width is compute units, on the same scale for both builds.\
         <span style=\"background:{}\"></span>costs more after\
         <span style=\"background:{}\"></span>costs less after\
         <span style=\"background:var(--same)\"></span>unchanged</p>",
        color(1.0),
        color(-1.0),
    );
    for (name, before, after, diff) in cases {
        case(&mut out, name, before, after, diff);
    }
    out.push_str("</html>\n");
    out
}

fn case(out: &mut String, name: &str, before: &Profile, after: &Profile, diff: &Diff) {
    write!(
        out,
        "<h2>{}: {} → {} CU ({})</h2><p>{}</p>",
        escape(name),
        before.compute_units,
        after.compute_units,
        change(before.compute_units, after.compute_units),
        causes(diff),
    )
    .unwrap();
    for warning in warnings(before, after) {
        write!(out, "<p class=\"warn\">Warning: {}</p>", escape(&warning)).unwrap();
    }

    let scale = before.compute_units.max(after.compute_units) as f64;
    let sides: [(&str, Side); 2] = [
        ("Before", |frame| frame.before),
        ("After", |frame| frame.after),
    ];
    for (label, side) in sides {
        write!(
            out,
            "<h3>{label}</h3><div class=\"graph\" style=\"height:{}px\">",
            depth(&diff.root, side) * ROW_HEIGHT
        )
        .unwrap();
        graph(out, &diff.root, side, scale, 0, 0);
        out.push_str("</div>");
    }

    if !diff.rows.is_empty() {
        out.push_str(
            "<div class=\"scroll\"><table><tr><th>Change<th>Before<th>After\
             <th>Calls before<th>Calls after<th>Frame (own cost)",
        );
        for row in &diff.rows {
            write!(
                out,
                "<tr><td>{:+}<td>{}<td>{}<td>{}<td>{}<td>{}",
                row.delta(),
                row.before.self_cu,
                row.after.self_cu,
                row.before.calls,
                row.after.calls,
                escape(&row.name)
            )
            .unwrap();
        }
        out.push_str("</table></div>");
    }
}

fn depth(frame: &Frame, side: Side) -> usize {
    if side(frame).total == 0 {
        return 0;
    }
    let deepest = frame.children.iter().map(|child| depth(child, side)).max();
    1 + deepest.unwrap_or(0)
}

fn graph(out: &mut String, frame: &Frame, side: Side, scale: f64, mut start: u32, level: usize) {
    let cost = side(frame);
    if cost.total == 0 {
        return;
    }
    let name = escape(&frame.name);
    let kind = match frame.kind {
        Kind::Program => "program",
        Kind::Function => "function",
        Kind::Syscall => "syscall",
        Kind::Runtime => "runtime",
    };
    let delta = frame.delta();
    let style = if delta == 0 {
        "class=\"same\" style=\"".into()
    } else {
        // Relative to the larger side, so a new or removed frame is saturated.
        let larger = frame.before.total.max(frame.after.total);
        let strength = delta as f64 / f64::from(larger);
        format!("style=\"background:{};", color(strength))
    };
    write!(
        out,
        "<div {style}left:{:.4}%;width:{:.4}%;top:{}px\" \
         title=\"{name} ({kind})&#10;total {} → {} CU ({delta:+})&#10;own {} → {} CU&#10;calls {} → {}\">{name}</div>",
        f64::from(start) / scale * 100.0,
        f64::from(cost.total) / scale * 100.0,
        level * ROW_HEIGHT,
        frame.before.total,
        frame.after.total,
        frame.before.self_cu,
        frame.after.self_cu,
        frame.before.calls,
        frame.after.calls,
    )
    .unwrap();
    for child in &frame.children {
        graph(out, child, side, scale, start, level + 1);
        start += side(child).total;
    }
}

/// Red for more, blue for less, stronger for a larger share.
fn color(strength: f64) -> String {
    let hue = if strength > 0.0 { 12 } else { 215 };
    let lightness = 88.0 - 22.0 * strength.abs().min(1.0);
    format!("hsl({hue} 85% {lightness:.0}%)")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
