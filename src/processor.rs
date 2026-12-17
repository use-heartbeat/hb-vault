//! The instructions of hb_vault. Tag = first byte of instruction data.
//!   0 init_global      1 set_global       2 register_coin   3 trade        4 burn
//!   5 wrap             6 migrate_venue    7 poke            9 set_config_admin
//!  10 register_legacy 11 deposit_legacy  12 sweep_legacy   (coins whose fee share is locked to an old keyed wallet)
//!  13 repin_pool      (upgrade authority: re-read a pool's sigma after pump changed its virtual quote)
//!  14 recentre_pool   (anyone: re-pin sigma within abs::RECENTRE_BAND_BPS, LP rounding drift; any parseable sigma
//!                     when no pin is stored or the fallback is open)
//!  15 keeper_touch    (keeper: resets the fallback clock, moves no money)
//!  16 fuel            (keeper, paired coins: sells a bounded amount of the vault's pair token in that token's canonical
//!                     PumpSwap pool against WSOL, into the vault's lamports, to pay its own fee refunds and rent)
//!  17 set_coin_signer (keeper or config_admin: names or clears the coin's own signer, Coin.signer; moves no money;
//!                     clearing always lands, also during a pause)
//!  18 fund_signer     (keeper or the coin's live signer: the vault pays its own coin's signer a bounded amount of SOL
//!                     for network fees)
//!  19 fund_signer_token (17.12; keeper or the coin's live signer, a coin quoted in USDC / WBTC only: the vault pays its
//!                     own coin's signer a bounded amount of its quote token, which the signer sells for SOL itself)
//!  20 settle_cut      (17.12 evening; anyone: an armed coin's vault pays Global.burner what it owes, floor(cut_in x
//!                     num / den) - paid; never fails on a payment condition)
//!  21 arm_cut         (17.12 evening; config_admin: arms a 9 500 / 10 000 coin registered before the cut existed)
//! The platform's cut (17.12 evening, UPGRADE_ALL_COINS.md section 2): a coin launched elsewhere whose sharing config
//! gives its vault 9 500 or 10 000 bps is armed at register_coin (CoinCut mode 1, Coin 1008..1064). Every instruction that
//! sees the vault's whole value V (lamports + wSOL for a SOL coin, the quote token for a token coin) counts what V
//! gained since the record last accounted for it (open), and after its own moves records V (close); instructions that
//! see only lamports of a SOL coin record their own lamport spend (CoinCut::spend). So whatever reached the vault from
//! outside the program (pump's distribution by anyone, a plain transfer, fees sent before registration) is counted once
//! and what an instruction itself moves (proceeds, refunds, rent, wraps, payments) never is. While something is owed, a
//! spend that would leave less than it payable is refused (7140) and a fee refund that would is skipped ("cut").
//! SPL-Token coins (17.12 evening): the coin's base token program is its mint's owner (SPL Token or Token-2022), read at
//! every use (register account 11, trade account 9, burn account 6 must be it); nothing about it is stored.
//! Who pays (16.12.2026): no instruction needs the keeper's lamports. register_coin takes any payer (the coin's own
//! signer, funded by the launcher's deposit, pays it and is named in the same transaction with the keeper co-signing
//! as the authority of tag 17 only); the keeper may hold 0 lamports and co-sign: a refund aimed at an account that
//! would stay under its rent-exempt minimum is skipped ("keeper rent"), never an error.
//!   Tag 8 is unused and returns InvalidInstruction.
//! The coin's signer (16.12.2026): each coin may name one key of its own (Coin.signer, set by the keeper or
//! config_admin). While its Coin.signer_epoch equals Global.signer_epoch it may do on THAT coin what the keeper does on
//! every coin: trade as the keeper (custody + R1-R5), burn, wrap down to the floor, keeper_touch, fuel, carry the fee
//! refund (paid to it), fund itself. It cannot name or clear any signer, touch another coin, or call set_global.
//! "Keeper" in the comments below means an actor of the coin (is_actor): Global.keeper or that coin's live signer.
//! A keeper trade is held by custody (the pinned pump market and its compiled account positions, top-level only, the
//! vault's state and balances checked around the pump call, the compiled lamport floor) and by the keeper rules R1-R5
//! (rules.rs: its price against the market's spot, the vault's own price move and trade count per slot, its stake
//! against an earlier-slot reference, its volume per minute). The fallback (a keyless caller once the keeper is silent)
//! keeps its own compiled bounds.
//! No instruction takes a destination for money. The vault (PDA ["vault", mint], System-owned, no data) signs only
//! inside: the allowlisted pump / PumpSwap trade, a Token-2022 burn from its own token account, a System
//! transfer into its own wSOL account (wrap), fuel (a paired coin's vault sells its pair token in that token's
//! canonical PumpSwap pool against WSOL: it creates and closes its own wSOL account, every lamport back to itself), the
//! fee refund: a System transfer of at most
//! Global.fee_refund_lamports (<= abs::MAX_FEE_REFUND_LAMPORTS) to the actor (the keeper, or the coin's live signer)
//! that signed this instruction, at most once
//! per coin per slot and once per transaction (top level, the instructions sysvar as the last account, one coin per
//! transaction), only at the end of a keeper trade, burn, wrap, migrate_venue, sweep_legacy, fuel, fund_signer or due
//! keeper_touch of that coin, and not below the vault's floor (fee_refund). When a condition is not met the refund is skipped; it is not
//! an error. And fund_signer: a System transfer to Coin.signer (the coin's own signer, nothing else), within the caps of
//! abs::signer, never below the vault's floor. And fund_signer_token (a USDC / WBTC coin only): a Token transfer of the
//! coin's quote to Coin.signer's own associated account of it (nothing else), within the caps of abs::signer_token.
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
    rent::Rent,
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
        16 => fuel(program_id, accounts, args),
        17 => set_coin_signer(program_id, accounts, args),
        18 => fund_signer(program_id, accounts, args),
        19 => fund_signer_token(program_id, accounts, args),
        20 => settle_cut(program_id, accounts, args),
        21 => arm_cut(program_id, accounts, args),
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

/// The coin has a signer that may act now: one is named, it was named at Global's current signer_epoch (set_global
/// kind 0 / 14 bump the epoch and so end every coin's signer at once), and the epoch is not saturated (at u32::MAX
/// no coin's signer is live, so a bump there still ends them).
fn signer_live(g: &Global, s: &CoinSigner) -> bool {
    s.signer != Pubkey::default() && s.signer_epoch == g.signer_epoch && g.signer_epoch != u32::MAX
}

/// An actor of the coin: Global.keeper, or this coin's live signer. The six places that were the keeper's (trade's role,
/// wrap's refund-buffer exemption, burn, the fee refund, fuel, keeper_touch) and fund_signer accept exactly these. No
/// keeper means no actor at all, coin signers included: config_admin's set_global kind 0 with the default key cuts
/// every hot key in one transaction. The caller's signature is checked by each caller.
/// `coin` is the Coin account the handler has just loaded with load_coin (owner, PDA and discriminator checked). The
/// keeper is recognised from Global alone; only for another caller are Coin.signer (920..952) and Coin.signer_epoch
/// (952..956) read, straight from the account (signer_live's rule), so a keeper instruction costs what it did before.
fn is_actor(g: &Global, coin: &AccountInfo, caller: &AccountInfo) -> bool {
    if g.keeper == Pubkey::default() {
        return false;
    }
    if *caller.key == g.keeper {
        return true;
    }
    if g.signer_epoch == u32::MAX {
        return false;
    }
    let Ok(d) = coin.try_borrow_data() else { return false };
    let (o, e) = (COIN_SIGNER_OFFSET, COIN_SIGNER_OFFSET + 32);
    match (d.get(o..e), d.get(e..e + 4)) {
        (Some(k), Some(ep)) => k == caller.key.as_ref() && k != [0u8; 32] && ep == g.signer_epoch.to_le_bytes(),
        _ => false,
    }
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

fn role(g: &Global, c: &Coin, coin: &AccountInfo, caller: &AccountInfo, slot: u64, ts: u64) -> Result<Role, ProgramError> {
    require!(caller.is_signer, HbError::MissingSignature);
    if is_actor(g, coin, caller) {
        return Ok(Role::Keeper);
    }
    fallback_open(g, c, slot, ts)?;
    Ok(Role::Fallback)
}

/// The keeper has been silent long enough for the fallback (role), whoever asks. Also read by recentre_pool.
fn fallback_open(g: &Global, c: &Coin, slot: u64, ts: u64) -> ProgramResult {
    if let Some(e) = fallback_closed_by(g, c, slot, ts) {
        msg!("hb_vault: {:?}", e);
        return Err(e.into());
    }
    Ok(())
}

/// fallback_open as a bool, logging nothing (fund_signer refuses while the fallback is open).
fn fallback_is_open(g: &Global, c: &Coin, slot: u64, ts: u64) -> bool {
    fallback_closed_by(g, c, slot, ts).is_none()
}

/// Why the fallback is still closed (None = open): 7016 NotKeeperAndFallbackClosed or 7094 FallbackClosedAfterPause.
fn fallback_closed_by(g: &Global, c: &Coin, slot: u64, ts: u64) -> Option<HbError> {
    // `last_keeper_slot` moves on every keeper-signed trade (buy or sell, any size), keeper burn and keeper_touch, so
    // a keeper that only sells and burns does not open the fallback
    if slot <= c.last_keeper_slot.saturating_add(g.fallback_after_slots) {
        return Some(HbError::NotKeeperAndFallbackClosed);
    }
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
        if unpaused < wait {
            return Some(HbError::FallbackClosedAfterPause);
        }
    }
    None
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

/// The tags whose handler may pay the fee refund: trade, burn, wrap, migrate_venue, sweep_legacy, keeper_touch, fuel,
/// fund_signer, settle_cut. Each names its Coin as account 2. set_coin_signer (17) moves no money and is not one of them:
/// it neither pays nor blocks a refund in its transaction; nor does arm_cut (21).
const REFUND_TAGS: [u8; 9] = [3, 4, 5, 6, 12, 15, 16, 18, 20];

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
/// Inside those positions: no pump / PumpSwap-owned account except the pinned market, the venue's global and the
/// vault's volume accumulator; no token account outside the slots that take one (the two pinned base accounts; the two
/// pinned quote accounts and pump's fee recipient, quote mint only). Accounts appended after them: check_appended.
/// `base_program`: the coin's own token program (its mint's owner, checked by the caller: SPL Token or Token-2022).
fn check_pump_accounts(c: &Coin, vault: &Pubkey, base_program: &Pubkey, rest: &[AccountInfo]) -> ProgramResult {
    let (market, market_base, market_quote) = if c.venue == 0 {
        (c.curve, ata_address(&c.curve, &c.mint, base_program).0, ata_address(&c.curve, &c.quote_mint, &c.quote_program).0)
    } else {
        (c.pool, c.pool_base, c.pool_quote)
    };
    let k = PumpKeys {
        venue: c.venue, mint: c.mint, base_program: *base_program, quote_mint: c.quote_mint, quote_program: c.quote_program,
        user_base: c.vault_base, user_quote: c.vault_quote, market, market_base, market_quote,
    };
    check_pump_keys(&k, vault, rest)
}

/// The keys one pump / PumpSwap trade of the vault must name at its venue's compiled positions: the coin's own trade
/// (check_pump_accounts, from Coin) or fuel's sale of the pair token in the pair's pool (base = the pair, quote = WSOL,
/// user base = vault_quote, user quote = the vault's wSOL account).
struct PumpKeys {
    venue: u8,
    mint: Pubkey,
    base_program: Pubkey,
    quote_mint: Pubkey,
    quote_program: Pubkey,
    user_base: Pubkey,
    user_quote: Pubkey,
    market: Pubkey,
    market_base: Pubkey,
    market_quote: Pubkey,
}

/// check_pump_accounts for any key set (PumpKeys); the checks are listed there.
#[inline(never)]
fn check_pump_keys(c: &PumpKeys, vault: &Pubkey, rest: &[AccountInfo]) -> ProgramResult {
    let p = ids::venue_pos(c.venue);
    require!(rest.len() >= p.len as usize, HbError::NotEnoughAccounts);
    let key = |i: u8| *rest[i as usize].key;
    let program = if c.venue == 0 { PUMP } else { PUMP_AMM };
    // the money slots
    require!(
        key(p.user) == *vault
            && key(p.user_base) == c.user_base
            && key(p.user_quote) == c.user_quote
            && key(p.market) == c.market
            && key(p.market_base) == c.market_base
            && key(p.market_quote) == c.market_quote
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
            && key(p.base_token_program) == c.base_program
            && key(p.quote_token_program) == c.quote_program
            && key(p.quote_mint) == c.quote_mint
            && key(p.volume_acc) == volume_acc,
        HbError::WrongFixedAccount
    );
    let all = rest;
    let rest = &all[..p.len as usize];
    // the instruction's own positions (`rest` is cut to them, so at_pos holds for every account of this loop; the
    // loop's code is the one of the build before appended accounts got their own rule, kept as it compiled)
    for (i, x) in rest.iter().enumerate() {
        let i8 = i as u8;
        let at_pos = i < p.len as usize;
        // the vault and its token accounts once each, in their own slots (the vault signs as `user` only)
        require!(*x.key != *vault || (at_pos && i8 == p.user), HbError::AccountIndexMismatch);
        require!(x.key != &c.user_base || (at_pos && i8 == p.user_base), HbError::AccountIndexMismatch);
        require!(x.key != &c.user_quote || (at_pos && i8 == p.user_quote), HbError::AccountIndexMismatch);
        // pump / PumpSwap accounts: only the pinned market, the venue's global and the vault's volume accumulator
        if *x.owner == PUMP || *x.owner == PUMP_AMM {
            require!(at_pos && (i8 == p.market || i8 == p.global || i8 == p.volume_acc), HbError::ForeignMarketAccount);
        }
        // token accounts: only in the slots that take them, and only of the slot's mint (base: the vault's and the
        // market's base accounts; quote: the vault's, the market's and pump's fee recipient's)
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
    // what follows them
    if all.len() > p.len as usize {
        check_appended(c.venue, vault, &c.mint, &c.quote_mint, &c.user_base, &c.user_quote, all)?;
    }
    Ok(())
}

/// An SPL token account is 165 bytes; a Token-2022 one with extensions is longer, account type 2 at byte 165.
fn is_token_account(owner: &Pubkey, d: &[u8]) -> bool {
    d.len() == 165 || (*owner == TOKEN_2022 && d.len() > 165 && d[165] == 2)
}

/// True when the 32 bytes of `k` stand anywhere in `d` after its 8-byte discriminator. Used on the venue's global
/// account (pump's Global, PumpSwap's GlobalConfig) to ask "did pump's admin write this key here": the fee
/// recipients and authorities pump lists. Position-free on purpose: pump has grown both accounts several times.
fn key_listed(d: &[u8], k: &Pubkey) -> bool {
    let k = k.as_ref();
    let mut i = 8usize;
    while i + 32 <= d.len() {
        if d[i] == k[0] && d[i..i + 32] == *k {
            return true;
        }
        i += 1;
    }
    false
}

/// The address that collects the pinned market's creator fees (ids::SEED_CREATOR_VAULT_*), derived from the creator
/// key the market itself holds. None when the market account is too short to hold one.
fn creator_vault(venue: u8, market: &AccountInfo) -> Option<Pubkey> {
    let d = market.try_borrow_data().ok()?;
    let (off, seed, program) =
        if venue == 0 { (curve_layout::CREATOR, SEED_CREATOR_VAULT_CURVE, PUMP) } else { (pool_layout::COIN_CREATOR, SEED_CREATOR_VAULT_POOL, PUMP_AMM) };
    let creator = d.get(off..off + 32)?;
    Some(Pubkey::find_program_address(&[seed, creator], &program).0)
}

/// The accounts a trade (or fuel) passes AFTER the 17 positions of pump's instruction. Pump reads its accounts by
/// position and ignores what follows the ones an instruction declares (tests/append.rs proves it on the real programs),
/// so today nothing is appended and this loop does not run. It exists for the day pump appends an account to an
/// instruction the vault already calls, as it did to its first generation. In pump-sdk 4.3.1's IDLs pump's `buy`
/// carries, after its `program` account, global_volume_accumulator, user_volume_accumulator (writable), fee_config and
/// fee_program, and `sell` fee_config and fee_program; PumpSwap's `buy` / `sell` carry there coin_creator_vault_ata
/// (a writable token account), coin_creator_vault_authority, the two accumulators (buy), fee_config and fee_program; the
/// SDK passes two more after those: the read-only address ["bonding-curve-v2", mint] and a writable fee recipient.
/// When pump does that to an instruction the vault calls, the heart passes the new account and no upgrade is needed.
/// The vault's money is protected by the checks around the call (the vault's own balances before and after, the
/// floor, R1-R5); this list only keeps accounts that could act as a second market or as a second account of the vault
/// out of pump's reach. Kind by kind (the account types of the pump, PumpSwap and pump-fees IDLs):
///
/// - the vault, its two token accounts: never (7031). They sit once each in their own slots.
/// - owned by pump or PumpSwap (both checked on both venues):
///   - BondingCurve, Pool (the 8-byte type tag pump writes; any length, since pump has lengthened both accounts and
///     a length would miss an older or a newer one): REFUSED, the coin's own included. These are the markets, the
///     only pump accounts that price and hold a trade. pump's multi_hop_swap takes exactly these, with their token
///     accounts, as its trailing accounts.
///   - the venue's global and the vault's volume accumulator a second time: REFUSED (pinned accounts appear once).
///   - any other account pump has typed (Global, GlobalConfig, GlobalVolumeAccumulator, UserVolumeAccumulator of any
///     user, QuoteControl, and a type pump adds later): ALLOWED, read-only or writable. Only pump writes the data of an
///     account it owns, so a non-zero type tag that is neither market's is pump's own statement that the account is
///     something else. None of today's types holds tokens (a token balance needs a token account, see below) and none
///     prices a trade. A writable flag lets pump change its own account, which anyone calling pump directly can also
///     make it do; what such a change may cost the vault is lamports, and those are counted (rent_allowance, R1-R5).
///     A market of a FUTURE type is not recognised here: its token accounts still are (below), and the vault's own
///     numbers are checked around the call whatever pump did.
///   - an account with no type (under 8 bytes, or 8 zero bytes: anyone can create one and assign it to pump):
///     ALLOWED read-only, REFUSED writable (pump did not make it, and a writable one could be given any type inside
///     the call).
/// - owned by pump-fees (FeeConfig, SharingConfig, BuybackVault, DonationFeePda, FeeProgramGlobal, SocialFeePda and
///   later types): ALLOWED. They hold fee rules and fee bookkeeping; none is a market and none holds the vault's or a
///   market's tokens.
/// - programs (pump-fees, or any executable), System-owned accounts (a wallet, or an address pump creates an account at
///   in the call: the vault pays that rent inside rent_allowance) and accounts of any other program: ALLOWED, as before.
/// - mints: ALLOWED, as before.
/// - token accounts (SPL Token or Token-2022): REFUSED, except a fee recipient's: mint = the trade's quote mint (pump
///   takes its fees in the quote) and the token owner is either 32 consecutive bytes of the venue's global account,
///   at any offset after its type tag (pump's protocol and buyback fee recipients are written there; key_listed does
///   not know pump's field boundaries, so a run of bytes that straddles two fields also matches; nobody holds a key
///   for such an owner) or the address that collects this market's creator fees
///   (creator_vault), and is not the vault, the market or the default key. So no token account of the vault, of the
///   pinned market outside its slots, of another market, of another coin, of another coin's creator vault, of the
///   keeper or of any wallet pump has not listed.
///   Known refusals among what pump has appended before: the cashback accounts of PumpSwap's first buy / sell (a quote
///   token account owned by the user's volume accumulator, and that accumulator a second time). Vault coins are never
///   cashback coins (registration refuses them, 7022). A fee recipient pump lists somewhere else than the venue's
///   global account is refused too. Either needs an upgrade.
/// The same list is checked again after the call (trade, fuel): an address that was empty before and that pump made a
/// curve, a pool or a refused token account inside the call fails the transaction. Rent the vault pays for an account
/// pump opens at an appended address is counted as rent by the keeper rules and by fuel (appended_rent).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn check_appended(venue: u8, vault: &Pubkey, mint: &Pubkey, quote_mint: &Pubkey, user_base: &Pubkey, user_quote: &Pubkey, rest: &[AccountInfo]) -> ProgramResult {
    let p = ids::venue_pos(venue);
    let (market_acc, global, volume_acc) = (&rest[p.market as usize], &rest[p.global as usize], rest[p.volume_acc as usize].key);
    let market = market_acc.key;
    for x in rest[p.len as usize..].iter() {
        require!(x.key != vault && x.key != user_base && x.key != user_quote, HbError::AccountIndexMismatch);
        if *x.owner == PUMP || *x.owner == PUMP_AMM {
            require!(x.key != market && x.key != global.key && x.key != volume_acc, HbError::ForeignMarketAccount);
            let d = x.try_borrow_data()?;
            let typed = d.len() >= 8 && d[..8] != [0u8; 8];
            let is_market = typed && (d[..8] == DISC_BONDING_CURVE || d[..8] == DISC_POOL);
            require!(!is_market && (typed || !x.is_writable), HbError::ForeignMarketAccount);
        } else if (*x.owner == SPL_TOKEN || *x.owner == TOKEN_2022) && x.key != mint && x.key != quote_mint {
            let d = x.try_borrow_data()?;
            if is_token_account(x.owner, &d) {
                let (m, o) = (key_at(&d, 0)?, key_at(&d, 32)?);
                let ok = m == *quote_mint
                    && o != *vault
                    && o != *market
                    && o != Pubkey::default()
                    // the listed recipient first: the common case, and no address derivation for it
                    && (key_listed(&global.try_borrow_data()?, &o) || creator_vault(venue, market_acc) == Some(o));
                require!(ok, HbError::ForeignMarketAccount);
            }
        }
    }
    Ok(())
}

/// Which appended accounts (the ones after the venue's compiled positions) hold no lamports: bit i = the i-th of them.
/// Taken before the pump call, for appended_rent after it. Accounts past the 64th are not marked.
#[inline(never)]
fn appended_empty(appended: &[AccountInfo]) -> u64 {
    let mut m = 0u64;
    for (i, x) in appended.iter().take(64).enumerate() {
        if x.lamports() == 0 {
            m |= 1 << i;
        }
    }
    m
}

/// Rent of the accounts pump opened in the call at appended addresses. When pump appended user_volume_accumulator to
/// its first `buy`, the account was opened inside the trade and its rent was paid by the user; if that repeats on an
/// instruction the vault calls, that rent is rent, as the pinned volume accumulator's is, and not part of the trade's
/// price. Counted: an appended address that held 0 lamports before the call (`empty`, from appended_empty) and is owned
/// by pump, PumpSwap or pump-fees after it; only its rent-exempt minimum for its length (lamports beyond that are not
/// rent); each address once, however many times it was passed. An address that stayed a System account, or became a
/// token account, counts nothing. The callers cap the sum, together with the pinned accumulator's, at rent_allowance.
/// Custody does not read this: what the vault may lose in lamports is bounded there, as before.
#[inline(never)]
fn appended_rent(appended: &[AccountInfo], empty: u64) -> Result<u64, ProgramError> {
    if empty == 0 {
        return Ok(0);
    }
    let rent = Rent::get()?;
    let mut sum = 0u64;
    for (i, x) in appended.iter().take(64).enumerate() {
        if empty & (1 << i) == 0 || x.lamports() == 0 || !(*x.owner == PUMP || *x.owner == PUMP_AMM || *x.owner == PUMP_FEES) {
            continue;
        }
        if appended[..i].iter().any(|y| y.key == x.key) {
            continue;
        }
        sum = sum.saturating_add(x.lamports().min(rent.minimum_balance(x.data_len())));
    }
    Ok(sum)
}

// ---------------------------------------------------------------- 1 set_global (config_admin)

/// Accounts: config_admin [s], global [w], program_data (needed by kind 0 only). Args: kind u8, payload.
///   0 keeper(pubkey; default = no keeper; never config_admin / upgrade authority / burner / infra). Also ends every
///     coin's signer: Global.signer_epoch + 1 (saturating), so a signer a former keeper named stops at once
///  14 (no payload) end every coin's signer, keeper unchanged: Global.signer_epoch + 1 (saturating)
///   3 fallback_after_slots(u64)   4 poke_min_slots(u64)   6 allow entry(index u8, AllowEntry)
///   7 pause_until_ts(u64, unix seconds): a new pause reaches at most 72 h (abs::MAX_PAUSE_SECS)
///     ahead and may start only once a cool-down as long as the last pause has passed since it ended; a running pause
///     may be shortened or lifted (0 / a past time), never extended
///   9 quote fill(index u8, mint): an EMPTY slot only, once; the mint must be compiled
///     (ids::abs::fallback_min_trade) and must not be listed already
///  11 rent_allowance(u64, inside abs::MIN_RENT_ALLOWANCE..=MAX_RENT_ALLOWANCE)
///  12 fee_refund_lamports(u64, inside 0..=abs::MAX_FEE_REFUND_LAMPORTS; 0 switches the refund off)
///  13 the keeper rules (rules::set): fill u16, slot_impact u16, free_dev u16, excess u16, ref_rate u16 (bps),
///     slot_trades u8, minute_vol u32 (bps), each inside its compiled range (rules::hard, else 7107). A set tighter or
///     equal in every field applies at once; a looser one applies 48 h later (Global keeps it pending until then)
/// Kinds 1, 2, 5, 8 and 10 are unused and return InvalidInstruction.
/// The config admin cannot change program ids, seeds, the burner, quote mints, a coin's pinned addresses, the
/// compiled allowlist entries or the money checks, and every value it sets stays inside ids::abs. Only a looser rule
/// set (kind 13) waits; every other kind takes effect at once.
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
            // a stolen keeper could have named signers of its own on every coin: rotating the keeper ends them all
            g.signer_epoch = g.signer_epoch.saturating_add(1);
            msg!("hb:signer_epoch {}", g.signer_epoch);
        }
        14 => {
            g.signer_epoch = g.signer_epoch.saturating_add(1);
            msg!("hb:signer_epoch {}", g.signer_epoch);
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
        13 => {
            let s = crate::rules::RuleSet {
                fill: r.u16()?, slot_impact: r.u16()?, free_dev: r.u16()?, excess: r.u16()?, ref_rate: r.u16()?, slot_trades: r.u8()?,
                minute_vol: r.u32()?,
            };
            crate::rules::set(&mut g.rules, &s, now_ts(&Clock::get()?))?;
        }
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
/// paid is not registered. The curve's spot is recorded as the coin's first observation for the keeper rules
/// (rules::seed: R3's reference from the next slot on).
/// 17.12 evening: SPL-Token coins (account 11 = the mint's owner); depth-0 pairs; an outside coin (9 500 / 10 000) is
/// armed for the cut (register_inner). The pair rule's clamp applies only when Global.keeper or config_admin signs among
/// the accounts (check_pair).
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn register_coin(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    register_inner(program_id, accounts, None, false)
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

/// What the pair rule (check_pair) stores in Coin: quote_kind 1, the curve's depth and initial virtual quote reserves
/// (quote_scale), and the first fuel reference: max(the pair pool's spot, 30 SOL / quote_scale). All zero for SOL and
/// Global-slot coins.
#[derive(Clone, Copy, Default)]
struct PairTerms {
    kind: u8,
    depth: u8,
    scale: u64,
    fuel_ref: u128,
}

/// A pair's mint (the curve's quote, on no Global slot): SPL Token or Token-2022 (the given program, already equal to
/// the mint's owner), initialized, no mint authority, no freeze authority, not Token-2022's native mint; an SPL mint is
/// exactly 82 bytes; a Token-2022 mint is 82 bytes, or has account type 1 (Mint) at byte 165 and only extensions 18
/// MetadataPointer / 19 TokenMetadata in its TLV list from byte 166 (the walk ends at a type-0 entry or the data's end).
/// A freeze authority could freeze the vault's account; a permanent delegate (12) could move its tokens; a transfer fee
/// (1), a transfer hook (14), a pausable (26) or default-frozen (6) mint, a close authority (3), confidential (4, 16),
/// non-transferable (9), interest-bearing (10) or scaled-UI (25) extensions change what the vault holds or can move.
/// Extensions cannot be added after a mint is initialized, so this holds for the coin's life. Refused: 7114.
#[inline(never)]
pub fn check_pair_mint(m: &AccountInfo, prog: &Pubkey) -> ProgramResult {
    require!(*m.key != TOKEN_2022_NATIVE_MINT && *m.key != WSOL, HbError::QuoteMintNotAccepted);
    let d = m.try_borrow_data()?;
    require!(d.len() >= 82 && d[45] == 1, HbError::QuoteMintNotAccepted);
    // COption tags: mint authority (0..4) and freeze authority (46..50) both None
    require!(d[0..4] == [0u8; 4] && d[46..50] == [0u8; 4], HbError::QuoteMintNotAccepted);
    if *prog == SPL_TOKEN || d.len() == 82 {
        require!(d.len() == 82, HbError::QuoteMintNotAccepted);
        return Ok(());
    }
    require!(d.len() > 166 && d[165] == 1, HbError::QuoteMintNotAccepted);
    let mut o = 166usize;
    while o + 4 <= d.len() {
        let t = u16::from_le_bytes([d[o], d[o + 1]]);
        if t == 0 {
            break;
        }
        require!(t == 18 || t == 19, HbError::QuoteMintNotAccepted);
        o += 4 + u16::from_le_bytes([d[o + 2], d[o + 3]]) as usize;
    }
    Ok(())
}

/// The pair's canonical PumpSwap pool against WSOL: PDA ["pool", [0, 0], pump's PDA ["pool-authority", pair], pair, WSOL]
/// under PumpSwap. Only pump's migration of a SOL-quoted curve creates it, so it proves "a pump coin that graduated from a
/// SOL curve" and is fuel's only market.
pub fn pair_pool_address(pair: &Pubkey) -> Pubkey {
    let (auth, _) = Pubkey::find_program_address(&[b"pool-authority", pair.as_ref()], &PUMP);
    Pubkey::find_program_address(&[b"pool", &[0, 0], auth.as_ref(), pair.as_ref(), WSOL.as_ref()], &PUMP_AMM).0
}

/// The pair pool's state as fuel and registration read it: its two token accounts (the keys the pool stores) and its
/// spot, lamports per pair unit (Q64) = (WSOL balance + virtual quote) / pair balance. The pool must be the pair's
/// canonical pool (key, owner, discriminator), base mint = the pair, quote mint = WSOL, not mayhem / cashback, its
/// virtual quote within hard::NO_PIN_MAX_VIRTUAL (1 000 SOL), and its price positive; the token accounts must be the
/// ones it names, owned by a token program, of the right mints, owned by the pool. `err` is raised otherwise.
struct PairPool {
    base: Pubkey,
    quote: Pubkey,
    rq: u64,
    rb: u64,
}
#[inline(never)]
fn read_pair_pool<'a>(pair: &Pubkey, pool: &AccountInfo, base: &AccountInfo<'a>, quote: &AccountInfo<'a>, err: HbError) -> Result<PairPool, ProgramError> {
    require!(*pool.key == pair_pool_address(pair) && *pool.owner == PUMP_AMM, err);
    let (pb, pq, v) = {
        let d = pool.try_borrow_data()?;
        require!(d.len() >= pool_layout::MIN_LEN_FOR_PRICE && d[0..8] == DISC_POOL, err);
        require!(key_at(&d, pool_layout::BASE_MINT)? == *pair && key_at(&d, pool_layout::QUOTE_MINT)? == WSOL, err);
        require!(d[pool_layout::IS_MAYHEM] == 0 && d[pool_layout::IS_CASHBACK] == 0, err);
        let o = pool_layout::VIRTUAL_QUOTE_RESERVES;
        let v = i128::from_le_bytes(d[o..o + 16].try_into().unwrap());
        require!(v.unsigned_abs() <= crate::rules::hard::NO_PIN_MAX_VIRTUAL, err);
        (key_at(&d, pool_layout::POOL_BASE_TOKEN_ACCOUNT)?, key_at(&d, pool_layout::POOL_QUOTE_TOKEN_ACCOUNT)?, v)
    };
    require!(*base.key == pb && *quote.key == pq, err);
    for (acc, m) in [(base, pair), (quote, &WSOL)] {
        require!(*acc.owner == SPL_TOKEN || *acc.owner == TOKEN_2022, err);
        let d = acc.try_borrow_data()?;
        require!(d.len() >= 165 && key_at(&d, 0)? == *m && key_at(&d, 32)? == *pool.key, err);
    }
    let (q, b) = (token_amount_or_zero(quote)?, token_amount_or_zero(base)?);
    let rq = (q as i128).checked_add(v).ok_or(err)?;
    require!(rq > 0 && rq <= u64::MAX as i128 && b > 0, err);
    Ok(PairPool { base: pb, quote: pq, rq: rq as u64, rb: b })
}

/// The pair rule of register_inner (a curve quoted in a token on no Global slot): the pair's mint (check_pair_mint,
/// 7114); its canonical pool against WSOL and the pool's two token accounts among `extra` (the accounts from 14 on,
/// found by key; 7115); the coin's curve: at least PAIR_MIN_LEN bytes, depth 0 or 1, initial virtual quote reserves > 0
/// and, on a curve that is not complete, virtual quote == initial + real quote exactly (7116); the initial reserves
/// within QUOTE_SCALE_BAND of 30 SOL at the pool's spot, or, when `trusted` (Global.keeper or config_admin signed the
/// registration), clamped into that band (else 7123). Returns quote_kind 1, the depth, quote_scale and the first fuel
/// reference, max(the pool's spot, the create price 30 SOL / quote_scale).
/// Depth 0 (17.12 evening): a curve quoted in a mint of pump's QuoteControl list; pump's admin set its initial virtual
/// quote reserves for that mint instead of reading the pair's price at create. What the program needs of quote_scale
/// (the value of 30 SOL in the pair, within QUOTE_SCALE_BAND) is what the band check proves for either depth; depth 2
/// and more stays refused (such a pair has no canonical pool against WSOL).
/// The clamp (17.12 evening, design check must-fix 4): register_coin is permissionless and the pool's spot is read
/// inside the registrant's own transaction, so a stranger who pushed an illiquid pair's spot could store any value the
/// clamp reaches. Only the heart (the keeper co-signs its setup; config_admin signs register_legacy) may register a coin
/// whose initial reserves left the band since its create (a Way 2 coin registered late); anyone else is refused 7123
/// as before, and a value inside the band is stored as read, by anyone.
fn check_pair(quote_mint: &AccountInfo, quote_prog: &Pubkey, curve: &AccountInfo, extra: &[AccountInfo], trusted: bool) -> Result<PairTerms, ProgramError> {
    check_pair_mint(quote_mint, quote_prog)?;
    let (depth, scale) = {
        let cd = curve.try_borrow_data()?;
        use crate::ids::curve_layout as C;
        require!(cd.len() >= C::PAIR_MIN_LEN, HbError::QuoteScaleUnreadable);
        let (depth, init) = (cd[C::DEPTH], u64_at(&cd, C::INITIAL_VIRTUAL_QUOTE_RESERVES)?);
        require!(depth <= 1 && init > 0, HbError::QuoteScaleUnreadable);
        if cd[C::COMPLETE] == 0 {
            let (vq, rq) = (u64_at(&cd, C::VIRTUAL_QUOTE_RESERVES)?, u64_at(&cd, C::REAL_QUOTE_RESERVES)?);
            require!(init.checked_add(rq) == Some(vq), HbError::QuoteScaleUnreadable);
        }
        (depth, init)
    };
    let pool_key = pair_pool_address(quote_mint.key);
    let find = |k: &Pubkey| extra.iter().find(|x| x.key == k);
    let pool = find(&pool_key).ok_or(HbError::QuoteMarketMissing)?;
    let (pb, pq) = {
        let d = pool.try_borrow_data()?;
        require!(d.len() >= pool_layout::MIN_LEN, HbError::QuoteMarketMissing);
        (key_at(&d, pool_layout::POOL_BASE_TOKEN_ACCOUNT)?, key_at(&d, pool_layout::POOL_QUOTE_TOKEN_ACCOUNT)?)
    };
    let (base, quote) = (find(&pb).ok_or(HbError::QuoteMarketMissing)?, find(&pq).ok_or(HbError::QuoteMarketMissing)?);
    let pp = read_pair_pool(quote_mint.key, pool, base, quote, HbError::QuoteMarketMissing)?;
    // 30 SOL at the pool's spot, in pair units: 30e9 x rb / rq. quote_scale within QUOTE_SCALE_BAND of it, either way
    let at_spot = abs::QUOTE_SCALE_SOL as u128 * pp.rb as u128 / pp.rq as u128;
    let band = abs::QUOTE_SCALE_BAND as u128;
    let (lo, hi) = (at_spot.div_ceil(band), at_spot.saturating_mul(band));
    let s = scale as u128;
    let scale = if s >= lo && s <= hi {
        scale
    } else {
        // outside the band: refused unless the heart registers (clamped into [lo, hi], never 0, at most u64)
        require!(trusted && hi > 0, HbError::QuoteScaleOutOfBand);
        let clamped = s.max(lo).min(hi).min(u64::MAX as u128).max(1) as u64;
        msg!("hb:register quote_scale clamped {} -> {}", scale, clamped);
        clamped
    };
    // the first fuel reference: max(the pool's spot, the pair's price at the coin's create = 30 SOL / quote_scale).
    // register_coin is permissionless, so the pool's spot may have been pushed down inside the registration bundle;
    // the floor keeps such a push from seeding the reference under the create price (review 16.12). scale > 0 here.
    let create_price = ((abs::QUOTE_SCALE_SOL as u128) << 64) / scale as u128;
    Ok(PairTerms { kind: 1, depth, scale, fuel_ref: price_q64(pp.rq, pp.rb)?.max(create_price) })
}

/// A legacy registration's terms: the split stored in Coin and the old keyed wallet the mint's fee share pays.
/// `exact_bps` (17.12 evening, legacy exact mode, 3.5): 0 = the stored whole-bps split, as before; otherwise the wallet's
/// share in the sharing config, and the platform's part of each sweep is counted by the cut record (mode 2) so that the
/// platform gets exactly 20 % of the coin's total creator fees.
#[derive(Clone, Copy)]
struct LegacyTerms {
    platform_bps: u16,
    infra_bps: u16,
    wallet: Pubkey,
    exact_bps: u16,
}

/// The vault's value V as the cut counts it (UPGRADE_ALL_COINS.md 2.3): a SOL coin's lamports plus the wSOL amount of
/// its quote account (0 while that account does not exist); a token coin's quote-token amount (its lamports are pump's
/// rent money and fuel's proceeds, never fees).
fn vault_value(c: &Coin, vault: &AccountInfo, vault_quote: &AccountInfo) -> Result<u64, ProgramError> {
    let q = token_amount_or_zero(vault_quote)?;
    Ok(if c.quote_is_sol == 1 { vault.lamports().saturating_add(q) } else { q })
}

/// The vault's floor: rent-exempt(0) + RESERVE_LAMPORTS (what the cut never takes from a SOL coin's lamports)
fn vault_floor() -> Result<u64, ProgramError> {
    Ok(rent_exempt(0)?.saturating_add(abs::RESERVE_LAMPORTS))
}

/// What settle_cut could pay out of a vault holding `lamports` and `q` of its quote account: a SOL coin's lamports above
/// the floor plus its wSOL; a token coin's quote token.
fn cut_payable(c: &Coin, floor: u64, lamports: u64, q: u64) -> u64 {
    if c.quote_is_sol == 1 { lamports.saturating_sub(floor).saturating_add(q) } else { q }
}

/// The coin's cut record is armed (mode 1). Only a coin whose vault holds 9 500 or 10 000 bps can be (legacy coins
/// hold 0), so every other coin pays one comparison of a field Coin::load already read; the record is a byte of the
/// account. The handlers then work on the record in the account itself (cut_open, cut_close, cut_spend, cut_owed),
/// so an unarmed coin's instruction carries no copy of it.
#[inline(always)]
fn is_armed(c: &Coin, coin: &AccountInfo) -> bool {
    c.vault_share_bps >= OUTSIDE_VAULT_SHARE_BPS && record_armed(coin)
}
#[cold]
#[inline(never)]
fn record_armed(coin: &AccountInfo) -> bool {
    coin.try_borrow_data().map(|d| CoinCut::mode_of(&d) == CUT_VAULT).unwrap_or(false)
}

/// open on the record in the account (an armed coin): count what V gained since the last count
#[cold]
#[inline(never)]
fn cut_open(coin: &AccountInfo, v: u64) -> ProgramResult {
    let mut d = coin.try_borrow_mut_data()?;
    let mut k = CoinCut::load(&d)?;
    k.open(v);
    k.store(&mut d);
    Ok(())
}

/// close on the record in the account (an armed coin): V as the instruction leaves it
#[cold]
#[inline(never)]
fn cut_close(coin: &AccountInfo, v: u64) -> ProgramResult {
    let mut d = coin.try_borrow_mut_data()?;
    let mut k = CoinCut::load(&d)?;
    k.close(v);
    k.store(&mut d);
    Ok(())
}

/// spend on the record in the account (an armed SOL coin's lamport-only instruction): `x` lamports left the vault
#[cold]
#[inline(never)]
fn cut_spend(coin: &AccountInfo, x: u64) -> ProgramResult {
    let mut d = coin.try_borrow_mut_data()?;
    let mut k = CoinCut::load(&d)?;
    k.spend(x);
    k.store(&mut d);
    Ok(())
}

/// An armed SOL coin's fee refund would leave the vault under its floor + the refund + `hold` (what it owes the platform
/// beyond its wSOL): the refund is skipped ("cut"), logged, never an error. Only called with hold > 0.
#[cold]
#[inline(never)]
fn cut_blocks_refund(g: &Global, vault: &AccountInfo, hold: u64) -> Result<bool, ProgramError> {
    let amount = g.fee_refund_lamports.min(abs::MAX_FEE_REFUND_LAMPORTS);
    let blocked = amount > 0 && vault.lamports() < vault_floor()?.saturating_add(amount).saturating_add(hold);
    if blocked {
        msg!("hb:fee_refund skip cut");
    }
    Ok(blocked)
}

/// The end of an armed coin's trade: the keeper's fee refund unless it would leave less above the floor than `hold`
/// (what the coin owes beyond its wSOL; cut_blocks_refund), Coin stored, close at V now (a SOL coin's lamports + `q1` of
/// wSOL; a token coin's `q1`).
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn cut_trade_end<'a>(
    program_id: &Pubkey, g: &Global, c: &mut Coin, coin: &AccountInfo<'a>, caller: &AccountInfo<'a>, vault: &AccountInfo<'a>,
    system: Option<&AccountInfo<'a>>, ixs: Option<&AccountInfo<'a>>, slot: u64, ts: u64, hold: u64, q1: u64, fallback: bool,
) -> ProgramResult {
    if !fallback && (hold == 0 || !cut_blocks_refund(g, vault, hold)?) {
        fee_refund(program_id, g, c, coin, caller, vault, system, ixs, slot, ts)?;
    }
    c.store(&mut coin.try_borrow_mut_data()?);
    cut_close(coin, if c.quote_is_sol == 1 { vault.lamports().saturating_add(q1) } else { q1 })
}

/// wrap of an armed coin: open at `v`, and the lamports its refund must leave (what is owed beyond `wsol`)
#[cold]
#[inline(never)]
fn cut_wrap(coin: &AccountInfo, v: u64, wsol: u64) -> Result<u64, ProgramError> {
    cut_open(coin, v)?;
    Ok(cut_owed(coin, 0)?.saturating_sub(wsol))
}

/// What the armed coin owes now, after a spend of `x` (0 = none) of its lamports (CoinCut::owed_if_spent)
#[cold]
#[inline(never)]
fn cut_owed(coin: &AccountInfo, x: u64) -> Result<u64, ProgramError> {
    Ok(CoinCut::load(&coin.try_borrow_data()?)?.owed_if_spent(x))
}

/// A trade of an armed coin (2.3, 2.5), after the pump call and every check of the trade: no pump-fees SharingConfig in
/// its account list (no_sharing_config); open at V before the call (`quote0`); then, when something is owed, what
/// settle_cut could pay after the trade (`cut_payable`) must cover it, unless the trade did not lower it (a sell
/// bringing quote in): 7140 otherwise (a buy spends; a sell may pay pump's rent in lamports). Returns the lamports the
/// trade's fee refund must leave above the floor (a SOL coin: what is owed beyond its wSOL). `lam0` / `q0` before
/// the pump call, `lam1` / `q1` after it.
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn cut_trade(c: &Coin, coin: &AccountInfo, rest: &[AccountInfo], quote0: u128, lam0: u64, q0: u64, lam1: u64, q1: u64) -> Result<u64, ProgramError> {
    no_sharing_config(rest)?;
    cut_open(coin, quote0.min(u64::MAX as u128) as u64)?;
    let owed = cut_owed(coin, 0)?;
    if owed > 0 {
        let floor = vault_floor()?;
        let (p0, p1) = (cut_payable(c, floor, lam0, q0), cut_payable(c, floor, lam1, q1));
        require!(p1 >= owed || p1 >= p0, HbError::SpendIntoCut);
    }
    Ok(if c.quote_is_sol == 1 { owed.saturating_sub(q1) } else { 0 })
}

/// An armed coin's trade takes no pump-fees SharingConfig after pump's own accounts (design check 17.12, caution 3):
/// if pump ever paid creator fees inside a buy or sell when handed one, they would land in the vault as trade proceeds,
/// out of the cut's count. 7074 (the appended-account rule's error).
#[inline(never)]
fn no_sharing_config(rest: &[AccountInfo]) -> ProgramResult {
    for x in rest.iter() {
        if *x.owner == PUMP_FEES {
            let d = x.try_borrow_data()?;
            require!(!(d.len() >= 8 && d[..8] == DISC_SHARING_CONFIG), HbError::ForeignMarketAccount);
        }
    }
    Ok(())
}

/// num of the cut for a vault share (9 500 or 10 000) and the burner's own share in the same sharing config (the sum of
/// its entries): 2 000 - burner. At 9 500 the burner holds at most the other 500; at 10 000 it holds nothing (the vault
/// is the sole shareholder). Anything else: 7026.
fn cut_num(vault_bps: u16, burner_bps: u32) -> Result<u16, ProgramError> {
    let room = 10_000u32.checked_sub(vault_bps as u32).ok_or(HbError::SharesMismatch)?;
    require!(burner_bps <= room && burner_bps <= PLATFORM_SHARE_BPS as u32, HbError::SharesMismatch);
    Ok(PLATFORM_SHARE_BPS - burner_bps as u16)
}

/// Event `Program data: ` + base64 of "hbC0" and 40 bytes: a cut record armed (register_coin, register_legacy in exact
/// mode, arm_cut): cut_in, pre, seen, slot (u64 each), num u16, den u16, mode u8, flags u8, 2 zero bytes.
fn armed_event(k: &CoinCut, slot: u64) {
    let mut ev = [0u8; 40];
    for (i, v) in [k.cut_in, k.pre, k.seen, slot].iter().enumerate() {
        ev[8 * i..8 * i + 8].copy_from_slice(&v.to_le_bytes());
    }
    ev[32..34].copy_from_slice(&k.num.to_le_bytes());
    ev[34..36].copy_from_slice(&k.den.to_le_bytes());
    ev[36] = k.mode;
    ev[37] = k.flags;
    solana_program::log::sol_log_data(&[b"hbC0", &ev]);
}

/// Shared by register_coin and register_legacy. Both read pump: the curve's creator is the
/// mint's sharing config, the sharing config is pump-fees' PDA of the mint, active, admin-revoked. A new coin's
/// shareholders are {vault 7 500, burner 2 000, one creator address 500} in any order, or an
/// outside coin's {vault 9 500, others} / {vault 10 000}. A legacy coin's shareholders name the legacy wallet (bps > 0),
/// never this coin's vault, and the stored split charges neither the platform nor infra when it already holds a share.
/// The coin's mint is SPL Token or Token-2022 (17.12 evening); account 11 is that program, and the vault's coin account
/// is the associated account under it. An SPL mint must be initialized with no mint and no freeze authority (7022): a
/// freeze authority could freeze the vault's coin account.
/// An outside coin (9 500 / 10 000) is armed for the cut (CoinCut mode 1): what the vault held before this instruction
/// (its lamports plus the wSOL of its quote account for a SOL coin, the quote token for a token coin: fees pump paid,
/// gifts) is read before any CPI (design check must-fix 2) and counted as cut_in; the payer's top-up is not.
/// `trusted`: config_admin signed register_legacy. For register_coin it is true when Global.keeper or config_admin (not
/// the default key) signed as any of its accounts (the keeper co-signs the heart's setup transaction). The pair rule may
/// then clamp quote_scale (check_pair).
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn register_inner(program_id: &Pubkey, accounts: &[AccountInfo], legacy: Option<LegacyTerms>, trusted: bool) -> ProgramResult {
    let a = accs(accounts, 14)?;
    let (payer, global, coin, vault, mint, curve, sharing, quote_mint) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5], &a[6], &a[7]);
    let (vault_base, vault_quote, system, base_prog, quote_prog, ata_prog) = (&a[8], &a[9], &a[10], &a[11], &a[12], &a[13]);
    require!(payer.is_signer, HbError::MissingSignature);
    let g = load_global(program_id, global)?;
    // the coin's own token program: its mint's owner, SPL Token (pump create v1) or Token-2022 (create_v2)
    require!((*mint.owner == TOKEN_2022 || *mint.owner == SPL_TOKEN) && *base_prog.key == *mint.owner, HbError::MintNotToken2022);
    if *mint.owner == SPL_TOKEN {
        let d = mint.try_borrow_data()?;
        // initialized, no mint authority (COption tag 0..4), no freeze authority (46..50)
        require!(d.len() >= 82 && d[45] == 1 && d[0..4] == [0u8; 4] && d[46..50] == [0u8; 4], HbError::UnsupportedCoin);
    }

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

    // the quote, three ways in: SOL; a token on one of Global's slots (USDC / WBTC, compiled bounds, quote_kind 0); or
    // a graduated pump coin quoted in SOL (the pair rule, check_pair: quote_kind 1, its quote_scale and fuel reference)
    let quote_is_sol = curve_quote == Pubkey::default() || curve_quote == WSOL;
    let mut pair = PairTerms::default();
    if quote_is_sol {
        require!(*quote_mint.key == WSOL && *quote_prog.key == SPL_TOKEN, HbError::QuoteNotAllowed);
    } else {
        require!(*quote_mint.key == curve_quote, HbError::QuoteNotAllowed);
        require!((*quote_prog.key == SPL_TOKEN || *quote_prog.key == TOKEN_2022) && quote_mint.owner == quote_prog.key, HbError::QuoteNotAllowed);
        if g.quote(&curve_quote).is_none() {
            let is = |k: &Pubkey| (g.keeper != Pubkey::default() && *k == g.keeper) || (g.config_admin != Pubkey::default() && *k == g.config_admin);
            let trusted = trusted || accounts.iter().any(|x| x.is_signer && is(x.key));
            pair = check_pair(quote_mint, quote_prog.key, curve, accounts.get(14..).unwrap_or(&[]), trusted)?;
        }
    }

    // the vault and the coin state
    let (vault_pda, vault_bump) = Pubkey::find_program_address(&[SEED_VAULT, mint.key.as_ref()], program_id);
    require!(vault_pda == *vault.key, HbError::WrongVaultAccount);
    require!(*vault.owner == SYSTEM && vault.data_is_empty(), HbError::VaultNotSystemOwned);
    let (coin_pda, coin_bump) = Pubkey::find_program_address(&[SEED_COIN, mint.key.as_ref()], program_id);
    require!(coin_pda == *coin.key, HbError::WrongCoinAccount);
    require!(coin.data_is_empty() && *coin.owner == SYSTEM, HbError::AlreadyInitialized);

    // the sharing config: pump-fees PDA of the mint, active, admin revoked. Returns (creator, vault share, the cut's num
    // and den: num 0 = no cut)
    let (creator, vault_share_bps, cut_mode, cut_num_bps, cut_den_bps) = {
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
                // - outside 95 %: the vault holds exactly 9 500 bps, listed once; any other shareholders (the burner's
                //   own entries, summed, at most the other 500).
                // - outside 100 % (old form): the vault is the sole shareholder with 10 000 bps.
                // pump pays every shareholder in one instruction, so every shareholder but
                // the vault and the burner must be payable by pump; its account is passed from index 14 on.
                require!(n >= 1 && sd.len() >= S::SHAREHOLDERS + n * S::SHAREHOLDER_SIZE, HbError::SharesMismatch);
                let (mut vault_bps, mut vault_seen, mut burner_seen, mut burner_bps, mut burner_sum) = (0u16, 0u32, 0u32, 0u16, 0u32);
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
                        burner_sum += bps as u32;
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
                        (creator, VAULT_SHARE_BPS, CUT_NONE, 0, 0)
                    }
                    // a coin launched elsewhere: the platform's 20 % is the program's cut (UPGRADE_ALL_COINS.md 2.1)
                    OUTSIDE_VAULT_SHARE_BPS => (Pubkey::default(), OUTSIDE_VAULT_SHARE_BPS, CUT_VAULT, cut_num(OUTSIDE_VAULT_SHARE_BPS, burner_sum)?, OUTSIDE_VAULT_SHARE_BPS),
                    OUTSIDE_SOLE_SHARE_BPS => {
                        require!(n == 1, HbError::SharesMismatch);
                        (Pubkey::default(), OUTSIDE_SOLE_SHARE_BPS, CUT_VAULT, cut_num(OUTSIDE_SOLE_SHARE_BPS, 0)?, OUTSIDE_SOLE_SHARE_BPS)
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
                let (mut wallet_sum, mut burner_sum) = (0u32, 0u32);
                for i in 0..n {
                    let o = S::SHAREHOLDERS + i * S::SHAREHOLDER_SIZE;
                    let k = key_at(&sd, o)?;
                    let bps = u16::from_le_bytes(sd[o + 32..o + 34].try_into().unwrap());
                    require!(k != vault_pda, HbError::VaultIsShareholder);
                    if k == t.wallet && bps > 0 {
                        seen_wallet = true;
                    }
                    if k == t.wallet {
                        wallet_sum += bps as u32;
                    }
                    if k == g.burner && bps > 0 {
                        burner_holds = true;
                        burner_sum += bps as u32;
                    }
                    if k == g.infra && bps > 0 {
                        infra_holds = true;
                    }
                }
                require!(seen_wallet, HbError::LegacyWalletNotShareholder);
                require!(!(burner_holds && t.platform_bps > 0) && !(infra_holds && t.infra_bps > 0), HbError::LegacyShareTwice);
                if t.exact_bps == 0 {
                    (Pubkey::default(), 0, CUT_NONE, 0, 0)
                } else {
                    // exact mode: the platform's 20 % of the total, counted over the coin's life (3.5)
                    require!(t.platform_bps == 0 && wallet_sum == t.exact_bps as u32, HbError::LegacyShareMismatch);
                    require!(burner_sum < PLATFORM_SHARE_BPS as u32, HbError::LegacyShareTwice);
                    (Pubkey::default(), 0, CUT_LEGACY, PLATFORM_SHARE_BPS - burner_sum as u16, t.exact_bps)
                }
            }
        }
    };

    let (vb, _) = ata_address(&vault_pda, mint.key, mint.owner);
    require!(vb == *vault_base.key, HbError::WrongVaultBaseAccount);
    let (vq, _) = ata_address(&vault_pda, quote_mint.key, quote_prog.key);
    require!(vq == *vault_quote.key, HbError::WrongVaultQuoteAccount);

    let clock = Clock::get()?;

    // an outside coin: what the vault holds before this instruction's first CPI (fees pump paid, gifts) is the cut's
    // first count (must-fix 2: a SOL coin's lamports and the wSOL of its quote account if pump or anyone opened it; a
    // token coin's quote account if it exists)
    let pre = if cut_mode == CUT_VAULT {
        let q = token_amount_or_zero(vault_quote)?;
        if quote_is_sol { vault.lamports().saturating_add(q) } else { q }
    } else {
        0
    };

    // create: coin state, the vault's token accounts (base now; a paired coin's quote now, wSOL at migration),
    // and top the vault up to rent + the compiled reserve so distributions never meet an empty account
    create_pda(payer, coin, COIN_LEN, program_id, &[SEED_COIN, mint.key.as_ref(), &[coin_bump]])?;
    create_ata_idempotent(payer, vault_base, vault, mint, system, base_prog, ata_prog)?;
    if !quote_is_sol {
        create_ata_idempotent(payer, vault_quote, vault, quote_mint, system, quote_prog, ata_prog)?;
    }
    // a paired coin's vault receives no lamports from distributions (they pay the token), yet pays pump's volume
    // accumulator rent (2 x 682 375 lamports, curve and pool) in lamports: it is funded for that too
    let need = rent_exempt(0)?.saturating_add(abs::RESERVE_LAMPORTS).saturating_add(if quote_is_sol { 0 } else { g.rent_allowance });
    if vault.lamports() < need {
        system_transfer(payer, vault, need - vault.lamports(), &[])?;
    }

    let mut c = Coin {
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
        quote_scale: pair.scale, quote_kind: pair.kind, quote_depth: pair.depth,
        fuels: 0, total_fuel_quote: 0, total_fuel_lamports: 0, last_fuel_slot: 0, fuel_ref_q64: pair.fuel_ref,
    };
    // no signer at registration (the record at 920..1008 of the new account is zero): set_coin_signer names one
    // the keeper rules: the curve's spot is the coin's first observation, in the registration slot, so it is R3's
    // reference from the next slot on (re-check 16.12: before, a coin's first keeper trade had no reference). As with
    // migrate_venue, only CUR is written: a push before the registration in its own slot is not a reference there.
    let ref_rate = crate::rules::effective(&g.rules, now_ts(&clock)).ref_rate;
    crate::rules::seed(&mut c, ref_rate, curve_spot, clock.slot);
    let mut d = coin.try_borrow_mut_data()?;
    c.store(&mut d);
    if cut_mode != CUT_NONE {
        // mode 1: cut_in = pre (counted), seen = V now (the top-up is not counted); mode 2: everything from the sweeps
        let seen = if cut_mode == CUT_VAULT { vault_value(&c, vault, vault_quote)? } else { 0 };
        let k = CoinCut { mode: cut_mode, flags: 0, num: cut_num_bps, den: cut_den_bps, seen, cut_in: pre, paid: 0, pre, last_slot: 0, settles: 0 };
        k.store(&mut d);
        armed_event(&k, clock.slot);
    }
    drop(d);
    msg!("hb:register_coin {} sol={} legacy={} creator={} vault_bps={} pair={} scale={} cut={}", mint.key, quote_is_sol, legacy.is_some(), creator, vault_share_bps, pair.kind, pair.scale, cut_mode);
    Ok(())
}

// ---------------------------------------------------------------- 10 register_legacy (config_admin + the wallet)

/// Accounts: config_admin [s], then the 14 accounts of register_coin (slot 6 = the mint's sharing config, as there),
/// then 15 the legacy wallet [s] (the old keyed wallet the mint's fee share pays), 16 its marker [w]
/// (PDA ["legacy", wallet]), then 17.. (optional) what register_coin takes from 14 on: for a coin quoted in a pump coin,
/// the pair's canonical pool against WSOL and its two token accounts (the pair rule). Args: platform_bps u16, infra_bps
/// u16 (each under its compiled-in maximum), then optionally wallet_share_bps u16 (17.12 evening, legacy exact mode):
/// the wallet's share in the sharing config (the sum of its entries must equal it, 5 000..=10 000), platform_bps must be
/// 0 (else 7141); the platform's part of each sweep / deposit is then counted by the cut record (CoinCut mode 2, num =
/// 2 000 - the burner's own share, den = wallet_share_bps; the burner at 2 000 or more: 7078), so it gets exactly 20 %
/// of the coin's total creator fees over the coin's life (a keyed Way 2 wallet at 9 500: 2 000 / 9 500 of each sweep,
/// which no whole-bps split can express). Without it everything runs as before. config_admin signs, so a pair coin's
/// quote_scale may be clamped (check_pair).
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
    let exact = if r.done() { 0 } else { r.u16()? };
    require!(r.done(), HbError::InvalidInstruction);
    require!(p <= abs::MAX_LEGACY_PLATFORM_BPS && i <= abs::MAX_LEGACY_INFRA_BPS, HbError::ValueOutOfBounds);
    if exact != 0 || args.len() > 4 {
        require!(
            p == 0 && (abs::MIN_LEGACY_EXACT_SHARE_BPS..=abs::MAX_LEGACY_EXACT_SHARE_BPS).contains(&exact),
            HbError::LegacyShareMismatch
        );
    }
    let (wallet, marker) = (&a[15], &a[16]);
    require!(wallet.is_signer, HbError::MissingSignature);
    require!(
        *wallet.key != Pubkey::default() && *wallet.key != g.burner && *wallet.key != g.infra
            && *wallet.owner == SYSTEM && wallet.data_is_empty(),
        HbError::WrongLegacyWallet
    );
    let mint = *a[5].key;
    let terms = Some(LegacyTerms { platform_bps: p, infra_bps: i, wallet: *wallet.key, exact_bps: exact });
    if a.len() > 17 {
        // the register_coin list: its 14 fixed accounts, then the accounts after the marker as its accounts 14..
        let mut v: Vec<AccountInfo> = a[1..15].to_vec();
        v.extend_from_slice(&a[17..]);
        register_inner(program_id, &v, terms, true)?;
    } else {
        register_inner(program_id, &a[1..15], terms, true)?;
    }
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

/// A legacy coin's cut record when it was registered in exact mode (CoinCut mode 2), or None (the stored whole-bps
/// split, as before). Such a coin's sweep / deposit must write the record every time, so Coin must be writable
/// (7142, design check must-fix 6: with a stale record each payment would round on its own).
fn legacy_cut(coin: &AccountInfo) -> Result<Option<CoinCut>, ProgramError> {
    let d = coin.try_borrow_data()?;
    if CoinCut::mode_of(&d) != CUT_LEGACY {
        return Ok(None);
    }
    require!(coin.is_writable, HbError::CutRecordReadOnly);
    Ok(Some(CoinCut::load(&d)?))
}

/// legacy exact mode (3.5): (platform, infra, vault) of `amount`, the platform's part counted over the coin's life:
/// p = floor((cut_in + amount) x num / den) - paid, i = floor(amount x infra_bps / 10 000), v = amount - p - i; the
/// record takes amount into cut_in and p into paid. The wallet's share is at least 5 000 bps, so p <= 0.4 x amount + 1
/// and p + i <= amount; checked anyway.
fn legacy_split_exact(c: &Coin, k: &mut CoinCut, amount: u64) -> Result<(u64, u64, u64), ProgramError> {
    let total = k.cut_in.checked_add(amount).ok_or(HbError::MathOverflow)?;
    let p = CoinCut::due(total, k.num, k.den).saturating_sub(k.paid);
    let i = (amount as u128 * c.legacy_infra_bps as u128 / BPS) as u64;
    let v = amount.checked_sub(p).and_then(|x| x.checked_sub(i)).ok_or(HbError::MathOverflow)?;
    k.cut_in = total;
    k.paid = k.paid.saturating_add(p);
    Ok((p, i, v))
}

fn check_payouts(g: &Global, platform: &AccountInfo, infra: &AccountInfo) -> ProgramResult {
    require!(*platform.key == g.burner && *infra.key == g.infra, HbError::WrongPayoutAccount);
    Ok(())
}

// ---------------------------------------------------------------- 11 deposit_legacy (anyone)

/// Accounts: payer [s,w], global, coin, vault [w], platform [w] (= Global.burner), infra [w] (= Global.infra), system.
/// Args: amount u64. The payer's lamports go out in the coin's stored split; the vault gets the rest. A coin registered
/// in exact mode (CoinCut mode 2) takes Coin [w] (7142) and splits by its cut record (legacy_split_exact).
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
    let mut cut = legacy_cut(coin)?;
    let (p, i, v) = match cut.as_mut() {
        Some(k) => legacy_split_exact(&c, k, amount)?,
        None => legacy_split(&c, amount),
    };
    if p > 0 { system_transfer(payer, platform, p, &[])?; }
    if i > 0 { system_transfer(payer, infra, i, &[])?; }
    if v > 0 { system_transfer(payer, vault, v, &[])?; }
    if let Some(k) = cut {
        k.store(&mut coin.try_borrow_mut_data()?);
    }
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
/// ["legacy", wallet], written by register_legacy); optional: 8 system, 9 the instructions sysvar (LAST): with them, the
/// caller [w] and Coin [w], a sweep by an actor of the coin carries the fee refund (tag 12 in REFUND_TAGS; anyone else:
/// no refund, the sweep runs the same).
/// The old keyed wallet, once its owner signed System `assign` to hb_vault, is a program-owned account with no data:
/// its lamports above the rent minimum go out in the stored split. No destination is taken from the caller: the
/// marker names the one mint whose vault the wallet pays. A coin registered in exact mode (CoinCut mode 2) takes Coin
/// [w] whoever sweeps (7142) and splits by its cut record (legacy_split_exact), written at every sweep.
#[inline(never)] // each handler keeps its own stack frame (SBF frames are 4 KiB)
fn sweep_legacy(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let a = accs(accounts, 8)?;
    let (caller, global, coin, wallet, vault, platform, infra, marker) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5], &a[6], &a[7]);
    require!(caller.is_signer, HbError::MissingSignature);
    let g = load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    require!(c.legacy == 1, HbError::NotLegacy);
    require!(*wallet.key == c.legacy_wallet && wallet.owner == program_id && wallet.data_is_empty(), HbError::WrongLegacyWallet);
    check_legacy_marker(program_id, marker, wallet.key, &c.mint)?;
    check_vault(program_id, &c, vault)?;
    check_payouts(&g, platform, infra)?;
    let floor = rent_exempt(0)?;
    let amount = wallet.lamports().saturating_sub(floor);
    require!(amount > 0, HbError::ZeroAmount);
    let mut cut = legacy_cut(coin)?;
    let (p, i, v) = match cut.as_mut() {
        Some(k) => legacy_split_exact(&c, k, amount)?,
        None => legacy_split(&c, amount),
    };
    // the fee refund of an actor's sweep (a moved coin's standalone sweep is then paid back like its trades). Only in
    // the refund form (System as account 8, the instructions sysvar last, Coin writable); the old 8-account form and
    // every other caller run exactly as before and store nothing. Every check of the sweep is done by now and the
    // moves below cannot fail. The refund is a CPI and comes BEFORE them: the runtime refuses a CPI while lamports
    // moved by hand are still unbalanced among the accounts it has seen. So it is paid from what the vault held before
    // this sweep's share arrives (a vault at its floor skips it: "floor").
    if a.len() > 9 && coin.is_writable {
        let clock = Clock::get()?;
        if fee_refund(program_id, &g, &mut c, coin, caller, vault, a.get(8), trailing_ixs_sysvar(a), clock.slot, now_ts(&clock))? > 0 {
            c.store(&mut coin.try_borrow_mut_data()?);
        }
    }
    **wallet.try_borrow_mut_lamports()? -= amount;
    **platform.try_borrow_mut_lamports()? += p;
    **infra.try_borrow_mut_lamports()? += i;
    **vault.try_borrow_mut_lamports()? += v;
    if let Some(k) = cut {
        k.store(&mut coin.try_borrow_mut_data()?);
    }
    msg!("hb:sweep_legacy vault={} platform={} infra={}", v, p, i);
    Ok(())
}

// ---------------------------------------------------------------- 6 migrate_venue (anyone)

/// Accounts: payer [s,w], global, coin [w], vault, curve, pool, pool_base, pool_quote, quote_mint, vault_quote [w],
///           system, quote_token_program, ata_program. When the payer is an actor of the coin and the vault is passed
///           [w], the switch carries the fee refund (with the instructions sysvar as a 14th, last account).
/// The vault's quote account (a SOL coin's wSOL account; a paired coin's was opened at registration): when the vault
/// is passed [w] and holds at least its floor (rent-exempt(0) + RESERVE_LAMPORTS) + what the account still needs
/// + one fee refund, the VAULT pays that rent itself (the lamports stay in the vault's own token account); otherwise
/// the payer does, as before. Whoever calls, this happens once per coin (venue 0 -> 1).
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
        // Best effort: poke and the fallback read the pin strictly, the keeper rules loosely (rules::market). When sigma
        // or the LP supply does not parse (pool shorter than 287 bytes, sigma < 0 or > u64, LP supply 0: a pump admin
        // change or a layout move), the venue still switches and the pin is left empty (pool_lp_supply 0): poke and the
        // fallback refuse 7087 until recentre_pool (anyone, the value read from the pool) or repin_pool sets it, while
        // the keeper can trade the graduated coin (its rules then use the no-pin bound of rules::market).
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
    // an armed coin (the platform's cut): open before any CPI (V now, what came from outside since the last count)
    let armed = is_armed(&c, coin);
    let owed = if armed {
        cut_open(coin, vault_value(&c, vault, vault_quote)?)?;
        cut_owed(coin, 0)?
    } else {
        0
    };
    // the vault pays its own quote account when it can: not created yet, the vault writable, and after it the vault
    // still holds its floor, one refund and what it owes the platform. (A coin quoted in a token had it opened at
    // registration: nothing to pay.)
    let need = if is_uncreated(vault_quote) { rent_exempt(token_layout::BASE_LEN)?.saturating_sub(vault_quote.lamports()) } else { 0 };
    let keep = rent_exempt(0)?.saturating_add(abs::RESERVE_LAMPORTS).saturating_add(g.fee_refund_lamports.min(abs::MAX_FEE_REFUND_LAMPORTS)).saturating_add(owed);
    let lam_before = vault.lamports();
    if need > 0 && c.quote_is_sol == 1 && vault.is_writable && vault.lamports() >= keep.saturating_add(need) {
        let bump = [c.vault_bump];
        let mint_key = c.mint;
        create_ata_idempotent_signed(vault, vault_quote, quote_mint, system, quote_prog, ata_prog, &vault_seeds(&mint_key, &bump))?;
        require!(*vault.owner == SYSTEM && vault.data_is_empty(), HbError::VaultChangedByCpi);
        msg!("hb:migrate_venue vault paid {}", need);
    } else {
        create_ata_idempotent(payer, vault_quote, vault, quote_mint, system, quote_prog, ata_prog)?;
    }
    if armed {
        // the vault's own payment is not inflow; lamports someone sent to the account's address before it existed
        // became wSOL inside the create: counted (open again)
        cut_spend(coin, lam_before.saturating_sub(vault.lamports()))?;
        cut_open(coin, vault_value(&c, vault, vault_quote)?)?;
    }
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
    // the keeper rules: the pool spot is the coin's latest observation in this slot and R3's reference from the next
    // slot on; a keeper trade in this slot is measured against the curve's latest keeper spot (rules::seed)
    let ref_rate = crate::rules::effective(&g.rules, now_ts(&clock)).ref_rate;
    crate::rules::seed(&mut c, ref_rate, spot, slot);
    msg!("hb:migrate_venue pool={}", pool.key);
    // the keeper's fee refund when the keeper pays for the switch (vault passed [w]); anyone else: no refund
    let hold = if armed && c.quote_is_sol == 1 { cut_owed(coin, 0)?.saturating_sub(token_amount_or_zero(vault_quote)?) } else { 0 };
    if hold == 0 || !cut_blocks_refund(&g, vault, hold)? {
        fee_refund(program_id, &g, &mut c, coin, payer, vault, Some(system), trailing_ixs_sysvar(a), slot, now_ts(&clock))?;
    }
    c.store(&mut coin.try_borrow_mut_data()?);
    if armed {
        cut_close(coin, vault_value(&c, vault, vault_quote)?)?;
    }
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
/// The value is read, never supplied. The keeper rules read the pin only loosely (rules::market: within half of it).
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
/// An armed coin (the cut): a wrap moves V nowhere (lamports into the vault's own wSOL account). With Coin [w] it opens
/// after the first sync_native (so lamports someone sent to the wSOL account are counted) and closes after its refund;
/// with Coin read-only nothing is stored and what sync_native folded in is counted at the next open.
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
    if g.fee_refund_lamports > 0 && !is_actor(&g, coin, caller) {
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
    // an armed coin with Coin [w]: open at V after the first sync_native (the wrap itself moved V nowhere: lamports into
    // the vault's own wSOL account, checked to the unit), so the refund keeps what is owed beyond the wSOL
    let armed = coin.is_writable && is_armed(&c, coin);
    let hold = if armed { cut_wrap(coin, vault.lamports().saturating_add(q0 + amount), q0 + amount)? } else { 0 };
    let refunded = if hold > 0 && cut_blocks_refund(&g, vault, hold)? { 0 } else { fee_refund(program_id, &g, &mut c, coin, caller, vault, Some(system), trailing_ixs_sysvar(a), clock.slot, now_ts(&clock))? };
    if refunded > 0 {
        c.store(&mut coin.try_borrow_mut_data()?);
    }
    if armed {
        cut_close(coin, vault.lamports().saturating_add(q0 + amount))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 4 burn (keeper only)

/// Accounts: caller [s] (the keeper), global, coin [w], vault, vault_base [w], mint [w], token program (the coin's own:
/// its mint's owner, SPL Token or Token-2022), 7 system (optional: with it, the vault [w], the keeper [w] and the
/// instructions sysvar as the last account 8, the burn carries the fee refund). Args: amount u64.
/// An armed SOL coin (the cut): the refund is the burn's only move of V (lamports): it is recorded (CoinCut::spend), and
/// skipped ("cut") when it would leave less than the vault owes.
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
    require!(is_actor(&g, coin, caller), HbError::BurnKeeperOnly);
    check_vault(program_id, &c, vault)?;
    require!(*vault_base.key == c.vault_base, HbError::WrongVaultBaseAccount);
    require!(*mint.key == c.mint, HbError::WrongMint);
    // the coin's own token program: its mint's owner (see trade)
    require!(*t22.key == *mint.owner, HbError::WrongProgramId);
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
    let armed = c.quote_is_sol == 1 && is_armed(&c, coin);
    let (lam0, hold) = if armed { (vault.lamports(), cut_owed(coin, g.fee_refund_lamports.min(abs::MAX_FEE_REFUND_LAMPORTS))?) } else { (0, 0) };
    if hold == 0 || !cut_blocks_refund(&g, vault, hold)? {
        fee_refund(program_id, &g, &mut c, coin, caller, vault, a.get(7), trailing_ixs_sysvar(a), clock.slot, now_ts(&clock))?;
    }
    c.store(&mut coin.try_borrow_mut_data()?);
    if armed {
        cut_spend(coin, lam0.saturating_sub(vault.lamports()))?;
    }
    msg!("hb:burn {}", amount);
    Ok(())
}

// ---------------------------------------------------------------- 3 trade (keeper, or anyone in fallback)

/// Accounts:
///   0 caller [s]  1 global  2 coin [w]  3 vault [w]  4 vault_base [w]  5 vault_quote [w]
///   6 market [w] (curve or pool)  7 market_base  8 market_quote (the pool's token accounts; on the curve any account)
///   9 the coin's token program (its mint's owner: Token-2022, or SPL Token for a pump create-v1 coin)  10 mint [w]
///   11 target program (pump or PumpSwap)  12.. the pump instruction's own accounts
/// Args: side u8 (0 buy, 1 sell), allow index u8, amount u64 (quote in for a buy, base in for a sell),
///       limit u64 (min base out / min quote out), reason u8 (a label for the log; no check reads it).
/// A keeper trade may complete the curve. Its bounds are custody (the vault and its token accounts unchanged by the
/// call, base and quote moving the trade's way, at most amount (+ rent_allowance of rent), min-out, the compiled
/// lamport floor) and the keeper rules R1-R5 (rules.rs), which read the market from the pump list's pinned accounts
/// just before and just after the call and the vault's own balance changes, never `amount`, `limit` or `reason`.
/// A fallback buy keeps its own compiled bounds (abs::FALLBACK_*) and is not subject to R1-R5.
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
    let fallback = matches!(role(&g, &c, coin, caller, slot, ts)?, Role::Fallback);
    require!(!(fallback && !buy), HbError::FallbackSellNotAllowed);

    // pinned addresses
    check_vault(program_id, &c, vault)?;
    require!(*vault_base.key == c.vault_base, HbError::WrongVaultBaseAccount);
    require!(*vault_quote.key == c.vault_quote, HbError::WrongVaultQuoteAccount);
    require!(*mint.key == c.mint, HbError::WrongMint);
    // the coin's own token program: its mint's owner (design check 17.12, must-fix 5: read at every use, never stored).
    // register_coin / register_legacy refused a mint owned by anything but SPL Token or Token-2022 and pinned vault_base
    // as the associated account under that owner; a mint's owner never changes (only its token program could reassign
    // it, and neither does), so this one comparison carries both, at the cost of the Token-2022 comparison it replaces.
    require!(*t22.key == *mint.owner, HbError::WrongProgramId);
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
    check_pump_accounts(&c, vault.key, t22.key, rest)?;

    require!(amount > 0, HbError::ZeroAmount);
    let sol = c.quote_is_sol == 1;
    let rent_allowance = g.rent_allowance.clamp(abs::MIN_RENT_ALLOWANCE, abs::MAX_RENT_ALLOWANCE) as u128;

    // ---- before: the vault's own balances (custody), and the lamports of the vault's volume accumulator at its
    // compiled position (the keeper rules count rent pump takes for it as rent, not as price)
    let lam0 = vault.lamports();
    let b0 = token_amount_or_zero(vault_base)?;
    let q0 = token_amount_or_zero(vault_quote)?;
    let quote0: u128 = if sol { lam0 as u128 + q0 as u128 } else { q0 as u128 };
    let vpos = ids::venue_pos(c.venue);
    let acc = &rest[vpos.volume_acc as usize];
    let acc0 = acc.lamports();
    // appended addresses with nothing at them yet, for appended_rent after the call (read there by a keeper trade on a
    // SOL curve: the one case where rent and price are both lamports of the vault)
    let app_empty = if rest.len() > vpos.len as usize { appended_empty(&rest[vpos.len as usize..]) } else { 0 };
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
    // the keeper rules before the call (rules::pre): the coin's per-slot state, R4, the market and the trade's deviation
    // from the reference. The market is read from the pump list's pinned accounts (check_pump_accounts), not from 6-8.
    let rules = crate::rules::effective(&g.rules, ts);
    let (km, kmb, kmq) = (&rest[vpos.market as usize], &rest[vpos.market_base as usize], &rest[vpos.market_quote as usize]);
    let kpre = if fallback { crate::rules::Pre::default() } else { crate::rules::pre(&mut c, &rules, buy, slot, km, kmb, kmq)? };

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
    check_vault_token_after(vault_base, &snap_b, &c.mint, vault.key, t22.key)?;
    check_vault_token_after(vault_quote, &snap_q, &c.quote_mint, vault.key, &c.quote_program)?;
    // appended accounts, as pump left them (an address that was empty before the call included). This second look is
    // part of the rule, not a repeat: an empty address and a zeroed account of token-account length pass the look
    // before the call, and only this one refuses what pump made of them.
    if rest.len() > vpos.len as usize {
        check_appended(c.venue, vault.key, &c.mint, &c.quote_mint, &c.vault_base, &c.vault_quote, rest)?;
    }
    let lam1 = vault.lamports();
    let b1 = token_amount_or_zero(vault_base)?;
    let q1 = token_amount_or_zero(vault_quote)?;
    let quote1: u128 = if sol { lam1 as u128 + q1 as u128 } else { q1 as u128 };
    // an armed coin (the platform's cut): open at V before the pump call (quote0: what came from outside since the last
    // count; the record is written now, nothing between the two readings touched it) and the reserve (cut_trade)
    let armed = is_armed(&c, coin);
    let hold = if armed { cut_trade(&c, coin, rest, quote0, lam0, q0, lam1, q1)? } else { 0 };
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

    // ---- the keeper rules after the call (rules::post): R1, R2, R3, R5, on the quote the trade moved, rent apart. In a
    // SOL pool the quote is wSOL and every lamport the vault lost is rent (as custody counts it). On a SOL curve the quote
    // is lamports, and the rent is the vault's volume accumulator's lamport gain in this call plus the rent of the
    // accounts pump opened in it at appended addresses (appended_rent), together at most rent_allowance: a
    // coin moved into its vault with tokens but no accumulator pays that rent out of its first curve sale's proceeds,
    // and the sale's price is what pump paid for the tokens, before that rent. A token quote moves only the token.
    if !fallback {
        let pool_sol = sol && c.venue == 1;
        let (x0, x1) = if pool_sol { (q0 as u128, q1 as u128) } else { (quote0, quote1) };
        let rent = if sol && !pool_sol {
            let mut gain = acc.lamports().saturating_sub(acc0);
            if app_empty != 0 {
                gain = gain.saturating_add(appended_rent(&rest[vpos.len as usize..], app_empty)?);
            }
            (gain as u128).min(rent_allowance)
        } else {
            0
        };
        let (notional, tokens) = if buy { (x0.saturating_sub(x1).saturating_sub(rent), got_b) } else { ((x1 + rent).saturating_sub(x0), sold_b) };
        crate::rules::post(&mut c, &rules, &kpre, buy, notional, tokens, ts, km, kmb, kmq)?;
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
        // the per-buy floor: a paired coin's from its quote_scale (the value of 0.0001 SOL in its pair at create); SOL and
        // Global-slot coins keep the compiled ones
        let floor = if c.quote_kind == 1 {
            (c.quote_scale / abs::PAIR_FALLBACK_FLOOR_DIVISOR).max(1)
        } else {
            abs::fallback_min_trade(if sol { None } else { Some(&c.quote_mint) }).ok_or(HbError::QuoteBoundsNotCompiled)?
        } as u128;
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
    let system = rest.get(ids::venue_pos(c.venue).system as usize);
    if armed {
        cut_trade_end(program_id, &g, &mut c, coin, caller, vault, system, ixs_sysvar, slot, ts, hold, q1, fallback)?;
    } else {
        if !fallback {
            fee_refund(program_id, &g, &mut c, coin, caller, vault, system, ixs_sysvar, slot, ts)?;
        }
        c.store(&mut coin.try_borrow_mut_data()?);
    }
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

/// Fee refund: each coin's vault pays the network fees of its actors' transactions for that coin. At the end of an
/// instruction of an actor (is_actor: Global.keeper, or this coin's live signer) that did real work for this coin (trade,
/// burn, wrap, migrate_venue, sweep_legacy, fuel, fund_signer, and a keeper_touch that was due), the vault pays the actor
/// that signed it Global.fee_refund_lamports (at most abs::MAX_FEE_REFUND_LAMPORTS) by a System transfer the vault
/// signs. It moves lamports only from this coin's vault to that actor ("keeper" below); no instruction does it on
/// its own. Every condition is checked first and a miss SKIPS the refund (logged "hb:fee_refund skip ..."): it
/// does not refuse, delay or shrink the instruction it rides on.
/// - `keeper` signed and is an actor of this coin (anyone else, a fallback caller, a former keeper after a rotation, a
///   signer of another coin, a signer named before the last epoch bump: no refund);
/// - no pause runs (trade, burn and keeper_touch are refused anyway; wrap and migrate_venue run but pay nothing);
/// - no refund was paid for this coin in this slot: a keeper key takes at most one refund per coin per slot, and a
///   transaction holding several of the coin's instructions (wrap + trade + burn) is refunded once, as it pays one fee;
/// - the System program is passed (`system`), and the keeper, the vault and Coin are writable;
/// - one refund per TRANSACTION: the instruction is top level (a program calling hb_vault gets no refund), the
///   instructions sysvar is passed as its last account (`ixs`), and every top-level hb_vault instruction of the
///   transaction that may pay a refund (REFUND_TAGS: 3, 4, 5, 6, 12, 15, 16, 18) names this same Coin as account 2. A transaction naming
///   two coins pays none ("batched"). With once per coin per slot, a transaction holds at most one refund for the one
///   fee it pays, so a keeper key gains at most refund - 5 000 per transaction;
/// - the vault keeps its floor after it: rent_exempt(0) + abs::RESERVE_LAMPORTS, plus Global.rent_allowance on a coin
///   quoted in a token (that coin's lamports are only there to pay pump's account rent; its money is the token);
/// - the keeper's account is rent-exempt after it (a credit to a rent-paying account would fail the transaction). A
///   keeper that holds 0 lamports and only co-signs therefore never receives a refund ("keeper rent");
/// - (17.12 evening) an armed SOL coin's caller first asks cut_blocks_refund: the vault keeps what it owes the platform
///   beyond its wSOL above that floor too, else the refund is skipped ("cut") and fee_refund is not called.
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
    let why = if !keeper.is_signer || !is_actor(g, coin, keeper) {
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

// ---------------------------------------------------------------- 16 fuel (keeper only, paired coins)

/// Accounts: 0 keeper [s,w], 1 global, 2 coin [w], 3 vault [w], 4 ata_program, 5 PumpSwap (the target),
///   6.. the sale's accounts at PumpSwap's compiled pool positions (ids::POOL_POS, 17 of them): market = the pair's
///   canonical pool against WSOL [w] and its two token accounts [w], user = the vault [w], base mint = the pair
///   (Coin.quote_mint), quote mint = WSOL, user base = Coin.vault_quote [w], user quote = ATA(vault, WSOL, SPL Token) [w]
///   (created and closed here), base token program = Coin.quote_program, quote token program = SPL Token, System, the
///   vault's PumpSwap volume accumulator [w], PumpSwap's global config, fee config, fee recipient [w] and event
///   authority, PumpSwap; then (optional) the instructions sysvar as the LAST account: fuel then carries the keeper's
///   fee refund (fee_refund, tag 16 in REFUND_TAGS).
/// Args: allow index u8 (an active pool-sell entry, Global's or the compiled one, as trade takes it: a later PumpSwap sell
///   generation with the same positions needs no upgrade), amount u64 (pair units to sell), limit u64 (the least the sale
///   must bring, lamports).
/// A paired coin's vault (Coin.quote_kind 1) holds its money in its pair token and gets no lamports from distributions,
/// yet pays the keeper's fee refunds and pump's account rent in lamports. Fuel sells a bounded amount of the pair token
/// for SOL in that token's own canonical pool, into the vault's lamports (the keyed heart's rule for paired coins:
/// fees come from the coin's own rewards). Checks, in order:
/// - top level; the keeper signs and is Global.keeper (7124); no pause (7054); quote_kind 1 (7117);
/// - due: vault lamports < rent-exempt(0) + RESERVE_LAMPORTS + Global.rent_allowance + abs::fuel::TRIGGER_LAMPORTS
///   (7118); spacing: the coin's first fuel, or abs::fuel::MIN_SLOTS slots after its last (7119);
/// - the market is derived from Coin.quote_mint, never supplied (pair_pool_address, read_pair_pool: 7007), and every
///   account of the sale is checked as a trade's (check_pump_keys with the pair as base and WSOL as quote); the coin's
///   own mint, curve, pool and vault_base appear nowhere in it (7122), so the sale cannot touch them;
/// - size: amount <= abs::fuel::MAX_BPS of the vault's pair tokens, and amount x max(the pool's spot, Coin.fuel_ref_q64)
///   <= abs::fuel::MAX_LAMPORTS (7120). The reference is at least MIN_SLOTS old, so a price pushed down inside the
///   fuel's own bundle cannot enlarge the sale (u128 / 256-bit math: a pump pair is worth less than 1 lamport a unit);
/// - the vault creates its wSOL account (create-idempotent, the vault pays and signs), PumpSwap sells with the vault's
///   signature, the vault closes the wSOL account into itself: every lamport of it (proceeds, its rent, anything sent
///   there) comes back to the vault;
/// - after: the vault System-owned with no data (7095), vault_quote as before (7096 / 7097), the wSOL account closed,
///   tokens sold > 0 and <= amount, and what the sale brought (the vault's lamport gain + PumpSwap's volume-accumulator
///   rent-exempt minimum when this call created it + the same for an account PumpSwap opened in this call at an
///   appended address, together at most rent_allowance) >= limit and >= tokens sold x the
///   pool's spot before it x (1 - abs::fuel::MAX_SLIP_BPS) (7121);
/// - counters, the reference moved toward this sale's price by at most abs::fuel::REF_STEP_BPS, an hbF1 event, then the
///   fee refund.
/// Fuel does not count as the keeper being alive (keeper_alive): a heart that only fuels does not keep the fallback
/// closed. It moves none of the coin's own market; the keeper rules R1-R5 bound the coin's trades, fuel has its own
/// compiled bounds above.
/// An armed coin (the cut): its value V is its pair tokens; fuel opens at q0, the sale must leave the vault at least
/// what it owes (7140), and closes at q1. The lamports fuel brings are not V.
#[inline(never)]
fn fuel(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let p = ids::POOL_POS;
    let a = accs(accounts, 6 + p.len as usize)?;
    let (keeper, global, coin, vault, ata_prog, target) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5]);
    let ixs_sysvar = trailing_ixs_sysvar(a);
    let rest = &a[6..a.len() - ixs_sysvar.is_some() as usize];
    let mut r = R::new(args);
    let (entry_ix, amount, limit) = (r.u8()? as usize, r.u64()?, r.u64()?);
    require!(r.done(), HbError::InvalidInstruction);
    require!(get_stack_height() == TRANSACTION_LEVEL_STACK_HEIGHT, HbError::NotTopLevel);
    let g = load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    let clock = Clock::get()?;
    let (slot, ts) = (clock.slot, now_ts(&clock));
    check_not_paused(&g, ts)?;
    require!(keeper.is_signer, HbError::MissingSignature);
    require!(is_actor(&g, coin, keeper), HbError::FuelKeeperOnly);
    require!(c.quote_kind == 1, HbError::FuelNotPairCoin);
    check_vault(program_id, &c, vault)?;
    require!(*ata_prog.key == ATA && *target.key == PUMP_AMM, HbError::WrongProgramId);
    // due, and spaced
    let rent_allowance = g.rent_allowance.clamp(abs::MIN_RENT_ALLOWANCE, abs::MAX_RENT_ALLOWANCE);
    let floor = rent_exempt(0)?.saturating_add(abs::RESERVE_LAMPORTS).saturating_add(rent_allowance);
    require!(vault.lamports() < floor.saturating_add(abs::fuel::TRIGGER_LAMPORTS), HbError::FuelNotDue);
    require!(c.fuels == 0 || slot >= c.last_fuel_slot.saturating_add(abs::fuel::MIN_SLOTS), HbError::FuelTooSoon);
    // the allowlisted pool sell, at the compiled positions
    let e = select_entry(&g, entry_ix)?;
    require!(e.active == 1 && e.venue == 1 && e.side == 1, HbError::DiscriminatorNotAllowed);
    require!(entry_positions_compiled(&e), HbError::IndexMapNotCompiled);
    require!(rest.len() >= e.min_accounts as usize, HbError::NotEnoughAccounts);
    // the market, derived from the pair; then every account of the sale, as a trade's
    let (pool, pool_base, pool_quote) = (&rest[p.market as usize], &rest[p.market_base as usize], &rest[p.market_quote as usize]);
    let pp = read_pair_pool(&c.quote_mint, pool, pool_base, pool_quote, HbError::WrongMarketAccount)?;
    let (wsol_acc, _) = ata_address(vault.key, &WSOL, &SPL_TOKEN);
    let keys = PumpKeys {
        venue: 1, mint: c.quote_mint, base_program: c.quote_program, quote_mint: WSOL, quote_program: SPL_TOKEN,
        user_base: c.vault_quote, user_quote: wsol_acc, market: *pool.key, market_base: pp.base, market_quote: pp.quote,
    };
    let own_pool = c.pool != Pubkey::default();
    for x in rest.iter() {
        require!(x.key != &c.mint && x.key != &c.vault_base && x.key != &c.curve && !(own_pool && x.key == &c.pool), HbError::FuelForeignAccount);
    }
    check_pump_keys(&keys, vault.key, rest)?;
    // size, valued at max(spot, reference)
    require!(amount > 0, HbError::ZeroAmount);
    let (vault_quote, vault_wsol) = (&rest[p.user_base as usize], &rest[p.user_quote as usize]);
    let q0 = token_amount_or_zero(vault_quote)?;
    let armed = is_armed(&c, coin);
    if armed {
        cut_open(coin, q0)?;
    }
    let p0 = price_q64(pp.rq, pp.rb)?;
    let ref0 = c.fuel_ref_q64;
    require!(amount as u128 * BPS <= q0 as u128 * abs::fuel::MAX_BPS as u128, HbError::FuelTooLarge);
    require!(mul_q64(amount as u128, p0.max(ref0)) <= abs::fuel::MAX_LAMPORTS as u128, HbError::FuelTooLarge);

    // ---- the sale: the vault's wSOL account (the vault pays its rent), PumpSwap's sell signed by the vault, the
    // account closed into the vault
    let (system, wsol_mint, spl) = (&rest[p.system as usize], &rest[p.quote_mint as usize], &rest[p.quote_token_program as usize]);
    let acc = &rest[p.volume_acc as usize];
    let (lam0, acc0) = (vault.lamports(), acc.lamports());
    let appended = &rest[p.len as usize..];
    let app_empty = if appended.is_empty() { 0 } else { appended_empty(appended) };
    let snap_q = token_snap(vault_quote)?;
    let bump = [c.vault_bump];
    let mint_key = c.mint;
    let seeds = vault_seeds(&mint_key, &bump);
    create_ata_idempotent_signed(vault, vault_wsol, wsol_mint, system, spl, ata_prog, &seeds)?;
    let mut data = Vec::with_capacity(8 + 16 + 4);
    data.extend_from_slice(&e.disc);
    data.extend_from_slice(&amount.to_le_bytes());
    data.extend_from_slice(&limit.to_le_bytes());
    data.extend_from_slice(&e.tail[..e.tail_len as usize]);
    let metas = rest.iter().map(|x| AccountMeta { pubkey: *x.key, is_signer: x.key == vault.key, is_writable: x.is_writable }).collect();
    let mut infos: Vec<AccountInfo> = rest.to_vec();
    infos.push(target.clone());
    invoke_signed(&Instruction { program_id: PUMP_AMM, accounts: metas, data }, &infos, &[&seeds])?;
    token_close(spl, vault_wsol, vault, vault, &seeds)?;

    // ---- after
    require!(*vault.owner == SYSTEM && vault.data_is_empty(), HbError::VaultChangedByCpi);
    check_vault_token_after(vault_quote, &snap_q, &c.quote_mint, vault.key, &c.quote_program)?;
    require!(vault_wsol.lamports() == 0, HbError::VaultTokenAccountChanged);
    // the second look at the appended accounts is part of the rule (see trade)
    if rest.len() > p.len as usize {
        check_appended(1, vault.key, &c.quote_mint, &WSOL, &c.vault_quote, vault_wsol.key, rest)?;
    }
    let q1 = token_amount_or_zero(vault_quote)?;
    require!(q1 < q0 && q0 - q1 <= amount, HbError::FuelProceedsTooLow);
    if armed {
        require!(q1 >= cut_owed(coin, 0)?, HbError::SpendIntoCut);
    }
    let spent = (q0 - q1) as u128;
    let lam1 = vault.lamports();
    require!(lam1 >= rent_exempt(0)?, HbError::ReserveBreached);
    // PumpSwap's volume accumulator of the vault, when this sale created it (the vault's first PumpSwap trade): its
    // rent-exempt minimum counts as proceeds, at most rent_allowance. Only an account PumpSwap owns, and only its rent:
    // lamports moved to that address beyond it, or to a System account there, are not credited. The same for an account
    // PumpSwap opened in this sale at an appended address (appended_rent); together at most rent_allowance.
    let credit = if acc0 == 0 && *acc.owner == PUMP_AMM { acc.lamports().min(rent_exempt(acc.data_len())?) } else { 0 };
    let credit = if app_empty != 0 { credit.saturating_add(appended_rent(appended, app_empty)?) } else { credit }.min(rent_allowance) as i128;
    let proceeds = lam1 as i128 - lam0 as i128 + credit;
    let floor_out = mul_q64(spent, p0).saturating_mul(BPS - abs::fuel::MAX_SLIP_BPS as u128) / BPS;
    require!(proceeds > 0 && proceeds as u128 >= limit as u128 && proceeds as u128 >= floor_out, HbError::FuelProceedsTooLow);
    let proceeds = proceeds as u128;
    // the reference moves toward this sale's price, at most REF_STEP_BPS
    let exec = (proceeds.min(u64::MAX as u128) << 64) / spent;
    let step = abs::fuel::REF_STEP_BPS as u32;
    let ref1 = if ref0 == 0 {
        exec
    } else {
        let lo = mul_div_wide(ref0, BPS as u32 - step, BPS as u32, false).unwrap_or(0);
        let hi = mul_div_wide(ref0, BPS as u32 + step, BPS as u32, true).unwrap_or(u128::MAX);
        exec.clamp(lo, hi)
    };
    c.fuel_ref_q64 = ref1;
    c.fuels = c.fuels.saturating_add(1);
    c.total_fuel_quote = c.total_fuel_quote.saturating_add(spent as u64);
    c.total_fuel_lamports = c.total_fuel_lamports.saturating_add(proceeds.min(u64::MAX as u128) as u64);
    c.last_fuel_slot = slot;
    // one event per fuel, `Program data: ` + base64 of "hbF1" and 96 bytes: amount, tokens sold, proceeds, accumulator
    // rent credited, vault lamports before / after (u64 each), the pool's spot, the reference before / after (Q64 u128)
    let mut ev = [0u8; 96];
    for (i, v) in [amount, spent as u64, proceeds.min(u64::MAX as u128) as u64, credit as u64, lam0, lam1].iter().enumerate() {
        ev[8 * i..8 * i + 8].copy_from_slice(&v.to_le_bytes());
    }
    ev[48..64].copy_from_slice(&p0.to_le_bytes());
    ev[64..80].copy_from_slice(&ref0.to_le_bytes());
    ev[80..96].copy_from_slice(&ref1.to_le_bytes());
    solana_program::log::sol_log_data(&[b"hbF1", &ev]);
    msg!("hb:fuel sold={} proceeds={} credit={}", spent as u64, proceeds.min(u64::MAX as u128) as u64, credit as u64);
    fee_refund(program_id, &g, &mut c, coin, keeper, vault, Some(system), ixs_sysvar, slot, ts)?;
    c.store(&mut coin.try_borrow_mut_data()?);
    if armed {
        cut_close(coin, q1)?;
    }
    Ok(())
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
    require!(is_actor(&g, coin, caller), HbError::TouchKeeperOnly);
    // a touch is real work for the coin only when it is due: at least half of fallback_after_slots since the
    // keeper's last trade, burn or touch. Only such a touch carries the fee refund, and only with the vault [w] and the
    // System program passed as accounts 3 and 4 (optional; a wrong vault there skips the refund, never the touch).
    let due = clock.slot >= c.last_keeper_slot.saturating_add(g.fallback_after_slots / 2);
    keeper_alive(&g, &mut c, clock.slot, now_ts(&clock));
    msg!("hb:keeper_touch");
    // an armed SOL coin (the cut): the refund is the touch's only move of V (lamports), recorded (CoinCut::spend)
    let mut spent: Option<u64> = None;
    if let (true, Some(vault)) = (due, a.get(3)) {
        if check_vault(program_id, &c, vault).is_ok() {
            let armed = c.quote_is_sol == 1 && is_armed(&c, coin);
            let hold = if armed { cut_owed(coin, g.fee_refund_lamports.min(abs::MAX_FEE_REFUND_LAMPORTS))? } else { 0 };
            let lam0 = vault.lamports();
            if hold == 0 || !cut_blocks_refund(&g, vault, hold)? {
                fee_refund(program_id, &g, &mut c, coin, caller, vault, a.get(4), trailing_ixs_sysvar(a), clock.slot, now_ts(&clock))?;
            }
            if armed {
                spent = Some(lam0.saturating_sub(vault.lamports()));
            }
        } else {
            msg!("hb:fee_refund skip wrong vault");
        }
    }
    c.store(&mut coin.try_borrow_mut_data()?);
    if let Some(x) = spent {
        cut_spend(coin, x)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 17 set_coin_signer (keeper or config_admin)

/// Accounts: 0 authority [s] (Global.keeper or Global.config_admin; it need not be the fee payer and may hold no
///   lamports), 1 global, 2 coin [w]; op 1 only: 3 program_data (the upgrade-authority check), 4 the new signer [s].
/// Args: op u8 (1 = name, 0 = clear), gen u16 (the sender's derivation counter: a record, nothing reads it), then
///   optionally epoch u32 (op 1: the Global.signer_epoch the sender derived the key for; refused 7137 when it is not
///   the current one, so a key derived before a set_global kind 0 / 14 is never named after it. Ignored by op 0).
/// Names the coin's own signer (Coin.signer): the one key besides Global.keeper that may act for THIS coin (is_actor)
/// while Coin.signer_epoch equals Global.signer_epoch. Moves no money, pays and blocks no fee refund (not in
/// REFUND_TAGS) and does not count as the keeper being alive.
/// - op 0 (clear) by the keeper or config_admin always lands: no pause check, no top-level check, no condition on the
///   coin's funds, counters or fallback. It only removes power, so a leaked signer can be switched off at any moment,
///   also during a pause and whatever the leaked key did first.
/// - op 1 (name): top level (7051); refused while a pause runs (7054; lift the pause first); the new signer signed
///   (7126: the sender holds the key, and it is not a PDA); it is a System account with no data (7130: it must be able
///   to pay fees); it is none of the default key, Global.keeper, config_admin, the burner, infra, the upgrade authority,
///   Coin.creator, Coin.legacy_wallet (7127).
/// Both write signer, signer_epoch = Global.signer_epoch, signer_gen, signer_set_slot and reset signer_funded_gen
/// (fund_signer's generation count). They never touch signer_fund_day / signer_fund_day_sum: a new name does not
/// reopen the coin's funding day. The coin's signer cannot call this (7125), for its own coin or any other.
/// Event: `Program data: ` + base64 of "hbS1" and 48 bytes: op u8, 1 zero byte, gen u16, epoch u32, the signer (32;
/// zero when cleared), slot u64.
#[inline(never)]
fn set_coin_signer(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 3)?;
    let (auth, global, coin) = (&a[0], &a[1], &a[2]);
    let mut r = R::new(args);
    let (op, gen) = (r.u8()?, r.u16()?);
    let epoch = if r.done() { None } else { Some(r.u32()?) };
    require!(r.done() && op <= 1, HbError::InvalidInstruction);
    let g = load_global(program_id, global)?;
    let c = load_coin(program_id, coin)?;
    let mut s = CoinSigner::load(&coin.try_borrow_data()?)?;
    require!(auth.is_signer, HbError::MissingSignature);
    let by_keeper = g.keeper != Pubkey::default() && *auth.key == g.keeper;
    let by_admin = g.config_admin != Pubkey::default() && *auth.key == g.config_admin;
    require!(by_keeper || by_admin, HbError::SignerAuthorityOnly);
    let clock = Clock::get()?;
    if op == 1 {
        require!(get_stack_height() == TRANSACTION_LEVEL_STACK_HEIGHT, HbError::NotTopLevel);
        check_not_paused(&g, now_ts(&clock))?;
        if let Some(e) = epoch {
            require!(e == g.signer_epoch, HbError::SignerEpochMismatch);
        }
        require!(a.len() >= 5, HbError::NotEnoughAccounts);
        let (program_data, new) = (&a[3], &a[4]);
        require!(new.is_signer, HbError::SignerMustSign);
        require!(*new.owner == SYSTEM && new.data_is_empty() && !new.executable, HbError::WrongSignerAccount);
        let k = *new.key;
        let ua = upgrade_authority(program_id, program_data)?;
        require!(
            k != Pubkey::default() && k != g.keeper && k != g.config_admin && k != g.burner && k != g.infra && Some(k) != ua
                && k != c.creator && k != c.legacy_wallet,
            HbError::SignerRoleConflict
        );
        s.signer = k;
    } else {
        s.signer = Pubkey::default();
    }
    s.signer_epoch = g.signer_epoch;
    s.signer_gen = gen;
    s.signer_set_slot = clock.slot;
    s.signer_funded_gen = 0;
    // the record only (Coin 920..1008): nothing else of Coin is written
    s.store(&mut coin.try_borrow_mut_data()?);
    let mut ev = [0u8; 48];
    ev[0] = op;
    ev[2..4].copy_from_slice(&gen.to_le_bytes());
    ev[4..8].copy_from_slice(&g.signer_epoch.to_le_bytes());
    ev[8..40].copy_from_slice(s.signer.as_ref());
    ev[40..48].copy_from_slice(&clock.slot.to_le_bytes());
    solana_program::log::sol_log_data(&[b"hbS1", &ev]);
    msg!("hb:signer op={} gen={} epoch={}", op, gen, g.signer_epoch);
    Ok(())
}

// ---------------------------------------------------------------- 18 fund_signer (keeper or the coin's signer)

/// The most a coin's signer may hold right after fund_signer: its own rent-exempt minimum, the rent of a wSOL account
/// (165 bytes, the largest account a signer opens) and abs::signer::FLOAT_EXTRA. Written in rents, so it moves with
/// the cluster's rent.
fn signer_cap() -> Result<u64, ProgramError> {
    Ok(rent_exempt(0)?.saturating_add(rent_exempt(abs::signer::WSOL_ACCOUNT_LEN)?).saturating_add(abs::signer::FLOAT_EXTRA))
}

/// Accounts: 0 actor [s, w] (Global.keeper, or this coin's live signer), 1 global, 2 coin [w], 3 vault [w],
///   4 signer [w] (= Coin.signer; may be the same account as 0), 5 system, 6 (optional) the instructions sysvar LAST
///   (the fee refund, tag 18 in REFUND_TAGS).
/// Args: amount u64 (lamports).
/// The vault pays its own coin's signer, the key written in Coin.signer and no other address, SOL for network fees.
/// Checks, in order:
/// - top level (7051); no pause (7054); the actor signed (7052) and is an actor of this coin (7128: not config_admin,
///   not a stranger, not another coin's signer); the coin has a live signer (7129); account 4 is Coin.signer, a System
///   account with no data (7130); the System program (7010); the coin's vault (7004 / 7027);
/// - the coin is quoted in SOL or in a pump coin (quote_kind 1): a coin quoted in a Global-slot token (USDC / WBTC) has
///   no lamport source and is refused (7132);
/// - the public fallback is closed (7131: once it is open the vault's SOL is for its buy-and-burn). fund_signer does
///   not count as the keeper being alive, so it never keeps the fallback shut;
/// - amount > 0 (7045); at most one fund per coin per slot (7136);
/// - the signer's balance after it lies in rent-exempt(0) ..= signer_cap() (7133);
/// - the vault keeps its floor: rent-exempt(0) + RESERVE_LAMPORTS, plus Global.rent_allowance on a coin quoted in a
///   token (7132);
/// - per coin and cluster-clock (UTC) day at most abs::signer::DAY_FLOATS caps (7134). The day only moves forward: a
///   clock that steps back keeps the stored day and its sum. Naming or clearing a signer does not reset it;
/// - since the signer was last named or cleared at most abs::signer::GEN_FLOATS caps (7135).
/// - (17.12 evening) an armed SOL coin (the cut): the vault's lamports above its floor after the fund cover what it owes
///   the platform (7140). Its lamports are all it sees of V: the fund and the refund are recorded (CoinCut::spend). A
///   pair coin's lamports are not its V: nothing.
/// Then the System transfer vault -> signer (signed by the vault), the counters, an event, and the fee refund to the
/// actor under every rule of fee_refund (a fund that leaves the vault at its floor skips it: "floor").
/// Event: `Program data: ` + base64 of "hbS2" and 56 bytes: amount, the signer's lamports after, the vault's lamports
/// after the transfer (before the refund), the day's sum, the generation's sum, the coin's total (u64 each), day u32,
/// the number of funds u32.
#[inline(never)]
fn fund_signer(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 6)?;
    let (actor, global, coin, vault, signer, system) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5]);
    let mut r = R::new(args);
    let amount = r.u64()?;
    require!(r.done(), HbError::InvalidInstruction);
    require!(get_stack_height() == TRANSACTION_LEVEL_STACK_HEIGHT, HbError::NotTopLevel);
    let g = load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    let mut s = CoinSigner::load(&coin.try_borrow_data()?)?;
    let clock = Clock::get()?;
    let (slot, ts) = (clock.slot, now_ts(&clock));
    check_not_paused(&g, ts)?;
    require!(actor.is_signer, HbError::MissingSignature);
    require!(is_actor(&g, coin, actor), HbError::SignerFundActorOnly);
    require!(signer_live(&g, &s), HbError::NoLiveSigner);
    require!(*signer.key == s.signer && *signer.owner == SYSTEM && signer.data_is_empty() && !signer.executable, HbError::WrongSignerAccount);
    require!(*system.key == SYSTEM, HbError::WrongProgramId);
    check_vault(program_id, &c, vault)?;
    require!(c.quote_is_sol == 1 || c.quote_kind == 1, HbError::SignerFundFloor);
    require!(!fallback_is_open(&g, &c, slot, ts), HbError::SignerFundFallbackOpen);
    require!(amount > 0, HbError::ZeroAmount);
    require!(s.signer_funds == 0 || slot > s.last_signer_fund_slot, HbError::SignerFundTooSoon);
    let cap = signer_cap()?;
    let after = signer.lamports().saturating_add(amount);
    require!(after >= rent_exempt(0)? && after <= cap, HbError::SignerFloatOutOfRange);
    // the vault's floor, as the fee refund counts it (a coin quoted in a token keeps rent_allowance too)
    let mut floor = rent_exempt(0)?.saturating_add(abs::RESERVE_LAMPORTS);
    if c.quote_is_sol == 0 {
        floor = floor.saturating_add(g.rent_allowance.clamp(abs::MIN_RENT_ALLOWANCE, abs::MAX_RENT_ALLOWANCE));
    }
    require!(vault.lamports() >= floor.saturating_add(amount), HbError::SignerFundFloor);
    let lam0 = vault.lamports();
    let armed = c.quote_is_sol == 1 && is_armed(&c, coin);
    if armed {
        require!(lam0 - amount - floor >= cut_owed(coin, amount)?, HbError::SpendIntoCut);
    }
    // the coin's cluster-clock day (forward only) and the current signer's lifetime
    let today = (ts / abs::signer::DAY_SECS).min(u32::MAX as u64) as u32;
    let (day, day_sum) = if today > s.signer_fund_day { (today, 0) } else { (s.signer_fund_day, s.signer_fund_day_sum) };
    require!(day_sum.saturating_add(amount) <= cap.saturating_mul(abs::signer::DAY_FLOATS), HbError::SignerFundDayCap);
    require!(s.signer_funded_gen.saturating_add(amount) <= cap.saturating_mul(abs::signer::GEN_FLOATS), HbError::SignerFundGenCap);
    let bump = [c.vault_bump];
    let mint = c.mint;
    system_transfer_signed(system, vault, signer, amount, &[&vault_seeds(&mint, &bump)])?;
    s.signer_fund_day = day;
    s.signer_fund_day_sum = day_sum.saturating_add(amount);
    s.signer_funded_gen = s.signer_funded_gen.saturating_add(amount);
    s.signer_funded_total = s.signer_funded_total.saturating_add(amount);
    s.signer_funds = s.signer_funds.saturating_add(1);
    s.last_signer_fund_slot = slot;
    let mut ev = [0u8; 56];
    for (i, v) in [amount, signer.lamports(), vault.lamports(), s.signer_fund_day_sum, s.signer_funded_gen, s.signer_funded_total].iter().enumerate() {
        ev[8 * i..8 * i + 8].copy_from_slice(&v.to_le_bytes());
    }
    ev[48..52].copy_from_slice(&day.to_le_bytes());
    ev[52..56].copy_from_slice(&s.signer_funds.to_le_bytes());
    solana_program::log::sol_log_data(&[b"hbS2", &ev]);
    msg!("hb:signer_fund {} day={} gen={}", amount, s.signer_fund_day_sum, s.signer_funded_gen);
    // the fee refund, to the actor, as after a trade (it reads the name from the account: unchanged by a fund)
    let hold = if armed { cut_owed(coin, amount.saturating_add(g.fee_refund_lamports.min(abs::MAX_FEE_REFUND_LAMPORTS)))? } else { 0 };
    if hold == 0 || !cut_blocks_refund(&g, vault, hold)? {
        fee_refund(program_id, &g, &mut c, coin, actor, vault, Some(system), trailing_ixs_sysvar(a), slot, ts)?;
    }
    let mut d = coin.try_borrow_mut_data()?;
    c.store(&mut d);
    s.store(&mut d);
    drop(d);
    if armed {
        cut_spend(coin, lam0.saturating_sub(vault.lamports()))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 19 fund_signer_token (keeper or the coin's signer)

/// Accounts: 0 actor [s] (Global.keeper, or this coin's live signer), 1 global, 2 coin [w], 3 vault (it signs the
///   token transfer inside; read-only is enough), 4 the vault's account of the quote [w] (= Coin.vault_quote), 5 the
///   signer's account of the quote [w], 6 the quote mint (= Coin.quote_mint), 7 the quote's token program
///   (= Coin.quote_program).
/// Args: amount u64 (units of the quote token).
/// A coin quoted in a Global-slot token (USDC / WBTC; quote_kind 0) holds its money in that token and its vault gets
/// no lamports: fund_signer refuses it (7132), fuel refuses it (7117), and the fee refund finds nothing above its floor.
/// This pays the coin's own signer, and no other address, in the coin's own quote token; the signer sells it for SOL
/// itself, outside this program, to pay its network fees. Checks, in order:
/// - top level (7051); no pause (7054); the actor signed (7052) and is an actor of this coin (7128); the coin has a live
///   signer (7129);
/// - the coin is quoted in a Global-slot token: not SOL, not a pump-coin pair, its quote mint on one of Global's slots
///   and compiled in abs::signer_token::hold (7138);
/// - the coin's vault (7004 / 7027), Coin.vault_quote (7006), the quote mint (7009) and its token program (7010); the
///   signer's account: the associated address of Coin.signer for the quote mint and program, owned by that program,
///   Initialized, of the quote mint, owner field Coin.signer (7130);
/// - the public fallback is closed (7131: once it is open the vault's quote is for its buy-and-burn); amount > 0
///   (7045); at most one payment per coin per slot, fund_signer's included (7136);
/// - the signer holds at most abs::signer_token::hold of the token after it (7133);
/// - per coin and cluster-clock (UTC) day at most DAY_HOLDS holds (7134), the day forward only; since the signer was
///   last named or cleared at most GEN_HOLDS holds (7135). The record is fund_signer's (Coin 968..1008), in units of
///   the quote: fund_signer refuses every coin this instruction takes, so the two never count into the same fields;
/// - (17.12 evening) an armed coin (the cut): open at the vault's balance v0; v0 - amount covers what it owes (7140);
///   closed at v1 (the payment is the program's own move, never counted).
/// Then Token transfer_checked vault account -> signer account (signed by the vault), the vault's account as it was
/// (check_vault_token_after), exactly `amount` moved on both sides (7034), the counters and an event. No fee refund:
/// the vault of such a coin holds only pump's rent money in lamports. It does not count as the keeper being alive.
/// Event: `Program data: ` + base64 of "hbS3" and 56 bytes: amount, the signer's balance of the token after, the
/// vault's after, the day's sum, the generation's sum, the coin's total (u64 each), day u32, the number of payments u32.
#[inline(never)]
fn fund_signer_token(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    let a = accs(accounts, 8)?;
    let (actor, global, coin, vault, vault_quote, signer_quote, quote_mint, quote_prog) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5], &a[6], &a[7]);
    let mut r = R::new(args);
    let amount = r.u64()?;
    require!(r.done(), HbError::InvalidInstruction);
    require!(get_stack_height() == TRANSACTION_LEVEL_STACK_HEIGHT, HbError::NotTopLevel);
    let g = load_global(program_id, global)?;
    let c = load_coin(program_id, coin)?;
    let mut s = CoinSigner::load(&coin.try_borrow_data()?)?;
    let clock = Clock::get()?;
    let (slot, ts) = (clock.slot, now_ts(&clock));
    check_not_paused(&g, ts)?;
    require!(actor.is_signer, HbError::MissingSignature);
    require!(is_actor(&g, coin, actor), HbError::SignerFundActorOnly);
    require!(signer_live(&g, &s), HbError::NoLiveSigner);
    // only a coin quoted in a Global-slot token; SOL and pump-coin pairs are fund_signer's (lamports)
    let hold = abs::signer_token::hold(&c.quote_mint).filter(|_| c.quote_is_sol == 0 && c.quote_kind == 0 && g.quote(&c.quote_mint).is_some());
    let hold = hold.ok_or(HbError::SignerTokenFundNotSlotCoin)?;
    check_vault(program_id, &c, vault)?;
    require!(*vault_quote.key == c.vault_quote, HbError::WrongVaultQuoteAccount);
    require!(*quote_mint.key == c.quote_mint, HbError::WrongMint);
    require!(*quote_prog.key == c.quote_program && *quote_mint.owner == c.quote_program, HbError::WrongProgramId);
    let (sq, _) = ata_address(&s.signer, &c.quote_mint, &c.quote_program);
    let account_ok = *signer_quote.key == sq && *signer_quote.owner == c.quote_program && {
        let d = signer_quote.try_borrow_data()?;
        d.len() >= token_layout::BASE_LEN
            && key_at(&d, token_layout::MINT)? == c.quote_mint
            && key_at(&d, token_layout::OWNER)? == s.signer
            && d[token_layout::STATE] == token_layout::STATE_INITIALIZED
    };
    require!(account_ok, HbError::WrongSignerAccount);
    require!(!fallback_is_open(&g, &c, slot, ts), HbError::SignerFundFallbackOpen);
    require!(amount > 0, HbError::ZeroAmount);
    require!(s.signer_funds == 0 || slot > s.last_signer_fund_slot, HbError::SignerFundTooSoon);
    let (v0, s0) = (token_amount_or_zero(vault_quote)?, token_amount_or_zero(signer_quote)?);
    require!(s0.saturating_add(amount) <= hold, HbError::SignerFloatOutOfRange);
    let today = (ts / abs::signer::DAY_SECS).min(u32::MAX as u64) as u32;
    let (day, day_sum) = if today > s.signer_fund_day { (today, 0) } else { (s.signer_fund_day, s.signer_fund_day_sum) };
    require!(day_sum.saturating_add(amount) <= hold.saturating_mul(abs::signer_token::DAY_HOLDS), HbError::SignerFundDayCap);
    require!(s.signer_funded_gen.saturating_add(amount) <= hold.saturating_mul(abs::signer_token::GEN_HOLDS), HbError::SignerFundGenCap);
    let armed = is_armed(&c, coin);
    if armed {
        cut_open(coin, v0)?;
        require!(v0.saturating_sub(amount) >= cut_owed(coin, 0)?, HbError::SpendIntoCut);
    }
    // the transfer, signed by the vault
    let snap = token_snap(vault_quote)?;
    let decimals = *quote_mint.try_borrow_data()?.get(44).ok_or(HbError::BadAccountData)?;
    let bump = [c.vault_bump];
    let mint = c.mint;
    token_transfer_checked(quote_prog, vault_quote, quote_mint, signer_quote, vault, amount, decimals, &vault_seeds(&mint, &bump))?;
    // after: the vault's account as it was, and exactly `amount` moved on both sides (a token with a fee or a hook
    // would differ; neither compiled mint has one)
    check_vault_token_after(vault_quote, &snap, &c.quote_mint, vault.key, &c.quote_program)?;
    let (v1, s1) = (token_amount_or_zero(vault_quote)?, token_amount_or_zero(signer_quote)?);
    require!(v0.checked_sub(amount) == Some(v1) && s0.checked_add(amount) == Some(s1), HbError::ConservationBroken);
    s.signer_fund_day = day;
    s.signer_fund_day_sum = day_sum.saturating_add(amount);
    s.signer_funded_gen = s.signer_funded_gen.saturating_add(amount);
    s.signer_funded_total = s.signer_funded_total.saturating_add(amount);
    s.signer_funds = s.signer_funds.saturating_add(1);
    s.last_signer_fund_slot = slot;
    let mut ev = [0u8; 56];
    for (i, v) in [amount, s1, v1, s.signer_fund_day_sum, s.signer_funded_gen, s.signer_funded_total].iter().enumerate() {
        ev[8 * i..8 * i + 8].copy_from_slice(&v.to_le_bytes());
    }
    ev[48..52].copy_from_slice(&day.to_le_bytes());
    ev[52..56].copy_from_slice(&s.signer_funds.to_le_bytes());
    solana_program::log::sol_log_data(&[b"hbS3", &ev]);
    msg!("hb:signer_fund_token {} day={} gen={}", amount, s.signer_fund_day_sum, s.signer_funded_gen);
    // the records only (Coin 920..1008, and an armed coin's cut at 1008..1064): nothing else of Coin is written
    s.store(&mut coin.try_borrow_mut_data()?);
    if armed {
        cut_close(coin, v1)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 20 settle_cut (anyone)

/// Why the cut's token payment cannot run now (None = it can): `x` units from the vault's quote account (`src`) to the
/// platform's associated account of the quote (`dst`, key checked by the caller). Every cause a token transfer could
/// fail on is checked here, so a settle riding in the heart's transaction never fails it (design check 17.12, caution 4):
/// nothing to pay; an account passed read-only; the vault's account missing, not the quote program's, or frozen; the
/// platform's account missing (3CEW must open it once), not the quote program's, of another mint or owner, frozen, or a
/// Token-2022 account that requires a memo on incoming transfers (extension 8, MemoTransfer).
fn cut_token_skip(src: &AccountInfo, dst: &AccountInfo, c: &Coin, platform: &Pubkey, x: u64) -> Option<&'static str> {
    if x == 0 {
        return Some("nothing");
    }
    if !src.is_writable || !dst.is_writable {
        return Some("read-only");
    }
    let ok_src = *src.owner == c.quote_program
        && src.try_borrow_data().map(|d| d.len() >= token_layout::BASE_LEN && d[token_layout::STATE] == token_layout::STATE_INITIALIZED).unwrap_or(false);
    if !ok_src {
        return Some("vault account");
    }
    if is_uncreated(dst) || *dst.owner != c.quote_program {
        return Some("no platform account");
    }
    let Ok(d) = dst.try_borrow_data() else { return Some("platform account") };
    if d.len() < token_layout::BASE_LEN
        || d[0..32] != *c.quote_mint.as_ref()
        || d[32..64] != *platform.as_ref()
        || d[token_layout::STATE] != token_layout::STATE_INITIALIZED
    {
        return Some("platform account");
    }
    // Token-2022 extensions (account type 2 at byte 165, then TLV entries): MemoTransfer (8) with its flag set
    if d.len() > 166 && d[165] == 2 {
        let mut o = 166usize;
        while o + 4 <= d.len() {
            let t = u16::from_le_bytes([d[o], d[o + 1]]);
            let l = u16::from_le_bytes([d[o + 2], d[o + 3]]) as usize;
            if t == 0 {
                break;
            }
            if t == 8 && l >= 1 && d.get(o + 4).copied().unwrap_or(0) != 0 {
                return Some("platform account requires a memo");
            }
            o += 4 + l;
        }
    }
    None
}

/// Accounts: 0 caller (anyone; a signer only for the fee refund), 1 global, 2 coin [w], 3 vault [w], 4 Coin.vault_quote
///   [w] (may not exist yet: a SOL coin on its curve), 5 platform [w] (= Global.burner, else 7061), 6 the platform's
///   account of the quote [w] (= ATA(Global.burner, Coin.quote_mint, Coin.quote_program), else 7061; may not exist),
///   7 the quote mint (= Coin.quote_mint, 7009), 8 the quote's token program (= Coin.quote_program, 7010), 9 System
///   (7010), 10 (optional) the instructions sysvar LAST: the fee refund to account 0 (tag 20 in REFUND_TAGS).
/// Data: [20], nothing else (7000).
/// An armed coin (CoinCut mode 1, else 7139; Coin read-only: 7142) pays Global.burner what it owes the platform:
/// open (V now, so what reached the vault since the last count is counted), owed = floor(cut_in x num / den) - paid,
/// then
/// - a SOL coin: lamports above the vault's floor (rent-exempt(0) + RESERVE_LAMPORTS) first, by a System transfer the
///   vault signs, then wSOL from the vault's wSOL account into the platform's wSOL account (transfer_checked);
/// - a token coin (a pump-coin pair, USDC, WBTC): the quote token, down to 0 if all of it is owed (transfer_checked),
///   exactly that much moved on both sides (7034, as tag 19).
/// A payment whose condition is not met (nothing above the floor; the platform's account missing, frozen, of another
/// owner or mint, or requiring a memo; the vault's account frozen; an account passed read-only) is skipped and logged
/// ("hb:cut skip ..."), never an error: a settle riding in the heart's transaction never fails it, and what is not paid
/// stays owed and held (the spends' 7140, the refund's "cut"). While a pause runs nothing moves and nothing is written
/// ("hb:cut paused", Ok).
/// Then paid, the slot of the payment and the count of payments; an event; the fee refund to account 0 when it signed,
/// is an actor of the coin and something was paid; close (V now).
/// Event `Program data: ` + base64 of "hbC1" and 64 bytes (when something was owed): owed before, paid in lamports,
/// paid in the token, cut_in, paid in all, V after (u64 each), slot u64, the number of payments u32, mode u8, 3 zero
/// bytes.
#[inline(never)]
fn settle_cut(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    require!(args.is_empty(), HbError::InvalidInstruction);
    let a = accs(accounts, 10)?;
    let (caller, global, coin, vault, vault_quote) = (&a[0], &a[1], &a[2], &a[3], &a[4]);
    let (platform, platform_quote, quote_mint, quote_prog, system) = (&a[5], &a[6], &a[7], &a[8], &a[9]);
    let g = load_global(program_id, global)?;
    let mut c = load_coin(program_id, coin)?;
    let mut k = CoinCut::load(&coin.try_borrow_data()?)?;
    require!(c.legacy == 0 && k.mode == CUT_VAULT, HbError::CutNotArmed);
    require!(coin.is_writable, HbError::CutRecordReadOnly);
    check_vault(program_id, &c, vault)?;
    require!(*vault_quote.key == c.vault_quote, HbError::WrongVaultQuoteAccount);
    require!(*quote_mint.key == c.quote_mint, HbError::WrongMint);
    require!(*quote_prog.key == c.quote_program && *system.key == SYSTEM, HbError::WrongProgramId);
    require!(*platform.key == g.burner, HbError::WrongPayoutAccount);
    require!(*platform_quote.key == ata_address(&g.burner, &c.quote_mint, &c.quote_program).0, HbError::WrongPayoutAccount);
    let clock = Clock::get()?;
    let (slot, ts) = (clock.slot, now_ts(&clock));
    if ts < g.pause_until_ts {
        msg!("hb:cut paused");
        return Ok(());
    }
    let sol = c.quote_is_sol == 1;
    let floor = vault_floor()?;
    let q0 = token_amount_or_zero(vault_quote)?;
    k.open(if sol { vault.lamports().saturating_add(q0) } else { q0 });
    let owed = k.owed();
    let (mut paid_l, mut paid_t) = (0u64, 0u64);
    let bump = [c.vault_bump];
    let mint_key = c.mint;
    let seeds = vault_seeds(&mint_key, &bump);
    if owed > 0 && sol {
        let x = owed.min(vault.lamports().saturating_sub(floor));
        if x == 0 {
            msg!("hb:cut skip lamports floor");
        } else if !vault.is_writable || !platform.is_writable || platform.lamports().saturating_add(x) < rent_exempt(platform.data_len())? {
            msg!("hb:cut skip lamports platform");
        } else {
            system_transfer_signed(system, vault, platform, x, &[&seeds])?;
            paid_l = x;
        }
    }
    let rest = owed - paid_l;
    if rest > 0 {
        let x = rest.min(q0);
        match cut_token_skip(vault_quote, platform_quote, &c, &g.burner, x) {
            Some(why) => msg!("hb:cut skip token {}", why),
            None => {
                let snap = token_snap(vault_quote)?;
                let decimals = *quote_mint.try_borrow_data()?.get(44).ok_or(HbError::BadAccountData)?;
                let d0 = token_amount_or_zero(platform_quote)?;
                token_transfer_checked(quote_prog, vault_quote, quote_mint, platform_quote, vault, x, decimals, &seeds)?;
                check_vault_token_after(vault_quote, &snap, &c.quote_mint, vault.key, &c.quote_program)?;
                let (v1, d1) = (token_amount_or_zero(vault_quote)?, token_amount_or_zero(platform_quote)?);
                require!(v1 == q0 - x && d0.checked_add(x) == Some(d1), HbError::ConservationBroken);
                paid_t = x;
            }
        }
    }
    let paid = paid_l + paid_t;
    if paid > 0 {
        k.paid = k.paid.saturating_add(paid);
        k.last_slot = slot;
        k.settles = k.settles.saturating_add(1);
    }
    // the fee refund, only for a settle that paid something
    let q1 = token_amount_or_zero(vault_quote)?;
    let refunded = if paid > 0 {
        let hold = if sol { k.owed().saturating_sub(q1) } else { 0 };
        if hold > 0 && cut_blocks_refund(&g, vault, hold)? { 0 } else { fee_refund(program_id, &g, &mut c, coin, caller, vault, Some(system), trailing_ixs_sysvar(a), slot, ts)? }
    } else {
        0
    };
    let v1 = if sol { vault.lamports().saturating_add(q1) } else { q1 };
    k.close(v1);
    if owed > 0 {
        let mut ev = [0u8; 64];
        for (i, v) in [owed, paid_l, paid_t, k.cut_in, k.paid, v1, slot].iter().enumerate() {
            ev[8 * i..8 * i + 8].copy_from_slice(&v.to_le_bytes());
        }
        ev[56..60].copy_from_slice(&k.settles.to_le_bytes());
        ev[60] = k.mode;
        solana_program::log::sol_log_data(&[b"hbC1", &ev]);
        msg!("hb:cut owed={} paid={} token={}", owed, paid_l, paid_t);
    } else {
        msg!("hb:cut nothing due");
    }
    let mut d = coin.try_borrow_mut_data()?;
    if refunded > 0 {
        c.store(&mut d);
    }
    k.store(&mut d);
    Ok(())
}

// ---------------------------------------------------------------- 21 arm_cut (config_admin)

/// Accounts: 0 config_admin [s], 1 global, 2 coin [w], 3 vault, 4 Coin.vault_quote, 5 the mint's sharing config.
/// Data: [21], nothing else (7000).
/// Arms the cut of a coin registered at 9 500 / 10 000 before the cut existed (its record is mode 0: it behaves as
/// before, uncut). Checks: config_admin signed (7052 / 7015); the coin is not legacy and its vault holds 9 500 or 10 000
/// bps (7139); its record is mode 0 (7013); Coin writable (7142); the vault (7004 / 7027) and Coin.vault_quote (7006);
/// the sharing config is pump-fees' PDA of the mint, active, admin revoked (7024 / 7079 / 7025) and lists the vault
/// once with Coin.vault_share_bps (7026); the burner's own share there (summed) gives num (cut_num, 7026).
/// What is counted (design check 17.12, must-fix 3): cut_in = pre = what the vault holds above what its sales brought:
/// a SOL coin V - floor - Coin.total_sell_quote, a token coin V - Coin.total_sell_quote (0 at least). Only sales bring
/// quote into V; buys, burns, fallback buys, fuel, refunds and signer funds only take it out. So proceeds are never
/// counted as fees, and a coin that only had fallback buys before it was armed still pays the cut on what it holds.
/// seen = V. Not refused by a pause. Event hbC0 (flags bit 0 set).
#[inline(never)]
fn arm_cut(program_id: &Pubkey, accounts: &[AccountInfo], args: &[u8]) -> ProgramResult {
    require!(args.is_empty(), HbError::InvalidInstruction);
    let a = accs(accounts, 6)?;
    let (admin, global, coin, vault, vault_quote, sharing) = (&a[0], &a[1], &a[2], &a[3], &a[4], &a[5]);
    let g = load_global(program_id, global)?;
    require!(admin.is_signer, HbError::MissingSignature);
    require!(g.config_admin != Pubkey::default() && *admin.key == g.config_admin, HbError::NotAdmin);
    let c = load_coin(program_id, coin)?;
    require!(
        c.legacy == 0 && (c.vault_share_bps == OUTSIDE_VAULT_SHARE_BPS || c.vault_share_bps == OUTSIDE_SOLE_SHARE_BPS),
        HbError::CutNotArmed
    );
    let mut k = CoinCut::load(&coin.try_borrow_data()?)?;
    require!(k.mode == CUT_NONE, HbError::AlreadyInitialized);
    require!(coin.is_writable, HbError::CutRecordReadOnly);
    check_vault(program_id, &c, vault)?;
    require!(*vault_quote.key == c.vault_quote, HbError::WrongVaultQuoteAccount);
    let burner_sum = {
        let (sh_pda, _) = Pubkey::find_program_address(&[b"sharing-config", c.mint.as_ref()], &PUMP_FEES);
        require!(sh_pda == *sharing.key && *sharing.owner == PUMP_FEES, HbError::WrongSharingConfig);
        use crate::ids::sharing_layout as S;
        let sd = sharing.try_borrow_data()?;
        require!(sd.len() >= S::SHAREHOLDERS && sd[0..8] == DISC_SHARING_CONFIG, HbError::WrongSharingConfig);
        require!(key_at(&sd, S::MINT)? == c.mint, HbError::WrongSharingConfig);
        require!(sd[S::STATUS] == S::STATUS_ACTIVE, HbError::SharingConfigNotActive);
        require!(sd[S::ADMIN_REVOKED] == 1, HbError::SharingAdminNotRevoked);
        let n = u32::from_le_bytes(sd[S::SHAREHOLDERS_LEN..S::SHAREHOLDERS].try_into().unwrap()) as usize;
        require!(n >= 1 && sd.len() >= S::SHAREHOLDERS + n * S::SHAREHOLDER_SIZE, HbError::SharesMismatch);
        let (mut vault_seen, mut vault_bps, mut burner_sum) = (0u32, 0u16, 0u32);
        for i in 0..n {
            let o = S::SHAREHOLDERS + i * S::SHAREHOLDER_SIZE;
            let key = key_at(&sd, o)?;
            let bps = u16::from_le_bytes(sd[o + 32..o + 34].try_into().unwrap());
            if key == *vault.key {
                vault_seen += 1;
                vault_bps = bps;
            } else if key == g.burner {
                burner_sum += bps as u32;
            }
        }
        require!(vault_seen == 1 && vault_bps == c.vault_share_bps, HbError::SharesMismatch);
        burner_sum
    };
    let num = cut_num(c.vault_share_bps, burner_sum)?;
    let v = vault_value(&c, vault, vault_quote)?;
    let held = if c.quote_is_sol == 1 { v.saturating_sub(vault_floor()?) } else { v };
    let pre = held.saturating_sub(c.total_sell_quote);
    let slot = Clock::get()?.slot;
    k = CoinCut { mode: CUT_VAULT, flags: CUT_FLAG_ARMED_LATE, num, den: c.vault_share_bps, seen: v, cut_in: pre, paid: 0, pre, last_slot: 0, settles: 0 };
    k.store(&mut coin.try_borrow_mut_data()?);
    armed_event(&k, slot);
    msg!("hb:arm_cut {} num={} den={} pre={} seen={}", c.mint, num, c.vault_share_bps, pre, v);
    Ok(())
}
