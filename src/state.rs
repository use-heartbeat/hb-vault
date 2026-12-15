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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
    /// emergency pause: `trade`, `burn` and `keeper_touch` refused while `unix_timestamp < pause_until_ts`. Expires
    /// by itself.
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
    /// LP supply. Keeper trades read no pool state.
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
    /// market reserves after the last fallback trade (layer 2 may read them; keeper trades read no reserves)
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
    /// layer 2: reserved, zero-filled; `policy[0]` will be its version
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
        })
    }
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
    }
}

/// Coin byte offsets: disc 8, 5 flag bytes, 9 keys (13..301), pool_sigma 301,
/// pool_lp_supply 309, creator 317, the 12 u64 counters / slots 349..445 (total_buy_quote 349 ... last_poke_slot 437),
/// poke_count 445, last_seen_rq 449, last_seen_rb 457, ema 465, ref_last 481, ref_prev1 497, ref_prev2 513,
/// policy 529, legacy 729, legacy bps 730 / 732, legacy_wallet 734, win_index 766, win_fb 774..830, vault_share_bps 830 (u16),
/// fee refund: last_refund_slot 832, total_fee_refunded 840, fee_refunds 848; 856 bytes used.
/// Global: fee_refund_lamports at 618; 626 bytes used.
pub const fn coin_bytes_used() -> usize { 8 + 5 + 9 * 32 + 8 + 8 + 32 + 12 * 8 + 4 + 8 + 8 + 4 * 16 + POLICY_LEN + 5 + 32 + 8 + WINDOW_N * 8 + 2 + 3 * 8 }
pub const fn global_bytes_used() -> usize { 8 + 2 + 4 * 32 + 4 * 8 + MAX_QUOTES * QUOTE_LEN + MAX_ALLOW * ALLOW_LEN + 8 + 8 + 8 }
const _: () = assert!(coin_bytes_used() == 856 && global_bytes_used() == 626);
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
