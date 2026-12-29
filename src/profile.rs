//! Runs one case against one build and attributes every compute unit.

use {
    crate::{
        meter::{self, SyscallEvent},
        scenario::{Case, Scenario},
        symbols::Symbols,
        tree::{Kind, NodeId, Tree},
        walk::walk,
    },
    agave_feature_set::{deplete_cu_meter_on_vm_failure, raise_cpi_nesting_limit_to_8},
    anyhow::{Context, Result, anyhow, ensure},
    litesvm::{InvocationInspectCallback, LiteSVM},
    solana_account::Account,
    solana_address::Address,
    solana_compute_budget::compute_budget::ComputeBudget,
    solana_instruction::{AccountMeta, Instruction},
    solana_keypair::Keypair,
    solana_message::Message,
    solana_program_runtime::invoke_context::{Executable, InvokeContext, RegisterTrace},
    solana_signer::Signer,
    solana_transaction::{Transaction, sanitized::SanitizedTransaction},
    solana_transaction_context::{IndexOfAccount, instruction::InstructionContext},
    std::{
        collections::HashMap,
        fs,
        path::Path,
        sync::{Arc, Mutex},
    },
};

/// Name of the program under test, equal for both builds so they line up.
pub const TARGET: &str = "program";
/// Frame for the units the runtime takes when a program crashes, for example on
/// an invalid memory access. It charges everything that was left.
const FORFEITED: &str = "[left over, forfeited by the crash]";
/// The most a transaction may use on mainnet.
const COMPUTE_UNIT_LIMIT: u64 = 1_400_000;

pub struct Profile {
    pub tree: Tree,
    pub root: NodeId,
    /// What the runtime reported. Always equals the total of `tree`.
    pub compute_units: u64,
    pub outcome: Outcome,
}

/// Everything a caller of the program can observe, to tell an optimization
/// from a change in behavior.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub error: Option<String>,
    /// The program that set the data, and the data.
    pub return_data: (Address, Vec<u8>),
    pub accounts: Vec<Option<Account>>,
    pub logs: Vec<String>,
}

impl Outcome {
    /// Names the parts in which two outcomes differ.
    pub fn differences(&self, other: &Self) -> Vec<&'static str> {
        [
            ("result", self.error != other.error),
            ("return data", self.return_data != other.return_data),
            ("accounts", self.accounts != other.accounts),
            ("logs", self.logs != other.logs),
        ]
        .into_iter()
        .filter_map(|(part, differs)| differs.then_some(part))
        .collect()
    }
}

/// A build deployed next to the scenario's other programs and accounts.
pub struct Harness {
    /// Traces programs and meters syscalls. Crashes cost only what was executed,
    /// so every unit has a cause.
    traced: LiteSVM,
    /// LiteSVM without tracing or metering, which decides the real cost.
    plain: LiteSVM,
    program_id: Address,
    payer: Keypair,
    recorded: Arc<Mutex<Recorded>>,
}

impl Harness {
    pub fn new(scenario: &Scenario, build: &Path) -> Result<Self> {
        let payer = Keypair::new_from_array([1; 32]);
        let mut features = LiteSVM::mainnet_feature_set();
        features.deactivate(&deplete_cu_meter_on_vm_failure::ID);
        let traced = LiteSVM::new_debuggable(true).with_feature_set(features); // Loads the bundled programs again, this time with metered syscalls.
        let traced = meter::install(traced).with_default_programs();
        let mut traced = prepare(traced, scenario, build, &payer)?;
        let plain = prepare(LiteSVM::new(), scenario, build, &payer)?;

        let recorded = Arc::new(Mutex::new(Recorded::default()));
        traced.set_invocation_inspect_callback(Recorder {
            target: scenario.program_id,
            recorded: Arc::clone(&recorded),
        });
        Ok(Self {
            traced,
            plain,
            program_id: scenario.program_id,
            payer,
            recorded,
        })
    }

    /// Runs `case` on a copy of the initial state.
    pub fn run(&self, case: &Case) -> Result<Profile> {
        let mut svm = self.plain.clone();
        let instruction = Instruction {
            program_id: self.program_id,
            accounts: case
                .accounts
                .iter()
                .map(|account| AccountMeta {
                    pubkey: account.pubkey,
                    is_signer: account.signer,
                    is_writable: account.writable,
                })
                .collect(),
            data: case.data.clone(),
        };
        let message = Message::new_with_blockhash(
            &[instruction],
            Some(&self.payer.pubkey()),
            &svm.latest_blockhash(),
        );
        let transaction = Transaction::new_unsigned(message);
        meter::take_events();
        let traced = match self.traced.clone().send_transaction(transaction.clone()) {
            Ok(meta) => meta,
            Err(failure) => failure.meta,
        };
        let recorded = std::mem::take(&mut *self.recorded.lock().unwrap());
        let (error, meta) = match svm.send_transaction(transaction) {
            Ok(meta) => (None, meta),
            Err(failure) => (Some(failure.err.to_string()), failure.meta),
        };
        ensure!(
            recorded.roots.contains_key(&0),
            "the program did not run: {}",
            error.as_deref().unwrap_or("no trace")
        );

        let (mut tree, root) = recorded.finish()?;
        let total = u64::from(tree.total(root));
        let compute_units = meta.compute_units_consumed;
        ensure!(
            total == traced.compute_units_consumed
                && (total == compute_units || error.is_some() && total < compute_units),
            "attributed {total} of {compute_units} CU ({} with tracing)",
            traced.compute_units_consumed
        );
        if total < compute_units {
            let name = tree.intern(FORFEITED);
            let node = tree.child(root, Kind::Runtime, name);
            tree.charge(node, 1, (compute_units - total) as u32);
        }
        Ok(Profile {
            tree,
            root,
            compute_units,
            outcome: Outcome {
                error,
                return_data: (meta.return_data.program_id, meta.return_data.data),
                accounts: case
                    .accounts
                    .iter()
                    .map(|account| svm.get_account(&account.pubkey))
                    .collect(),
                logs: meta
                    .logs
                    .into_iter()
                    .filter(|line| {
                        line.starts_with("Program log: ") || line.starts_with("Program data: ")
                    })
                    .collect(),
            },
        })
    }
}

/// Adds everything a case can touch.
fn prepare(svm: LiteSVM, scenario: &Scenario, build: &Path, payer: &Keypair) -> Result<LiteSVM> {
    let deeper_cpi = LiteSVM::mainnet_feature_set().is_active(&raise_cpi_nesting_limit_to_8::ID);
    let mut budget = ComputeBudget::new_with_defaults(deeper_cpi);
    budget.compute_unit_limit = COMPUTE_UNIT_LIMIT;
    let mut svm = svm
        .with_compute_budget(budget)
        .with_sigverify(false)
        // The default limit would hide differences between long logs, and drop
        // the runtime's own lines that `Consumed` reads.
        .with_log_bytes_limit(None);
    for (id, path) in &scenario.programs {
        let id = id.parse().map_err(|_| anyhow!("invalid address {id:?}"))?;
        deploy(&mut svm, id, path)?;
    }
    deploy(&mut svm, scenario.program_id, build)?;
    for state in &scenario.accounts {
        let account = Account {
            lamports: state.lamports,
            data: state.data.clone(),
            owner: state.owner,
            executable: false,
            rent_epoch: u64::MAX,
        };
        svm.set_account(state.pubkey, account)
            .map_err(|e| anyhow!("cannot set account {}: {e:?}", state.pubkey))?;
    }
    svm.airdrop(&payer.pubkey(), 1_000_000_000)
        .map_err(|e| anyhow!("cannot fund the fee payer: {:?}", e.err))?;
    Ok(svm)
}

fn deploy(svm: &mut LiteSVM, id: Address, path: &Path) -> Result<()> {
    let elf = fs::read(path).with_context(|| format!("cannot read program {}", path.display()))?;
    svm.add_program(id, &elf)
        .map_err(|e| anyhow!("cannot load {}: {e:?}", path.display()))
}

/// Charges of one transaction, before CPI callees are attached to their callers.
#[derive(Default)]
struct Recorded {
    tree: Tree,
    events: Vec<SyscallEvent>,
    /// Node that made each event's call, parallel to `events`.
    callers: Vec<Option<NodeId>>,
    /// Root of each traced instruction, by index in the instruction trace.
    roots: HashMap<u32, NodeId>,
}

impl Recorded {
    /// Moves each CPI callee below the syscall that invoked it. A CPI's own cost
    /// is what remains after subtracting the callee, so built-in programs, which
    /// leave no trace, stay part of the syscall.
    fn finish(mut self) -> Result<(Tree, NodeId)> {
        // Later events start later, so the last event whose range contains an
        // instruction is the innermost one.
        let mut parents: HashMap<u32, usize> = HashMap::new();
        for (index, event) in self.events.iter().enumerate() {
            for child in event.first_child..event.end_child {
                parents.insert(child, index);
            }
        }
        // Callees finish their own subtrees before being grafted themselves.
        for index in (0..self.events.len()).rev() {
            let event = self.events[index];
            let caller = self.callers[index].context("a syscall is missing from the trace")?;
            let name = self.tree.intern(event.name());
            let node = self.tree.child(caller, Kind::Syscall, name);
            let mut own = event.cost;
            for child in event.first_child..event.end_child {
                if parents[&child] == index
                    && let Some(&root) = self.roots.get(&child)
                {
                    own = own
                        .checked_sub(self.tree.total(root))
                        .context("a program cost more than the call that invoked it")?;
                    self.tree.graft(node, root);
                }
            }
            self.tree.charge(node, 1, own);
        }

        let root = self.roots[&0];
        Ok((self.tree, root))
    }
}

struct Recorder {
    target: Address,
    recorded: Arc<Mutex<Recorded>>,
}

impl InvocationInspectCallback for Recorder {
    fn before_invocation(
        &self,
        _: &LiteSVM,
        _: &SanitizedTransaction,
        _: &[IndexOfAccount],
        _: &mut InvokeContext,
        _: bool,
    ) {
    }

    fn after_invocation(
        &self,
        svm: &LiteSVM,
        _: &SanitizedTransaction,
        _: &[IndexOfAccount],
        context: &InvokeContext,
        _: bool,
    ) {
        let mut recorded = self.recorded.lock().unwrap();
        let events = meter::take_events();
        *recorded = Recorded {
            callers: vec![None; events.len()],
            events,
            ..Recorded::default()
        };
        let logs = context.get_log_collector();
        let logs = logs.as_ref().map(|logs| logs.borrow());
        let lines = match &logs {
            Some(logs) => logs.get_recorded_content(),
            None => &[],
        };
        let state = Mutex::new((&mut *recorded, Consumed(lines.iter())));
        context.iterate_vm_traces(&|instruction, executable, trace| {
            let (recorded, consumed) = &mut *state.lock().unwrap();
            self.record(recorded, consumed, svm, instruction, executable, trace);
        });
    }
}

impl Recorder {
    fn record(
        &self,
        recorded: &mut Recorded,
        consumed: &mut Consumed,
        svm: &LiteSVM,
        instruction: InstructionContext,
        executable: &Executable,
        trace: RegisterTrace,
    ) {
        let index = instruction.get_index_in_trace() as u32;
        let Ok(program_id) = instruction.get_program_key() else {
            return;
        };
        let elf = svm
            .accounts_db()
            .try_program_elf_bytes(program_id)
            .unwrap_or_default();
        let (_, text) = executable.get_text_bytes();
        let entries = executable.get_function_registry().iter();
        let symbols = Symbols::new(elf, text, entries.map(|(_, (_, pc))| pc as u32));

        let Recorded {
            tree,
            events,
            callers,
            roots,
        } = recorded;
        let name = if *program_id == self.target {
            tree.intern(TARGET)
        } else {
            tree.intern(&program_id.to_string())
        };
        let root = tree.root(Kind::Program, name);
        tree.charge(root, 1, 0);
        roots.insert(index, root);

        // The JIT checks the meter once per block, so a program that runs out of
        // units leaves a few steps in its trace that were never charged.
        let trace = match consumed.next(program_id) {
            Some(units) => {
                let syscalls: u32 = events
                    .iter()
                    .filter(|event| event.instruction == index)
                    .map(|event| event.cost)
                    .sum();
                let charged = units.saturating_sub(syscalls) as usize;
                &trace[..trace.len().min(charged)]
            }
            None => trace,
        };

        let mut names: HashMap<usize, u32> = HashMap::new();
        let own = events
            .iter()
            .zip(callers)
            .filter(|(event, _)| event.instruction == index);
        walk(
            text,
            trace,
            tree,
            root,
            own.map(|(event, caller)| Call { event, caller }),
            |tree, pc| {
                *names
                    .entry(pc)
                    .or_insert_with(|| tree.intern(&symbols.name(pc as u32)))
            },
            |node, call| *call.caller = Some(node),
        );
    }
}

/// Reads what the runtime says each invocation consumed. It logs one line when an
/// invocation ends, which is also the order of the traces.
struct Consumed<'a>(std::slice::Iter<'a, String>);

impl Consumed<'_> {
    fn next(&mut self, program_id: &Address) -> Option<u32> {
        // Programs cannot forge this, their own lines start with "Program log: ".
        let prefix = format!("Program {program_id} consumed ");
        self.0
            .find_map(|line| line.strip_prefix(&prefix)?.split(' ').next()?.parse().ok())
    }
}

/// An event together with the place to store who made the call.
struct Call<'a> {
    event: &'a SyscallEvent,
    caller: &'a mut Option<NodeId>,
}

impl std::borrow::Borrow<SyscallEvent> for Call<'_> {
    fn borrow(&self) -> &SyscallEvent {
        self.event
    }
}
