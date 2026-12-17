//! Small helpers: reading SPL token accounts, address checks, and the few CPIs hb_vault makes besides the pump trade
//! (System transfer / create, ATA create-idempotent, Token burn, sync_native). Instruction data is built by hand.
use crate::{error::HbError, ids::*, require};
use solana_program::{
    account_info::AccountInfo,
    entrypoint::ProgramResult,
    instruction::{AccountMeta, Instruction},
    program::{invoke, invoke_signed},
    program_error::ProgramError,
    pubkey::Pubkey,
    rent::Rent,
    sysvar::Sysvar,
};

pub fn u64_at(d: &[u8], off: usize) -> Result<u64, ProgramError> {
    Ok(u64::from_le_bytes(d.get(off..off + 8).ok_or(HbError::BadAccountData)?.try_into().unwrap()))
}
pub fn key_at(d: &[u8], off: usize) -> Result<Pubkey, ProgramError> {
    Ok(Pubkey::new_from_array(d.get(off..off + 32).ok_or(HbError::BadAccountData)?.try_into().unwrap()))
}

/// Balance of an SPL Token / Token-2022 account in the standard layout (mint 0..32, owner 32..64, amount 64..72).
/// `None` when the account does not exist yet (the vault's wSOL account of a curve coin, for instance).
/// An address still System-owned with no data is "not created yet" whatever lamports it holds, so lamports sent to
/// the future wSOL account of a SOL curve coin do not make its trades fail; it holds no token, so its balance is 0
/// (ATA create_idempotent later takes it over).
pub fn token_amount(a: &AccountInfo) -> Result<Option<u64>, ProgramError> {
    if is_uncreated(a) { return Ok(None); }
    require!(*a.owner == SPL_TOKEN || *a.owner == TOKEN_2022, HbError::WrongAccountOwner);
    let d = a.try_borrow_data()?;
    require!(d.len() >= 165, HbError::BadAccountData);
    Ok(Some(u64_at(&d, 64)?))
}
pub fn token_amount_or_zero(a: &AccountInfo) -> Result<u64, ProgramError> { Ok(token_amount(a)?.unwrap_or(0)) }

/// No account at this address: no lamports and no data, or lamports only, still System-owned, no data.
pub fn is_uncreated(a: &AccountInfo) -> bool {
    a.data_is_empty() && (a.lamports() == 0 || *a.owner == SYSTEM)
}

/// The SPL Token / Token-2022 account fields hb_vault checks after the pump call (base layout, 165 bytes).
pub mod token_layout {
    pub const MINT: usize = 0;
    pub const OWNER: usize = 32;
    /// COption<Pubkey>: u32 tag (0 = None) + key
    pub const DELEGATE_TAG: usize = 72;
    /// 0 Uninitialized, 1 Initialized, 2 Frozen
    pub const STATE: usize = 108;
    pub const STATE_INITIALIZED: u8 = 1;
    /// COption<Pubkey>: u32 tag (0 = None) + key
    pub const CLOSE_AUTHORITY_TAG: usize = 129;
    pub const BASE_LEN: usize = 165;
}

/// A vault token account as it was before the pump call: whether it existed, its token program and its data
/// length (Token-2022 extensions included).
#[derive(Clone, Copy)]
pub struct TokenSnap {
    pub exists: bool,
    pub program: Pubkey,
    pub len: usize,
}
pub fn token_snap(a: &AccountInfo) -> Result<TokenSnap, ProgramError> {
    Ok(match token_amount(a)? {
        None => TokenSnap { exists: false, program: SYSTEM, len: 0 },
        Some(_) => TokenSnap { exists: true, program: *a.owner, len: a.data_len() },
    })
}

/// After the pump call a vault token account is what it was: still there (or still not created), same token
/// program (or `program` if pump created it), same data length, same `mint`, Initialized (not frozen), owner field =
/// the vault, no delegate, no close authority. A changed pump holding the vault's signature could otherwise Approve,
/// SetAuthority, freeze, reallocate or close it without moving any amount the conservation checks read.
pub fn check_vault_token_after(a: &AccountInfo, before: &TokenSnap, mint: &Pubkey, vault: &Pubkey, program: &Pubkey) -> ProgramResult {
    let absent = is_uncreated(a);
    if before.exists {
        require!(!absent && *a.owner == before.program && a.data_len() == before.len, HbError::VaultTokenAccountChanged);
    } else {
        if absent {
            return Ok(());
        }
        require!(*a.owner == *program, HbError::VaultTokenAccountChanged);
    }
    let d = a.try_borrow_data()?;
    require!(d.len() >= token_layout::BASE_LEN, HbError::VaultTokenAccountChanged);
    require!(
        key_at(&d, token_layout::MINT)? == *mint && d[token_layout::STATE] == token_layout::STATE_INITIALIZED,
        HbError::VaultTokenAccountChanged
    );
    let none = |off: usize| d[off..off + 4] == [0u8; 4];
    require!(
        key_at(&d, token_layout::OWNER)? == *vault && none(token_layout::DELEGATE_TAG) && none(token_layout::CLOSE_AUTHORITY_TAG),
        HbError::VaultTokenAuthorityChanged
    );
    Ok(())
}

pub fn ata_address(owner: &Pubkey, mint: &Pubkey, token_program: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[owner.as_ref(), token_program.as_ref(), mint.as_ref()], &ATA)
}

pub fn rent_exempt(len: usize) -> Result<u64, ProgramError> { Ok(Rent::get()?.minimum_balance(len)) }

pub fn system_transfer<'a>(from: &AccountInfo<'a>, to: &AccountInfo<'a>, lamports: u64, seeds: &[&[&[u8]]]) -> ProgramResult {
    let mut data = vec![2, 0, 0, 0];
    data.extend_from_slice(&lamports.to_le_bytes());
    let ix = Instruction { program_id: SYSTEM, accounts: vec![AccountMeta::new(*from.key, true), AccountMeta::new(*to.key, false)], data };
    invoke_signed(&ix, &[from.clone(), to.clone()], seeds)
}

/// A System transfer signed by `seeds`, with the System program's own account passed to the CPI (the fee refund).
pub fn system_transfer_signed<'a>(system: &AccountInfo<'a>, from: &AccountInfo<'a>, to: &AccountInfo<'a>, lamports: u64, seeds: &[&[&[u8]]]) -> ProgramResult {
    let mut data = vec![2, 0, 0, 0];
    data.extend_from_slice(&lamports.to_le_bytes());
    let ix = Instruction { program_id: SYSTEM, accounts: vec![AccountMeta::new(*from.key, true), AccountMeta::new(*to.key, false)], data };
    invoke_signed(&ix, &[from.clone(), to.clone(), system.clone()], seeds)
}

/// Create a program-owned PDA account. Works even when someone sent lamports to the address first
/// (transfer + allocate + assign instead of create_account, which would fail on a funded address).
pub fn create_pda<'a>(payer: &AccountInfo<'a>, target: &AccountInfo<'a>, space: usize, owner: &Pubkey, seeds: &[&[u8]]) -> ProgramResult {
    let need = rent_exempt(space)?;
    let have = target.lamports();
    if have < need { system_transfer(payer, target, need - have, &[])?; }
    let mut alloc = vec![8, 0, 0, 0];
    alloc.extend_from_slice(&(space as u64).to_le_bytes());
    invoke_signed(&Instruction { program_id: SYSTEM, accounts: vec![AccountMeta::new(*target.key, true)], data: alloc }, &[target.clone()], &[seeds])?;
    let mut assign = vec![1, 0, 0, 0];
    assign.extend_from_slice(owner.as_ref());
    invoke_signed(&Instruction { program_id: SYSTEM, accounts: vec![AccountMeta::new(*target.key, true)], data: assign }, &[target.clone()], &[seeds])
}

/// ATA program `create_idempotent` (data = [1]). The payer pays the rent.
pub fn create_ata_idempotent<'a>(payer: &AccountInfo<'a>, ata: &AccountInfo<'a>, owner: &AccountInfo<'a>, mint: &AccountInfo<'a>,
    system: &AccountInfo<'a>, token_program: &AccountInfo<'a>, ata_program: &AccountInfo<'a>) -> ProgramResult {
    require!(*ata_program.key == ATA, HbError::WrongProgramId);
    require!(*system.key == SYSTEM, HbError::WrongProgramId);
    let ix = Instruction {
        program_id: ATA,
        accounts: vec![AccountMeta::new(*payer.key, true), AccountMeta::new(*ata.key, false), AccountMeta::new_readonly(*owner.key, false),
            AccountMeta::new_readonly(*mint.key, false), AccountMeta::new_readonly(SYSTEM, false), AccountMeta::new_readonly(*token_program.key, false)],
        data: vec![1],
    };
    invoke(&ix, &[payer.clone(), ata.clone(), owner.clone(), mint.clone(), system.clone(), token_program.clone(), ata_program.clone()])
}

/// ATA program `create_idempotent` with a PDA payer that signs by `seeds` (fuel: the vault pays its own wSOL account's
/// rent and gets it back when the account is closed in the same instruction).
pub fn create_ata_idempotent_signed<'a>(payer: &AccountInfo<'a>, ata: &AccountInfo<'a>, mint: &AccountInfo<'a>, system: &AccountInfo<'a>,
    token_program: &AccountInfo<'a>, ata_program: &AccountInfo<'a>, seeds: &[&[u8]]) -> ProgramResult {
    require!(*ata_program.key == ATA, HbError::WrongProgramId);
    require!(*system.key == SYSTEM, HbError::WrongProgramId);
    let ix = Instruction {
        program_id: ATA,
        accounts: vec![AccountMeta::new(*payer.key, true), AccountMeta::new(*ata.key, false), AccountMeta::new_readonly(*payer.key, false),
            AccountMeta::new_readonly(*mint.key, false), AccountMeta::new_readonly(SYSTEM, false), AccountMeta::new_readonly(*token_program.key, false)],
        data: vec![1],
    };
    invoke_signed(&ix, &[payer.clone(), ata.clone(), mint.clone(), system.clone(), token_program.clone(), ata_program.clone()], &[seeds])
}

/// Token `close_account` (instruction 9): every lamport of `account` (a native wSOL account: its wrapped balance
/// too) to `destination`, signed by the owner `authority`.
pub fn token_close<'a>(token_program: &AccountInfo<'a>, account: &AccountInfo<'a>, destination: &AccountInfo<'a>, authority: &AccountInfo<'a>, seeds: &[&[u8]]) -> ProgramResult {
    let ix = Instruction { program_id: *token_program.key,
        accounts: vec![AccountMeta::new(*account.key, false), AccountMeta::new(*destination.key, false), AccountMeta::new_readonly(*authority.key, true)], data: vec![9] };
    invoke_signed(&ix, &[account.clone(), destination.clone(), authority.clone(), token_program.clone()], &[seeds])
}

/// Token `burn` (instruction 8) from `account`, signed by the vault.
pub fn token_burn<'a>(token_program: &AccountInfo<'a>, account: &AccountInfo<'a>, mint: &AccountInfo<'a>, authority: &AccountInfo<'a>, amount: u64, seeds: &[&[u8]]) -> ProgramResult {
    let mut data = vec![8];
    data.extend_from_slice(&amount.to_le_bytes());
    let ix = Instruction { program_id: *token_program.key,
        accounts: vec![AccountMeta::new(*account.key, false), AccountMeta::new(*mint.key, false), AccountMeta::new_readonly(*authority.key, true)], data };
    invoke_signed(&ix, &[account.clone(), mint.clone(), authority.clone(), token_program.clone()], &[seeds])
}

/// Token `transfer_checked` (instruction 12) of `amount` from `source` to `destination`, signed by the owner `authority`
/// (the vault): fund_signer_token.
#[allow(clippy::too_many_arguments)]
pub fn token_transfer_checked<'a>(
    token_program: &AccountInfo<'a>, source: &AccountInfo<'a>, mint: &AccountInfo<'a>, destination: &AccountInfo<'a>, authority: &AccountInfo<'a>,
    amount: u64, decimals: u8, seeds: &[&[u8]],
) -> ProgramResult {
    let mut data = vec![12];
    data.extend_from_slice(&amount.to_le_bytes());
    data.push(decimals);
    let ix = Instruction { program_id: *token_program.key,
        accounts: vec![AccountMeta::new(*source.key, false), AccountMeta::new_readonly(*mint.key, false), AccountMeta::new(*destination.key, false), AccountMeta::new_readonly(*authority.key, true)], data };
    invoke_signed(&ix, &[source.clone(), mint.clone(), destination.clone(), authority.clone(), token_program.clone()], &[seeds])
}

/// SPL Token `sync_native` (instruction 17).
pub fn sync_native<'a>(token_program: &AccountInfo<'a>, account: &AccountInfo<'a>) -> ProgramResult {
    let ix = Instruction { program_id: *token_program.key, accounts: vec![AccountMeta::new(*account.key, false)], data: vec![17] };
    invoke(&ix, &[account.clone(), token_program.clone()])
}

/// a * b / c for a full-width u128 `a` and 32-bit `b`, `c`, with a 256-bit intermediate (Q64 prices times bps
/// overflow u128). Rounds down, or up when `round_up`. None when c is 0 or the result does not fit in u128.
pub fn mul_div_wide(a: u128, b: u32, c: u32, round_up: bool) -> Option<u128> {
    if c == 0 {
        return None;
    }
    let (b, c) = (b as u128, c as u128);
    let (hi, lo) = (a >> 64, a & u64::MAX as u128);
    // a * b = (hi * b) * 2^64 + lo * b, each product < 2^96
    let (hb, lb) = (hi * b, lo * b);
    let (q_hi, r_hi) = (hb / c, hb % c);
    // r_hi < c <= 2^32, so (r_hi << 64) + lb < 2^97
    let mid = (r_hi << 64) + lb;
    let (q_lo, r) = (mid / c, mid % c);
    if q_hi >> 64 != 0 {
        return None;
    }
    let q = (q_hi << 64).checked_add(q_lo)?;
    if round_up && r != 0 { q.checked_add(1) } else { Some(q) }
}

/// Quote per base in Q64 (2^64 = 1). rq < 2^64, so rq << 64 fits in u128. Q32 would be too coarse for WBTC curves
/// (p ~ 28 units, 3.5 % per unit).
pub fn price_q64(rq: u64, rb: u64) -> Result<u128, ProgramError> {
    require!(rb > 0, HbError::EmptyMarket);
    Ok(((rq as u128) << 64) / rb as u128)
}

/// floor(a x p / 2^64) for a Q64 price `p`, with a 256-bit intermediate; saturates at u128::MAX
pub fn mul_q64(a: u128, p: u128) -> u128 {
    let (hi, lo) = crate::rules::wide(a, p);
    if hi >> 64 != 0 { u128::MAX } else { (hi << 64) | (lo >> 64) }
}

/// a * b / c in u128, refusing overflow
pub fn mul_div(a: u128, b: u128, c: u128) -> Result<u128, ProgramError> {
    require!(c != 0, HbError::MathOverflow);
    Ok(a.checked_mul(b).ok_or(HbError::MathOverflow)? / c)
}
