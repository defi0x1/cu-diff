//! Turns a register trace into call-tree charges.

use crate::{
    meter::SyscallEvent,
    tree::{Kind, NodeId, Tree},
};

/// The register trace of one program invocation. Entry 11 is the program counter.
pub type Trace = [[u64; 12]];

const PC: usize = 11;
pub(crate) const CALL_IMM: u8 = 0x85;
const CALL_REG: u8 = 0x8d;
const EXIT: u8 = 0x95;

/// Charges every step of `trace` to the frame that executed it.
///
/// `text` and `trace` are borrowed from the VM. A trace takes 96 bytes per
/// instruction, up to 134 MB, so it is read once and never copied.
///
/// `events` are this invocation's syscalls in execution order. `name` maps the
/// entry point of a function to its interned name. `on_syscall` receives each
/// event with the node that made the call.
pub fn walk<E: std::borrow::Borrow<SyscallEvent>>(
    text: &[u8],
    trace: &Trace,
    tree: &mut Tree,
    root: NodeId,
    events: impl IntoIterator<Item = E>,
    mut name: impl FnMut(&mut Tree, usize) -> u32,
    mut on_syscall: impl FnMut(NodeId, E),
) {
    let mut events = events.into_iter().peekable();
    let mut stack = vec![root];
    let mut frame = root;
    // Steps of `frame` that are not charged yet. Keeping the count in a local
    // leaves the tree untouched until the frame changes.
    let mut steps = 0;
    for (step, entry) in trace.iter().enumerate() {
        steps += 1;
        match text[entry[PC] as usize * 8] {
            CALL_IMM | CALL_REG => {
                if let Some(event) = events.next_if(|e| e.borrow().step as usize == step) {
                    on_syscall(frame, event);
                } else if let Some(entry) = trace.get(step + 1) {
                    // Every call that is not a syscall enters a function, even
                    // when its target is the next address.
                    tree.charge(frame, 0, std::mem::take(&mut steps));
                    let callee = name(tree, entry[PC] as usize);
                    frame = tree.child(frame, Kind::Function, callee);
                    tree.charge(frame, 1, 0);
                    stack.push(frame);
                }
            }
            EXIT if stack.len() > 1 => {
                tree.charge(frame, 0, std::mem::take(&mut steps));
                stack.pop();
                frame = stack[stack.len() - 1];
            }
            _ => {}
        }
    }
    tree.charge(frame, 0, steps);
}

#[cfg(test)]
mod tests {
    use super::*;

    const LDDW: u8 = 0x18;
    const ADD: u8 = 0x07;
    const JEQ: u8 = 0x15;

    /// Walks a trace and returns `(path, calls, self_cu)` for every frame.
    fn frames(opcodes: &[u8], pcs: &[u64]) -> Vec<(String, u32, u32)> {
        let text: Vec<u8> = opcodes
            .iter()
            .flat_map(|&opcode| [opcode, 0, 0, 0, 0, 0, 0, 0])
            .collect();
        let trace: Vec<[u64; 12]> = pcs
            .iter()
            .map(|&pc| {
                let mut entry = [0; 12];
                entry[PC] = pc;
                entry
            })
            .collect();
        let mut tree = Tree::default();
        let main = tree.intern("main");
        let root = tree.root(Kind::Program, main);
        walk(
            &text,
            &trace,
            &mut tree,
            root,
            [] as [SyscallEvent; 0],
            |tree, pc| tree.intern(&format!("f{pc}")),
            |_, _| {},
        );
        let mut out = Vec::new();
        collect(&tree, root, String::new(), &mut out);
        out.sort();
        out
    }

    fn collect(tree: &Tree, id: NodeId, prefix: String, out: &mut Vec<(String, u32, u32)>) {
        let path = format!("{prefix}/{}", tree.frame(id).1);
        out.push((path.clone(), tree.calls(id), tree.self_cu(id)));
        for child in tree.children(id) {
            collect(tree, child, path.clone(), out);
        }
    }

    fn row(path: &str, calls: u32, cu: u32) -> (String, u32, u32) {
        (path.into(), calls, cu)
    }

    #[test]
    fn function_right_after_a_noreturn_call() {
        // `call` at 1 targets 2, the next address.
        assert_eq!(
            frames(&[ADD, CALL_IMM, ADD, EXIT], &[0, 1, 2, 3]),
            [row("/main", 0, 2), row("/main/f2", 1, 2)]
        );
    }

    #[test]
    fn recursion_and_return() {
        // f2 calls itself once, then both frames return.
        let opcodes = [CALL_IMM, EXIT, JEQ, CALL_REG, EXIT];
        assert_eq!(
            frames(&opcodes, &[0, 2, 3, 2, 4, 4, 1]),
            [
                row("/main", 0, 2),
                row("/main/f2", 1, 3),
                row("/main/f2/f2", 1, 2)
            ]
        );
    }

    #[test]
    fn wide_load_is_one_step_in_two_slots() {
        assert_eq!(
            frames(&[LDDW, 0, ADD, EXIT], &[0, 2, 3]),
            [row("/main", 0, 3)]
        );
    }

    #[test]
    fn trace_that_ends_early() {
        assert_eq!(frames(&[ADD, ADD, EXIT], &[0, 1]), [row("/main", 0, 2)]);
        assert_eq!(frames(&[ADD, CALL_IMM], &[0, 1]), [row("/main", 0, 2)]);
    }
}
