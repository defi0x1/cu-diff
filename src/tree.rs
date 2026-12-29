//! The call tree of one execution, stored as a flat arena.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Program,
    Function,
    Syscall,
    /// Charged by the runtime, not by executing anything.
    Runtime,
}

/// Marks a missing link. An arena never gets close to this many nodes.
const NONE: u32 = u32::MAX;

/// 24 bytes, so a tree with thousands of frames still fits in L2.
#[derive(Clone, Copy, Debug)]
struct Node {
    name: u32,
    self_cu: u32,
    calls: u32,
    first_child: u32,
    next_sibling: u32,
    kind: Kind,
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    nodes: Vec<Node>,
    names: Vec<Box<str>>,
    ids: HashMap<Box<str>, u32>,
}

pub type NodeId = u32;

impl Tree {
    pub fn intern(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.ids.get(name) {
            return id;
        }
        let id = self.names.len() as u32;
        self.names.push(name.into());
        self.ids.insert(name.into(), id);
        id
    }

    /// Adds a node without a parent.
    pub fn root(&mut self, kind: Kind, name: u32) -> NodeId {
        self.nodes.push(Node {
            name,
            self_cu: 0,
            calls: 0,
            first_child: NONE,
            next_sibling: NONE,
            kind,
        });
        self.nodes.len() as u32 - 1
    }

    /// Finds or adds the child frame. Frames have few children, so walking the
    /// siblings beats hashing.
    pub fn child(&mut self, parent: NodeId, kind: Kind, name: u32) -> NodeId {
        let mut next = self.nodes[parent as usize].first_child;
        while next != NONE {
            let node = &self.nodes[next as usize];
            if node.name == name && node.kind == kind {
                return next;
            }
            next = node.next_sibling;
        }
        let id = self.root(kind, name);
        self.nodes[id as usize].next_sibling = self.nodes[parent as usize].first_child;
        self.nodes[parent as usize].first_child = id;
        id
    }

    #[inline]
    pub fn charge(&mut self, id: NodeId, calls: u32, cu: u32) {
        let node = &mut self.nodes[id as usize];
        node.calls += calls;
        node.self_cu += cu;
    }

    /// Merges the tree under `source` into a child of `parent`.
    pub fn graft(&mut self, parent: NodeId, source: NodeId) {
        // Depth is bounded by the VM's call depth times its CPI depth.
        let node = self.nodes[source as usize];
        let target = self.child(parent, node.kind, node.name);
        self.charge(target, node.calls, node.self_cu);
        let mut next = node.first_child;
        while next != NONE {
            let following = self.nodes[next as usize].next_sibling;
            self.graft(target, next);
            next = following;
        }
    }

    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let link = |id: u32| (id != NONE).then_some(id);
        std::iter::successors(link(self.nodes[id as usize].first_child), move |&id| {
            link(self.nodes[id as usize].next_sibling)
        })
    }

    pub fn total(&self, id: NodeId) -> u32 {
        self.self_cu(id)
            + self
                .children(id)
                .map(|child| self.total(child))
                .sum::<u32>()
    }

    pub fn self_cu(&self, id: NodeId) -> u32 {
        self.nodes[id as usize].self_cu
    }

    pub fn calls(&self, id: NodeId) -> u32 {
        self.nodes[id as usize].calls
    }

    pub fn frame(&self, id: NodeId) -> (Kind, &str) {
        let node = &self.nodes[id as usize];
        (node.kind, &self.names[node.name as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_stays_small() {
        assert_eq!(size_of::<Node>(), 24);
    }

    #[test]
    fn graft_merges_equal_frames() {
        let mut tree = Tree::default();
        let [p, f, g] = ["p", "f", "g"].map(|name| tree.intern(name));
        let top = tree.root(Kind::Program, p);
        for cu in [5, 7] {
            let source = tree.root(Kind::Program, f);
            tree.charge(source, 1, 1);
            let inner = tree.child(source, Kind::Function, g);
            tree.charge(inner, 2, cu);
            tree.graft(top, source);
        }
        assert_eq!(tree.total(top), 14);
        let merged = tree.children(top).collect::<Vec<_>>();
        assert_eq!(merged.len(), 1);
        assert_eq!(tree.calls(merged[0]), 2);
        assert_eq!(tree.calls(tree.children(merged[0]).next().unwrap()), 4);
    }
}
