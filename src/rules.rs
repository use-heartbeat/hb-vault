//! Bounds on every keeper trade (rules R1-R5). The fallback keeps its own compiled bounds and never reads or writes
//! this state.
//!
//! Every check reads what the trade did: the market's reserves just before and just after the pump call, and the
//! vault's own balance changes around it. None reads the instruction's arguments (`amount`, `limit`, `reason`) or which
//! allowlist entry was used, so an entry config_admin adds is bound the same way as the compiled four.
//!   R1 fill:        the trade's average price, fees included, at most `fill` bps worse than the market's spot price
//!                   just before it (buy: spent / got <= p0 (1 + fill); sell: received / sold >= p0 (1 - fill)).
//!   R2 slot impact: the price move of the vault's own keeper trades in one slot, |p1 / p0 - 1| summed over them, at
//!                   most `slot_impact` bps.
//!   R3 excess:      summed over the coin's keeper trades in one slot, value at stake x max(0, D - free_dev) / depth at
//!                   most `excess` bps, where D is how far the spot before the trade stands against it (buy: above,
//!                   sell: below) from the reference: the spot after the coin's latest keeper trade in an EARLIER slot
//!                   (moved toward it at most `ref_rate` bps per slot when that is below 10 000), however old that
//!                   trade is: the reference does not expire. register_coin / register_legacy record the curve's
//!                   spot as the coin's first observation, so it is the reference from the slot after the
//!                   registration; D = 0 only in the registration slot itself, and on a coin registered before this
//!                   version until its first keeper trade or migrate_venue. migrate_venue's pool spot counts as a
//!                   keeper trade's spot in the migration slot: it is the reference from the next slot on, and in the
//!                   migration slot itself the curve's latest observation (keeper trade or registration) still is. A
//!                   transaction in the same slot cannot move the reference. At stake: a buy's quote spent; a sell's
//!                   tokens valued at the reference. After a quiet spell in which the market moved (the registration
//!                   included), or in the migration slot, the heart's first large trade can be refused (7111); a small
//!                   trade then makes the market's price the reference for the next slot. With ref_rate below 10 000
//!                   the reference follows that price only at ref_rate per slot (re-check 16.12: at 25, after the
//!                   market doubled, a buy of 10 % of depth passed only after 238 slots of small trades, ~52 s).
//!   R4 slot count:  at most `slot_trades` keeper trades of the coin per slot.
//!   R5 runaway:     the keeper's volume (quote) runs through a bucket that holds `minute_vol` bps of the market's
//!                   quote reserve and drains at that much per 60 s of the cluster clock. A full bucket refuses.
//! Depth = the market's quote reserve before the trade: the curve's virtual quote, or the pool's quote balance plus its
//! virtual quote.
//!
//! The market state before the trade is read from the pinned accounts of the pump list. If it cannot be read (a pump
//! layout change, or a pool whose virtual quote left its pinned band by more than half), the trade is not checked
//! against R1-R3 and R5: it passes and logs an `hbR0` event (R4 still counts it). If only the state after the trade
//! cannot be read, R2 is skipped for that trade and the event says so.
//!
//! What these bounds stop, and what they do not. They stop a single trade at a price far from the market (a limit-0
//! dump, the whole cash into a thin market, a mislabelled allowlist entry) and hold a heart bug that loops. They BOUND,
//! but do not stop, a stolen keeper key with a counterparty inside ONE slot (one bundle: the counterparty's push counts
//! against the keeper's trade however long since the keeper's last trade): within R3's allowance (free_dev, then
//! excess of depth per slot) a push still passes. Measured at the edge (LiteSVM, the real pump programs, 16.12.2026):
//! against a keeper trade of 10 % of depth the counterparty makes about 1.4 % of depth per bundle (0.75 SOL on a 55 SOL
//! curve, 1.5-1.6 SOL on a 114 SOL pool), against 3 % of depth about 0.5-0.65 %; and the price after the keeper's
//! trade is the next slot's reference. No reference, so no R3 at all: a keeper trade in the registration slot, and a coin
//! registered before this version until its first keeper trade. They do NOT stop a stolen keeper key working with a
//! counterparty over two slots: in one slot the counterparty moves the price and the keeper trades a small amount
//! there, or anyone calls migrate_venue there in a graduated coin's first pool slot, or registers the coin there, which
//! makes that price the reference; in the next slot the counterparty moves the price there again and the keeper trades
//! the vault's money at it. Without the keeper key, the permissionless registration and migrate_venue let a stranger
//! make a pushed price the reference; that only costs the honest heart a refused trade (7111) and a small one.
use crate::{error::HbError, ids::*, state::*, util::*};
use solana_program::{account_info::AccountInfo, log::sol_log_data, program_error::ProgramError};

const BPS: u128 = 10_000;
/// Global bytes 626..722: [version u8][current RuleSet 15 B][pending RuleSet 15 B][pending_ts u64][57 reserved]
pub const RULES_LEN: usize = 96;
const SET_LEN: usize = 15;
const PENDING: usize = 1 + SET_LEN;
const PENDING_TS: usize = 1 + 2 * SET_LEN;

/// The values of the five rules. All in bps except `slot_trades` (a count).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleSet {
    pub fill: u16,
    pub slot_impact: u16,
    pub free_dev: u16,
    pub excess: u16,
    /// 10 000 = the reference is the latest earlier-slot observation, with no speed limit
    pub ref_rate: u16,
    pub slot_trades: u8,
    pub minute_vol: u32,
}

/// Compiled: [the tightest value config_admin may set, the loosest (the hard limit), the value used while Global holds
/// no rule set]. Nothing changes these but a program upgrade.
pub mod hard {
    pub const FILL: [u16; 3] = [300, 2_500, 2_000];
    pub const SLOT_IMPACT: [u16; 3] = [200, 4_000, 3_000];
    pub const FREE_DEV: [u16; 3] = [0, 500, 200];
    pub const EXCESS: [u16; 3] = [25, 400, 150];
    pub const REF_RATE: [u16; 3] = [25, 10_000, 10_000];
    pub const SLOT_TRADES: [u8; 3] = [4, 32, 24];
    pub const MINUTE_VOL: [u32; 3] = [5_000, 40_000, 20_000];
    /// a looser set waits this long (cluster clock, 48 h); a tighter or equal one applies at once
    pub const LOOSEN_DELAY_SECS: u64 = 172_800;
    /// the reference's speed limit counts at most this many slots per observation. The reference has no age limit
    /// (review 16.12: a 25-slot expiry let the one-bundle sandwich through after ~5 s without a keeper trade)
    pub const REF_DMAX_SLOTS: u64 = 10;
    /// R5's bucket drains its capacity once per this many seconds
    pub const BUCKET_SECS: u64 = 60;
    /// R1 gives the trade this many quote units for pump's integer rounding (each fee is rounded up, the output down)
    pub const FILL_SLACK_UNITS: u128 = 10;
    /// with no pool pin stored, a pool's virtual quote beyond this is read as a moved layout (unreadable): 1 000 SOL.
    /// A paired coin's pool is quoted in its pair, so there the bound is the value of 1 000 SOL in the pair at create:
    /// quote_scale x 1 000 / 30 (no_pin_max_virtual)
    pub const NO_PIN_MAX_VIRTUAL: u128 = 1_000_000_000_000;
}

impl RuleSet {
    pub fn defaults() -> RuleSet {
        RuleSet {
            fill: hard::FILL[2], slot_impact: hard::SLOT_IMPACT[2], free_dev: hard::FREE_DEV[2], excess: hard::EXCESS[2],
            ref_rate: hard::REF_RATE[2], slot_trades: hard::SLOT_TRADES[2], minute_vol: hard::MINUTE_VOL[2],
        }
    }
    pub fn read(d: &[u8]) -> RuleSet {
        let u16_ = |o: usize| u16::from_le_bytes([d[o], d[o + 1]]);
        RuleSet {
            fill: u16_(0), slot_impact: u16_(2), free_dev: u16_(4), excess: u16_(6), ref_rate: u16_(8), slot_trades: d[10],
            minute_vol: u32::from_le_bytes([d[11], d[12], d[13], d[14]]),
        }
    }
    fn write(&self, d: &mut [u8]) {
        d[0..2].copy_from_slice(&self.fill.to_le_bytes());
        d[2..4].copy_from_slice(&self.slot_impact.to_le_bytes());
        d[4..6].copy_from_slice(&self.free_dev.to_le_bytes());
        d[6..8].copy_from_slice(&self.excess.to_le_bytes());
        d[8..10].copy_from_slice(&self.ref_rate.to_le_bytes());
        d[10] = self.slot_trades;
        d[11..15].copy_from_slice(&self.minute_vol.to_le_bytes());
    }
    pub fn in_bounds(&self) -> bool {
        let w = |v: u32, b: [u32; 2]| v >= b[0] && v <= b[1];
        let h = |b: [u16; 3]| [b[0] as u32, b[1] as u32];
        w(self.fill as u32, h(hard::FILL))
            && w(self.slot_impact as u32, h(hard::SLOT_IMPACT))
            && w(self.free_dev as u32, h(hard::FREE_DEV))
            && w(self.excess as u32, h(hard::EXCESS))
            && w(self.ref_rate as u32, h(hard::REF_RATE))
            && w(self.slot_trades as u32, [hard::SLOT_TRADES[0] as u32, hard::SLOT_TRADES[1] as u32])
            && w(self.minute_vol, [hard::MINUTE_VOL[0], hard::MINUTE_VOL[1]])
    }
    /// true when any field of `self` is looser than the same field of `cur` (every field: a higher value is looser)
    pub fn looser_than(&self, cur: &RuleSet) -> bool {
        self.fill > cur.fill || self.slot_impact > cur.slot_impact || self.free_dev > cur.free_dev || self.excess > cur.excess
            || self.ref_rate > cur.ref_rate || self.slot_trades > cur.slot_trades || self.minute_vol > cur.minute_vol
    }
}

/// The rules in force at `ts`: the compiled defaults while Global's version byte is 0 (the live Global as deployed),
/// else Global's current set, or its pending looser set once its 48 h have passed (read lazily, no crank).
pub fn effective(raw: &[u8; RULES_LEN], ts: u64) -> RuleSet {
    if raw[0] == 0 {
        return RuleSet::defaults();
    }
    let at = u64::from_le_bytes(raw[PENDING_TS..PENDING_TS + 8].try_into().unwrap());
    RuleSet::read(&raw[if at != 0 && ts >= at { PENDING } else { 1 }..])
}

/// set_global kind 13. A set inside the compiled bounds that is tighter or equal in every field (against the rules in
/// force now) applies at once and drops any pending set; a set looser in any field is parked, applies
/// LOOSEN_DELAY_SECS later, and the rules in force until then stay.
pub fn set(raw: &mut [u8; RULES_LEN], new: &RuleSet, ts: u64) -> Result<(), ProgramError> {
    crate::require!(new.in_bounds(), HbError::RulesOutOfBounds);
    let cur = effective(raw, ts);
    raw[0] = 1;
    cur.write(&mut raw[1..PENDING]);
    let at = if new.looser_than(&cur) {
        new.write(&mut raw[PENDING..PENDING_TS]);
        ts.saturating_add(hard::LOOSEN_DELAY_SECS)
    } else {
        new.write(&mut raw[1..PENDING]);
        raw[PENDING..PENDING_TS].fill(0);
        0
    };
    raw[PENDING_TS..PENDING_TS + 8].copy_from_slice(&at.to_le_bytes());
    // the whole block as written: [version][set in force][pending set][its unix time]
    sol_log_data(&[b"hbRS", &raw[..PENDING_TS + 8]]);
    Ok(())
}

// ---------------------------------------------------------------- per-coin state, in Coin.policy (bytes 529..623)
pub mod st {
    pub const VERSION: usize = 0;
    /// u128 Q64: the reference
    pub const REF: usize = 1;
    pub const REF_SLOT: usize = 17;
    /// u128 Q64: the spot after the coin's latest keeper trade, made in CUR_SLOT
    pub const CUR: usize = 25;
    pub const CUR_SLOT: usize = 41;
    /// u32 bps: R2's sum in CUR_SLOT
    pub const SLOT_IMPACT: usize = 49;
    /// u8: R4's count in CUR_SLOT
    pub const SLOT_TRADES: usize = 53;
    /// u64 quote units: R5's bucket level and its last update (unix seconds)
    pub const BUCKET: usize = 54;
    pub const BUCKET_TS: usize = 62;
    /// u64: R3's sum in CUR_SLOT, in units of 1/EXCESS_SCALE bps of depth
    pub const SLOT_EXCESS: usize = 70;
    /// u64 counters: keeper trades checked, and keeper trades passed unchecked (hbR0)
    pub const CHECKED: usize = 78;
    pub const UNCHECKED: usize = 86;
    pub const USED: usize = 94;
}
const _: () = assert!(st::USED <= POLICY_LEN);
/// R3's per-slot sum is kept in 1/EXCESS_SCALE of a bps
const EXCESS_SCALE: u128 = 10_000;

fn g64(p: &[u8], o: usize) -> u64 { u64::from_le_bytes(p[o..o + 8].try_into().unwrap()) }
fn s64(p: &mut [u8], o: usize, v: u64) { p[o..o + 8].copy_from_slice(&v.to_le_bytes()) }
fn g128(p: &[u8], o: usize) -> u128 { u128::from_le_bytes(p[o..o + 16].try_into().unwrap()) }
fn s128(p: &mut [u8], o: usize, v: u128) { p[o..o + 16].copy_from_slice(&v.to_le_bytes()) }
fn g32(p: &[u8], o: usize) -> u32 { u32::from_le_bytes(p[o..o + 4].try_into().unwrap()) }
fn s32(p: &mut [u8], o: usize, v: u32) { p[o..o + 4].copy_from_slice(&v.to_le_bytes()) }
fn sat64(v: u128) -> u64 { v.min(u64::MAX as u128) as u64 }

/// The first touch of the coin's rules state in `slot` (a keeper trade or migrate_venue): when `slot` is a new one,
/// the latest observation of the earlier slot (CUR, when there is one) becomes the reference, moved toward from the old
/// reference at most `ref_rate` bps per slot (counting at most REF_DMAX_SLOTS) when that is below 10 000; then R2, R3
/// and R4 start again from zero. Nothing in the current slot can change REF.
fn roll(p: &mut [u8], ref_rate: u16, slot: u64) {
    let cur_slot = g64(p, st::CUR_SLOT);
    if slot == cur_slot {
        return;
    }
    let cur = g128(p, st::CUR);
    if cur != 0 {
        let old = g128(p, st::REF);
        let next = if old == 0 || ref_rate as u128 >= BPS {
            cur
        } else {
            let d = cur_slot.saturating_sub(g64(p, st::REF_SLOT)).min(hard::REF_DMAX_SLOTS) as u32;
            let step = (ref_rate as u32).saturating_mul(d).min(BPS as u32);
            let lo = mul_div_wide(old, BPS as u32 - step, BPS as u32, false).unwrap_or(0);
            let hi = mul_div_wide(old, BPS as u32 + step, BPS as u32, true).unwrap_or(u128::MAX);
            cur.clamp(lo, hi)
        };
        s128(p, st::REF, next);
        s64(p, st::REF_SLOT, cur_slot);
    }
    s64(p, st::CUR_SLOT, slot);
    s32(p, st::SLOT_IMPACT, 0);
    p[st::SLOT_TRADES] = 0;
    s64(p, st::SLOT_EXCESS, 0);
}

/// migrate_venue (anyone may call it): the pool's spot it read becomes the coin's latest observation (CUR) in the
/// migration slot, as a keeper trade's spot would, so it is R3's reference from the next slot on. REF itself is only
/// rolled (the curve's latest observation from an earlier slot), never written from the pool here: a push in the
/// migration slot before migrate_venue cannot become the reference of a keeper trade in that slot (review 16.12).
/// register_coin / register_legacy (16.12) call it on the new Coin with the curve's spot: the first observation,
/// in the registration slot, so the coin has a reference from the next slot on (before, a coin's first keeper trade had
/// none). A spot of 0 (the pool did not read, an empty curve) leaves CUR as it was.
pub fn seed(c: &mut Coin, ref_rate: u16, spot: u128, slot: u64) {
    let p = &mut c.policy;
    p[st::VERSION] = 1;
    roll(p, ref_rate, slot);
    if spot != 0 {
        s128(p, st::CUR, spot);
    }
}

/// The market's reserves (quote, base) for the rules, read from the pinned accounts of the pump list (the market and,
/// in the pool, its two token accounts; check_pump_accounts has compared every key). None when the state cannot be
/// read: a curve whose layout does not parse, or a pool whose layout does not parse, whose sigma lies more than half
/// away from the pin scaled by the LP supply (with no pin: whose virtual quote is beyond hard::NO_PIN_MAX_VIRTUAL), or
/// whose quote balance + virtual quote is not positive. A moved pump layout reads as None, never as an error: the
/// keeper's trade then passes unchecked (hbR0).
pub fn market(c: &Coin, m: &AccountInfo, mb: &AccountInfo, mq: &AccountInfo) -> Option<(u64, u64)> {
    let d = m.try_borrow_data().ok()?;
    if c.venue == 0 {
        if *m.owner != PUMP || d.len() < curve_layout::MIN_LEN || d[0..8] != DISC_BONDING_CURVE {
            return None;
        }
        let at = |o: usize| u64_at(&d, o).ok();
        let (vq, vt, rq, rt) = (at(curve_layout::VIRTUAL_QUOTE_RESERVES)?, at(curve_layout::VIRTUAL_TOKEN_RESERVES)?,
            at(curve_layout::REAL_QUOTE_RESERVES)?, at(curve_layout::REAL_TOKEN_RESERVES)?);
        return (vq >= rq && vt >= rt && vq > 0 && vt > 0).then_some((vq, vt));
    }
    if *m.owner != PUMP_AMM || d.len() < pool_layout::MIN_LEN_FOR_PRICE || d[0..8] != DISC_POOL {
        return None;
    }
    let o = pool_layout::VIRTUAL_QUOTE_RESERVES;
    let v = i128::from_le_bytes(d[o..o + 16].try_into().unwrap());
    let sigma = v.checked_add(u64_at(&d, pool_layout::PROTOCOL_FEES).ok()? as i128)?.checked_add(u64_at(&d, pool_layout::CREATOR_FEES).ok()? as i128)?;
    let lp = u64_at(&d, pool_layout::LP_SUPPLY).ok()?;
    if c.pool_lp_supply > 0 {
        let expect = (c.pool_sigma as u128 * lp as u128 / c.pool_lp_supply as u128) as i128;
        if sigma.checked_sub(expect)?.unsigned_abs() > (expect.unsigned_abs() / 2).max(1_000_000) {
            return None;
        }
    } else if v.unsigned_abs() > no_pin_max_virtual(c) {
        return None;
    }
    let (q, b) = (token_amount(mq).ok()??, token_amount(mb).ok()??);
    let rq = (q as i128).checked_add(v)?;
    (rq > 0 && rq <= u64::MAX as i128 && b > 0).then_some((rq as u64, b))
}

/// The no-pin bound on a pool's virtual quote in the coin's quote units: 1 000 SOL, or for a paired coin
/// (Coin.quote_kind 1) the value of 1 000 SOL in its pair at create, quote_scale x 1 000 / 30 (u128: no overflow at any
/// quote_scale). Global-slot coins (USDC / WBTC) keep the SOL figure, as before.
pub fn no_pin_max_virtual(c: &Coin) -> u128 {
    if c.quote_kind == 1 && c.quote_scale > 0 {
        c.quote_scale as u128 * 1_000 / 30
    } else {
        hard::NO_PIN_MAX_VIRTUAL
    }
}

/// What the step before the pump call hands to the step after it.
#[derive(Clone, Copy, Default)]
pub struct Pre {
    /// the market state before the call was read (else the trade passes unchecked)
    pub read: bool,
    pub rq0: u64,
    pub rb0: u64,
    pub reference: u128,
    /// how far the spot before the trade stands against it from the reference, bps (0 with no reference)
    pub dev_bps: u64,
}

/// a / b in bps, saturating; u64::MAX when b is 0
fn ratio_bps(a: u128, b: u128) -> u64 {
    if b == 0 {
        return u64::MAX;
    }
    sat64(match a.checked_mul(BPS) {
        Some(x) => x / b,
        None => a / (b / BPS).max(1),
    })
}

/// The full 256-bit product of two u128 as (high, low).
pub fn wide(a: u128, b: u128) -> (u128, u128) {
    const M: u128 = u64::MAX as u128;
    let (a1, a0, b1, b0) = (a >> 64, a & M, b >> 64, b & M);
    let (ll, lh, hl, hh) = (a0 * b0, a0 * b1, a1 * b0, a1 * b1);
    let mid = (ll >> 64) + (lh & M) + (hl & M);
    (hh + (lh >> 64) + (hl >> 64) + (mid >> 64), (ll & M) | (mid << 64))
}

/// Before the pump call, keeper trades only: roll the coin's per-slot state, count the trade (R4), read the market and
/// the trade's deviation from the reference.
#[inline(never)]
pub fn pre(c: &mut Coin, r: &RuleSet, buy: bool, slot: u64, m: &AccountInfo, mb: &AccountInfo, mq: &AccountInfo) -> Result<Pre, ProgramError> {
    let reserves = market(c, m, mb, mq);
    let p = &mut c.policy;
    p[st::VERSION] = 1;
    roll(p, r.ref_rate, slot);
    let n = p[st::SLOT_TRADES].saturating_add(1);
    crate::require!(n <= r.slot_trades, HbError::SlotTradesExceeded);
    p[st::SLOT_TRADES] = n;
    let Some((rq0, rb0)) = reserves else { return Ok(Pre::default()) };
    let reference = g128(p, st::REF);
    let p0 = price_q64(rq0, rb0)?;
    let dev_bps = match (reference, buy) {
        (0, _) => 0,
        (x, true) if p0 > x => ratio_bps(p0 - x, x),
        (x, false) if p0 < x => ratio_bps(x - p0, x),
        _ => 0,
    };
    Ok(Pre { read: true, rq0, rb0, reference, dev_bps })
}

/// After the pump call and the custody checks, keeper trades only. `notional` = the quote the trade spent (buy) or
/// received before any account rent pump charged the vault (sell); `tokens` = the base it got (buy) or sold (sell).
/// `ts` = the cluster clock (unix seconds).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub fn post(c: &mut Coin, r: &RuleSet, pre: &Pre, buy: bool, notional: u128, tokens: u128, ts: u64,
    m: &AccountInfo, mb: &AccountInfo, mq: &AccountInfo) -> Result<(), ProgramError> {
    let sell = !buy as u8;
    if !pre.read {
        let p = &mut c.policy;
        let n = g64(p, st::UNCHECKED).saturating_add(1);
        s64(p, st::UNCHECKED, n);
        sol_log_data(&[b"hbR0", &[sell, p[st::SLOT_TRADES]]]);
        return Ok(());
    }
    let (rq0, rb0) = (pre.rq0 as u128, pre.rb0 as u128);
    let (notional, tokens) = (notional.min(u64::MAX as u128), tokens.min(u64::MAX as u128));
    // R1: buy (spent - slack) rb0 / (got rq0) <= 1 + fill; sell (received + slack) rb0 / (sold rq0) >= 1 - fill
    let lhs = if buy { notional.saturating_sub(hard::FILL_SLACK_UNITS) } else { notional + hard::FILL_SLACK_UNITS } * rb0;
    let rhs = tokens * rq0;
    let fill_ok = if buy {
        wide(lhs, BPS) <= wide(rhs, BPS + r.fill as u128)
    } else {
        wide(lhs, BPS) >= wide(rhs, BPS - r.fill as u128)
    };
    crate::require!(fill_ok, HbError::FillTooFarFromSpot);
    // R2: the vault's own price move, summed over its keeper trades in this slot. Skipped when the state after the
    // call does not read (or the market was emptied of base by it).
    let after = market(c, m, mb, mq);
    let p = &mut c.policy;
    let imp = match after {
        Some((rq1, rb1)) => {
            let (x, y) = (rq1 as u128 * rb0, rq0 * rb1 as u128);
            ratio_bps(x.abs_diff(y), y).min(u32::MAX as u64) as u32
        }
        None => 0,
    };
    let slot_imp = g32(p, st::SLOT_IMPACT).saturating_add(imp);
    crate::require!(slot_imp <= r.slot_impact as u32, HbError::SlotImpactTooHigh);
    // R3: summed over this slot, at stake x (D - free_dev) / depth <= excess. At stake: a buy's quote; a sell's tokens
    // at the reference (a sale into a crash loses tokens x (reference - price), which its small proceeds understate).
    let over = pre.dev_bps.saturating_sub(r.free_dev as u64) as u128;
    let at_stake = if buy || pre.reference == 0 { notional } else { tokens.saturating_mul(pre.reference) >> 64 };
    let x = at_stake.saturating_mul(over).saturating_mul(EXCESS_SCALE) / rq0;
    let slot_x = (g64(p, st::SLOT_EXCESS) as u128).saturating_add(x);
    crate::require!(slot_x <= r.excess as u128 * EXCESS_SCALE, HbError::ExcessOverReference);
    // R5: a bucket of minute_vol bps of depth that drains that much per BUCKET_SECS
    let cap = r.minute_vol as u128 * rq0 / BPS;
    let drained = cap.saturating_mul(ts.saturating_sub(g64(p, st::BUCKET_TS)) as u128) / hard::BUCKET_SECS as u128;
    let level = (g64(p, st::BUCKET) as u128).saturating_sub(drained).saturating_add(notional);
    crate::require!(level <= cap, HbError::RunawayVolume);
    s64(p, st::BUCKET, sat64(level));
    s64(p, st::BUCKET_TS, ts);
    s32(p, st::SLOT_IMPACT, slot_imp);
    s64(p, st::SLOT_EXCESS, sat64(slot_x));
    let n = g64(p, st::CHECKED).saturating_add(1);
    s64(p, st::CHECKED, n);
    let (rq1, rb1) = after.unwrap_or((0, 0));
    if after.is_some() {
        s128(p, st::CUR, price_q64(rq1, rb1)?);
    }
    // one event per checked keeper trade, `Program data: ` + base64 of "hbR1" and 82 bytes: flags (1 sell, 2 state after
    // not read), rq0, rb0, rq1, rb1, reference (Q64), dev_bps, impact_bps, slot_impact_bps, slot_trades, R3's slot sum
    // (1/10 000 bps of depth), R5's level (quote units)
    let mut ev = [0u8; 82];
    ev[0] = sell | if after.is_none() { 2 } else { 0 };
    for (i, v) in [pre.rq0, pre.rb0, rq1, rb1].iter().enumerate() {
        ev[1 + 8 * i..9 + 8 * i].copy_from_slice(&v.to_le_bytes());
    }
    ev[33..49].copy_from_slice(&pre.reference.to_le_bytes());
    ev[49..57].copy_from_slice(&pre.dev_bps.to_le_bytes());
    ev[57..61].copy_from_slice(&imp.to_le_bytes());
    ev[61..65].copy_from_slice(&slot_imp.to_le_bytes());
    ev[65] = p[st::SLOT_TRADES];
    ev[66..74].copy_from_slice(&sat64(slot_x).to_le_bytes());
    ev[74..82].copy_from_slice(&sat64(level).to_le_bytes());
    sol_log_data(&[b"hbR1", &ev]);
    Ok(())
}
