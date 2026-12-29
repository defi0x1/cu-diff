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
}

/// Costs of one function or syscall summed over all its callers.
#[derive(Debug)]
pub struct Row {
    pub kind: Kind,
    pub name: String,
    pub before: Cost,
    pub after: Cost,
}

impl Row {
    /// Change in the frame's own cost. These add up to the total change.
    pub fn delta(&self) -> i64 {
        i64::from(self.after.self_cu) - i64::from(self.before.self_cu)
    }
}

pub struct Diff {
    pub root: Frame,
    /// Changed frames, largest change first.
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

type Sums = BTreeMap<(String, u8), (Kind, Cost, Cost)>;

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
        Cost::default(),
        Cost::default(),
    ));
    for (sum, cost) in [(before, frame.before), (after, frame.after)] {
        sum.calls += cost.calls;
        sum.self_cu += cost.self_cu;
        // Recursion would count a callee's total more than once.
        sum.total = sum.total.max(cost.total);
    }
    for child in &frame.children {
        accumulate(child, program, sums);
    }
}
