//! `attribution` walks a synthetic trace of the largest possible size: a loop of
//! calls to one small function, without syscalls.
//! `case` runs one case with full attribution, `litesvm` runs the same
//! transaction in plain LiteSVM, including
//! building it, so the difference is the price of profiling.

use {
    criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main},
    cu_diff::{Diff, Harness, Kind, Scenario, meter::SyscallEvent, tree::Tree, walk::walk},
    litesvm::LiteSVM,
    solana_compute_budget::compute_budget::ComputeBudget,
    solana_instruction::{AccountMeta, Instruction},
    solana_keypair::Keypair,
    solana_message::Message,
    solana_signer::Signer,
    solana_transaction::Transaction,
    std::{hint::black_box, path::PathBuf, time::Duration},
};

fn path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn scenario(name: &str, case: &str) -> Scenario {
    let mut scenario = Scenario::load(&path(&format!("examples/{name}.json"))).unwrap();
    scenario.select(case).unwrap();
    scenario
}

fn harness(scenario: &Scenario, build: &str) -> Harness {
    Harness::new(scenario, &path(&format!("fixtures/{build}.so"))).unwrap()
}

/// A program that calls a 13-instruction function in a loop.
fn attribution(c: &mut Criterion) {
    const STEPS: usize = 1_400_000;
    const ADD: u8 = 0x07;
    const CALL: u8 = 0x85;
    const EXIT: u8 = 0x95;
    let mut opcodes = vec![ADD, CALL, ADD];
    opcodes.extend([ADD; 12]);
    opcodes.push(EXIT);
    let text: Vec<u8> = opcodes
        .iter()
        .flat_map(|&opcode| [opcode, 0, 0, 0, 0, 0, 0, 0])
        .collect();
    let order: Vec<u64> = [0, 1].into_iter().chain(3..16).chain([2]).collect();
    let trace: Vec<[u64; 12]> = (0..STEPS).map(|i| [order[i % order.len()]; 12]).collect();

    let mut group = c.benchmark_group("attribution");
    group.throughput(Throughput::Elements(STEPS as u64));
    group.bench_function("1.4M CU", |b| {
        b.iter(|| {
            let mut tree = Tree::default();
            let name = tree.intern("program");
            let root = tree.root(Kind::Program, name);
            let events: [SyscallEvent; 0] = [];
            walk(&text, &trace, &mut tree, root, events, |_, _| 1, |_, _| {});
            tree
        })
    });
}

fn profile(c: &mut Criterion) {
    for (name, case, build) in [
        ("token", "Transfer", "spl_token-3.5.0"),
        ("regress", "long", "regress_v2"),
        ("torture", "hot-loop", "torture"),
        ("torture", "exhaustion", "torture"),
    ] {
        let scenario = scenario(name, case);
        let harness = harness(&scenario, build);
        c.bench_function(&format!("case/{case}"), |b| {
            b.iter(|| black_box(harness.run(&scenario.cases[0]).unwrap()))
        });

        let (svm, payer) = plain(&scenario, build);
        c.bench_function(&format!("litesvm/{case}"), |b| {
            b.iter(|| black_box(send(svm.clone(), &scenario, &payer)))
        });
    }
}

fn plain(scenario: &Scenario, build: &str) -> (LiteSVM, Keypair) {
    let mut budget = ComputeBudget::new_with_defaults(true);
    budget.compute_unit_limit = 1_400_000;
    let mut svm = LiteSVM::new()
        .with_compute_budget(budget)
        .with_sigverify(false);
    svm.add_program_from_file(scenario.program_id, path(&format!("fixtures/{build}.so")))
        .unwrap();
    for state in &scenario.accounts {
        let account = solana_account::Account {
            lamports: state.lamports,
            data: state.data.clone(),
            owner: state.owner,
            executable: false,
            rent_epoch: u64::MAX,
        };
        svm.set_account(state.pubkey, account).unwrap();
    }
    let payer = Keypair::new();
    svm.airdrop(&payer.pubkey(), 1_000_000_000).unwrap();
    (svm, payer)
}

fn send(mut svm: LiteSVM, scenario: &Scenario, payer: &Keypair) -> bool {
    let case = &scenario.cases[0];
    let instruction = Instruction {
        program_id: scenario.program_id,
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
    let blockhash = svm.latest_blockhash();
    let message = Message::new_with_blockhash(&[instruction], Some(&payer.pubkey()), &blockhash);
    svm.send_transaction(Transaction::new_unsigned(message))
        .is_ok()
}

fn setup(c: &mut Criterion) {
    let scenario = scenario("token", "Transfer");
    c.bench_function("load build", |b| {
        b.iter(|| harness(&scenario, "spl_token-3.5.0"))
    });

    let after = harness(&scenario, "pinocchio_token_program");
    let before = harness(&scenario, "spl_token-3.5.0");
    let case = &scenario.cases[0];
    let (before, after) = (before.run(case).unwrap(), after.run(case).unwrap());
    c.bench_with_input(BenchmarkId::new("diff", "Transfer"), &(), |b, ()| {
        b.iter(|| Diff::new(&before, &after))
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(20)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(2));
    targets = attribution, profile, setup
}
criterion_main!(benches);
