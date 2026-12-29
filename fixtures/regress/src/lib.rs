#![cfg(target_os = "solana")]
#![allow(unexpected_cfgs)]

use solana_account_info::AccountInfo;
use solana_instruction::Instruction;
use solana_program_error::ProgramError;
use solana_pubkey::{pubkey, Pubkey};

solana_program_entrypoint::entrypoint!(process_instruction);

const MEMO: Pubkey = pubkey!("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr");

#[inline(never)]
fn checksum(input: &[u8]) -> u32 {
    let mut sum = 0u32;
    for _ in 0..if cfg!(feature = "v2") { 2 } else { 1 } {
        for &byte in input {
            sum = sum.wrapping_add(u32::from(byte));
        }
    }
    // Transaction input is bounded. Normalize the redundant second pass.
    if cfg!(feature = "v2") {
        sum / 2
    } else {
        sum
    }
}

#[inline(never)]
fn unchanged(sum: u32) -> u32 {
    sum.wrapping_mul(31).wrapping_add(7)
}

#[inline(never)]
fn log_input(input: &str) {
    // Fixtures contain ASCII. Keep even arbitrary UTF-8 input on a char boundary.
    let prefix = input.get(..16).unwrap_or(input);
    solana_msg::sol_log(if cfg!(feature = "v2") { input } else { prefix });
}

#[inline(never)]
fn notify(memo: &AccountInfo) -> Result<(), ProgramError> {
    solana_cpi::invoke(
        &Instruction::new_with_bytes(MEMO, b"done", vec![]),
        std::slice::from_ref(memo),
    )
}

fn process_instruction(
    _: &Pubkey,
    accounts: &[AccountInfo],
    input: &[u8],
) -> Result<(), ProgramError> {
    if input.is_empty() {
        return Err(ProgramError::InvalidInstructionData);
    }
    let text = core::str::from_utf8(input).map_err(|_| ProgramError::InvalidInstructionData)?;
    let memo = accounts.first().ok_or(ProgramError::NotEnoughAccountKeys)?;
    if memo.key != &MEMO {
        return Err(ProgramError::IncorrectProgramId);
    }
    let result = unchanged(checksum(input));
    log_input(text);
    notify(memo)?;
    solana_cpi::set_return_data(&result.to_le_bytes());
    Ok(())
}
