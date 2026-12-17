//! Account layouts. Each account starts with an 8-byte discriminator and a version byte, so a later build can read
//! older layouts. Fields are (de)serialized explicitly, in the order listed, little endian.
use crate::error::HbError;
use solana_program::{program_error::ProgramError, pubkey::Pubkey};

pub const GLOBAL_DISC: [u8; 8] = *b"hbGLOBAL";
pub const COIN_DISC: [u8; 8] = *b"hbCOIN\0\0";
pub const GLOBAL_LEN: usize = 1024;
pub const COIN_LEN: usize = 1152;
pub const POLICY_LEN: usize = 200;
pub const MAX_ALLOW: usize = 12;
pub const MAX_QUOTES: usize = 3;
pub const VERSION: u8 = 1;

/// One allowed pump / PumpSwap trade instruction and where its accounts sit (the "index map").
/// Changed by `config_admin` only. Its indices must equal the compiled positions of its venue (ids::CURVE_POS /
/// POOL_POS), so config_admin chooses discriminators, not positions. The money checks do not depend on it: every
/// index points at an account that is also compared with a key pinned in `Coin`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AllowEntry {
    pub active: u8,
    /// 0 = curve (pump), 1 = pool (PumpSwap)
    pub venue: u8,
    /// 0 = buy (quote in, base out), 1 = sell (base in, quote out)
    pub side: u8,
    pub disc: [u8; 8],
    /// bytes appended after `amount, limit` (e.g. `partial_fill = false` for a v3 curve buy)
    pub tail_len: u8,
    pub tail: [u8; 4],
    pub idx_user: u8,
    pub idx_base_user: u8,
    pub idx_quote_user: u8,
    pub idx_market: u8,
    /// pool base / quote token accounts (pool venue only; 255 = not used)
    pub idx_market_base: u8,
    pub idx_market_quote: u8,
    pub idx_mint: u8,
    pub min_accounts: u8,
}
/// The serialized size of an entry, as read and written: ALLOW_FIELDS_LEN bytes of fields, then
/// ALLOW_LEN - ALLOW_FIELDS_LEN reserved bytes (zero; set_global kind 6 takes them too).
pub const ALLOW_LEN: usize = 28;
/// active, venue, side, disc[8], tail_len, tail[4], the eight index bytes
pub const ALLOW_FIELDS_LEN: usize = 3 + 8 + 1 + 4 + 8;
const _: () = assert!(ALLOW_FIELDS_LEN == 24 && ALLOW_LEN >= ALLOW_FIELDS_LEN);
pub const NO_INDEX: u8 = 255;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuoteEntry {
    /// written once (init_global or set_global kind 9), a compiled quote mint (ids::abs::fallback_min_trade);
    /// config_admin cannot change it afterwards
    pub mint: Pubkey,
}
pub const QUOTE_LEN: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Global {
    pub version: u8,
    pub bump: u8,
    /// signs `set_global`. A different key from the upgrade authority (checked at init_global and set_config_admin).
    pub config_admin: Pubkey,
    pub keeper: Pubkey,
    /// the platform shareholder every registered coin must carry (2 000 bps). Fixed at `init_global`.
    pub burner: Pubkey,
    /// the infrastructure fund: receives a legacy coin's infra share. Fixed at `init_global`.
    pub infra: Pubkey,
    /// emergency pause: `trade`, `burn`, `keeper_touch`, `fuel`, `fund_signer` and the keeper's naming of a coin's
    /// signer (set_coin_signer op 1) refused while `unix_timestamp < pause_until_ts`. Expires by itself.
    pub pause_until_ts: u64,
    pub fallback_after_slots: u64,
    /// poke spacing (the samples feed the fallback's band only)
    pub poke_min_slots: u64,
    /// the most one trade may pay in rent for accounts pump creates for the vault, inside
    /// abs::MIN_RENT_ALLOWANCE..=MAX_RENT_ALLOWANCE (set_global kind 11)
    pub rent_allowance: u64,
    pub quotes: [QuoteEntry; MAX_QUOTES],
    pub allow: [AllowEntry; MAX_ALLOW],
    /// when the current (or last) pause started (unix seconds). With `pause_until_ts` it gives the last pause's length,
    /// which is also the cool-down before the next pause may start.
    pub pause_start_ts: u64,
    /// the total length, in seconds, of every pause before the current (or last) one (processor::paused_secs), so the
    /// fallback's clock skips exactly the paused time
    pub paused_secs_closed: u64,
    /// Fee refund (appended at byte 618): lamports the vault pays the keeper back for the network fee of a keeper
    /// transaction on its coin (processor::fee_refund), at most once per coin per slot. 0 = off. Set at init_global and
    /// by set_global kind 12, inside 0..=abs::MAX_FEE_REFUND_LAMPORTS.
    pub fee_refund_lamports: u64,
    /// The bounds on keeper trades (appended at byte 626, rules.rs): [version][rule set in force][pending looser set]
    /// [its unix time]. Version 0 (all zero, as on the live Global before this field existed) = the compiled defaults.
    /// Written by set_global kind 13 only.
    pub rules: [u8; crate::rules::RULES_LEN],
    /// The coins' signers (appended at byte 722): a coin's signer acts only while its Coin.signer_epoch equals this.
    /// +1 (saturating) at every set_global kind 0 (a new keeper) and kind 14 (switch every coin's signer off), so one
    /// config_admin transaction ends every coin's signer at once. Zero on the live Global before this field existed;
    /// at u32::MAX no coin's signer is live (processor::signer_live).
    pub signer_epoch: u32,
}

impl Default for Global {
    fn default() -> Self {
        Global {
            version: 0, bump: 0, config_admin: Pubkey::default(), keeper: Pubkey::default(), burner: Pubkey::default(), infra: Pubkey::default(),
            pause_until_ts: 0, fallback_after_slots: 0, poke_min_slots: 0, rent_allowance: 0, quotes: Default::default(), allow: Default::default(),
            pause_start_ts: 0, paused_secs_closed: 0, fee_refund_lamports: 0, rules: [0; crate::rules::RULES_LEN], signer_epoch: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coin {
    pub version: u8,
    pub bump: u8,
    pub vault_bump: u8,
    /// 0 = curve, 1 = pool
    pub venue: u8,
    pub quote_is_sol: u8,
    // pinned addresses (set at registration / migration; nothing changes them later)
    pub mint: Pubkey,
    pub quote_mint: Pubkey,
    pub quote_program: Pubkey,
    pub curve: Pubkey,
    pub pool: Pubkey,
    pub pool_base: Pubkey,
    pub pool_quote: Pubkey,
    pub vault_base: Pubkey,
    pub vault_quote: Pubkey,
    /// sigma = the pool's virtual quote + protocol fees + creator fees at migrate_venue (or repin_pool /
    /// recentre_pool). Every pool read of `poke` and of the fallback requires the live sigma to match it, scaled by the
    /// LP supply. The keeper rules check it loosely (rules::market).
    pub pool_sigma: u64,
    /// the pool's LP supply when `pool_sigma` was pinned; 0 on the curve
    pub pool_lp_supply: u64,
    /// the creator shareholder (CREATOR_SHARE_BPS) read from the sharing config at register_coin: a record only.
    /// Default for a legacy coin.
    pub creator: Pubkey,
    // counters (monotonic)
    pub total_buy_quote: u64,
    pub total_buy_base: u64,
    pub total_sell_base: u64,
    pub total_sell_quote: u64,
    pub total_burned: u64,
    pub total_rent_paid: u64,
    pub trades: u64,
    /// the slot of the last trade (the fallback's interval is counted from it)
    pub last_trade_slot: u64,
    /// the slot of the keeper's last trade, burn or touch (any side, any size), or of the registration: the fallback opens
    /// fallback_after_slots after it
    pub last_keeper_slot: u64,
    /// the cluster clock (unix seconds) at that same moment
    pub last_keeper_ts: u64,
    /// Global's paused seconds so far (processor::paused_secs) at that same moment; the fallback's clock skips the
    /// paused seconds since
    pub keeper_paused_secs: u64,
    /// the slot of the last sample, or of the seed (register_coin / migrate_venue); the next poke waits
    /// `poke_min_slots` from it and is weighted by the slots since it
    pub last_poke_slot: u64,
    /// samples (pokes) since the reference was last seeded; a fallback buy needs abs::MIN_REF_SAMPLES of them
    pub poke_count: u32,
    /// market reserves after the last fallback trade (the keeper rules keep their own state in `policy`)
    pub last_seen_rq: u64,
    pub last_seen_rb: u64,
    /// price EMA fed by `poke`, quote per base scaled by 2^64 (processor::ema_step). Seeded at register_coin and reset
    /// at migrate_venue to the venue's spot.
    pub ema_price_q64: u128,
    /// the last sample (or the seed) and the two samples before it (0 = none since the seed): the fallback's band is
    /// around min(EMA, median of the three)
    pub ref_last_q64: u128,
    pub ref_prev1_q64: u128,
    pub ref_prev2_q64: u128,
    /// The keeper rules' per-coin state (rules::st, bytes 0..94 of the block; the rest reserved, zero). All zero on a
    /// coin registered before the rules: version 1 is written at its first keeper trade, with no reference yet.
    pub policy: [u8; POLICY_LEN],
    /// legacy coin (register_legacy): its fee share points at `legacy_wallet`, not at the vault
    pub legacy: u8,
    pub legacy_platform_bps: u16,
    pub legacy_infra_bps: u16,
    pub legacy_wallet: Pubkey,
    /// the index (slot / abs::WINDOW_BUCKET_SLOTS) of the newest bucket of the fallback's rolling day
    pub win_index: u64,
    /// quote spent by fallback buys, one entry per bucket (bucket index % abs::WINDOW_BUCKETS)
    pub win_fb: [u64; WINDOW_N],
    /// the vault's share in the coin's sharing config at register_coin: 7 500 (a coin launched into the program),
    /// 9 500 or 10 000 (a coin launched elsewhere that gives the vault 95 % or 100 %); 0 for a legacy coin.
    /// A record only: nothing in trade, burn or wrap reads it.
    pub vault_share_bps: u16,
    // ---- fee refund (appended at byte 832), kept apart from the trade counters above, which it never changes
    /// the slot of the last fee refund (meaningful once fee_refunds > 0): at most one refund per coin per slot
    pub last_refund_slot: u64,
    /// every lamport the vault has paid its keeper back for network fees
    pub total_fee_refunded: u64,
    /// how many refunds were paid
    pub fee_refunds: u64,
    // ---- paired coins (appended at byte 856). Zero on every coin registered before them (SOL and Global-slot coins
    // keep zeros: quote_kind 0).
    /// the curve's initial virtual quote reserves at registration (the value of 30 SOL in the pair at create), a pair's
    /// unit: the fallback's per-buy floor is quote_scale / abs::PAIR_FALLBACK_FLOOR_DIVISOR. 0 unless quote_kind 1.
    pub quote_scale: u64,
    /// 0 = SOL or a Global-slot mint (USDC / WBTC); 1 = a graduated pump coin quoted in SOL (the pair rule of
    /// register_inner), which fuel serves
    pub quote_kind: u8,
    /// the curve's quote-chain depth at registration (1 for every pair)
    pub quote_depth: u8,
    /// fuel counters: calls, pair tokens sold, lamports they brought (gained + the first sale's accumulator rent)
    pub fuels: u64,
    pub total_fuel_quote: u64,
    pub total_fuel_lamports: u64,
    /// the slot of the last fuel (meaningful once fuels > 0); the next waits abs::fuel::MIN_SLOTS
    pub last_fuel_slot: u64,
    /// the fuel reference, lamports per pair unit (Q64): seeded at registration with the pair pool's spot, then moved
    /// toward each fuel's execution price by at most abs::fuel::REF_STEP_BPS. A fuel's size cap is valued at
    /// max(the pool's spot, this), so a price pushed down inside one bundle cannot enlarge it.
    pub fuel_ref_q64: u128,
}

/// The coin's own signer: Coin bytes 920..1008 (COIN_SIGNER_OFFSET), appended in bytes that were reserved and zero on
/// every coin registered before it (zero = no signer, the keeper only). It is a record of its own, not part of
/// `Coin`: Coin::load does not read these bytes and Coin::store does not write them, so every instruction that existed
/// before costs what it did. Only set_coin_signer (tag 17) and fund_signer (tag 18) write it (CoinSigner::store);
/// processor::is_actor reads the key and the epoch straight from the account, and only for a caller that is not the
/// keeper.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoinSigner {
    /// 920: the key that may act for this coin as the keeper does (processor::is_actor) while signer_epoch equals
    /// Global.signer_epoch; default = none
    pub signer: Pubkey,
    /// 952: Global.signer_epoch when the signer was named (or cleared)
    pub signer_epoch: u32,
    /// 956: the heart's derivation counter of the signer, as set_coin_signer was given it (a record: nothing reads it).
    /// 958..960 reserved, zero
    pub signer_gen: u16,
    /// 960: the slot of the last set_coin_signer (a record)
    pub signer_set_slot: u64,
    /// 968: lamports the vault paid the signer since it was last named or cleared (fund_signer; set_coin_signer resets
    /// it): at most abs::signer::GEN_FLOATS caps
    pub signer_funded_gen: u64,
    /// 976: lamports the vault paid any signer of this coin (a record)
    pub signer_funded_total: u64,
    /// 984: the slot of the last fund_signer (meaningful once signer_funds > 0): at most one per coin per slot
    pub last_signer_fund_slot: u64,
    /// 992: the cluster clock's unix day (unix_timestamp / 86 400) of signer_fund_day_sum; it only moves forward
    pub signer_fund_day: u32,
    /// 996: how many fund_signer calls were paid (a record)
    pub signer_funds: u32,
    /// 1000: lamports paid on signer_fund_day: at most abs::signer::DAY_FLOATS caps. set_coin_signer does not reset it.
    pub signer_fund_day_sum: u64,
}
pub const COIN_SIGNER_OFFSET: usize = 920;
pub const COIN_SIGNER_LEN: usize = 88;
impl CoinSigner {
    /// `d`: the whole data of a Coin account the caller has loaded (owner, PDA and discriminator checked).
    pub fn load(d: &[u8]) -> Result<CoinSigner, ProgramError> {
        let mut r = R::new(d.get(COIN_SIGNER_OFFSET..COIN_SIGNER_OFFSET + COIN_SIGNER_LEN).ok_or(HbError::BadAccountData)?);
        Ok(CoinSigner {
            signer: r.key()?,
            signer_epoch: r.u32()?,
            signer_gen: {
                let g = r.u16()?;
                r.take(2)?; // reserved
                g
            },
            signer_set_slot: r.u64()?,
            signer_funded_gen: r.u64()?,
            signer_funded_total: r.u64()?,
            last_signer_fund_slot: r.u64()?,
            signer_fund_day: r.u32()?,
            signer_funds: r.u32()?,
            signer_fund_day_sum: r.u64()?,
        })
    }
    pub fn store(&self, d: &mut [u8]) {
        let mut w = W::new(&mut d[COIN_SIGNER_OFFSET..COIN_SIGNER_OFFSET + COIN_SIGNER_LEN]);
        w.key(&self.signer);
        w.u32(self.signer_epoch);
        w.u16(self.signer_gen);
        w.bytes(&[0u8; 2]);
        for v in [self.signer_set_slot, self.signer_funded_gen, self.signer_funded_total, self.last_signer_fund_slot] { w.u64(v); }
        w.u32(self.signer_fund_day);
        w.u32(self.signer_funds);
        w.u64(self.signer_fund_day_sum);
    }
}
/// The platform's cut (17.12.2026, UPGRADE_ALL_COINS.md section 2): Coin bytes 1008..1064 (COIN_CUT_OFFSET), appended in
/// bytes that were reserved and zero on every coin registered before it (zero = mode 0 = no cut). A record of its own,
/// like CoinSigner: Coin::load does not read it and Coin::store does not write it.
/// - mode 1 (CUT_VAULT): a coin launched elsewhere whose sharing config gives its vault 9 500 or 10 000 bps
///   (register_coin arms it; arm_cut, tag 21, arms one registered before the upgrade). The program counts what reached
///   the vault from outside the program (its value V between hb_vault instructions: lamports + wSOL for a SOL coin, the
///   quote token for a token coin) in `cut_in` and owes Global.burner floor(cut_in x num / den) - paid (settle_cut,
///   tag 20, pays it).
/// - mode 2 (CUT_LEGACY): a legacy coin registered in exact mode (register_legacy with wallet_share_bps): every lamport
///   sweep_legacy / deposit_legacy moves counts into `cut_in`, and the platform's part of each is
///   floor(cut_in x num / den) - paid.
/// u64 is enough: a pump coin has at most 10^15 units, lamports fit 1.8 x 10^19. Products are taken in u128.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoinCut {
    /// 1008: 0 none, 1 vault inflow, 2 legacy exact
    pub mode: u8,
    /// 1009: bit 0 = armed by arm_cut (a record)
    pub flags: u8,
    /// 1010: 2 000 minus the burner's own share in the sharing config
    pub num: u16,
    /// 1012: the vault's share (mode 1) or the legacy wallet's share (mode 2); 1014..1016 reserved, zero
    pub den: u16,
    /// 1016: mode 1, the vault's value V as the record last accounted for it
    pub seen: u64,
    /// 1024: everything counted as fees, in quote units (lamports for a SOL coin)
    pub cut_in: u64,
    /// 1032: everything paid to the platform
    pub paid: u64,
    /// 1040: of cut_in, what was counted when the coin was armed (a record)
    pub pre: u64,
    /// 1048: the slot of the last payment (a record)
    pub last_slot: u64,
    /// 1056: the number of payments (a record); 1060..1064 reserved, zero
    pub settles: u32,
}
pub const COIN_CUT_OFFSET: usize = 1008;
pub const COIN_CUT_LEN: usize = 56;
pub const CUT_NONE: u8 = 0;
pub const CUT_VAULT: u8 = 1;
pub const CUT_LEGACY: u8 = 2;
/// CoinCut.flags bit 0: armed by arm_cut (a coin registered at 9 500 / 10 000 before the upgrade)
pub const CUT_FLAG_ARMED_LATE: u8 = 1;
impl CoinCut {
    /// `d`: the whole data of a Coin account the caller has loaded (owner, PDA and discriminator checked).
    pub fn load(d: &[u8]) -> Result<CoinCut, ProgramError> {
        let mut r = R::new(d.get(COIN_CUT_OFFSET..COIN_CUT_OFFSET + COIN_CUT_LEN).ok_or(HbError::BadAccountData)?);
        let (mode, flags, num, den) = (r.u8()?, r.u8()?, r.u16()?, r.u16()?);
        r.take(2)?; // reserved
        Ok(CoinCut {
            mode, flags, num, den,
            seen: r.u64()?, cut_in: r.u64()?, paid: r.u64()?, pre: r.u64()?, last_slot: r.u64()?, settles: r.u32()?,
        })
    }
    /// The record's mode byte alone (Coin byte 1008), 0 when the account is shorter.
    pub fn mode_of(d: &[u8]) -> u8 {
        d.get(COIN_CUT_OFFSET).copied().unwrap_or(0)
    }
    pub fn store(&self, d: &mut [u8]) {
        let mut w = W::new(&mut d[COIN_CUT_OFFSET..COIN_CUT_OFFSET + COIN_CUT_LEN]);
        w.u8(self.mode);
        w.u8(self.flags);
        w.u16(self.num);
        w.u16(self.den);
        w.bytes(&[0u8; 2]);
        for v in [self.seen, self.cut_in, self.paid, self.pre, self.last_slot] { w.u64(v); }
        w.u32(self.settles);
        w.bytes(&[0u8; 4]);
    }
    /// What the platform is owed now: floor(cut_in x num / den) - paid (one floor over the coin's whole life).
    pub fn owed(&self) -> u64 {
        Self::due(self.cut_in, self.num, self.den).saturating_sub(self.paid)
    }
    /// floor(x x num / den), 0 when den is 0
    pub fn due(x: u64, num: u16, den: u16) -> u64 {
        if den == 0 {
            return 0;
        }
        (x as u128 * num as u128 / den as u128).min(u64::MAX as u128) as u64
    }
    /// open (an instruction that sees the whole V, at its start): what V gained since the record last accounted for it
    /// came from outside the program and is counted.
    pub fn open(&mut self, v: u64) {
        if v > self.seen {
            self.cut_in = self.cut_in.saturating_add(v - self.seen);
        }
        self.seen = v;
    }
    /// close (at the end of such an instruction, after its own moves): V as it leaves it.
    pub fn close(&mut self, v: u64) {
        self.seen = v;
    }
    /// spend (an instruction of a SOL coin that sees and moves only lamports, by `x` out of the vault). The pending
    /// outside inflow, V - seen, is kept: seen goes down by x. When x is more than seen, the excess can only be outside
    /// inflow the instruction itself spent: it is counted now and seen is 0 (design check 17.12, must-fix 1: the total
    /// counted stays exactly V before - seen).
    pub fn spend(&mut self, x: u64) {
        if x <= self.seen {
            self.seen -= x;
        } else {
            self.cut_in = self.cut_in.saturating_add(x - self.seen);
            self.seen = 0;
        }
    }
    /// What is owed after spend(x), without changing the record.
    pub fn owed_if_spent(&self, x: u64) -> u64 {
        let mut k = *self;
        k.spend(x);
        k.owed()
    }
}

pub const WINDOW_N: usize = crate::ids::abs::WINDOW_BUCKETS;

// ---------- a tiny explicit reader / writer ----------
pub struct R<'a> { d: &'a [u8], p: usize }
impl<'a> R<'a> {
    pub fn new(d: &'a [u8]) -> Self { R { d, p: 0 } }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], ProgramError> {
        let s = self.d.get(self.p..self.p + n).ok_or(HbError::BadAccountData)?;
        self.p += n;
        Ok(s)
    }
    pub fn u8(&mut self) -> Result<u8, ProgramError> { Ok(self.take(1)?[0]) }
    pub fn u16(&mut self) -> Result<u16, ProgramError> { Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap())) }
    pub fn u32(&mut self) -> Result<u32, ProgramError> { Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap())) }
    pub fn u64(&mut self) -> Result<u64, ProgramError> { Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap())) }
    pub fn u128(&mut self) -> Result<u128, ProgramError> { Ok(u128::from_le_bytes(self.take(16)?.try_into().unwrap())) }
    pub fn key(&mut self) -> Result<Pubkey, ProgramError> { Ok(Pubkey::new_from_array(self.take(32)?.try_into().unwrap())) }
    pub fn u64s<const N: usize>(&mut self) -> Result<[u64; N], ProgramError> {
        let mut a = [0u64; N];
        for x in a.iter_mut() { *x = self.u64()?; }
        Ok(a)
    }
    pub fn arr<const N: usize>(&mut self) -> Result<[u8; N], ProgramError> { Ok(self.take(N)?.try_into().unwrap()) }
    pub fn allow(&mut self) -> Result<AllowEntry, ProgramError> {
        let e = AllowEntry {
            active: self.u8()?, venue: self.u8()?, side: self.u8()?, disc: self.arr()?, tail_len: self.u8()?, tail: self.arr()?,
            idx_user: self.u8()?, idx_base_user: self.u8()?, idx_quote_user: self.u8()?, idx_market: self.u8()?,
            idx_market_base: self.u8()?, idx_market_quote: self.u8()?, idx_mint: self.u8()?, min_accounts: self.u8()?,
        };
        self.take(ALLOW_LEN - ALLOW_FIELDS_LEN)?;
        Ok(e)
    }
    pub fn done(&self) -> bool { self.p == self.d.len() }
}
pub struct W<'a> { d: &'a mut [u8], p: usize }
impl<'a> W<'a> {
    pub fn new(d: &'a mut [u8]) -> Self { W { d, p: 0 } }
    fn put(&mut self, s: &[u8]) { self.d[self.p..self.p + s.len()].copy_from_slice(s); self.p += s.len(); }
    pub fn u8(&mut self, v: u8) { self.put(&[v]) }
    pub fn u16(&mut self, v: u16) { self.put(&v.to_le_bytes()) }
    pub fn u32(&mut self, v: u32) { self.put(&v.to_le_bytes()) }
    pub fn u64(&mut self, v: u64) { self.put(&v.to_le_bytes()) }
    pub fn u128(&mut self, v: u128) { self.put(&v.to_le_bytes()) }
    pub fn key(&mut self, k: &Pubkey) { self.put(k.as_ref()) }
    pub fn bytes(&mut self, b: &[u8]) { self.put(b) }
    pub fn allow(&mut self, e: &AllowEntry) {
        self.u8(e.active); self.u8(e.venue); self.u8(e.side); self.bytes(&e.disc); self.u8(e.tail_len); self.bytes(&e.tail);
        self.u8(e.idx_user); self.u8(e.idx_base_user); self.u8(e.idx_quote_user); self.u8(e.idx_market);
        self.u8(e.idx_market_base); self.u8(e.idx_market_quote); self.u8(e.idx_mint); self.u8(e.min_accounts);
        self.bytes(&[0u8; ALLOW_LEN - ALLOW_FIELDS_LEN]);
    }
}

impl Global {
    pub fn load(d: &[u8]) -> Result<Global, ProgramError> {
        let mut r = R::new(d);
        if r.arr::<8>()? != GLOBAL_DISC { return Err(HbError::WrongGlobalAccount.into()); }
        let version = r.u8()?;
        if version == 0 || version > VERSION { return Err(HbError::BadAccountData.into()); }
        let mut g = Global { version, bump: r.u8()?, ..Default::default() };
        g.config_admin = r.key()?; g.keeper = r.key()?; g.burner = r.key()?; g.infra = r.key()?;
        g.pause_until_ts = r.u64()?; g.fallback_after_slots = r.u64()?; g.poke_min_slots = r.u64()?; g.rent_allowance = r.u64()?;
        for q in g.quotes.iter_mut() { *q = QuoteEntry { mint: r.key()? }; }
        for a in g.allow.iter_mut() { *a = r.allow()?; }
        g.pause_start_ts = r.u64()?;
        g.paused_secs_closed = r.u64()?;
        g.fee_refund_lamports = r.u64()?;
        g.rules = r.arr()?;
        g.signer_epoch = r.u32()?;
        Ok(g)
    }
    pub fn store(&self, d: &mut [u8]) {
        let mut w = W::new(d);
        w.bytes(&GLOBAL_DISC); w.u8(self.version); w.u8(self.bump);
        w.key(&self.config_admin); w.key(&self.keeper); w.key(&self.burner); w.key(&self.infra);
        w.u64(self.pause_until_ts); w.u64(self.fallback_after_slots); w.u64(self.poke_min_slots); w.u64(self.rent_allowance);
        for q in &self.quotes { w.key(&q.mint); }
        for a in &self.allow { w.allow(a); }
        w.u64(self.pause_start_ts);
        w.u64(self.paused_secs_closed);
        w.u64(self.fee_refund_lamports);
        w.bytes(&self.rules);
        w.u32(self.signer_epoch);
    }
    pub fn quote(&self, mint: &Pubkey) -> Option<&QuoteEntry> {
        self.quotes.iter().find(|q| q.mint == *mint && *mint != Pubkey::default())
    }
}

impl Coin {
    pub fn load(d: &[u8]) -> Result<Coin, ProgramError> {
        let mut r = R::new(d);
        if r.arr::<8>()? != COIN_DISC { return Err(HbError::WrongCoinAccount.into()); }
        let version = r.u8()?;
        if version == 0 || version > VERSION { return Err(HbError::BadAccountData.into()); }
        Ok(Coin {
            version, bump: r.u8()?, vault_bump: r.u8()?, venue: r.u8()?, quote_is_sol: r.u8()?,
            mint: r.key()?, quote_mint: r.key()?, quote_program: r.key()?, curve: r.key()?, pool: r.key()?,
            pool_base: r.key()?, pool_quote: r.key()?, vault_base: r.key()?, vault_quote: r.key()?,
            pool_sigma: r.u64()?, pool_lp_supply: r.u64()?, creator: r.key()?,
            total_buy_quote: r.u64()?, total_buy_base: r.u64()?, total_sell_base: r.u64()?, total_sell_quote: r.u64()?,
            total_burned: r.u64()?, total_rent_paid: r.u64()?, trades: r.u64()?,
            last_trade_slot: r.u64()?, last_keeper_slot: r.u64()?, last_keeper_ts: r.u64()?, keeper_paused_secs: r.u64()?,
            last_poke_slot: r.u64()?, poke_count: r.u32()?, last_seen_rq: r.u64()?, last_seen_rb: r.u64()?,
            ema_price_q64: r.u128()?, ref_last_q64: r.u128()?, ref_prev1_q64: r.u128()?, ref_prev2_q64: r.u128()?,
            policy: r.arr()?,
            legacy: r.u8()?, legacy_platform_bps: r.u16()?, legacy_infra_bps: r.u16()?, legacy_wallet: r.key()?,
            win_index: r.u64()?,
            win_fb: r.u64s()?,
            vault_share_bps: r.u16()?,
            last_refund_slot: r.u64()?,
            total_fee_refunded: r.u64()?,
            fee_refunds: r.u64()?,
            quote_scale: r.u64()?,
            quote_kind: r.u8()?,
            quote_depth: {
                let d = r.u8()?;
                r.take(6)?; // reserved
                d
            },
            fuels: r.u64()?,
            total_fuel_quote: r.u64()?,
            total_fuel_lamports: r.u64()?,
            last_fuel_slot: r.u64()?,
            fuel_ref_q64: r.u128()?,
        })
    }
    /// Writes bytes 0..920 only: the signer record behind them (CoinSigner, 920..1008) and the reserved bytes stay as
    /// they are.
    pub fn store(&self, d: &mut [u8]) {
        let mut w = W::new(d);
        w.bytes(&COIN_DISC); w.u8(self.version); w.u8(self.bump); w.u8(self.vault_bump); w.u8(self.venue); w.u8(self.quote_is_sol);
        for k in [&self.mint, &self.quote_mint, &self.quote_program, &self.curve, &self.pool, &self.pool_base, &self.pool_quote, &self.vault_base, &self.vault_quote] { w.key(k); }
        w.u64(self.pool_sigma); w.u64(self.pool_lp_supply); w.key(&self.creator);
        for v in [self.total_buy_quote, self.total_buy_base, self.total_sell_base, self.total_sell_quote, self.total_burned, self.total_rent_paid,
            self.trades, self.last_trade_slot, self.last_keeper_slot, self.last_keeper_ts, self.keeper_paused_secs, self.last_poke_slot] { w.u64(v); }
        w.u32(self.poke_count); w.u64(self.last_seen_rq); w.u64(self.last_seen_rb);
        w.u128(self.ema_price_q64); w.u128(self.ref_last_q64); w.u128(self.ref_prev1_q64); w.u128(self.ref_prev2_q64);
        w.bytes(&self.policy);
        w.u8(self.legacy); w.u16(self.legacy_platform_bps); w.u16(self.legacy_infra_bps); w.key(&self.legacy_wallet);
        w.u64(self.win_index);
        for v in self.win_fb.iter() { w.u64(*v); }
        w.u16(self.vault_share_bps);
        w.u64(self.last_refund_slot);
        w.u64(self.total_fee_refunded);
        w.u64(self.fee_refunds);
        w.u64(self.quote_scale);
        w.u8(self.quote_kind);
        w.u8(self.quote_depth);
        w.bytes(&[0u8; 6]);
        for v in [self.fuels, self.total_fuel_quote, self.total_fuel_lamports, self.last_fuel_slot] { w.u64(v); }
        w.u128(self.fuel_ref_q64);
    }
}

/// Coin byte offsets: disc 8, 5 flag bytes, 9 keys (13..301), pool_sigma 301,
/// pool_lp_supply 309, creator 317, the 12 u64 counters / slots 349..445 (total_buy_quote 349 ... last_poke_slot 437),
/// poke_count 445, last_seen_rq 449, last_seen_rb 457, ema 465, ref_last 481, ref_prev1 497, ref_prev2 513,
/// policy 529, legacy 729, legacy bps 730 / 732, legacy_wallet 734, win_index 766, win_fb 774..830, vault_share_bps 830 (u16),
/// fee refund: last_refund_slot 832, total_fee_refunded 840, fee_refunds 848;
/// paired coins: quote_scale 856, quote_kind 864, quote_depth 865, reserved 866..872 (zero; the coin's base token
/// program is read from its mint's owner at every use, never stored: design check 17.12 must-fix 5), fuels 872,
/// total_fuel_quote 880, total_fuel_lamports 888, last_fuel_slot 896, fuel_ref_q64 904 (u128);
/// the coin's signer: signer 920, signer_epoch 952 (u32), signer_gen 956 (u16), reserved 958..960, signer_set_slot 960,
/// signer_funded_gen 968, signer_funded_total 976, last_signer_fund_slot 984, signer_fund_day 992 (u32), signer_funds
/// 996 (u32), signer_fund_day_sum 1000 (the CoinSigner record, 920..1008);
/// the platform's cut (17.12.2026): mode 1008 (u8), flags 1009 (u8), num 1010 (u16), den 1012 (u16), reserved
/// 1014..1016, seen 1016, cut_in 1024, paid 1032, pre 1040, last_slot 1048, settles 1056 (u32), reserved 1060..1064 (the
/// CoinCut record, 1008..1064); 1064 bytes used. Bytes 1064..1152 are reserved, zero, never read or written.
/// Global: fee_refund_lamports at 618, the keeper rules 626..722, signer_epoch 722 (u32); 726 bytes used.
/// coin_bytes_used: what Coin::load reads and Coin::store writes (0..920); the signer record follows it.
pub const fn coin_bytes_used() -> usize { 8 + 5 + 9 * 32 + 8 + 8 + 32 + 12 * 8 + 4 + 8 + 8 + 4 * 16 + POLICY_LEN + 5 + 32 + 8 + WINDOW_N * 8 + 2 + 3 * 8 + 8 + 2 + 6 + 4 * 8 + 16 }
pub const fn global_bytes_used() -> usize { 8 + 2 + 4 * 32 + 4 * 8 + MAX_QUOTES * QUOTE_LEN + MAX_ALLOW * ALLOW_LEN + 8 + 8 + 8 + crate::rules::RULES_LEN + 4 }
const _: () = assert!(coin_bytes_used() == 920 && global_bytes_used() == 726);
const _: () = assert!(COIN_SIGNER_OFFSET == coin_bytes_used() && COIN_SIGNER_OFFSET + COIN_SIGNER_LEN == 1008 && 1008 <= COIN_LEN);
const _: () = assert!(32 + 4 + 2 + 2 + 4 * 8 + 4 + 4 + 8 == COIN_SIGNER_LEN);
const _: () = assert!(COIN_SIGNER_OFFSET + COIN_SIGNER_LEN == COIN_CUT_OFFSET && COIN_CUT_OFFSET == 1008);
const _: () = assert!(COIN_CUT_OFFSET + COIN_CUT_LEN <= COIN_LEN && COIN_CUT_OFFSET + COIN_CUT_LEN == 1064);
const _: () = assert!(1 + 1 + 2 + 2 + 2 + 5 * 8 + 4 + 4 == COIN_CUT_LEN);
const _: () = assert!(coin_bytes_used() <= COIN_LEN);
const _: () = assert!(global_bytes_used() <= GLOBAL_LEN);

/// The marker of a legacy wallet, PDA ["legacy", wallet] owned by hb_vault. Created by
/// `register_legacy` (so a second registration of the same wallet fails with AlreadyInitialized) and checked by
/// `sweep_legacy` (the wallet's lamports go only to the vault of the mint written here).
pub const LEGACY_DISC: [u8; 8] = *b"hbLEGACY";
pub const LEGACY_LEN: usize = 96;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyMarker {
    pub version: u8,
    pub bump: u8,
    pub mint: Pubkey,
    pub wallet: Pubkey,
}
impl LegacyMarker {
    pub fn load(d: &[u8]) -> Result<LegacyMarker, ProgramError> {
        let mut r = R::new(d);
        if r.arr::<8>()? != LEGACY_DISC { return Err(HbError::LegacyMarkerMismatch.into()); }
        let version = r.u8()?;
        if version == 0 || version > VERSION { return Err(HbError::LegacyMarkerMismatch.into()); }
        Ok(LegacyMarker { version, bump: r.u8()?, mint: r.key()?, wallet: r.key()? })
    }
    pub fn store(&self, d: &mut [u8]) {
        let mut w = W::new(d);
        w.bytes(&LEGACY_DISC); w.u8(self.version); w.u8(self.bump); w.key(&self.mint); w.key(&self.wallet);
    }
}
const _: () = assert!(8 + 2 + 2 * 32 <= LEGACY_LEN);
