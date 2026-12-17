//! hb_vault: the Heartbeat vault program. It holds each Heartbeat coin's market-making funds in a per-coin vault
//! PDA. See README.md.
#![allow(deprecated)]
pub mod error;
pub mod ids;
pub mod policy;
pub mod processor;
pub mod rules;
pub mod state;
pub mod util;

#[cfg(not(feature = "no-entrypoint"))]
mod entry {
    use solana_program::{account_info::AccountInfo, entrypoint, entrypoint::ProgramResult, pubkey::Pubkey};
    entrypoint!(process_instruction);
    fn process_instruction(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
        crate::processor::process(program_id, accounts, data)
    }
}
