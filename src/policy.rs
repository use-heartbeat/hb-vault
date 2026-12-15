//! Layer-2 policy slot: in this version policy_check always returns Ok. `Coin.policy` (200 bytes) is reserved and
//! zero-filled, so rules can be added by a later upgrade without an account migration.
use crate::state::Coin;
use solana_program::entrypoint::ProgramResult;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action { Buy, Sell, Burn }

/// What the trade saw: the coin's market reserves and the vault's balances, before or after.
#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot { pub rq: u64, pub rb: u64, pub vault_quote: u64, pub vault_base: u64 }

pub fn policy_check(_coin: &Coin, _action: Action, _reason: u8, _before: &Snapshot, _after: &Snapshot) -> ProgramResult {
    Ok(())
}
