//! Lines up two call trees and ranks what changed.

use {
    crate::{
        profile::Profile,
        tree::{Kind, NodeId, Tree},
    },
    std::collections::BTreeMap,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    pub calls: u32,
    pub self_cu: u32,
    pub total: u32,
}

/// A frame of either build. A frame missing from one build costs nothing there.
#[derive(Debug)]
pub struct Frame {
    pub kind: Kind,
    pub name: String,
    pub before: Cost,
    pub after: Cost,
    pub children: Vec<Frame>,
}

impl Frame {
    pub fn delta(&self) -> i64 {
        i64::from(self.after.total) - i64::from(self.before.total)
    }

    /// Changes can cancel out, so an equal total does not mean equal callees.
    pub fn changed(&self) -> bool {
        self.before != self.after || self.children.iter().any(Self::changed)
    }
}

/// What a frame spent itself, without its callees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Own {
    pub calls: u32,
    pub cu: u32,
}

/// Own costs of one function or syscall, summed over all its callers.
#[derive(Debug)]
pub struct Row {
    pub kind: Kind,
    pub name: String,
    pub before: Own,
    pub after: Own,
}

impl Row {
    /// These add up to the total change.
    pub fn delta(&self) -> i64 {
        i64::from(self.after.cu) - i64::from(self.before.cu)
    }
}

pub struct Diff {
    pub root: Frame,
    /// Frames whose own cost or number of calls changed, largest change first.
    /// Empty when the same work only moved to other callers.
    pub rows: Vec<Row>,
}

impl Diff {
    pub fn new(before: &Profile, after: &Profile) -> Self {
        let root = align(
            Some((&before.tree, before.root)),
            Some((&after.tree, after.root)),
        );
        let mut sums = BTreeMap::new();
        accumulate(&root, "", &mut sums);
        let mut rows: Vec<Row> = sums
            .into_iter()
            .map(|((name, _), (kind, before, after))| Row {
                kind,
                name,
                before,
                after,
            })
            .filter(|row| row.before != row.after)
            .collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.delta().abs()));
        Self { root, rows }
    }

    /// Change caused by executed instructions, by syscall charges, and by units
    /// forfeited in a crash.
    pub fn split(&self) -> [i64; 3] {
        let mut sums = [0; 3];
        for row in &self.rows {
            let cause = match row.kind {
                Kind::Program | Kind::Function => 0,
                Kind::Syscall => 1,
                Kind::Runtime => 2,
            };
            sums[cause] += row.delta();
        }
        sums
    }
}

type Side<'a> = Option<(&'a Tree, NodeId)>;

fn align(before: Side, after: Side) -> Frame {
    let (tree, id) = before.or(after).expect("a frame exists on one side");
    let (kind, name) = tree.frame(id);

    let mut pairs: BTreeMap<(&str, u8), [Side; 2]> = BTreeMap::new();
    for (index, side) in [before, after].into_iter().enumerate() {
        for (tree, child) in side
            .into_iter()
            .flat_map(|(tree, id)| tree.children(id).map(move |child| (tree, child)))
        {
            let (kind, name) = tree.frame(child);
            pairs.entry((name, kind as u8)).or_default()[index] = Some((tree, child));
        }
    }
    let mut children: Vec<Frame> = pairs
        .into_values()
        .map(|[before, after]| align(before, after))
        .collect();
    children.sort_by_key(|child| std::cmp::Reverse(child.before.total.max(child.after.total)));
    Frame {
        kind,
        name: name.to_owned(),
        before: cost(before),
        after: cost(after),
        children,
    }
}

fn cost(side: Side) -> Cost {
    side.map_or(Cost::default(), |(tree, id)| Cost {
        calls: tree.calls(id),
        self_cu: tree.self_cu(id),
        total: tree.total(id),
    })
}

type Sums = BTreeMap<(String, u8), (Kind, Own, Own)>;

fn accumulate(frame: &Frame, program: &str, sums: &mut Sums) {
    // The same syscall in another program is a different cause.
    let program = if frame.kind == Kind::Program {
        &frame.name
    } else {
        program
    };
    let name = if frame.kind == Kind::Program || program == crate::profile::TARGET {
        frame.name.clone()
    } else {
        format!("{program}: {}", frame.name)
    };
    let (_, before, after) = sums.entry((name, frame.kind as u8)).or_insert((
        frame.kind,
        Own::default(),
        Own::default(),
    ));
    for (sum, cost) in [(before, frame.before), (after, frame.after)] {
        sum.calls += cost.calls;
        sum.cu += cost.self_cu;
    }
    for child in &frame.children {
        accumulate(child, program, sums);
    }
}

#[cfg(test)]
mod tests {
    use {super::*, crate::profile::Outcome};

    /// A program whose functions `first` and `second` each make one call.
    fn profile(callees: [(&str, u32); 2]) -> Profile {
        let mut tree = Tree::default();
        let name = tree.intern("program");
        let root = tree.root(Kind::Program, name);
        for (caller, (callee, cu)) in ["first", "second"].into_iter().zip(callees) {
            let (caller, callee) = (tree.intern(caller), tree.intern(callee));
            let caller = tree.child(root, Kind::Function, caller);
            tree.charge(caller, 1, 5);
            let callee = tree.child(caller, Kind::Function, callee);
            tree.charge(callee, 1, cu);
        }
        Profile {
            compute_units: u64::from(tree.total(root)),
            tree,
            root,
            outcome: Outcome::default(),
        }
    }

    #[test]
    fn rows_leave_out_callers_of_what_changed() {
        let diff = Diff::new(
            &profile([("left", 10), ("right", 10)]),
            &profile([("left", 30), ("right", 10)]),
        );
        let names: Vec<_> = diff.rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["left"]);
        assert_eq!(diff.rows[0].delta(), 20);
    }

    #[test]
    fn moved_work_is_a_change_without_rows() {
        let before = profile([("left", 10), ("right", 10)]);
        let after = profile([("right", 10), ("left", 10)]);
        let diff = Diff::new(&before, &after);
        assert!(diff.rows.is_empty() && diff.root.changed());
        let text = crate::text("a", &before, &after, &diff, 10);
        assert!(text.contains("moved to other callers"));
        let markdown = crate::markdown(&[("a", before, after, diff)]);
        assert!(markdown.contains("moved to other callers"));
        assert!(markdown.contains("### Call tree"));
    }
}
