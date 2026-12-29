//! Measures what every syscall charges, by wrapping it.
//!
//! The VM's register trace has one entry per executed instruction, but says
//! nothing about syscall charges. LiteSVM hands the syscall table to
//! [`LiteSVM::with_custom_syscall`], so [`install`] swaps each entry for a
//! wrapper that reads the compute meter before and after the original call.
//! Costs are therefore measured, never estimated from a price list.

use {
    litesvm::LiteSVM,
    solana_program_runtime::{
        invoke_context::InvokeContext,
        solana_sbpf::{
            elf::ElfError,
            program::{BuiltinFunction, BuiltinProgram, JitCompiler},
            vm::{ContextObject, EncryptedHostAddressToEbpfVm},
        },
    },
    std::{
        cell::RefCell,
        sync::{Mutex, OnceLock},
    },
};

type Context = InvokeContext<'static, 'static>;
type Syscall = BuiltinFunction<Context>;

/// One executed syscall. Events are stored in the order the calls started.
#[derive(Clone, Copy, Debug)]
pub struct SyscallEvent {
    /// Index in the transaction's instruction trace of the calling program.
    pub instruction: u32,
    /// Index in the caller's register trace of the `call` instruction.
    pub step: u32,
    /// Compute units charged, including any program invoked through CPI.
    pub cost: u32,
    /// Instructions `first_child..end_child` ran inside this call.
    pub first_child: u32,
    pub end_child: u32,
    slot: u32,
}

impl SyscallEvent {
    pub fn name(&self) -> &'static str {
        ORIGINALS[self.slot as usize]
            .get()
            .map_or("unknown syscall", |slot| &slot.name)
    }
}

struct Slot {
    name: Box<str>,
    function: Syscall,
}

/// A syscall is a plain `fn` pointer and cannot capture the function it wraps,
/// so each wrapper is a separate instantiation that owns one slot.
const SLOTS: usize = 96;
static ORIGINALS: [OnceLock<Slot>; SLOTS] = [const { OnceLock::new() }; SLOTS];
static CLAIM: Mutex<()> = Mutex::new(());

thread_local! {
    static EVENTS: RefCell<Vec<SyscallEvent>> = const { RefCell::new(Vec::new()) };
}

/// Takes the events recorded on this thread since the last call.
pub fn take_events() -> Vec<SyscallEvent> {
    EVENTS.take()
}

/// Wraps every syscall of `svm`. Programs capture the syscall table when they
/// are loaded, so this must run before any program that should be measured.
pub fn install(svm: LiteSVM) -> LiteSVM {
    svm.with_custom_syscall("cu_diff_meter", |program, _| wrap_all(program))
}

fn wrap_all(program: &mut BuiltinProgram<Context>) -> Result<(), ElfError> {
    let originals: Vec<(String, Syscall)> = program
        .get_function_registry()
        .iter()
        .map(|(_, (name, (function, _)))| (String::from_utf8_lossy(name).into_owned(), function))
        .collect();
    for (name, function) in originals {
        let wrapper = WRAPPERS[claim_slot(&name, function)];
        program.unregister_function(&name);
        program.register_function(&name, wrapper)?;
    }
    Ok(())
}

fn claim_slot(name: &str, function: Syscall) -> usize {
    let _guard = CLAIM.lock().unwrap_or_else(|e| e.into_inner());
    for (index, slot) in ORIGINALS.iter().enumerate() {
        match slot.get() {
            Some(used) if &*used.name == name && used.function as usize == function as usize => {
                return index;
            }
            Some(_) => {}
            None => {
                let name = name.into();
                assert!(slot.set(Slot { name, function }).is_ok(), "slot is claimed");
                return index;
            }
        }
    }
    panic!("more than {SLOTS} distinct syscalls");
}

fn metered<const SLOT: usize>(
    mut vm: EncryptedHostAddressToEbpfVm<Context>,
    a: u64,
    b: u64,
    c: u64,
    d: u64,
    e: u64,
) {
    let original = ORIGINALS[SLOT].get().expect("slot was claimed").function;
    // SAFETY: the type is a plain address without a destructor. The copies are
    // only used one after the other, never to hold two references at once.
    let inner = unsafe { std::ptr::read(&vm) };

    // SAFETY: the VM is suspended in this syscall, nothing else borrows it.
    let (event, before) = unsafe {
        vm.with_vm(|vm| {
            let step = vm.register_trace.len().saturating_sub(1) as u32;
            // Instructions executed since the last syscall are not charged yet.
            let due = vm.previous_instruction_meter - vm.due_insn_count;
            let context = vm.context();
            let transaction = &context.transaction_context;
            let started = transaction.get_instruction_trace_length() as u32;
            let event = SyscallEvent {
                instruction: transaction.get_current_instruction_index().unwrap_or(0) as u32,
                step,
                cost: 0,
                first_child: started,
                end_child: started,
                slot: SLOT as u32,
            };
            (event, context.get_remaining().saturating_sub(due))
        })
    };
    let index = EVENTS.with_borrow_mut(|events| {
        events.push(event);
        events.len() - 1
    });

    original(inner, a, b, c, d, e);

    // SAFETY: as above, `original` has returned.
    let (after, end_child) = unsafe {
        vm.with_vm(|vm| {
            let context = vm.context();
            let length = context.transaction_context.get_instruction_trace_length();
            (context.get_remaining(), length as u32)
        })
    };
    EVENTS.with_borrow_mut(|events| {
        events[index].cost = (before - after) as u32;
        events[index].end_child = end_child;
    });
}

fn codegen<const SLOT: usize>(jit: &mut JitCompiler<Context>) {
    jit.emit_external_call(metered::<SLOT>);
}

type Wrapper = (Syscall, fn(&mut JitCompiler<Context>));

macro_rules! wrappers {
    ($($tens:literal)*) => { [$(
        wrappers!(@ $tens, 0), wrappers!(@ $tens, 1), wrappers!(@ $tens, 2), wrappers!(@ $tens, 3),
        wrappers!(@ $tens, 4), wrappers!(@ $tens, 5), wrappers!(@ $tens, 6), wrappers!(@ $tens, 7),
    )*] };
    (@ $tens:literal, $ones:literal) => {
        (metered::<{ $tens * 8 + $ones }>, codegen::<{ $tens * 8 + $ones }>)
    };
}

static WRAPPERS: [Wrapper; SLOTS] = wrappers!(0 1 2 3 4 5 6 7 8 9 10 11);
