//! The instructions of hb_vault. Tag = first byte of instruction data.
//!   0 init_global      1 set_global       2 register_coin   3 trade        4 burn
//!   5 wrap             6 migrate_venue    7 poke            9 set_config_admin
//!  10 register_legacy 11 deposit_legacy  12 sweep_legacy   (coins whose fee share is locked to an old keyed wallet)
//!  13 repin_pool      (upgrade authority: re-read a pool's sigma after pump changed its virtual quote)
//!  14 recentre_pool   (anyone: re-pin sigma within abs::RECENTRE_BAND_BPS, LP rounding drift; any parseable sigma
//!                     when no pin is stored or the fallback is open)
//!  15 keeper_touch    (keeper: resets the fallback clock, moves no money)
//!   Tag 8 is unused and returns InvalidInstruction.
//! A keeper trade is held only by custody: the pinned pump market and its compiled account positions, top-level only,
//! the vault's state and balances checked around the pump call, and the compiled lamport floor. The fallback (a
//! keyless caller once the keeper is silent) keeps its own compiled bounds.
//! No instruction takes a destination for money. The vault (PDA ["vault", mint], System-owned, no data) signs only
//! inside: the allowlisted pump / PumpSwap trade, a Token-2022 burn from its own token account, a System
//! transfer into its own wSOL account (wrap), and the fee refund: a System transfer of at most
//! Global.fee_refund_lamports (<= abs::MAX_FEE_REFUND_LAMPORTS) to the keeper that signed this instruction, at most once
//! per coin per slot and once per transaction (top level, the instructions sysvar as the last account, one coin per
//! transaction), only at the end of a keeper trade, burn, wrap, migrate_venue or due keeper_touch of that coin, and
//! not below the vault's floor (fee_refund). When a condition is not met the refund is skipped; it is not an error.
use crate::{
    error::HbError,
    ids::{self, abs, *},
    policy::{policy_check, Action, Snapshot},
    require,
    state::*,
    util::*,
};
use solana_program::{
    account_info::AccountInfo,
    clock::Clock,
    entrypoint::ProgramResult,
    instruction::{get_stack_height, AccountMeta, Instruction, TRANSACTION_LEVEL_STACK_HEIGHT},
    msg,
    program::invoke_signed,
    program_error::ProgramError,
    pubkey::Pubkey,
    sysvar::Sysvar,
};

const BPS: u128 = 10_000;

pub fn process(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    let (&tag, args) = data.split_first().ok_or(HbError::InvalidInstruction)?;
    match tag {
        0 => init_global(program_id, accounts, args),
        1 => set_global(program_id, accounts, args),
        2 => register_coin(program_id, accounts),
        3 => trade(program_id, accounts, args),
        4 => burn(program_id, accounts, args),
        5 => wrap(program_id, accounts, args),
        6 => migrate_venue(program_id, accounts),
        7 => poke(program_id, accounts),
        9 => set_config_admin(program_id, accounts, args),
        10 => register_legacy(program_id, accounts, args),
        11 => deposit_legacy(program_id, accounts, args),
        12 => sweep_legacy(program_id, accounts),
        13 => repin_pool(program_id, accounts),
        14 => recentre_pool(program_id, accounts),
        15 => keeper_touch(program_id, accounts),
        _ => Err(HbError::InvalidInstruction.into()),
    }
}

// ---------------------------------------------------------------- shared checks

fn accs<'a, 'b>(a: &'a [AccountInfo<'b>], n: usize) -> Result<&'a [AccountInfo<'b>], ProgramError> {
    require!(a.len() >= n, HbError::NotEnoughAccounts);
    Ok(a)
}

fn load_global(program_id: &Pubkey, a: &AccountInfo) -> Result<Global, ProgramError> {
    require!(a.owner == program_id, HbError::WrongGlobalAccount);
    let g = Global::load(&a.try_borrow_data()?)?;
    let pda = Pubkey::create_program_address(&[SEED_GLOBAL, &[g.bump]], program_id).map_err(|_| HbError::WrongGlobalAccount)?;
    require!(pda == *a.key, HbError::WrongGlobalAccount);
    Ok(g)
}

/// On the heap: Coin is too large for a 4 KiB SBF stack frame next to a handler's locals (e.g. `wrap`).
fn load_coin(program_id: &Pubkey, a: &AccountInfo) -> Result<Box<Coin>, ProgramError> {
    require!(a.owner == program_id, HbError::WrongCoinAccount);
    let c = Box::new(Coin::load(&a.try_borrow_data()?)?);
    let pda = Pubkey::create_program_address(&[SEED_COIN, c.mint.as_ref(), &[c.bump]], program_id).map_err(|_| HbError::WrongCoinAccount)?;
    require!(pda == *a.key, HbError::WrongCoinAccount);
    Ok(c)
}

fn check_vault(program_id: &Pubkey, c: &Coin, vault: &AccountInfo) -> ProgramResult {
    let pda = Pubkey::create_program_address(&[SEED_VAULT, c.mint.as_ref(), &[c.vault_bump]], program_id).map_err(|_| HbError::WrongVaultAccount)?;
    require!(pda == *vault.key, HbError::WrongVaultAccount);
    require!(*vault.owner == SYSTEM && vault.data_is_empty(), HbError::VaultNotSystemOwned);
    Ok(())
}

/// The upgrade authority recorded in the program's ProgramData account (loader v3 layout: u32 tag 3, u64 slot,
/// Option<Pubkey>).
fn upgrade_authority(program_id: &Pubkey, program_data: &AccountInfo) -> Result<Option<Pubkey>, ProgramError> {
    let (pd, _) = Pubkey::find_program_address(&[program_id.as_ref()], &BPF_LOADER_UPGRADEABLE);
    require!(pd == *program_data.key && *program_data.owner == BPF_LOADER_UPGRADEABLE, HbError::NotUpgradeAuthority);
    let d = program_data.try_borrow_data()?;
    require!(d.len() >= 45 && d[0..4] == [3, 0, 0, 0], HbError::NotUpgradeAuthority);
    Ok(if d[12] == 1 { Some(key_at(&d, 13)?) } else { None })
}

fn vault_seeds<'a>(mint: &'a Pubkey, bump: &'a [u8; 1]) -> [&'a [u8]; 3] {
    [SEED_VAULT, mint.as_ref(), bump]
}

/// The pool's signed virtual quote, its sigma = virtual quote + protocol fees + creator fees
/// (ids::pool_layout) and its LP supply. The caller has checked the key, owner and discriminator. A fee accrual lowers
/// v by what it adds to a bucket and a (permissionless) sweep does the reverse, so trades and sweeps keep sigma
/// exactly; a (permissionless) LP deposit or withdraw scales sigma with the LP supply.
fn pool_virtual_and_sigma(d: &[u8]) -> Result<(i128, i128, u64), ProgramError> {
    require!(d.len() >= pool_layout::MIN_LEN_FOR_PRICE, HbError::PoolLayoutUnsupported);
    let o = pool_layout::VIRTUAL_QUOTE_RESERVES;
    let v = i128::from_le_bytes(d[o..o + 16].try_into().unwrap());
    let pf = u64_at(d, pool_layout::PROTOCOL_FEES)? as i128;
    let cf = u64_at(d, pool_layout::CREATOR_FEES)? as i128;
    let lp = u64_at(d, pool_layout::LP_SUPPLY)?;
    // checked: a garbage v near i128::MAX must fail, not wrap
    let sigma = v.checked_add(pf).and_then(|x| x.checked_add(cf)).ok_or(HbError::MathOverflow)?;
    Ok((v, sigma, lp))
}

/// The live sigma must equal the pin scaled by the LP supply, pool_sigma * lp / pool_lp_supply,
/// within abs::POOL_SIGMA_TOL_BPS of that value plus abs::POOL_SIGMA_TOL_ABS. PumpSwap's deposit and withdraw move
/// sigma in proportion to the LP supply and round each step by up to one unit; trades and sweeps leave it exact.
/// Since quote + v >= sigma on a pump pool, the tolerance bounds the error it admits in hb's pool price to about
/// POOL_SIGMA_TOL_BPS.
fn check_pool_sigma(c: &Coin, sigma: i128, lp: u64) -> ProgramResult {
    require!(c.pool_lp_supply > 0, HbError::PoolLpSupplyZero);
    let expect = (c.pool_sigma as u128).checked_mul(lp as u128).ok_or(HbError::MathOverflow)? / c.pool_lp_supply as u128;
    let expect = i128::try_from(expect).map_err(|_| HbError::MathOverflow)?;
    let tol = (expect / BPS as i128) * abs::POOL_SIGMA_TOL_BPS as i128 + abs::POOL_SIGMA_TOL_ABS as i128;
    let diff = sigma.checked_sub(expect).ok_or(HbError::MathOverflow)?;
    require!(diff.unsigned_abs() <= tol as u128, HbError::PoolSigmaMismatch);
    Ok(())
}

/// Market reserves (quote, base): on the curve its virtual reserves (ids::curve_layout), in the pool the balances of
/// its two token accounts pinned in Coin plus the pool's virtual quote (ids::pool_layout).
fn reserves(c: &Coin, market: &AccountInfo, mbase: &AccountInfo, mquote: &AccountInfo) -> Result<(u64, u64), ProgramError> {
    if c.venue == 0 {
        require!(*market.key == c.curve && *market.owner == PUMP, HbError::WrongMarketAccount);
        let d = market.try_borrow_data()?;
        require!(d.len() >= curve_layout::MIN_LEN && d[0..8] == DISC_BONDING_CURVE, HbError::WrongCurve);
        let (vq, vt) = (u64_at(&d, curve_layout::VIRTUAL_QUOTE_RESERVES)?, u64_at(&d, curve_layout::VIRTUAL_TOKEN_RESERVES)?);
        // pump's curve keeps virtual = real + a constant offset on both sides
        let (rq, rt) = (u64_at(&d, curve_layout::REAL_QUOTE_RESERVES)?, u64_at(&d, curve_layout::REAL_TOKEN_RESERVES)?);
        require!(vq >= rq && vt >= rt, HbError::CurveReservesInconsistent);
        Ok((vq, vt))
    } else {
        require!(*market.key == c.pool && *market.owner == PUMP_AMM, HbError::WrongMarketAccount);
        require!(*mbase.key == c.pool_base && *mquote.key == c.pool_quote, HbError::WrongMarketVaultAccount);
        let q = token_amount(mquote)?.ok_or(HbError::WrongMarketVaultAccount)?;
        let b = token_amount(mbase)?.ok_or(HbError::WrongMarketVaultAccount)?;
        let d = market.try_borrow_data()?;
        require!(d.len() >= pool_layout::MIN_LEN && d[0..8] == DISC_POOL, HbError::WrongMarketAccount);
        // the pin is sigma, which no fee sweep changes, taken per LP unit, since an LP deposit or withdraw
        // scales sigma; a moved field lands outside the narrow tolerance and fails closed
        let (v, sigma, lp) = pool_virtual_and_sigma(&d)?;
        check_pool_sigma(c, sigma, lp)?;
        // v is signed (0 on pre-boost pools, below 0 once sigma is used up); pump's own condition is
        // quote balance + v > 0
        let rq = (q as i128).checked_add(v).ok_or(HbError::MathOverflow)?;
        require!(rq > 0, HbError::PoolQuoteNotPositive);
        require!(rq <= u64::MAX as i128, HbError::MathOverflow);
        Ok((rq as u64, b))
    }
}

enum Role {
    Keeper,
    Fallback,
}

fn is_keeper(g: &Global, caller: &AccountInfo) -> bool {
    g.keeper != Pubkey::default() && *caller.key == g.keeper
}

/// The cluster clock in unix seconds, never below 0. Used for the pause and the fallback's clock.
fn now_ts(clock: &Clock) -> u64 {
    clock.unix_timestamp.max(0) as u64
}

/// Trade, burn and keeper_touch are refused while a pause runs (`unix_timestamp < pause_until_ts`).
fn check_not_paused(g: &Global, ts: u64) -> ProgramResult {
    require!(ts >= g.pause_until_ts, HbError::Paused);
    Ok(())
}

fn role(g: &Global, c: &Coin, caller: &AccountInfo, slot: u64, ts: u64) -> Result<Role, ProgramError> {
    require!(caller.is_signer, HbError::MissingSignature);
    if is_keeper(g, caller) {
        return Ok(Role::Keeper);
    }
    fallback_open(g, c, slot, ts)?;
    Ok(Role::Fallback)
}

/// The keeper has been silent long enough for the fallback (role), whoever asks. Also read by recentre_pool.
fn fallback_open(g: &Global, c: &Coin, slot: u64, ts: u64) -> ProgramResult {
    // `last_keeper_slot` moves on every keeper-signed trade (buy or sell, any size), keeper burn and keeper_touch, so
    // a keeper that only sells and burns does not open the fallback
    require!(slot > c.last_keeper_slot.saturating_add(g.fallback_after_slots), HbError::NotKeeperAndFallbackClosed);
    // The fallback's clock does not run during a pause. The keeper cannot act while paused, so when any pause time
    // lies between the keeper's last action and now, the fallback also needs fallback_after_slots x
    // FALLBACK_PAUSE_MS_PER_SLOT ms of UNPAUSED clock time since that action: the paused seconds are skipped, not
    // restarted from (restarting would let short repeated pauses keep the fallback shut). Pauses cover at most half of
    // any stretch (a new one waits a cool-down as long as the last), so unpaused time keeps growing and the fallback
    // opens at the latest about 2 x wait + 72 h after the keeper's last action; once open, a later pause holds it only
    // while that pause runs. With no pause since that action the slot rule above alone applies.
    let paused = paused_secs(g, ts).saturating_sub(c.keeper_paused_secs);
    if paused > 0 {
        let wait = g.fallback_after_slots.saturating_mul(abs::FALLBACK_PAUSE_MS_PER_SLOT) / 1_000;
        let unpaused = ts.saturating_sub(c.last_keeper_ts).saturating_sub(paused);
        require!(unpaused >= wait, HbError::FallbackClosedAfterPause);
    }
    Ok(())
}

/// Every paused second up to `ts`: the closed pauses (Global.paused_secs_closed) plus the part of the
/// current or last pause that lies before `ts` (a lifted pause ends at its lift: pause_until_ts is set to that time).
fn paused_secs(g: &Global, ts: u64) -> u64 {
    let cur = if g.pause_until_ts > g.pause_start_ts { ts.min(g.pause_until_ts).saturating_sub(g.pause_start_ts) } else { 0 };
    g.paused_secs_closed.saturating_add(cur)
}

/// One sample's step of the reference EMA (Q64). The step is the gap to the sample times
/// min(elapsed, REF_MAX_WEIGHT_SLOTS) / REF_WINDOW_SLOTS (time-weighted: a burst of pokes moves it no faster than one
/// poke per window), rounded away from zero (so the EMA reaches the price, no dead zone on coarse prices), and at most
/// REF_MAX_STEP_BPS of the EMA (at least 1 unit). It never overshoots the sample.
pub fn ema_step(ema: u128, p: u128, elapsed: u64) -> Result<u128, ProgramError> {
    let gap = if p >= ema { p - ema } else { ema - p };
    if gap == 0 {
        return Ok(ema);
    }
    let w = elapsed.min(abs::REF_MAX_WEIGHT_SLOTS) as u32;
    let step = mul_div_wide(gap, w, abs::REF_WINDOW_SLOTS as u32, true).ok_or(HbError::MathOverflow)?;
    let cap = mul_div_wide(ema, abs::REF_MAX_STEP_BPS as u32, BPS as u32, true).ok_or(HbError::MathOverflow)?.max(1);
    let step = step.min(cap).min(gap);
    Ok(if p >= ema { ema + step } else { ema - step })
}

/// (Re)seed the reference at the venue's spot price: EMA = last sample = spot, no samples yet. The fallback's band
/// then waits for MIN_REF_SAMPLES pokes spread in time.
/// The seed is only a record and the spacing start. It is not a sample: the third sample after it sets the EMA to the
/// median of the three samples, so a seed taken at a moved price (a permissionless register_coin or migrate_venue in
/// a bundle) carries no weight once the samples arrive.
fn seed_reference(c: &mut Coin, spot: u128, slot: u64) {
    c.ema_price_q64 = spot;
    c.ref_last_q64 = spot;
    c.ref_prev1_q64 = 0;
    c.ref_prev2_q64 = 0;
    c.poke_count = 0;
    c.last_poke_slot = slot;
}

/// The median of three samples.
pub fn median3(a: u128, b: u128, c: u128) -> u128 {
    a.max(b).min(a.min(b).max(c))
}

/// The median of the last three samples (meaningful once poke_count >= MIN_REF_SAMPLES).
fn ref_median(c: &Coin) -> u128 {
    median3(c.ref_prev2_q64, c.ref_prev1_q64, c.ref_last_q64)
}

/// A poke's transaction holds nothing but compute-budget instructions and pokes (of any coin). So no pump /
/// PumpSwap trade, and no program that might call one, sits next to the poke in the same transaction. Read from the
/// instructions sysvar (program id and first data byte of each top-level instruction).
fn poke_alone(program_id: &Pubkey, ixs: &AccountInfo) -> ProgramResult {
    require!(*ixs.key == INSTRUCTIONS_SYSVAR, HbError::WrongInstructionsSysvar);
    let d = ixs.try_borrow_data()?;
    let u16_at = |o: usize| -> Result<usize, ProgramError> {
        Ok(u16::from_le_bytes(d.get(o..o + 2).ok_or(HbError::BadAccountData)?.try_into().unwrap()) as usize)
    };
    require!(d.len() >= 4, HbError::BadAccountData);
    let n = u16_at(0)?;
    let current = u16_at(d.len() - 2)?;
    for i in 0..n {
        if i == current {
            continue;
        }
        let start = u16_at(2 + 2 * i)?;
        let na = u16_at(start)?;
        let pid_at = start + 2 + na * 33;
        let pid = key_at(&d, pid_at)?;
        let dlen = u16_at(pid_at + 32)?;
        let tag = if dlen > 0 { *d.get(pid_at + 34).ok_or(HbError::BadAccountData)? } else { u8::MAX };
        require!(pid == COMPUTE_BUDGET || (pid == *program_id && tag == 7), HbError::PokeNotAlone);
    }
    Ok(())
}

/// The tags whose handler may pay the fee refund: trade, burn, wrap, migrate_venue, keeper_touch. Each names its Coin as
/// account 2.
const REFUND_TAGS: [u8; 5] = [3, 4, 5, 6, 15];

/// The instructions sysvar when it is passed as the LAST account of the instruction (the
/// optional trailing account of every instruction that may pay the fee refund). Checked by key: no other account can
/// sit at that address.
fn trailing_ixs_sysvar<'a, 'b>(a: &'a [AccountInfo<'b>]) -> Option<&'a AccountInfo<'b>> {
    a.last().filter(|x| *x.key == INSTRUCTIONS_SYSVAR)
}

/// True when every top-level hb_vault instruction of the transaction that may pay a fee
/// refund (REFUND_TAGS) names `coin` as its account 2. With once per coin per slot, the transaction then holds at most
/// one refund, against the one network fee it pays. Read from the instructions sysvar (`ixs`, key checked by the
/// caller). Anything unreadable counts as "not one coin" (the refund is skipped, never the instruction).
fn one_coin_tx(program_id: &Pubkey, coin: &Pubkey, ixs: &AccountInfo) -> bool {
    let Ok(d) = ixs.try_borrow_data() else { return false };
    let u16_at = |o: usize| -> Option<usize> { Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as usize) };
    let key_is = |o: usize, k: &Pubkey| -> Option<bool> { Some(d.get(o..o + 32)? == k.as_ref()) };
    let scan = || -> Option<bool> {
        let n = u16_at(0)?;
        for i in 0..n {
            let start = u16_at(2 + 2 * i)?;
            let na = u16_at(start)?;
            let pid_at = start + 2 + na * 33;
            if !key_is(pid_at, program_id)? || u16_at(pid_at + 32)? == 0 || !REFUND_TAGS.contains(d.get(pid_at + 34)?) {
                continue;
            }
            // account 2 of that instruction: 1 byte of flags, then the key (33 bytes per account)
            if na < 3 || !key_is(start + 2 + 2 * 33 + 1, coin)? {
                return Some(false);
            }
        }
        Some(true)
    };
    scan().unwrap_or(false)
}

/// Bring the fallback's rolling day up to `slot`: the buckets that left the window (abs::WINDOW_BUCKETS buckets of
/// abs::WINDOW_BUCKET_SLOTS) are emptied. Slots never go back, so the window only moves forward.
fn roll_window(c: &mut Coin, slot: u64) {
    let idx = slot / abs::WINDOW_BUCKET_SLOTS;
    if idx <= c.win_index {
        return;
    }
    let n = abs::WINDOW_BUCKETS as u64;
    let gap = idx - c.win_index;
    for k in 1..=gap.min(n) {
        let p = ((c.win_index + k) % n) as usize;
        c.win_fb[p] = 0;
    }
    c.win_index = idx;
}

/// The sum of one counter over the rolling day.
fn win_sum(r: &[u64; WINDOW_N]) -> u128 {
    r.iter().map(|&v| v as u128).sum()
}

/// Add to the newest bucket of one counter.
fn win_add(r: &mut [u64; WINDOW_N], win_index: u64, v: u128) {
    let p = (win_index % abs::WINDOW_BUCKETS as u64) as usize;
    r[p] = (r[p] as u128).saturating_add(v).min(u64::MAX as u128) as u64;
}

// ---------------------------------------------------------------- 0 init_global

/// Accounts: upgrade_authority [s,w], global [w], program_data, system.
/// Args: config_admin, keeper, burner, infra, fallback_after_slots u64, poke_min_slots u64, rent_allowance u64,
///       3 x quote mint (default = empty slot), fee_refund_lamports u64 (0..=abs::MAX_FEE_REFUND_LAMPORTS; intended
///       value abs::DEFAULT_FEE_REFUND_LAMPORTS).
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn init_global(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 4)?;
    let (auth, global, program_data, system) = (&a[0], &a[1], &a[2], &a[3]);
    require!(auth.is_signer, HbError::MissingSignature);
    require!(*system.key == SYSTEM, HbError::WrongProgramId);
    let ua = upgrade_authority(program_id, program_data)?;
    require!(ua == Some(*auth.key), HbError::NotUpgradeAuthority);
    let (pda, bump) = Pubkey::find_program_address(&[SEED_GLOBAL], program_id);
    require!(pda == *global.key, HbError::WrongGlobalAccount);
    require!(global.data_is_empty() && *global.owner == SYSTEM, HbError::AlreadyInitialized);

    let mut r = R::new(args);
    let mut g = Global { version: VERSION, bump, config_admin: r.key()?, keeper: r.key()?, burner: r.key()?, infra: r.key()?, ..Default::default() };
    g.fallback_after_slots = r.u64()?;
    g.poke_min_slots = r.u64()?;
    g.rent_allowance = r.u64()?;
    for q in g.quotes.iter_mut() {
        *q = QuoteEntry { mint: r.key()? };
    }
    g.fee_refund_lamports = r.u64()?;
    require!(r.done(), HbError::InvalidInstruction);
    // the config admin is never the upgrade authority
    require!(g.config_admin != *auth.key && g.config_admin != Pubkey::default(), HbError::SameKeyForBothAuthorities);
    require!(g.burner != Pubkey::default() && g.infra != Pubkey::default() && g.burner != g.infra, HbError::ValueOutOfBounds);
    // four roles, four keys
    check_keeper_role(&g, ua)?;
    check_admin_role(&g)?;
    check_global_values(&g)?;
    g.allow = default_allowlist();

    create_pda(auth, global, GLOBAL_LEN, program_id, &[SEED_GLOBAL, &[bump]])?;
    g.store(&mut global.try_borrow_mut_data()?);
    msg!("hb:init_global");
    Ok(())
}

/// Every value config_admin can set, held to the compiled bounds (ids::abs): rent_allowance inside
/// abs::MIN_RENT_ALLOWANCE..=MAX_RENT_ALLOWANCE, the poke spacing, fallback_after_slots, fee_refund_lamports and the
/// compiled quote mints.
fn check_global_values(g: &Global) -> ProgramResult {
    require!(g.rent_allowance >= abs::MIN_RENT_ALLOWANCE, HbError::LimitBelowFloor);
    require!(g.rent_allowance <= abs::MAX_RENT_ALLOWANCE, HbError::LimitAboveCeiling);
    require!((abs::MIN_FALLBACK_AFTER_SLOTS..=abs::MAX_FALLBACK_AFTER_SLOTS).contains(&g.fallback_after_slots), HbError::ValueOutOfBounds);
    require!(g.poke_min_slots >= abs::MIN_POKE_SPACING_SLOTS, HbError::ValueOutOfBounds);
    require!(g.poke_min_slots <= abs::MAX_POKE_SPACING_SLOTS, HbError::LimitAboveCeiling);
    // the fee refund is bounded by its compiled maximum (0 = off)
    require!(g.fee_refund_lamports <= abs::MAX_FEE_REFUND_LAMPORTS, HbError::LimitAboveCeiling);
    for (j, q) in g.quotes.iter().enumerate() {
        if q.mint == Pubkey::default() {
            continue;
        }
        // a quote mint is listed once, and only a compiled one
        require!(!g.quotes[..j].iter().any(|p| p.mint == q.mint), HbError::QuoteAlreadyListed);
        require!(abs::fallback_min_trade(Some(&q.mint)).is_some(), HbError::QuoteBoundsNotCompiled);
    }
    Ok(())
}

/// The keeper (when set) is none of config_admin, the upgrade authority, the burner, infra.
fn check_keeper_role(g: &Global, upgrade_auth: Option<Pubkey>) -> ProgramResult {
    if g.keeper == Pubkey::default() {
        return Ok(());
    }
    require!(
        g.keeper != g.config_admin && g.keeper != g.burner && g.keeper != g.infra && Some(g.keeper) != upgrade_auth,
        HbError::KeeperRoleConflict
    );
    Ok(())
}

/// config_admin (when set) is neither the keeper, the burner nor infra. (The upgrade authority is checked
/// where it is known: init_global and set_config_admin, SameKeyForBothAuthorities.)
fn check_admin_role(g: &Global) -> ProgramResult {
    if g.config_admin == Pubkey::default() {
        return Ok(());
    }
    require!(
        (g.keeper == Pubkey::default() || g.config_admin != g.keeper) && g.config_admin != g.burner && g.config_admin != g.infra,
        HbError::AdminRoleConflict
    );
    Ok(())
}

/// The allowlist entry a trade names: `ix < MAX_ALLOW` is Global's (config_admin's) entry; `COMPILED_ENTRY_BASE + k`
/// is compiled entry k of `default_allowlist`, which config_admin cannot change or switch off.
fn select_entry(g: &Global, ix: usize) -> Result<AllowEntry, ProgramError> {
    let base = abs::COMPILED_ENTRY_BASE as usize;
    if ix < MAX_ALLOW {
        return Ok(g.allow[ix]);
    }
    require!(ix >= base && ix < base + abs::COMPILED_ENTRIES as usize, HbError::DiscriminatorNotAllowed);
    Ok(default_allowlist()[ix - base])
}

pub fn default_allowlist() -> [AllowEntry; MAX_ALLOW] {
    let curve = |side: u8, disc: [u8; 8], tail_len: u8| AllowEntry {
        active: 1, venue: 0, side, disc, tail_len, tail: [0; 4], idx_user: 8, idx_base_user: 9, idx_quote_user: 10, idx_market: 5,
        idx_market_base: NO_INDEX, idx_market_quote: NO_INDEX, idx_mint: 1, min_accounts: 17,
    };
    let pool = |side: u8, disc: [u8; 8]| AllowEntry {
        active: 1, venue: 1, side, disc, tail_len: 0, tail: [0; 4], idx_user: 1, idx_base_user: 5, idx_quote_user: 6, idx_market: 0,
        idx_market_base: 7, idx_market_quote: 8, idx_mint: 3, min_accounts: 17,
    };
    let mut a = [AllowEntry::default(); MAX_ALLOW];
    a[0] = curve(0, ids::IX_CURVE_BUY_EXACT_QUOTE_IN_V3, 1); // partial_fill = false
    a[1] = curve(1, ids::IX_CURVE_SELL_V3, 0);
    a[2] = pool(0, ids::IX_POOL_BUY_EXACT_QUOTE_IN_V2);
    a[3] = pool(1, ids::IX_POOL_SELL_V2);
    a
}

fn check_allow_entry(e: &AllowEntry) -> ProgramResult {
    if e.active == 0 {
        return Ok(());
    }
    let n = e.min_accounts;
    require!(e.venue <= 1 && e.side <= 1 && e.tail_len <= 4 && n >= 1, HbError::ValueOutOfBounds);
    for i in [e.idx_user, e.idx_base_user, e.idx_quote_user, e.idx_market, e.idx_mint] {
        require!(i < n, HbError::ValueOutOfBounds);
    }
    if e.venue == 1 {
        require!(e.idx_market_base < n && e.idx_market_quote < n, HbError::ValueOutOfBounds);
    }
    // the vault's own slots are distinct positions
    let vs = [e.idx_user, e.idx_base_user, e.idx_quote_user, e.idx_market];
    for i in 0..vs.len() {
        for j in i + 1..vs.len() {
            require!(vs[i] != vs[j], HbError::ValueOutOfBounds);
        }
    }
    // the index map is the compiled one of the venue; config_admin may add a discriminator, not move accounts
    require!(entry_positions_compiled(e), HbError::IndexMapNotCompiled);
    Ok(())
}

/// An entry's indices equal the compiled positions of its venue (ids::CURVE_POS / POOL_POS) and it asks for at
/// least the instruction's own account count. On the curve the market token-account indices are unused (NO_INDEX) or
/// the compiled ones.
fn entry_positions_compiled(e: &AllowEntry) -> bool {
    let p = ids::venue_pos(e.venue);
    let market_vaults = if e.venue == 1 {
        e.idx_market_base == p.market_base && e.idx_market_quote == p.market_quote
    } else {
        (e.idx_market_base == NO_INDEX && e.idx_market_quote == NO_INDEX)
            || (e.idx_market_base == p.market_base && e.idx_market_quote == p.market_quote)
    };
    e.venue <= 1
        && e.idx_user == p.user
        && e.idx_base_user == p.user_base
        && e.idx_quote_user == p.user_quote
        && e.idx_market == p.market
        && e.idx_mint == p.mint
        && market_vaults
        && e.min_accounts >= p.len
}

/// The pump instruction's accounts, at the compiled positions of the coin's venue. Every position but
/// pump's protocol fee recipient (`buyback`, validated by pump against its own admin-set list) is pinned: the vault and
/// its two token accounts, the pinned market and its token accounts, the mint and quote mint, the token programs,
/// System, the venue's global / fee config / event authority, the vault's volume accumulator and the program itself.
/// Anywhere in the list (appended accounts included): no pump / PumpSwap-owned account except the pinned market, the
/// venue's global and the vault's volume accumulator (so no other pool or curve); no token account outside the slots
/// that take one (the two pinned base accounts; the two pinned quote accounts and pump's fee recipient, quote mint only:
/// so no other pool's, coin's or keeper's token account); the vault and its two token accounts once each.
fn check_pump_accounts(c: &Coin, vault: &Pubkey, rest: &[AccountInfo]) -> ProgramResult {
    let p = ids::venue_pos(c.venue);
    require!(rest.len() >= p.len as usize, HbError::NotEnoughAccounts);
    let key = |i: u8| *rest[i as usize].key;
    let program = if c.venue == 0 { PUMP } else { PUMP_AMM };
    // the money slots
    let (market, market_base, market_quote) = if c.venue == 0 {
        (c.curve, ata_address(&c.curve, &c.mint, &TOKEN_2022).0, ata_address(&c.curve, &c.quote_mint, &c.quote_program).0)
    } else {
        (c.pool, c.pool_base, c.pool_quote)
    };
    require!(
        key(p.user) == *vault
            && key(p.user_base) == c.vault_base
            && key(p.user_quote) == c.vault_quote
            && key(p.market) == market
            && key(p.market_base) == market_base
            && key(p.market_quote) == market_quote
            && key(p.mint) == c.mint,
        HbError::AccountIndexMismatch
    );
    // the fixed keys
    let (global, fee_config, event_authority) = if c.venue == 0 {
        (PUMP_GLOBAL, PUMP_FEE_CONFIG, PUMP_EVENT_AUTHORITY)
    } else {
        (AMM_GLOBAL_CONFIG, AMM_FEE_CONFIG, AMM_EVENT_AUTHORITY)
    };
    let (volume_acc, _) = Pubkey::find_program_address(&[SEED_VOLUME_ACC, vault.as_ref()], &program);
    require!(
        key(p.global) == global
            && key(p.fee_config) == fee_config
            && key(p.event_authority) == event_authority
            && key(p.program) == program
            && key(p.system) == SYSTEM
            && key(p.base_token_program) == TOKEN_2022
            && key(p.quote_token_program) == c.quote_program
            && key(p.quote_mint) == c.quote_mint
            && key(p.volume_acc) == volume_acc,
        HbError::WrongFixedAccount
    );
    // the whole list, appended accounts included
    for (i, x) in rest.iter().enumerate() {
        let i8 = i as u8;
        let at_pos = i < p.len as usize;
        // the vault and its token accounts once each, in their own slots (the vault signs as `user` only)
        require!(*x.key != *vault || (at_pos && i8 == p.user), HbError::AccountIndexMismatch);
        require!(x.key != &c.vault_base || (at_pos && i8 == p.user_base), HbError::AccountIndexMismatch);
        require!(x.key != &c.vault_quote || (at_pos && i8 == p.user_quote), HbError::AccountIndexMismatch);
        // pump / PumpSwap accounts: only the pinned market, the venue's global and the vault's volume accumulator
        if *x.owner == PUMP || *x.owner == PUMP_AMM {
            require!(at_pos && (i8 == p.market || i8 == p.global || i8 == p.volume_acc), HbError::ForeignMarketAccount);
        }
        // token accounts: only in the slots that take them, and only of the slot's mint (base: the vault's and the
        // market's base accounts; quote: the vault's, the market's and pump's fee recipient's). Any other token
        // account, appended ones included (another pool's, another coin's, the keeper's), is refused.
        if (*x.owner == SPL_TOKEN || *x.owner == TOKEN_2022) && x.key != &c.mint && x.key != &c.quote_mint {
            let d = x.try_borrow_data()?;
            // an SPL token account is 165 bytes; a Token-2022 one with extensions is longer, account type 2 at 165
            let is_account = d.len() == 165 || (*x.owner == TOKEN_2022 && d.len() > 165 && d[165] == 2);
            if is_account {
                let m = key_at(&d, 0)?;
                let ok = at_pos
                    && if m == c.mint {
                        i8 == p.user_base || i8 == p.market_base
                    } else if m == c.quote_mint {
                        i8 == p.user_quote || i8 == p.market_quote || i8 == p.buyback
                    } else {
                        false
                    };
                require!(ok, HbError::ForeignMarketAccount);
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- 1 set_global (config_admin)

/// Accounts: config_admin [s], global [w], program_data (needed by kind 0 only). Args: kind u8, payload.
///   0 keeper(pubkey; default = no keeper; never config_admin / upgrade authority / burner / infra)
///   3 fallback_after_slots(u64)   4 poke_min_slots(u64)   6 allow entry(index u8, AllowEntry)
///   7 pause_until_ts(u64, unix seconds): a new pause reaches at most 72 h (abs::MAX_PAUSE_SECS)
///     ahead and may start only once a cool-down as long as the last pause has passed since it ended; a running pause
///     may be shortened or lifted (0 / a past time), never extended
///   9 quote fill(index u8, mint): an EMPTY slot only, once; the mint must be compiled
///     (ids::abs::fallback_min_trade) and must not be listed already
///  11 rent_allowance(u64, inside abs::MIN_RENT_ALLOWANCE..=MAX_RENT_ALLOWANCE)
///  12 fee_refund_lamports(u64, inside 0..=abs::MAX_FEE_REFUND_LAMPORTS; 0 switches the refund off)
/// Kinds 1, 2, 5, 8 and 10 are unused and return InvalidInstruction.
/// The config admin cannot change program ids, seeds, the burner, quote mints, a coin's pinned addresses, the
/// compiled allowlist entries or the money checks, and every value it sets stays inside ids::abs. No delay is
/// coded here.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn set_global(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 2)?;
    let (admin, global) = (&a[0], &a[1]);
    let mut g = load_global(program_id, global)?;
    require!(admin.is_signer, HbError::MissingSignature);
    require!(*admin.key == g.config_admin, HbError::NotAdmin);
    let mut r = R::new(args);
    match r.u8()? {
        0 => {
            g.keeper = r.key()?;
            let program_data = a.get(2).ok_or(HbError::NotEnoughAccounts)?;
            check_keeper_role(&g, upgrade_authority(program_id, program_data)?)?;
        }
        3 => g.fallback_after_slots = r.u64()?,
        4 => g.poke_min_slots = r.u64()?,
        6 => {
            let i = r.u8()? as usize;
            require!(i < MAX_ALLOW, HbError::ValueOutOfBounds);
            let e = r.allow()?;
            check_allow_entry(&e)?;
            g.allow[i] = e;
        }
        11 => g.rent_allowance = r.u64()?,
        12 => g.fee_refund_lamports = r.u64()?,
        9 => {
            // fill an empty quote slot, once. The mint must be compiled (check_global_values:
            // QuoteBoundsNotCompiled) and must not be listed already; a filled slot's mint never changes.
            let i = r.u8()? as usize;
            require!(i < MAX_QUOTES, HbError::ValueOutOfBounds);
            let m = r.key()?;
            require!(g.quotes[i].mint == Pubkey::default(), HbError::QuoteSlotNotEmpty);
            require!(m != Pubkey::default(), HbError::ValueOutOfBounds);
            require!(g.quote(&m).is_none(), HbError::QuoteAlreadyListed);
            g.quotes[i] = QuoteEntry { mint: m };
        }
        7 => {
            // every pause time is unix seconds of the cluster clock, so "72 h" is 72 h of wall time
            let until = r.u64()?;
            let now = now_ts(&Clock::get()?);
            require!(until <= now.saturating_add(abs::MAX_PAUSE_SECS), HbError::PauseTooLong);
            let running = now < g.pause_until_ts;
            if until <= now {
                // lift: a running pause ends now (its length, and so the next cool-down, is what it really lasted)
                if running {
                    g.pause_until_ts = now;
                }
            } else if running {
                // shorten only; renewing before expiry would make an endless pause
                require!(until <= g.pause_until_ts, HbError::PauseExtensionRefused);
                g.pause_until_ts = until;
            } else {
                // a new pause waits as long as the last one lasted, counted from its end
                let last_len = g.pause_until_ts.saturating_sub(g.pause_start_ts);
                require!(now >= g.pause_until_ts.saturating_add(last_len), HbError::PauseCooldown);
                // the last pause is over; its length joins the closed total (paused_secs)
                g.paused_secs_closed = g.paused_secs_closed.saturating_add(last_len);
                g.pause_start_ts = now;
                g.pause_until_ts = until;
            }
        }
        _ => return Err(HbError::InvalidInstruction.into()),
    }
    require!(r.done(), HbError::InvalidInstruction);
    check_global_values(&g)?;
    g.store(&mut global.try_borrow_mut_data()?);
    msg!("hb:set_global");
    Ok(())
}

// ---------------------------------------------------------------- 9 set_config_admin (upgrade authority)

/// Accounts: signer [s], global [w], program_data. Args: new config_admin.
/// While the program is upgradeable, only the upgrade authority signs (the config admin cannot replace itself), and
/// the new key is neither the authority nor the default key. Once the program is final (no upgrade
/// authority), the config admin itself signs: it may hand over to another key or renounce (default key = no admin,
/// set_global closed for good). Either way the new key is not the keeper, the burner or infra.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn set_config_admin(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 3)?;
    let (auth, global, program_data) = (&a[0], &a[1], &a[2]);
    require!(auth.is_signer, HbError::MissingSignature);
    let ua = upgrade_authority(program_id, program_data)?;
    let mut g = load_global(program_id, global)?;
    let mut r = R::new(args);
    let k = r.key()?;
    require!(r.done(), HbError::InvalidInstruction);
    match ua {
        Some(u) => {
            require!(*auth.key == u, HbError::NotUpgradeAuthority);
            require!(k != u && k != Pubkey::default(), HbError::SameKeyForBothAuthorities);
        }
        None => {
            require!(g.config_admin != Pubkey::default() && *auth.key == g.config_admin, HbError::NotAdmin);
        }
    }
    g.config_admin = k;
    check_admin_role(&g)?;
    g.store(&mut global.try_borrow_mut_data()?);
    msg!("hb:set_config_admin");
    Ok(())
}

// ---------------------------------------------------------------- 2 register_coin (anyone)

/// Accounts: payer [s,w], global, coin [w], vault [w], mint, bonding_curve, sharing_config, quote_mint,
///           vault_base [w], vault_quote [w], system, token_2022, quote_token_program, ata_program,
///           14.. the account of every shareholder other than the vault and Global.burner, any order
///           (own launch: the creator; outside 95 %: the other holders of the 5 %; outside 100 %: none). Read-only.
/// Such a shareholder must be payable by pump's distribution (check_payable), so a coin whose vault could not be
/// paid is not registered.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn register_coin(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    register_inner(program_id, accounts, None)
}

/// pump-fees' distribute_creator_fees pays every shareholder in one instruction and fails for
/// all of them on one it cannot pay (6052 for an executable account, PrivilegeEscalation for a reserved account key),
/// and the split cannot be repaired once the sharing admin is revoked (6009). The shareholder `k` is refused when it is
/// executable, owned by the sysvar owner or the native loader, or one of the runtime's reserved account keys
/// (ids::RESERVED_KEYS, refused whether an account exists there or not). Anything else pump pays (measured: wallets,
/// System-owned PDAs, addresses that do not exist yet, token accounts, accounts of other programs and of hb_vault), so
/// refusing it would only freeze the fees pump does pay into the vault: it is accepted. Registration only; trade, burn
/// and wrap never read it.
fn check_payable(extra: &[AccountInfo], k: &Pubkey) -> ProgramResult {
    let acc = extra.iter().find(|x| x.key == k).ok_or(HbError::ShareholderAccountMissing)?;
    require!(
        !acc.executable && *acc.owner != SYSVAR_OWNER && *acc.owner != NATIVE_LOADER && !RESERVED_KEYS.contains(k),
        HbError::ShareholderUnpayable
    );
    Ok(())
}

/// A legacy registration's terms: the split stored in Coin and the old keyed wallet the mint's fee share pays.
#[derive(Clone, Copy)]
struct LegacyTerms {
    platform_bps: u16,
    infra_bps: u16,
    wallet: Pubkey,
}

/// Shared by register_coin and register_legacy. Both read pump: the curve's creator is the
/// mint's sharing config, the sharing config is pump-fees' PDA of the mint, active, admin-revoked. A new coin's
/// shareholders are {vault 7 500, burner 2 000, one creator address 500} in any order, or an
/// outside coin's {vault 9 500, others} / {vault 10 000}. A legacy coin's shareholders name the legacy wallet (bps > 0),
/// never this coin's vault, and the stored split charges neither the platform nor infra when it already holds a share.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn register_inner(program_id: &Pubkey, accounts: &[AccountInfo], legacy: Option<LegacyTerms>) -> ProgramResult {
    let a = accs(accounts, 14)?;
    let (payer, global, coin, vault, mint, curve, sharing, quote_mint) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5], &a[6], &a[7]);
    let (vault_base, vault_quote, system, t22, quote_prog, ata_prog) = (&a[8], &a[9], &a[10], &a[11], &a[12], &a[13]);
    require!(payer.is_signer, HbError::MissingSignature);
    let g = load_global(program_id, global)?;
    // a classic SPL-Token coin (pump create v1) is refused by name; trade, burn and the compiled pump
    // positions (ids::CURVE_POS / POOL_POS: base token program = Token-2022) handle Token-2022 coins only
    require!(*mint.owner != SPL_TOKEN, HbError::SplTokenCoinNotSupported);
    require!(*mint.owner == TOKEN_2022 && *t22.key == TOKEN_2022, HbError::MintNotToken2022);

    // the curve: pump's PDA for this mint, creator = the sharing config, not mayhem / cashback
    let (curve_pda, _) = Pubkey::find_program_address(&[b"bonding-curve", mint.key.as_ref()], &PUMP);
    require!(curve_pda == *curve.key && *curve.owner == PUMP, HbError::WrongCurve);
    let (curve_quote, curve_spot) = {
        let cd = curve.try_borrow_data()?;
        require!(cd.len() >= curve_layout::MIN_LEN && cd[0..8] == DISC_BONDING_CURVE, HbError::WrongCurve);
        // legacy coins too. A coin without a sharing config pays its creator directly, through pump's
        // creator vault, which only the creator's signature collects: such a coin is refused here.
        require!(key_at(&cd, curve_layout::CREATOR)? == *sharing.key, HbError::CreatorNotSharingConfig);
        require!(cd[curve_layout::IS_MAYHEM] == 0 && cd[curve_layout::IS_CASHBACK] == 0, HbError::UnsupportedCoin);
        // the fallback's reference is seeded at the curve's spot (virtual reserves); 0 on an empty curve
        let (vq, vt) = (u64_at(&cd, curve_layout::VIRTUAL_QUOTE_RESERVES)?, u64_at(&cd, curve_layout::VIRTUAL_TOKEN_RESERVES)?);
        (key_at(&cd, curve_layout::QUOTE_MINT)?, if vq > 0 && vt > 0 { price_q64(vq, vt)? } else { 0 })
    };

    // the quote: SOL, or a token on Global's list
    let quote_is_sol = curve_quote == Pubkey::default() || curve_quote == WSOL;
    if quote_is_sol {
        require!(*quote_mint.key == WSOL && *quote_prog.key == SPL_TOKEN, HbError::QuoteNotAllowed);
    } else {
        require!(*quote_mint.key == curve_quote && g.quote(&curve_quote).is_some(), HbError::QuoteNotAllowed);
        require!((*quote_prog.key == SPL_TOKEN || *quote_prog.key == TOKEN_2022) && quote_mint.owner == quote_prog.key, HbError::QuoteNotAllowed);
    }

    // the vault and the coin state
    let (vault_pda, vault_bump) = Pubkey::find_program_address(&[SEED_VAULT, mint.key.as_ref()], program_id);
    require!(vault_pda == *vault.key, HbError::WrongVaultAccount);
    require!(*vault.owner == SYSTEM && vault.data_is_empty(), HbError::VaultNotSystemOwned);
    let (coin_pda, coin_bump) = Pubkey::find_program_address(&[SEED_COIN, mint.key.as_ref()], program_id);
    require!(coin_pda == *coin.key, HbError::WrongCoinAccount);
    require!(coin.data_is_empty() && *coin.owner == SYSTEM, HbError::AlreadyInitialized);

    // the sharing config: pump-fees PDA of the mint, active, admin revoked
    let creator = {
        let (sh_pda, _) = Pubkey::find_program_address(&[b"sharing-config", mint.key.as_ref()], &PUMP_FEES);
        require!(sh_pda == *sharing.key && *sharing.owner == PUMP_FEES, HbError::WrongSharingConfig);
        use crate::ids::sharing_layout as S;
        let sd = sharing.try_borrow_data()?;
        require!(sd.len() >= S::SHAREHOLDERS && sd[0..8] == DISC_SHARING_CONFIG, HbError::WrongSharingConfig);
        require!(key_at(&sd, S::MINT)? == *mint.key, HbError::WrongSharingConfig);
        require!(sd[S::STATUS] == S::STATUS_ACTIVE, HbError::SharingConfigNotActive);
        require!(sd[S::ADMIN_REVOKED] == 1, HbError::SharingAdminNotRevoked);
        let n = u32::from_le_bytes(sd[S::SHAREHOLDERS_LEN..S::SHAREHOLDERS].try_into().unwrap()) as usize;
        match legacy {
            None => {
                // Three accepted forms; only the vault's own share decides which:
                // - a coin launched into the program: exactly {vault 7 500, burner 2 000, one creator 500}, in
                //   any order. The creator is any one key but the vault, the burner and the default key; a key listed
                //   twice (the vault or the burner as the creator included) is refused.
                // - outside 95 %: the vault holds exactly 9 500 bps, listed once; any other shareholders.
                // - outside 100 % (old form): the vault is the sole shareholder with 10 000 bps.
                // pump pays every shareholder in one instruction, so every shareholder but
                // the vault and the burner must be payable by pump; its account is passed from index 14 on.
                require!(n >= 1 && sd.len() >= S::SHAREHOLDERS + n * S::SHAREHOLDER_SIZE, HbError::SharesMismatch);
                let (mut vault_bps, mut vault_seen, mut burner_seen, mut burner_bps) = (0u16, 0u32, 0u32, 0u16);
                let (mut creator, mut creator_bps, mut others) = (Pubkey::default(), 0u16, 0u32);
                for i in 0..n {
                    let o = S::SHAREHOLDERS + i * S::SHAREHOLDER_SIZE;
                    let k = key_at(&sd, o)?;
                    let bps = u16::from_le_bytes(sd[o + 32..o + 34].try_into().unwrap());
                    if k == vault_pda {
                        vault_seen += 1;
                        vault_bps = bps;
                    } else if k == g.burner {
                        burner_seen += 1;
                        burner_bps = bps;
                    } else {
                        require!(k != Pubkey::default(), HbError::SharesMismatch);
                        check_payable(accounts.get(14..).unwrap_or(&[]), &k)?;
                        if others == 0 {
                            (creator, creator_bps) = (k, bps);
                        }
                        others += 1;
                    }
                }
                require!(vault_seen == 1, HbError::SharesMismatch);
                match vault_bps {
                    VAULT_SHARE_BPS => {
                        require!(
                            n == 3 && burner_seen == 1 && burner_bps == PLATFORM_SHARE_BPS && others == 1 && creator_bps == CREATOR_SHARE_BPS,
                            HbError::SharesMismatch
                        );
                        (creator, VAULT_SHARE_BPS)
                    }
                    OUTSIDE_VAULT_SHARE_BPS => (Pubkey::default(), OUTSIDE_VAULT_SHARE_BPS),
                    OUTSIDE_SOLE_SHARE_BPS => {
                        require!(n == 1, HbError::SharesMismatch);
                        (Pubkey::default(), OUTSIDE_SOLE_SHARE_BPS)
                    }
                    _ => return Err(HbError::SharesMismatch.into()),
                }
            }
            Some(t) => {
                // the legacy wallet is a shareholder of THIS mint; the vault is not (a coin launched
                // into the program is registered with register_coin, so config_admin cannot pre-empt it); the split
                // does not charge the platform / infra a second time
                require!(n >= 1 && sd.len() >= S::SHAREHOLDERS + n * S::SHAREHOLDER_SIZE, HbError::WrongSharingConfig);
                let (mut seen_wallet, mut burner_holds, mut infra_holds) = (false, false, false);
                for i in 0..n {
                    let o = S::SHAREHOLDERS + i * S::SHAREHOLDER_SIZE;
                    let k = key_at(&sd, o)?;
                    let bps = u16::from_le_bytes(sd[o + 32..o + 34].try_into().unwrap());
                    require!(k != vault_pda, HbError::VaultIsShareholder);
                    if k == t.wallet && bps > 0 {
                        seen_wallet = true;
                    }
                    if k == g.burner && bps > 0 {
                        burner_holds = true;
                    }
                    if k == g.infra && bps > 0 {
                        infra_holds = true;
                    }
                }
                require!(seen_wallet, HbError::LegacyWalletNotShareholder);
                require!(!(burner_holds && t.platform_bps > 0) && !(infra_holds && t.infra_bps > 0), HbError::LegacyShareTwice);
                (Pubkey::default(), 0)
            }
        }
    };
    let (creator, vault_share_bps) = creator;

    let (vb, _) = ata_address(&vault_pda, mint.key, &TOKEN_2022);
    require!(vb == *vault_base.key, HbError::WrongVaultBaseAccount);
    let (vq, _) = ata_address(&vault_pda, quote_mint.key, quote_prog.key);
    require!(vq == *vault_quote.key, HbError::WrongVaultQuoteAccount);

    let clock = Clock::get()?;

    // create: coin state, the vault's token accounts (base now; a paired coin's quote now, wSOL at migration),
    // and top the vault up to rent + the compiled reserve so distributions never meet an empty account
    create_pda(payer, coin, COIN_LEN, program_id, &[SEED_COIN, mint.key.as_ref(), &[coin_bump]])?;
    create_ata_idempotent(payer, vault_base, vault, mint, system, t22, ata_prog)?;
    if !quote_is_sol {
        create_ata_idempotent(payer, vault_quote, vault, quote_mint, system, quote_prog, ata_prog)?;
    }
    // a paired coin's vault receives no lamports from distributions (they pay the token), yet pays pump's volume
    // accumulator rent (2 x 682 375 lamports, curve and pool) in lamports: it is funded for that too
    let need = rent_exempt(0)?.saturating_add(abs::RESERVE_LAMPORTS).saturating_add(if quote_is_sol { 0 } else { g.rent_allowance });
    if vault.lamports() < need {
        system_transfer(payer, vault, need - vault.lamports(), &[])?;
    }

    let c = Coin {
        version: VERSION, bump: coin_bump, vault_bump, venue: 0, quote_is_sol: quote_is_sol as u8,
        mint: *mint.key, quote_mint: *quote_mint.key, quote_program: *quote_prog.key, curve: *curve.key,
        pool: Pubkey::default(), pool_base: Pubkey::default(), pool_quote: Pubkey::default(), vault_base: vb, vault_quote: vq, pool_sigma: 0, pool_lp_supply: 0,
        creator, total_buy_quote: 0, total_buy_base: 0, total_sell_base: 0, total_sell_quote: 0, total_burned: 0, total_rent_paid: 0,
        trades: 0, last_trade_slot: 0,
        // the fallback's clock starts here, skipping pause time from now on
        last_keeper_slot: clock.slot, last_keeper_ts: now_ts(&clock), keeper_paused_secs: paused_secs(&g, now_ts(&clock)),
        last_poke_slot: clock.slot, poke_count: 0, last_seen_rq: 0, last_seen_rb: 0,
        // the fallback's reference is seeded at the curve spot, no samples yet (seed_reference)
        ema_price_q64: curve_spot, ref_last_q64: curve_spot, ref_prev1_q64: 0, ref_prev2_q64: 0, policy: [0; POLICY_LEN],
        legacy: legacy.is_some() as u8, legacy_platform_bps: legacy.map(|l| l.platform_bps).unwrap_or(0),
        legacy_infra_bps: legacy.map(|l| l.infra_bps).unwrap_or(0),
        legacy_wallet: legacy.map(|l| l.wallet).unwrap_or_default(),
        win_index: 0, win_fb: [0; WINDOW_N], vault_share_bps,
        last_refund_slot: 0, total_fee_refunded: 0, fee_refunds: 0,
    };
    c.store(&mut coin.try_borrow_mut_data()?);
    msg!("hb:register_coin {} sol={} legacy={} creator={} vault_bps={}", mint.key, quote_is_sol, legacy.is_some(), creator, vault_share_bps);
    Ok(())
}

// ---------------------------------------------------------------- 10 register_legacy (config_admin + the wallet)

/// Accounts: config_admin [s], then the 14 accounts of register_coin (slot 6 = the mint's sharing config, as there),
/// then 15 the legacy wallet [s] (the old keyed wallet the mint's fee share pays), 16 its marker [w]
/// (PDA ["legacy", wallet]). Args: platform_bps u16, infra_bps u16 (each under its compiled-in maximum).
/// The wallet signs (its owner binds it to this coin), is a System account and a shareholder
/// of this mint's sharing config, and gets one marker, so it belongs to exactly one coin; a second registration of
/// the same wallet fails with AlreadyInitialized. Register and assign the wallet in one transaction: once assigned to
/// hb_vault it can no longer sign. The coin then trades under the same rules as any other; its fees reach the vault
/// through deposit_legacy / sweep_legacy, which apply the stored split.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn register_legacy(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 17)?;
    let g = load_global(program_id, &a[2])?;
    require!(a[0].is_signer, HbError::MissingSignature);
    require!(*a[0].key == g.config_admin, HbError::NotAdmin);
    let mut r = R::new(args);
    let (p, i) = (r.u16()?, r.u16()?);
    require!(r.done(), HbError::InvalidInstruction);
    require!(p <= abs::MAX_LEGACY_PLATFORM_BPS && i <= abs::MAX_LEGACY_INFRA_BPS, HbError::ValueOutOfBounds);
    let (wallet, marker) = (&a[15], &a[16]);
    require!(wallet.is_signer, HbError::MissingSignature);
    require!(
        *wallet.key != Pubkey::default() && *wallet.key != g.burner && *wallet.key != g.infra
            && *wallet.owner == SYSTEM && wallet.data_is_empty(),
        HbError::WrongLegacyWallet
    );
    let mint = *a[5].key;
    register_inner(program_id, &a[1..15], Some(LegacyTerms { platform_bps: p, infra_bps: i, wallet: *wallet.key }))?;
    // the marker: one wallet, one coin
    let (mpda, mbump) = Pubkey::find_program_address(&[SEED_LEGACY, wallet.key.as_ref()], program_id);
    require!(mpda == *marker.key, HbError::LegacyMarkerMismatch);
    require!(marker.data_is_empty() && *marker.owner == SYSTEM, HbError::AlreadyInitialized);
    create_pda(&a[1], marker, LEGACY_LEN, program_id, &[SEED_LEGACY, wallet.key.as_ref(), &[mbump]])?;
    LegacyMarker { version: VERSION, bump: mbump, mint, wallet: *wallet.key }.store(&mut marker.try_borrow_mut_data()?);
    msg!("hb:register_legacy wallet={}", wallet.key);
    Ok(())
}

/// The stored split of a legacy coin: (platform, infra, vault) of `amount`.
fn legacy_split(c: &Coin, amount: u64) -> (u64, u64, u64) {
    let p = (amount as u128 * c.legacy_platform_bps as u128 / BPS) as u64;
    let i = (amount as u128 * c.legacy_infra_bps as u128 / BPS) as u64;
    (p, i, amount - p - i)
}

fn check_payouts(g: &Global, platform: &AccountInfo, infra: &AccountInfo) -> ProgramResult {
    require!(*platform.key == g.burner && *infra.key == g.infra, HbError::WrongPayoutAccount);
    Ok(())
}

// ---------------------------------------------------------------- 11 deposit_legacy (anyone)

/// Accounts: payer [s,w], global, coin, vault [w], platform [w] (= Global.burner), infra [w] (= Global.infra), system.
/// Args: amount u64. The payer's lamports go out in the coin's stored split; the vault gets the rest.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn deposit_legacy(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 7)?;
    let (payer, global, coin, vault, platform, infra, system) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5], &a[6]);
    require!(payer.is_signer, HbError::MissingSignature);
    require!(*system.key == SYSTEM, HbError::WrongProgramId);
    let g = load_global(program_id, global)?;
    let c = load_coin(program_id, coin)?;
    require!(c.legacy == 1, HbError::NotLegacy);
    check_vault(program_id, &c, vault)?;
    check_payouts(&g, platform, infra)?;
    let mut r = R::new(args);
    let amount = r.u64()?;
    require!(r.done(), HbError::InvalidInstruction);
    require!(amount > 0, HbError::ZeroAmount);
    let (p, i, v) = legacy_split(&c, amount);
    if p > 0 { system_transfer(payer, platform, p, &[])?; }
    if i > 0 { system_transfer(payer, infra, i, &[])?; }
    system_transfer(payer, vault, v, &[])?;
    msg!("hb:deposit_legacy vault={} platform={} infra={}", v, p, i);
    Ok(())
}

/// The marker PDA ["legacy", wallet] exists, is hb_vault's, and binds the wallet to `mint`.
fn check_legacy_marker(program_id: &Pubkey, marker: &AccountInfo, wallet: &Pubkey, mint: &Pubkey) -> ProgramResult {
    require!(marker.owner == program_id, HbError::LegacyMarkerMismatch);
    let m = LegacyMarker::load(&marker.try_borrow_data()?)?;
    let pda = Pubkey::create_program_address(&[SEED_LEGACY, wallet.as_ref(), &[m.bump]], program_id).map_err(|_| HbError::LegacyMarkerMismatch)?;
    require!(pda == *marker.key && m.wallet == *wallet && m.mint == *mint, HbError::LegacyMarkerMismatch);
    Ok(())
}

// ---------------------------------------------------------------- 12 sweep_legacy (anyone)

/// Accounts: caller [s], global, coin, legacy_wallet [w], vault [w], platform [w], infra [w], marker (PDA
/// ["legacy", wallet], written by register_legacy).
/// The old keyed wallet, once its owner signed System `assign` to hb_vault, is a program-owned account with no data:
/// its lamports above the rent minimum go out in the stored split. No destination is taken from the caller: the
/// marker names the one mint whose vault the wallet pays.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn sweep_legacy(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let a = accs(accounts, 8)?;
    let (caller, global, coin, wallet, vault, platform, infra, marker) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5], &a[6], &a[7]);
    require!(caller.is_signer, HbError::MissingSignature);
    let g = load_global(program_id, global)?;
    let c = load_coin(program_id, coin)?;
    require!(c.legacy == 1, HbError::NotLegacy);
    require!(*wallet.key == c.legacy_wallet && wallet.owner == program_id && wallet.data_is_empty(), HbError::WrongLegacyWallet);
    check_legacy_marker(program_id, marker, wallet.key, &c.mint)?;
    check_vault(program_id, &c, vault)?;
    check_payouts(&g, platform, infra)?;
    let floor = rent_exempt(0)?;
    let amount = wallet.lamports().saturating_sub(floor);
    require!(amount > 0, HbError::ZeroAmount);
    let (p, i, v) = legacy_split(&c, amount);
    **wallet.try_borrow_mut_lamports()? -= amount;
    **platform.try_borrow_mut_lamports()? += p;
    **infra.try_borrow_mut_lamports()? += i;
    **vault.try_borrow_mut_lamports()? += v;
    msg!("hb:sweep_legacy vault={} platform={} infra={}", v, p, i);
    Ok(())
}

// ---------------------------------------------------------------- 6 migrate_venue (anyone)

/// Accounts: payer [s,w], global, coin [w], vault, curve, pool, pool_base, pool_quote, quote_mint, vault_quote [w],
///           system, quote_token_program, ata_program. When the payer is the keeper and the vault is passed [w],
///           the switch carries the fee refund (with the instructions sysvar as a 14th, last account).
/// Pins the canonical pool and its two token accounts in Coin; nothing changes them later. Also pins the pool's sigma
/// (virtual quote + protocol fees + creator fees) with its LP supply, best effort: an
/// unparseable value leaves the pin empty and never refuses the switch.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn migrate_venue(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let a = accs(accounts, 13)?;
    let (payer, global, coin, vault, curve, pool, pool_base, pool_quote) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5], &a[6], &a[7]);
    let (quote_mint, vault_quote, system, quote_prog, ata_prog) = (&a[8], &a[9], &a[10], &a[11], &a[12]);
    require!(payer.is_signer, HbError::MissingSignature);
    let g = load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    check_vault(program_id, &c, vault)?;
    require!(c.venue == 0, HbError::WrongVenue);
    require!(*curve.key == c.curve && *curve.owner == PUMP, HbError::WrongCurve);
    {
        let cd = curve.try_borrow_data()?;
        require!(cd.len() >= curve_layout::MIN_LEN && cd[0..8] == DISC_BONDING_CURVE, HbError::WrongCurve);
        require!(cd[curve_layout::COMPLETE] == 1, HbError::CurveNotComplete);
    }
    // the canonical pool pump's migration creates: index 0 under pump's pool-authority PDA of the mint
    let (pool_auth, _) = Pubkey::find_program_address(&[b"pool-authority", c.mint.as_ref()], &PUMP);
    let (pool_pda, _) = Pubkey::find_program_address(&[b"pool", &[0, 0], pool_auth.as_ref(), c.mint.as_ref(), c.quote_mint.as_ref()], &PUMP_AMM);
    require!(pool_pda == *pool.key && *pool.owner == PUMP_AMM, HbError::WrongMarketAccount);
    let (pb, pq, (pv, plp)) = {
        let pd = pool.try_borrow_data()?;
        require!(pd.len() >= pool_layout::MIN_LEN && pd[0..8] == DISC_POOL, HbError::WrongMarketAccount);
        require!(key_at(&pd, pool_layout::BASE_MINT)? == c.mint && key_at(&pd, pool_layout::QUOTE_MINT)? == c.quote_mint, HbError::WrongMarketAccount);
        // pin sigma = v + protocol fees + creator fees, which a fee sweep does not change; sigma is >= 0 on every pump
        // pool. Sigma is pinned per LP unit (LP deposits and withdrawals scale it), so the supply is pinned too.
        // Best effort: only poke and the fallback read the pin; the keeper's pool trades read no pool state. When sigma
        // or the LP supply does not parse (pool shorter than 287 bytes, sigma < 0 or > u64, LP supply 0: a pump admin
        // change or a layout move), the venue still switches and the pin is left empty (pool_lp_supply 0): poke and the
        // fallback refuse 7087 until recentre_pool (anyone, the value read from the pool) or repin_pool sets it, while
        // the keeper can trade the graduated coin.
        let pin = match pool_virtual_and_sigma(&pd) {
            Ok((_, sigma, lp)) if sigma >= 0 && sigma <= u64::MAX as i128 && lp > 0 => (sigma as u64, lp),
            _ => (0, 0),
        };
        (key_at(&pd, pool_layout::POOL_BASE_TOKEN_ACCOUNT)?, key_at(&pd, pool_layout::POOL_QUOTE_TOKEN_ACCOUNT)?, pin)
    };
    require!(pb == *pool_base.key && pq == *pool_quote.key, HbError::WrongMarketVaultAccount);
    // both must be real token accounts of the right mints, owned by the pool
    for (acc, m) in [(pool_base, &c.mint), (pool_quote, &c.quote_mint)] {
        require!(*acc.owner == SPL_TOKEN || *acc.owner == TOKEN_2022, HbError::WrongMarketVaultAccount);
        let d = acc.try_borrow_data()?;
        require!(d.len() >= 165 && key_at(&d, 0)? == *m && key_at(&d, 32)? == *pool.key, HbError::WrongMarketVaultAccount);
    }
    require!(*quote_mint.key == c.quote_mint && *quote_prog.key == c.quote_program, HbError::QuoteNotAllowed);
    require!(*vault_quote.key == c.vault_quote, HbError::WrongVaultQuoteAccount);
    create_ata_idempotent(payer, vault_quote, vault, quote_mint, system, quote_prog, ata_prog)?;
    c.venue = 1;
    c.pool = *pool.key;
    c.pool_base = pb;
    c.pool_quote = pq;
    c.pool_sigma = pv;
    c.pool_lp_supply = plp;
    // the curve's EMA does not carry into the pool: the fallback's reference is reset to the pool's spot and waits
    // for MIN_REF_SAMPLES fresh pool samples. Keeper trades on the pool need no sample.
    let spot = match reserves(&c, pool, pool_base, pool_quote) {
        Ok((rq, rb)) if rq > 0 && rb > 0 => price_q64(rq, rb)?,
        _ => 0,
    };
    let clock = Clock::get()?;
    let slot = clock.slot;
    seed_reference(&mut c, spot, slot);
    msg!("hb:migrate_venue pool={}", pool.key);
    // the keeper's fee refund when the keeper pays for the switch (vault passed [w]); anyone else: no refund
    fee_refund(program_id, &g, &mut c, coin, payer, vault, Some(system), trailing_ixs_sysvar(a), slot, now_ts(&clock))?;
    c.store(&mut coin.try_borrow_mut_data()?);
    Ok(())
}

// ---------------------------------------------------------------- 13 repin_pool (upgrade authority)

/// Accounts: upgrade_authority [s], global, coin [w], pool (the pinned one), program_data. No arguments.
/// Re-reads sigma and the LP supply from the coin's pinned pool and stores them. For pump's admin changing a pool's
/// virtual quote (`set_virtual_quote_reserves`), which no sweep or trade does. The value is read, never supplied.
/// The upgrade authority only (it can replace the code anyway): config_admin cannot re-pin, so a moved pump field
/// stays refused for it. A program without an upgrade authority cannot re-pin.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn repin_pool(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let a = accs(accounts, 5)?;
    let (auth, global, coin, pool, program_data) = (&a[0], &a[1], &a[2], &a[3], &a[4]);
    require!(auth.is_signer, HbError::MissingSignature);
    let ua = upgrade_authority(program_id, program_data)?;
    require!(ua == Some(*auth.key), HbError::NotUpgradeAuthority);
    load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    require!(c.venue == 1, HbError::WrongVenue);
    require!(*pool.key == c.pool && *pool.owner == PUMP_AMM, HbError::WrongMarketAccount);
    let sigma = {
        let pd = pool.try_borrow_data()?;
        require!(pd.len() >= pool_layout::MIN_LEN && pd[0..8] == DISC_POOL, HbError::WrongMarketAccount);
        require!(key_at(&pd, pool_layout::BASE_MINT)? == c.mint && key_at(&pd, pool_layout::QUOTE_MINT)? == c.quote_mint, HbError::WrongMarketAccount);
        require!(key_at(&pd, pool_layout::POOL_BASE_TOKEN_ACCOUNT)? == c.pool_base && key_at(&pd, pool_layout::POOL_QUOTE_TOKEN_ACCOUNT)? == c.pool_quote, HbError::WrongMarketVaultAccount);
        let (_, sigma, lp) = pool_virtual_and_sigma(&pd)?;
        require!(sigma >= 0 && sigma <= u64::MAX as i128, HbError::PoolSigmaMismatch);
        require!(lp > 0, HbError::PoolLpSupplyZero);
        (sigma as u64, lp)
    };
    msg!("hb:repin_pool sigma {} lp {} -> sigma {} lp {}", c.pool_sigma, c.pool_lp_supply, sigma.0, sigma.1);
    c.pool_sigma = sigma.0;
    c.pool_lp_supply = sigma.1;
    c.store(&mut coin.try_borrow_mut_data()?);
    Ok(())
}

// ---------------------------------------------------------------- 14 recentre_pool (anyone)

/// Accounts: global, coin [w], pool (the pinned one). No arguments, no signer needed.
/// PumpSwap's permissionless LP deposit / withdraw round sigma by up to a unit per operation, so a pool's sigma drifts
/// from the pin over many operations (a pool with a small sigma could leave abs::POOL_SIGMA_TOL_* and stop poke and
/// the fallback, 7083). This re-reads sigma and the LP supply and stores them when the live sigma lies within
/// abs::RECENTRE_BAND_BPS (1 %) of the pin scaled by the LP supply: rounding drift is absorbed by anyone, while a
/// moved pump field or an admin change of the pool is refused (RecentreOutOfBand) while the keeper is alive.
/// The band does not apply
/// - when no pin is stored (pool_lp_supply 0: migrate_venue could not parse the pool): the first parseable value is
///   pinned, as migrate_venue would have;
/// - when the fallback is open (the keeper silent past fallback_after_slots, fallback_open): with no keeper to
///   recentre, many small LP operations could otherwise move sigma past the band and keep poke and the fallback
///   stopped. Any parseable sigma >= 0 with LP supply > 0 is pinned then. The pool's key, owner, discriminator, mints
///   and token-account keys must still match Coin (a moved layout fails there), and the fallback keeps its own
///   compiled band, slip, impact, 1 % per buy and 5 % a day.
/// The value is read, never supplied; the keeper's trades do not read the pin.
#[inline(never)]
fn recentre_pool(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let a = accs(accounts, 3)?;
    let (global, coin, pool) = (&a[0], &a[1], &a[2]);
    let g = load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    require!(c.venue == 1, HbError::WrongVenue);
    require!(*pool.key == c.pool && *pool.owner == PUMP_AMM, HbError::WrongMarketAccount);
    let (sigma, lp) = {
        let pd = pool.try_borrow_data()?;
        require!(pd.len() >= pool_layout::MIN_LEN && pd[0..8] == DISC_POOL, HbError::WrongMarketAccount);
        require!(key_at(&pd, pool_layout::BASE_MINT)? == c.mint && key_at(&pd, pool_layout::QUOTE_MINT)? == c.quote_mint, HbError::WrongMarketAccount);
        require!(key_at(&pd, pool_layout::POOL_BASE_TOKEN_ACCOUNT)? == c.pool_base && key_at(&pd, pool_layout::POOL_QUOTE_TOKEN_ACCOUNT)? == c.pool_quote, HbError::WrongMarketVaultAccount);
        let (_, sigma, lp) = pool_virtual_and_sigma(&pd)?;
        require!(sigma >= 0 && sigma <= u64::MAX as i128, HbError::PoolSigmaMismatch);
        require!(lp > 0, HbError::PoolLpSupplyZero);
        (sigma, lp)
    };
    if c.pool_lp_supply > 0 {
        let expect = (c.pool_sigma as u128).checked_mul(lp as u128).ok_or(HbError::MathOverflow)? / c.pool_lp_supply as u128;
        let expect = i128::try_from(expect).map_err(|_| HbError::MathOverflow)?;
        let band = expect / BPS as i128 * abs::RECENTRE_BAND_BPS as i128;
        let diff = sigma.checked_sub(expect).ok_or(HbError::MathOverflow)?;
        if diff.unsigned_abs() > band as u128 {
            let clock = Clock::get()?;
            require!(fallback_open(&g, &c, clock.slot, now_ts(&clock)).is_ok(), HbError::RecentreOutOfBand);
            msg!("hb:recentre_pool out of band, fallback open");
        }
    }
    msg!("hb:recentre_pool sigma {} lp {} -> sigma {} lp {}", c.pool_sigma, c.pool_lp_supply, sigma, lp);
    c.pool_sigma = sigma as u64;
    c.pool_lp_supply = lp;
    c.store(&mut coin.try_borrow_mut_data()?);
    Ok(())
}

// ---------------------------------------------------------------- 7 poke (anyone)

/// Accounts: global, coin [w], market, market_base, market_quote, instructions sysvar. Takes one sample of the
/// price into the reference EMA; moves no money.
/// Top-level only, alone in its transaction (compute-budget instructions and other pokes aside),
/// at least `poke_min_slots` after the last sample or the seed; the step is time-weighted and clamped (ema_step), so
/// no sample is taken outright.
/// The seed is not a sample. The third sample after it sets the EMA to the median of
/// the three; later samples step it as above. The last three samples are kept for the fallback's median.
/// The samples feed the fallback's band only; no keeper trade needs or reads them.
/// Poke carries no fee refund. It has no signer and no vault among its accounts and must be alone in its
/// transaction; it serves only the fallback, which runs when the keeper is gone (its callers poke for themselves), so
/// the keeper has no reason to send it.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn poke(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let a = accs(accounts, 6)?;
    require!(get_stack_height() == TRANSACTION_LEVEL_STACK_HEIGHT, HbError::NotTopLevel);
    poke_alone(program_id, &a[5])?;
    let g = load_global(program_id, &a[0])?;
    let mut c = load_coin(program_id, &a[1])?;
    let slot = Clock::get()?.slot;
    // the spacing runs from the seed too (Global's value is >= the compiled MIN_POKE_SPACING_SLOTS)
    let spacing = g.poke_min_slots.max(abs::MIN_POKE_SPACING_SLOTS);
    require!(slot >= c.last_poke_slot.saturating_add(spacing), HbError::PokeTooSoon);
    let (rq, rb) = reserves(&c, &a[2], &a[3], &a[4])?;
    require!(rq > 0 && rb > 0, HbError::EmptyMarket);
    let p = price_q64(rq, rb)?;
    // samples since the seed are kept three deep; the seed is not one of them
    let elapsed = slot - c.last_poke_slot;
    if c.poke_count == 0 {
        c.ref_prev2_q64 = 0;
        c.ref_prev1_q64 = 0;
    } else {
        c.ref_prev2_q64 = c.ref_prev1_q64;
        c.ref_prev1_q64 = c.ref_last_q64;
    }
    c.ref_last_q64 = p;
    c.poke_count = c.poke_count.saturating_add(1);
    c.last_poke_slot = slot;
    if c.poke_count == abs::MIN_REF_SAMPLES {
        // the reference starts at the median of the first three samples (each spaced in time), not at the seed
        c.ema_price_q64 = ref_median(&c);
    } else if c.poke_count > abs::MIN_REF_SAMPLES {
        c.ema_price_q64 = ema_step(c.ema_price_q64, p, elapsed)?;
    }
    c.store(&mut a[1].try_borrow_mut_data()?);
    Ok(())
}

// ---------------------------------------------------------------- 5 wrap (anyone)

/// Accounts: caller [s], global, coin, vault [w], vault_quote [w], system, spl_token. Args: amount u64.
/// Moves lamports of the vault into the vault's own wSOL account (pool coins quoted in SOL).
/// When the caller is the keeper [s, w], coin is passed [w] and the instructions sysvar follows as account 7 (last),
/// the wrap carries the fee refund. While the refund is on, anyone else leaves abs::REFUND_BUFFER_LAMPORTS unwrapped (7106).
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn wrap(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 7)?;
    let (caller, global, coin, vault, vault_quote, system, token) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5], &a[6]);
    require!(caller.is_signer, HbError::MissingSignature);
    let g = load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    check_vault(program_id, &c, vault)?;
    require!(c.venue == 1 && c.quote_is_sol == 1, HbError::WrapNotAllowed);
    require!(*vault_quote.key == c.vault_quote && token_amount(vault_quote)?.is_some(), HbError::WrongVaultQuoteAccount);
    require!(*system.key == SYSTEM && *token.key == SPL_TOKEN, HbError::WrongProgramId);
    let mut r = R::new(args);
    let amount = r.u64()?;
    require!(r.done(), HbError::InvalidInstruction);
    require!(amount > 0, HbError::ZeroAmount);
    let floor = rent_exempt(0)?.saturating_add(abs::RESERVE_LAMPORTS);
    require!(vault.lamports() >= amount && vault.lamports() - amount >= floor, HbError::ReserveBreached);
    // while the refund is on, anyone but the keeper leaves abs::REFUND_BUFFER_LAMPORTS unwrapped above the floor: the
    // refund pays from lamports only, so wrapping every lamport above the floor would leave later keeper transactions
    // of a pool coin unrefunded. The keeper's own wrap may go down to the floor.
    if g.fee_refund_lamports > 0 && !is_keeper(&g, caller) {
        require!(vault.lamports() - amount >= floor.saturating_add(abs::REFUND_BUFFER_LAMPORTS), HbError::WrapIntoRefundBuffer);
    }
    // wrapping down to the floor still leaves a fresh pool coin able to pay PumpSwap's accumulator rent on its first
    // pool trade: the trade's floor rule lets rent come out of the reserve (abs::RESERVE_LAMPORTS = 2 000 000 >= both
    // accumulators' rent).
    // fold any lamports already sent to the wSOL account into its balance first, so the exact check below
    // sees this wrap alone (a donation there would otherwise fail it with 7034)
    sync_native(token, vault_quote)?;
    let q0 = token_amount_or_zero(vault_quote)?;
    let bump = [c.vault_bump];
    let mint_key = c.mint;
    let seeds = vault_seeds(&mint_key, &bump);
    system_transfer(vault, vault_quote, amount, &[&seeds])?;
    sync_native(token, vault_quote)?;
    require!(token_amount_or_zero(vault_quote)? == q0 + amount, HbError::ConservationBroken);
    msg!("hb:wrap {}", amount);
    // the keeper's fee refund (anyone may wrap; only the keeper is refunded, and only with Coin writable)
    let clock = Clock::get()?;
    if fee_refund(program_id, &g, &mut c, coin, caller, vault, Some(system), trailing_ixs_sysvar(a), clock.slot, now_ts(&clock))? > 0 {
        c.store(&mut coin.try_borrow_mut_data()?);
    }
    Ok(())
}

// ---------------------------------------------------------------- 4 burn (keeper only)

/// Accounts: caller [s] (the keeper), global, coin [w], vault, vault_base [w], mint [w], token_2022,
/// 7 system (optional: with it, the vault [w], the keeper [w] and the instructions sysvar as the last account 8,
/// the burn carries the fee refund). Args: amount u64.
/// Keeper only (BurnKeeperOnly); the fallback burns inside its own buy (trade), only what that buy got.
/// Any amount up to the whole stock in one call.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn burn(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 7)?;
    let (caller, global, coin, vault, vault_base, mint, t22) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5], &a[6]);
    let g = load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    let clock = Clock::get()?;
    check_not_paused(&g, now_ts(&clock))?;
    // a standalone burn is the keeper's only. The fallback's burn is the one inside its own buy (trade),
    // of exactly what that buy got, so a keyless caller can never burn the vault's standing stock.
    require!(caller.is_signer, HbError::MissingSignature);
    require!(is_keeper(&g, caller), HbError::BurnKeeperOnly);
    check_vault(program_id, &c, vault)?;
    require!(*vault_base.key == c.vault_base, HbError::WrongVaultBaseAccount);
    require!(*mint.key == c.mint, HbError::WrongMint);
    require!(*t22.key == TOKEN_2022, HbError::WrongProgramId);
    let mut r = R::new(args);
    let amount = r.u64()?;
    require!(r.done(), HbError::InvalidInstruction);
    require!(amount > 0, HbError::ZeroAmount);
    let before = token_amount_or_zero(vault_base)?;
    require!(amount <= before, HbError::BurnExceedsBalance);
    let snap = Snapshot { vault_base: before, ..Default::default() };
    policy_check(&c, Action::Burn, 0, &snap, &snap)?;
    let bump = [c.vault_bump];
    let mint_key = c.mint;
    token_burn(t22, vault_base, mint, vault, amount, &vault_seeds(&mint_key, &bump))?;
    require!(token_amount_or_zero(vault_base)? == before - amount, HbError::ConservationBroken);
    c.total_burned = c.total_burned.saturating_add(amount);
    // a keeper burn counts as the keeper being alive and keeps the fallback closed
    keeper_alive(&g, &mut c, clock.slot, now_ts(&clock));
    // the fee refund needs the vault writable and the System program as account 7 (optional; without it the
    // burn runs and pays no refund)
    fee_refund(program_id, &g, &mut c, coin, caller, vault, a.get(7), trailing_ixs_sysvar(a), clock.slot, now_ts(&clock))?;
    c.store(&mut coin.try_borrow_mut_data()?);
    msg!("hb:burn {}", amount);
    Ok(())
}

// ---------------------------------------------------------------- 3 trade (keeper, or anyone in fallback)

/// Accounts:
///   0 caller [s]  1 global  2 coin [w]  3 vault [w]  4 vault_base [w]  5 vault_quote [w]
///   6 market [w] (curve or pool)  7 market_base  8 market_quote (the pool's token accounts; on the curve any account)
///   9 token_2022  10 mint [w]  11 target program (pump or PumpSwap)  12.. the pump instruction's own accounts
/// Args: side u8 (0 buy, 1 sell), allow index u8, amount u64 (quote in for a buy, base in for a sell),
///       limit u64 (min base out / min quote out), reason u8 (a label for the log; layer 2 may read it).
/// A keeper trade has no size, share, impact, slip, interval, same-slot, daily or price-band
/// limit and may complete the curve. Its bounds are custody only: the vault and its token accounts
/// unchanged by the call, base and quote moving the trade's way, at most amount (+ rent_allowance of rent), min-out,
/// and the compiled lamport floor. A fallback buy keeps its own compiled bounds (abs::FALLBACK_*).
/// The instructions sysvar may follow the pump list as the LAST account; it is then taken
/// off the list (pump never sees it) and lets the keeper's trade carry the fee refund (fee_refund). Without it the trade runs
/// the same and pays no refund.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn trade(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 12)?;
    let (caller, global, coin, vault, vault_base, vault_quote) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5]);
    let (market, mbase, mquote, t22, mint, target) = (&a[6], &a[7], &a[8], &a[9], &a[10], &a[11]);
    let ixs_sysvar = if a.len() > 12 { trailing_ixs_sysvar(a) } else { None };
    let rest = &a[12..a.len() - ixs_sysvar.is_some() as usize];
    let mut r = R::new(args);
    let (side, entry_ix, amount, limit, reason) = (r.u8()?, r.u8()? as usize, r.u64()?, r.u64()?, r.u8()?);
    require!(r.done() && side <= 1, HbError::InvalidInstruction);
    let buy = side == 0;

    // only as a top-level instruction: no program can wrap our trade inside its own
    require!(get_stack_height() == TRANSACTION_LEVEL_STACK_HEIGHT, HbError::NotTopLevel);
    let g = load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    let clock = Clock::get()?;
    let slot = clock.slot;
    let ts = now_ts(&clock);
    check_not_paused(&g, ts)?;
    let fallback = matches!(role(&g, &c, caller, slot, ts)?, Role::Fallback);
    require!(!(fallback && !buy), HbError::FallbackSellNotAllowed);

    // pinned addresses
    check_vault(program_id, &c, vault)?;
    require!(*vault_base.key == c.vault_base, HbError::WrongVaultBaseAccount);
    require!(*vault_quote.key == c.vault_quote, HbError::WrongVaultQuoteAccount);
    require!(*mint.key == c.mint, HbError::WrongMint);
    require!(*t22.key == TOKEN_2022, HbError::WrongProgramId);
    let program = if c.venue == 0 { PUMP } else { PUMP_AMM };
    require!(*target.key == program, HbError::WrongProgramId);

    // the allowlisted instruction and its index map; every index is compared with a pinned key
    // (Global's entries 0..MAX_ALLOW, or the compiled ones at COMPILED_ENTRY_BASE.. that config_admin cannot touch)
    let e = select_entry(&g, entry_ix)?;
    require!(e.active == 1 && e.venue == c.venue && e.side == side, HbError::DiscriminatorNotAllowed);
    require!(rest.len() >= e.min_accounts as usize, HbError::NotEnoughAccounts);
    let at = |i: u8| rest.get(i as usize).map(|x| *x.key);
    require!(at(e.idx_user) == Some(*vault.key), HbError::AccountIndexMismatch);
    require!(at(e.idx_base_user) == Some(c.vault_base), HbError::AccountIndexMismatch);
    require!(at(e.idx_quote_user) == Some(c.vault_quote), HbError::AccountIndexMismatch);
    require!(at(e.idx_market) == Some(*market.key), HbError::AccountIndexMismatch);
    require!(at(e.idx_mint) == Some(c.mint), HbError::AccountIndexMismatch);
    if c.venue == 1 {
        require!(at(e.idx_market_base) == Some(c.pool_base) && at(e.idx_market_quote) == Some(c.pool_quote), HbError::AccountIndexMismatch);
    }
    // the vault appears exactly once (as `user`), so it signs in no other role
    for (i, x) in rest.iter().enumerate() {
        require!(i == e.idx_user as usize || x.key != vault.key, HbError::AccountIndexMismatch);
    }
    // whatever an entry stored in Global holds, the accounts sit at the compiled positions of the venue,
    // the fixed keys are pinned, and no other pool / curve or token account of the coin's mints is anywhere in the list
    require!(entry_positions_compiled(&e), HbError::IndexMapNotCompiled);
    check_pump_accounts(&c, vault.key, rest)?;

    require!(amount > 0, HbError::ZeroAmount);
    let sol = c.quote_is_sol == 1;
    let rent_allowance = g.rent_allowance.clamp(abs::MIN_RENT_ALLOWANCE, abs::MAX_RENT_ALLOWANCE) as u128;

    // ---- before: the vault's own balances (custody). A keeper trade reads no market state: no
    // reserves, no pool pin, no reference. Pump itself refuses an empty or broken market inside the call.
    let lam0 = vault.lamports();
    let b0 = token_amount_or_zero(vault_base)?;
    let q0 = token_amount_or_zero(vault_quote)?;
    let quote0: u128 = if sol { lam0 as u128 + q0 as u128 } else { q0 as u128 };
    // the fallback's pre-trade bounds (compiled): 3 samples, the band against min(EMA, median of three),
    // the interval. Read only when the caller is not the keeper.
    let (mut rq0, mut rb0) = (0u64, 0u64);
    if fallback {
        let (q, b) = reserves(&c, market, mbase, mquote)?;
        require!(q > 0 && b > 0, HbError::EmptyMarket);
        (rq0, rb0) = (q, b);
        let med = ref_median(&c);
        require!(c.poke_count >= abs::MIN_REF_SAMPLES && c.ema_price_q64 > 0 && med > 0, HbError::NoReferencePrice);
        let r = c.ema_price_q64.min(med);
        let p0 = price_q64(rq0, rb0)?;
        let cap = mul_div_wide(r, BPS as u32 + abs::FALLBACK_MAX_REF_DEV_BPS as u32, BPS as u32, false).unwrap_or(u128::MAX);
        require!(p0 <= cap, HbError::PriceAwayFromReference);
        require!(c.last_trade_slot == 0 || slot >= c.last_trade_slot.saturating_add(abs::FALLBACK_MIN_INTERVAL_SLOTS), HbError::TooSoon);
    }

    // ---- the CPI: program id fixed by venue, discriminator from the allowlist, accounts passed through
    let mut data = Vec::with_capacity(8 + 16 + 4);
    data.extend_from_slice(&e.disc);
    data.extend_from_slice(&amount.to_le_bytes());
    data.extend_from_slice(&limit.to_le_bytes());
    data.extend_from_slice(&e.tail[..e.tail_len as usize]);
    let metas = rest.iter().map(|x| AccountMeta { pubkey: *x.key, is_signer: x.key == vault.key, is_writable: x.is_writable }).collect();
    let ix = Instruction { program_id: program, accounts: metas, data };
    let mut infos: Vec<AccountInfo> = rest.to_vec();
    infos.push(target.clone());
    let bump = [c.vault_bump];
    let mint_key = c.mint;
    let seeds = vault_seeds(&mint_key, &bump);
    let (snap_b, snap_q) = (token_snap(vault_base)?, token_snap(vault_quote)?);
    invoke_signed(&ix, &infos, &[&seeds])?;

    // ---- after
    // the vault and its token accounts are in the state they were in before pump held the vault's signature:
    // the vault System-owned with no data; each token account still there (or still not created), same program and
    // length, same mint, Initialized, the vault as owner field, no delegate, no close authority.
    require!(*vault.owner == SYSTEM && vault.data_is_empty(), HbError::VaultChangedByCpi);
    check_vault_token_after(vault_base, &snap_b, &c.mint, vault.key, &TOKEN_2022)?;
    check_vault_token_after(vault_quote, &snap_q, &c.quote_mint, vault.key, &c.quote_program)?;
    let lam1 = vault.lamports();
    let b1 = token_amount_or_zero(vault_base)?;
    let q1 = token_amount_or_zero(vault_quote)?;
    let quote1: u128 = if sol { lam1 as u128 + q1 as u128 } else { q1 as u128 };
    let lam_drop = lam0.saturating_sub(lam1) as u128;
    let (amount, limit) = (amount as u128, limit as u128);

    // direction and conservation, on the vault's own balances only (custody)
    let (spent_q, rent_paid, got_b, sold_b, recv_q);
    if buy {
        // a buy spends quote and gets base; it spends at most `amount` of quote plus at most rent_allowance of rent
        // (lamports) for accounts pump creates for the vault. A buy may complete the curve; amount and limit are the
        // keeper's.
        require!(quote1 < quote0 && b1 > b0, HbError::ConservationBroken);
        let drop = quote0 - quote1;
        got_b = (b1 - b0) as u128;
        if sol {
            require!(drop <= amount + rent_allowance, HbError::SpentMoreThanAllowed);
            spent_q = drop.min(amount);
            rent_paid = drop - spent_q;
        } else {
            require!(drop <= amount, HbError::SpentMoreThanAllowed);
            require!(lam_drop <= rent_allowance, HbError::RentAllowanceExceeded);
            spent_q = drop;
            rent_paid = lam_drop;
        }
        require!(got_b >= limit, HbError::ReceivedLessThanMin);
        sold_b = 0;
        recv_q = 0;
    } else {
        // a sell gives at most `amount` of base, and the vault's quote does not fall except by the rent pump charges
        // for an account it creates for the vault. On a SOL coin that rent is the lamport drop, recorded as
        // rent_paid (<= rent_allowance) and in total_rent_paid, never charged as quote spending; a dust sell that pays
        // pump's 682 375-lamport accumulator rent passes.
        require!(b1 < b0, HbError::ConservationBroken);
        sold_b = (b0 - b1) as u128;
        require!(sold_b <= amount, HbError::SpentMoreThanAllowed);
        require!(lam_drop <= rent_allowance, HbError::RentAllowanceExceeded);
        rent_paid = lam_drop;
        let credit = if sol { rent_paid } else { 0 };
        require!(quote1 + credit >= quote0, HbError::ConservationBroken);
        recv_q = quote1 + credit - quote0;
        require!(recv_q >= limit, HbError::ReceivedLessThanMin);
        spent_q = 0;
        got_b = 0;
    }
    // broken-state protection, not a limit. Lamports a trade spends AS QUOTE (a SOL curve buy) come only from above
    // the floor = rent-exempt minimum + the compiled RESERVE_LAMPORTS (the keeper counts only lamports above that as
    // cash). Lamports pump takes as RENT for an account it creates for the vault may use the reserve, down to the
    // rent-exempt minimum: that is what the reserve is for (right after graduation a vault at the floor pays
    // PumpSwap's 682 375-lamport volume-accumulator rent on its first pool sale). A trade that took no lamports is
    // not refused by it.
    if lam1 < lam0 {
        let hard = rent_exempt(0)?;
        let floor = hard.saturating_add(abs::RESERVE_LAMPORTS);
        // the part of the lamport drop that is rent: all of it on a sell, on a non-SOL coin and on the pool (the
        // quote moves as wSOL there); on a SOL curve buy what was taken beyond the quote spent
        let lam_rent = if !buy || !sol || c.venue == 1 { lam_drop } else { rent_paid.min(lam_drop) };
        let lam_quote = lam_drop - lam_rent;
        require!(lam1 >= hard, HbError::ReserveBreached);
        require!(lam_quote == 0 || (lam0 as u128).saturating_sub(lam_quote) >= floor as u128, HbError::ReserveBreached);
    }

    // ---- the fallback's own bounds after the call (compiled): no curve completion, per-buy share of the
    // vault and the market (never under the compiled floor), slip, impact, and the rolling day's share of the vault
    let (mut rq1, mut rb1) = (0u64, 0u64);
    if fallback {
        if c.venue == 0 {
            let d = market.try_borrow_data()?;
            require!(d.get(curve_layout::COMPLETE).copied() == Some(0), HbError::BuyCompletesCurve);
        }
        let (q, b) = reserves(&c, market, mbase, mquote)?;
        require!(b > 0, HbError::EmptyMarket);
        (rq1, rb1) = (q, b);
        let (rq0w, rb0w) = (rq0 as u128, rb0 as u128);
        let floor = abs::fallback_min_trade(if sol { None } else { Some(&c.quote_mint) }).ok_or(HbError::QuoteBoundsNotCompiled)? as u128;
        let cap_vault = (quote0 * abs::FALLBACK_MAX_TRADE_BPS_OF_VAULT as u128 / BPS).max(floor);
        let cap_pool = (rq0w * abs::FALLBACK_MAX_TRADE_BPS_OF_POOL as u128 / BPS).max(floor);
        require!(spent_q <= cap_vault, HbError::TradeTooLargeForVault);
        require!(spent_q <= cap_pool, HbError::TradeTooLargeForPool);
        // execution price spent/got vs the reserve price rq0/rb0
        require!(
            mul_div(spent_q, rb0w * BPS, 1)? <= mul_div(got_b, rq0w * (BPS + abs::FALLBACK_MAX_SLIP_BPS as u128), 1)?,
            HbError::ExecutionPriceTooBad
        );
        // price impact: |rq1/rb1 - rq0/rb0| <= impact x rq0/rb0
        let (x, y) = (rq1 as u128 * rb0w, rq0w * rb1 as u128);
        let diff = if x > y { x - y } else { y - x };
        require!(diff * BPS <= abs::FALLBACK_MAX_IMPACT_BPS as u128 * y, HbError::PriceImpactTooHigh);
        // the rolling day: the fallback's buys (SOL rent included) stay under FALLBACK_DAILY_BPS_OF_VAULT of the
        // vault's quote before them (quote now + the fallback's buys in the window)
        roll_window(&mut c, slot);
        let day_cost = spent_q + if sol { rent_paid } else { 0 };
        let prev = win_sum(&c.win_fb);
        let base = quote0 + prev;
        require!((prev + day_cost) * BPS <= abs::FALLBACK_DAILY_BPS_OF_VAULT as u128 * base, HbError::DailyCapReached);
        win_add(&mut c.win_fb, c.win_index, day_cost);
    }

    let before = Snapshot { rq: rq0, rb: rb0, vault_quote: quote0.min(u64::MAX as u128) as u64, vault_base: b0 };
    let after = Snapshot { rq: rq1, rb: rb1, vault_quote: quote1.min(u64::MAX as u128) as u64, vault_base: b1 };
    policy_check(&c, if buy { Action::Buy } else { Action::Sell }, reason, &before, &after)?;

    // fallback profile: buy-and-burn, everything bought is burned in the same instruction
    if fallback {
        token_burn(t22, vault_base, mint, vault, got_b as u64, &seeds)?;
        c.total_burned = c.total_burned.saturating_add(got_b as u64);
        c.last_seen_rq = rq1;
        c.last_seen_rb = rb1;
    } else {
        // any keeper-signed trade, buy or sell, of any size, keeps the fallback closed
        keeper_alive(&g, &mut c, slot, ts);
    }

    c.total_buy_quote = c.total_buy_quote.saturating_add(spent_q as u64);
    c.total_buy_base = c.total_buy_base.saturating_add(got_b as u64);
    c.total_sell_base = c.total_sell_base.saturating_add(sold_b as u64);
    c.total_sell_quote = c.total_sell_quote.saturating_add(recv_q as u64);
    c.total_rent_paid = c.total_rent_paid.saturating_add(rent_paid as u64);
    c.trades = c.trades.saturating_add(1);
    c.last_trade_slot = slot;
    // the keeper's fee refund, after every check of the trade and outside its numbers (the System program sits at
    // the venue's compiled `system` position of the pump list, checked by check_pump_accounts)
    if !fallback {
        let system = rest.get(ids::venue_pos(c.venue).system as usize);
        fee_refund(program_id, &g, &mut c, coin, caller, vault, system, ixs_sysvar, slot, ts)?;
    }
    c.store(&mut coin.try_borrow_mut_data()?);
    msg!("hb:trade side={} reason={} fallback={} spent={} got={} sold={} recv={} rent={}", side, reason, fallback as u8, spent_q, got_b, sold_b, recv_q, rent_paid);
    Ok(())
}

/// The keeper acted (any trade, burn or touch). The fallback opens fallback_after_slots after this,
/// with the paused seconds since skipped (role).
fn keeper_alive(g: &Global, c: &mut Coin, slot: u64, ts: u64) {
    c.last_keeper_slot = slot;
    c.last_keeper_ts = ts;
    c.keeper_paused_secs = paused_secs(g, ts);
}

// ---------------------------------------------------------------- the fee refund

/// Fee refund: each coin's vault pays its keeper's network fees for that coin. At the end of a keeper instruction
/// that did real work for this coin (trade, burn, wrap, migrate_venue, and a keeper_touch that was due), the vault
/// pays the keeper that signed it Global.fee_refund_lamports (at most abs::MAX_FEE_REFUND_LAMPORTS) by a System
/// transfer the vault signs. It moves lamports only from this coin's vault to that keeper; no instruction does it on
/// its own. Every condition is checked first and a miss SKIPS the refund (logged "hb:fee_refund skip ..."): it
/// does not refuse, delay or shrink the instruction it rides on.
/// - `keeper` signed and is Global.keeper (anyone else, a fallback caller, a former keeper after a rotation: no refund);
/// - no pause runs (trade, burn and keeper_touch are refused anyway; wrap and migrate_venue run but pay nothing);
/// - no refund was paid for this coin in this slot: a keeper key takes at most one refund per coin per slot, and a
///   transaction holding several of the coin's instructions (wrap + trade + burn) is refunded once, as it pays one fee;
/// - the System program is passed (`system`), and the keeper, the vault and Coin are writable;
/// - one refund per TRANSACTION: the instruction is top level (a program calling hb_vault gets no refund), the
///   instructions sysvar is passed as its last account (`ixs`), and every top-level hb_vault instruction of the
///   transaction that may pay a refund (tags 3, 4, 5, 6, 15) names this same Coin as account 2. A transaction naming
///   two coins pays none ("batched"). With once per coin per slot, a transaction holds at most one refund for the one
///   fee it pays, so a keeper key gains at most refund - 5 000 per transaction;
/// - the vault keeps its floor after it: rent_exempt(0) + abs::RESERVE_LAMPORTS, plus Global.rent_allowance on a coin
///   quoted in a token (that coin's lamports are only there to pay pump's account rent; its money is the token);
/// - the keeper's account is rent-exempt after it (a credit to a rent-paying account would fail the transaction).
/// The refund is outside every trade's accounting: the trade's checks ran on the balances around the pump call, before
/// it. It is counted only in Coin.total_fee_refunded, fee_refunds and last_refund_slot (the caller stores Coin).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn fee_refund<'a>(
    program_id: &Pubkey, g: &Global, c: &mut Coin, coin: &AccountInfo<'a>, keeper: &AccountInfo<'a>, vault: &AccountInfo<'a>,
    system: Option<&AccountInfo<'a>>, ixs: Option<&AccountInfo<'a>>, slot: u64, ts: u64,
) -> Result<u64, ProgramError> {
    let amount = g.fee_refund_lamports.min(abs::MAX_FEE_REFUND_LAMPORTS);
    if amount == 0 {
        return Ok(0);
    }
    let why = if !keeper.is_signer || !is_keeper(g, keeper) {
        "not keeper"
    } else if ts < g.pause_until_ts {
        "paused"
    } else if c.fee_refunds > 0 && slot <= c.last_refund_slot {
        "slot"
    } else if !matches!(system, Some(s) if *s.key == SYSTEM) {
        "no system program"
    } else if !keeper.is_writable || !vault.is_writable || !coin.is_writable {
        "read-only account"
    } else if get_stack_height() != TRANSACTION_LEVEL_STACK_HEIGHT {
        "not top level"
    } else if !matches!(ixs, Some(x) if *x.key == INSTRUCTIONS_SYSVAR) {
        "no instructions sysvar"
    } else if !one_coin_tx(program_id, coin.key, ixs.unwrap()) {
        "batched"
    } else {
        let mut floor = rent_exempt(0)?.saturating_add(abs::RESERVE_LAMPORTS);
        if c.quote_is_sol == 0 {
            floor = floor.saturating_add(g.rent_allowance.clamp(abs::MIN_RENT_ALLOWANCE, abs::MAX_RENT_ALLOWANCE));
        }
        if vault.lamports() < floor.saturating_add(amount) {
            "floor"
        } else if keeper.lamports().saturating_add(amount) < rent_exempt(keeper.data_len())? {
            "keeper rent"
        } else {
            ""
        }
    };
    if !why.is_empty() {
        msg!("hb:fee_refund skip {}", why);
        return Ok(0);
    }
    let bump = [c.vault_bump];
    let mint = c.mint;
    system_transfer_signed(system.unwrap(), vault, keeper, amount, &[&vault_seeds(&mint, &bump)])?;
    c.last_refund_slot = slot;
    c.total_fee_refunded = c.total_fee_refunded.saturating_add(amount);
    c.fee_refunds = c.fee_refunds.saturating_add(1);
    msg!("hb:fee_refund {}", amount);
    Ok(amount)
}

// ---------------------------------------------------------------- 15 keeper_touch (keeper only)

/// Accounts: keeper [s], global, coin [w]; optional: 3 vault [w], 4 system, 5 instructions sysvar (the fee refund
/// of a due touch).
/// No arguments.
/// Lets the keeper show it is alive without moving money (a keeper that holds still on purpose, with no cash above
/// the floor and no stock, or waiting, would otherwise let the fallback open after fallback_after_slots). This only
/// resets the fallback clock (keeper_alive). It moves no money and checks nothing beyond the keeper's signature and
/// the pause (as burn).
#[inline(never)]
fn keeper_touch(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let a = accs(accounts, 3)?;
    let (caller, global, coin) = (&a[0], &a[1], &a[2]);
    let g = load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    let clock = Clock::get()?;
    check_not_paused(&g, now_ts(&clock))?;
    require!(caller.is_signer, HbError::MissingSignature);
    require!(is_keeper(&g, caller), HbError::TouchKeeperOnly);
    // a touch is real work for the coin only when it is due: at least half of fallback_after_slots since the
    // keeper's last trade, burn or touch. Only such a touch carries the fee refund, and only with the vault [w] and the
    // System program passed as accounts 3 and 4 (optional; a wrong vault there skips the refund, never the touch).
    let due = clock.slot >= c.last_keeper_slot.saturating_add(g.fallback_after_slots / 2);
    keeper_alive(&g, &mut c, clock.slot, now_ts(&clock));
    msg!("hb:keeper_touch");
    if let (true, Some(vault)) = (due, a.get(3)) {
        if check_vault(program_id, &c, vault).is_ok() {
            fee_refund(program_id, &g, &mut c, coin, caller, vault, a.get(4), trailing_ixs_sysvar(a), clock.slot, now_ts(&clock))?;
        } else {
            msg!("hb:fee_refund skip wrong vault");
        }
    }
    c.store(&mut coin.try_borrow_mut_data()?);
    Ok(())
}
