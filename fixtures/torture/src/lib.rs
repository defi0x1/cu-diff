#![cfg(target_os = "solana")]
#![allow(unexpected_cfgs)]

use solana_account_info::AccountInfo;
use solana_cpi::{invoke, set_return_data};
use solana_instruction::{AccountMeta, Instruction};
use solana_program_entrypoint::ProgramResult;
use solana_program_error::ProgramError;
use solana_pubkey::{pubkey, Pubkey};

solana_program_entrypoint::entrypoint!(process_instruction);

const MEMO: Pubkey = pubkey!("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr");

#[inline(never)]
fn recurse(depth: u8) -> u64 {
    if depth == 0 {
        return 1;
    }
    // Keep a live stack slot across the recursive call to prevent tail folding.
    let child = recurse(depth - 1);
    // SAFETY: depth is a live, initialized local.
    child.wrapping_mul(unsafe { core::ptr::read_volatile(&depth) } as u64)
}

#[inline(never)]
fn double(x: u64) -> u64 {
    x.wrapping_mul(2)
}
#[inline(never)]
fn triple(x: u64) -> u64 {
    x.wrapping_mul(3)
}

#[inline(never)]
fn indirect(f: fn(u64) -> u64, x: u64) -> u64 {
    f(x)
}

#[inline(never)]
fn memo(accounts: &[AccountInfo], bytes: &[u8]) -> ProgramResult {
    invoke(&Instruction::new_with_bytes(MEMO, bytes, vec![]), accounts)
}

#[inline(never)]
fn nested(id: &Pubkey, accounts: &[AccountInfo], depth: u8) -> ProgramResult {
    if depth == 0 {
        return memo(accounts, b"nested");
    }
    let ix = Instruction::new_with_bytes(
        *id,
        &[2, depth - 1],
        vec![
            AccountMeta::new_readonly(*id, false),
            AccountMeta::new_readonly(MEMO, false),
        ],
    );
    invoke(&ix, accounts)
}

#[inline(never)]
fn system_transfer(accounts: &[AccountInfo]) -> ProgramResult {
    let [from, to, _] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut data = [0; 12];
    data[0] = 2; // SystemInstruction::Transfer
    data[4] = 1; // one lamport
    invoke(
        &Instruction::new_with_bytes(
            Pubkey::default(),
            &data,
            vec![
                AccountMeta::new(*from.key, true),
                AccountMeta::new(*to.key, false),
            ],
        ),
        accounts,
    )
}

#[inline(never)]
fn spin(mut n: u64) -> u64 {
    let mut value = 7u64;
    while n != 0 {
        value = value.wrapping_mul(31) ^ n;
        n -= 1;
    }
    value
}

fn process_instruction(id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    match data {
        [0, depth] => set_return_data(&recurse(*depth).to_le_bytes()),
        [1, selector] => {
            let functions: [fn(u64) -> u64; 2] = [double, triple];
            let f = functions[usize::from(*selector & 1)];
            set_return_data(&indirect(f, u64::from(*selector)).to_le_bytes());
        }
        [2, depth] => return nested(id, accounts, *depth),
        [3] => {
            let payload = [b'x'; 256];
            for len in [4, 128, 256] {
                memo(accounts, &payload[..len])?;
            }
        }
        [4] => return system_transfer(accounts),
        [5] => return memo(accounts, &[0xff]),
        [6] => {
            // SBF-only negative test. The VM validates the unmapped guest
            // address before reading it. No Rust reference is constructed.
            unsafe { solana_msg::syscalls::sol_log_(usize::MAX as *const u8, 1) };
        }
        [7] => panic!("fixture panic"),
        [8] => loop {
            core::hint::spin_loop();
        },
        [9, a, b, c, d] => {
            let rounds = u32::from_le_bytes([*a, *b, *c, *d]);
            set_return_data(&spin(u64::from(rounds)).to_le_bytes());
        }
        // Recurses past the call depth limit inside a CPI.
        [10] => {
            let id = AccountMeta::new_readonly(*id, false);
            let ix = Instruction::new_with_bytes(id.pubkey, &[0, 70], vec![id]);
            return invoke(&ix, accounts);
        }
        _ => return Err(ProgramError::InvalidInstructionData),
    }
    Ok(())
}
