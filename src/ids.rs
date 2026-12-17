//! Program ids hb_vault talks to, seeds, pump account layouts it reads, and the compiled-in absolute bounds
//! that no `set_global` can exceed. Nothing in this file can be changed by `config_admin`.
use solana_program::{pubkey, pubkey::Pubkey};

pub const PUMP: Pubkey = pubkey!("6EF8rrecthR5Dkzon8Nwu78hRvfCKubJ14M5uBEwF6P");
pub const PUMP_AMM: Pubkey = pubkey!("pAMMBay6oceH9fJKBRHGP5D4bD4sWpmSwMn52FMfXEA");
pub const PUMP_FEES: Pubkey = pubkey!("pfeeUxB6jkeY1Hxd7CsFCAjcbHA9rWtchMGdZ6VojVZ");
pub const TOKEN_2022: Pubkey = pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
pub const SPL_TOKEN: Pubkey = pubkey!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
pub const ATA: Pubkey = pubkey!("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
pub const SYSTEM: Pubkey = pubkey!("11111111111111111111111111111111");
pub const WSOL: Pubkey = pubkey!("So11111111111111111111111111111111111111112");
/// the compiled quote mints besides SOL (abs::fallback_min_trade)
pub const USDC: Pubkey = pubkey!("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");
pub const WBTC: Pubkey = pubkey!("3NZ9JMVBmGAqocybic2c7LQCJScmgsAZ6vQqTDzcqmJh");
/// Token-2022's native mint: never a pair (pump refuses it too)
pub const TOKEN_2022_NATIVE_MINT: Pubkey = pubkey!("9pan9bMn5HatX4EJdBwg9VgCa7Uz5HL8N1m5D3NdXejP");
pub const BPF_LOADER_UPGRADEABLE: Pubkey = pubkey!("BPFLoaderUpgradeab1e11111111111111111111111");
/// Besides other pokes, the only program a `poke` transaction may call (compute-unit limit / price)
pub const COMPUTE_BUDGET: Pubkey = pubkey!("ComputeBudget111111111111111111111111111111");
/// The instructions sysvar `poke` reads to see the rest of its transaction
pub const INSTRUCTIONS_SYSVAR: Pubkey = pubkey!("Sysvar1nstructions1111111111111111111111111");

pub const SEED_GLOBAL: &[u8] = b"global";
pub const SEED_COIN: &[u8] = b"coin";
pub const SEED_VAULT: &[u8] = b"vault";
/// The marker of a legacy wallet, PDA ["legacy", wallet]: one wallet belongs to exactly one coin
pub const SEED_LEGACY: &[u8] = b"legacy";

/// Anchor account discriminators of the pump programs (pump-sdk 4.3.1 IDLs).
pub const DISC_BONDING_CURVE: [u8; 8] = [0x17, 0xb7, 0xf8, 0x37, 0x60, 0xd8, 0xac, 0x60];
pub const DISC_POOL: [u8; 8] = [0xf1, 0x9a, 0x6d, 0x04, 0x11, 0xb1, 0x6d, 0xbc];
pub const DISC_SHARING_CONFIG: [u8; 8] = [0xd8, 0x4a, 0x09, 0x00, 0x38, 0x8c, 0x5d, 0x4b];

/// Instruction discriminators of the trades allowed at `init_global` (sha256("global:<name>")[..8]).
/// Later generations with the same account positions (CURVE_POS / POOL_POS below) are added by `config_admin` to the
/// allowlist in `Global`, with no code upgrade, and may take more accounts after those positions
/// (processor::check_appended); a generation that moves an account needs one.
pub const IX_CURVE_BUY_EXACT_QUOTE_IN_V3: [u8; 8] = [0xe1, 0xf7, 0x50, 0x1e, 0xd5, 0xb3, 0x84, 0x88];
pub const IX_CURVE_SELL_V3: [u8; 8] = [0x1c, 0x92, 0xde, 0x77, 0x26, 0xc4, 0x69, 0xd5];
pub const IX_POOL_BUY_EXACT_QUOTE_IN_V2: [u8; 8] = [0xc2, 0xab, 0x1c, 0x46, 0x68, 0x4d, 0x5b, 0x2f];
pub const IX_POOL_SELL_V2: [u8; 8] = [0x5d, 0xf6, 0x82, 0x3c, 0xe7, 0xe9, 0x40, 0xb2];

/// The fixed accounts of the allowed pump / PumpSwap trades. PDAs with fixed seeds, compiled in so that `trade`
/// compares keys instead of deriving them (the seeds are given for each).
/// pump global: PDA(["global"], PUMP)
pub const PUMP_GLOBAL: Pubkey = pubkey!("4wTV1YmiEkRvAtNtsSGPtUrqRYQMe5SKy2uB4Jjaxnjf");
/// pump event authority: PDA(["__event_authority"], PUMP)
pub const PUMP_EVENT_AUTHORITY: Pubkey = pubkey!("Ce6TQqeHC9p8KetsN6JsjHK7UTZk7nasjjnr7XxXp9F1");
/// pump fee config: PDA(["fee_config", PUMP], PUMP_FEES)
pub const PUMP_FEE_CONFIG: Pubkey = pubkey!("8Wf5TiAheLUqBrKXeYg2JtAFFMWtKdG2BSFgqUcPVwTt");
/// PumpSwap global config: PDA(["global_config"], PUMP_AMM)
pub const AMM_GLOBAL_CONFIG: Pubkey = pubkey!("ADyA8hdefvWN2dbGGWFotbzWxrAvLW83WG6QCVXvJKqw");
/// PumpSwap event authority: PDA(["__event_authority"], PUMP_AMM)
pub const AMM_EVENT_AUTHORITY: Pubkey = pubkey!("GS4CU59F31iL7aR2Q8zVS8DRrcRnXX1yjQ66TqNVQnaR");
/// PumpSwap fee config: PDA(["fee_config", PUMP_AMM], PUMP_FEES)
pub const AMM_FEE_CONFIG: Pubkey = pubkey!("5PHirr8joyTMp9JMm6nW7hNDVyEYdkzDqazxPD7RaTjx");
/// seed of pump's / PumpSwap's per-user volume accumulator: PDA([SEED_VOLUME_ACC, user], program)
pub const SEED_VOLUME_ACC: &[u8] = b"user_volume_accumulator";
/// The address that collects a coin's creator fees: on the curve PDA([SEED_CREATOR_VAULT_CURVE, BondingCurve.creator],
/// pump); in a pool PDA([SEED_CREATOR_VAULT_POOL, Pool.coin_creator], PumpSwap). Only read for a token account
/// appended to a trade (processor::check_appended): the first generation of PumpSwap's buy / sell took this
/// address's token account after its own accounts.
pub const SEED_CREATOR_VAULT_CURVE: &[u8] = b"creator-vault";
pub const SEED_CREATOR_VAULT_POOL: &[u8] = b"creator_vault";

/// Where every account of an allowed trade instruction sits, per venue. Compiled in: config_admin
/// cannot remap them (an allowlist entry whose indices differ is refused, IndexMapNotCompiled), and `trade` checks the
/// accounts at these positions whatever the entry holds. Curve: pump buy_exact_quote_in_v3 / sell_v3; pool: PumpSwap
/// buy_exact_quote_in_v2 / sell_v2 (17 accounts each, pump IDL). Accounts appended after them pass through to pump,
/// except a curve or a pool, a second copy of a pinned pump account, a pump account with no type passed writable, and
/// every token account but a listed fee recipient's of the quote mint (processor::check_appended has the list kind by
/// kind). So a pump change that APPENDS an account of the kinds it has appended before (a pump / PumpSwap PDA that is
/// not a market, a pump-fees account, a program, a wallet, a fee recipient's token account) needs no code upgrade:
/// the heart passes the new account. A pump generation that MOVES an account needs a code upgrade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VenuePos {
    pub global: u8,
    pub mint: u8,
    pub quote_mint: u8,
    pub base_token_program: u8,
    pub quote_token_program: u8,
    pub market: u8,
    pub market_base: u8,
    pub market_quote: u8,
    pub user: u8,
    pub user_base: u8,
    pub user_quote: u8,
    pub volume_acc: u8,
    pub fee_config: u8,
    /// pump's protocol fee recipient: picked by pump from its own admin-set list and validated by pump, so not pinned
    /// here (only refused if it is the vault or one of the vault's token accounts)
    pub buyback: u8,
    pub system: u8,
    pub event_authority: u8,
    pub program: u8,
    /// the instruction's own account count (a trade passes at least this many)
    pub len: u8,
}
pub const CURVE_POS: VenuePos = VenuePos {
    global: 0, mint: 1, quote_mint: 2, base_token_program: 3, quote_token_program: 4, market: 5, market_base: 6, market_quote: 7,
    user: 8, user_base: 9, user_quote: 10, volume_acc: 11, fee_config: 12, buyback: 13, system: 14, event_authority: 15, program: 16, len: 17,
};
pub const POOL_POS: VenuePos = VenuePos {
    market: 0, user: 1, global: 2, mint: 3, quote_mint: 4, user_base: 5, user_quote: 6, market_base: 7, market_quote: 8,
    base_token_program: 9, quote_token_program: 10, system: 11, volume_acc: 12, fee_config: 13, buyback: 14, event_authority: 15, program: 16, len: 17,
};
pub fn venue_pos(venue: u8) -> VenuePos {
    if venue == 0 { CURVE_POS } else { POOL_POS }
}

/// The pump bonding-curve layout hb_vault reads (offsets into the account data, discriminator included).
/// THE ONE PLACE that depends on pump's curve layout: if pump moves these fields, this block changes and a code
/// upgrade is needed. Pool reserves are the balances of the pool's two token accounts,
/// pinned in `Coin` at migration, plus the pool's virtual quote (see pool_layout).
pub mod curve_layout {
    pub const VIRTUAL_TOKEN_RESERVES: usize = 8;
    pub const VIRTUAL_QUOTE_RESERVES: usize = 16;
    /// Read only for the layout invariant virtual >= real on both sides, which every pump curve keeps
    /// (virtual = real + a constant offset); a field moved into these slots fails closed (7085).
    pub const REAL_TOKEN_RESERVES: usize = 24;
    pub const REAL_QUOTE_RESERVES: usize = 32;
    pub const COMPLETE: usize = 48;
    pub const CREATOR: usize = 49;
    pub const IS_MAYHEM: usize = 81;
    pub const IS_CASHBACK: usize = 82;
    pub const QUOTE_MINT: usize = 83;
    pub const MIN_LEN: usize = 115;
    /// Paired coins (a coin quoted in a pump coin): how deep its quote chain is (u8; 0 = quoted in SOL / a listed
    /// mint, 1 = quoted in a pump coin that is quoted in SOL) and the virtual quote reserves the curve started with
    /// (u64; pump sets them to the value of 30 SOL in the quote at create). pump-sdk 4.3.1 IDL `BondingCurve`, read on
    /// $TEN, HUM and LAST. Only register_coin / register_legacy read them, for a pair (Coin.quote_kind 1), and refuse
    /// what does not parse (7116): a live curve must keep virtual quote == initial + real quote exactly.
    pub const DEPTH: usize = 141;
    pub const INITIAL_VIRTUAL_QUOTE_RESERVES: usize = 142;
    pub const PAIR_MIN_LEN: usize = 150;
}
/// Pump pool fields. The four keys are read once, at `migrate_venue`, to pin the pool's token accounts in `Coin`.
/// `VIRTUAL_QUOTE_RESERVES` (i128, signed) is read by poke, fallback trades and the keeper rules (rules.rs):
/// PumpSwap prices a pump pool on (quote balance + virtual quote) / base balance; a migrated pool carries about
/// 17.58 SOL of it, so without it the price checks would be off by 18 % or more.
/// PumpSwap subtracts every protocol / creator fee accrual from the virtual quote, and the permissionless
/// `sweep_*_fee` adds the swept amount back, so the virtual quote alone moves both ways and may go negative (a
/// pre-boost pool starts at 0). What stays constant is
///   sigma = virtual quote + PROTOCOL_FEES + CREATOR_FEES
/// (exact through buys, sells and fee sweeps). `migrate_venue` pins sigma in `Coin.pool_sigma` with the LP supply
/// (`LP_SUPPLY`) in `Coin.pool_lp_supply`; every such read requires the live sigma to equal pin * live LP supply /
/// pinned LP supply within abs::POOL_SIGMA_TOL_* (7083: LP deposits and withdrawals scale sigma with the supply) and
/// quote balance + virtual quote > 0 (7084, pump's own condition). A pool account shorter than `MIN_LEN_FOR_PRICE`
/// (no fee buckets) is refused (7086). A move of any of these three fields is a pool-layout change that needs a code
/// upgrade; pump changing sigma itself (its admin `set_virtual_quote_reserves`) needs `repin_pool` by the upgrade
/// authority. The keeper rules read the same fields with a loose check instead (rules::market: sigma within half of the
/// scaled pin); what fails it is read as "unreadable" and the keeper's trade passes unchecked, never refused.
pub mod pool_layout {
    pub const VIRTUAL_QUOTE_RESERVES: usize = 245;
    pub const PROTOCOL_FEES: usize = 271;
    pub const CREATOR_FEES: usize = 279;
    pub const MIN_LEN_FOR_PRICE: usize = 287;
    /// The pool's LP supply (u64); PumpSwap's deposit / withdraw scale sigma with it
    pub const LP_SUPPLY: usize = 203;
    pub const BASE_MINT: usize = 43;
    pub const QUOTE_MINT: usize = 75;
    pub const POOL_BASE_TOKEN_ACCOUNT: usize = 139;
    pub const POOL_QUOTE_TOKEN_ACCOUNT: usize = 171;
    pub const MIN_LEN: usize = 203;
    /// Pool.coin_creator (the key whose creator vault collects the pool's creator fees). Read only by
    /// processor::check_appended; a pool too short for it has no creator vault as far as that check goes
    pub const COIN_CREATOR: usize = 211;
    /// is_mayhem_mode / is_cashback_coin (bool each): a pair's pool with either set is refused at registration and by
    /// fuel (their trades take other accounts)
    pub const IS_MAYHEM: usize = 243;
    pub const IS_CASHBACK: usize = 244;
}
/// pump-fees SharingConfig: disc, bump u8, version u8, status u8, mint, admin, admin_revoked bool,
/// Vec<{address, share_bps u16}>. Read by `register_coin` and `register_legacy`. STATUS_ACTIVE = 1.
pub mod sharing_layout {
    pub const STATUS: usize = 10;
    pub const MINT: usize = 11;
    pub const ADMIN_REVOKED: usize = 75;
    pub const SHAREHOLDERS_LEN: usize = 76;
    pub const SHAREHOLDERS: usize = 80;
    pub const SHAREHOLDER_SIZE: usize = 34;
    pub const STATUS_ACTIVE: u8 = 1;
}

/// Compiled numbers. The keeper's trades are bounded by custody (the vault's own balances, the pinned pump market,
/// the balance check around the pump call), the lamport floor below and the keeper rules R1-R5, whose compiled ranges
/// are in rules::hard. What is here is the fallback's own bounds (a keyless caller), the poke spacing that feeds them,
/// the pause, the rent numbers and the fee refund.
pub mod abs {
    /// The lamports the vault keeps above its rent-exempt minimum, compiled (no setting changes it). Broken-state
    /// protection, not anti-theft: lamports a trade spends as quote stop at rent-exempt + this; rent pump takes for an
    /// account it creates for the vault may use it. The keeper treats only lamports above it as cash.
    /// 2 000 000 covers the rent of both volume accumulators pump creates for the vault (curve and PumpSwap, 682 375
    /// lamports each at the current mainnet rent) with no cash above the floor: trades may take rent from the reserve
    /// down to the rent-exempt minimum; only quote spending stops at the floor.
    pub const RESERVE_LAMPORTS: u64 = 2_000_000;
    /// Global.rent_allowance stays inside this range: the most a trade may pay in rent for accounts pump creates for
    /// the vault (pump's real rents are about 0.68-2.7 M lamports). The floor of 2 000 000 lets the vault's first trade
    /// on each venue pay for pump's volume accumulator (137 bytes): 682 375 lamports at the current mainnet rent,
    /// 1 844 400 at Rent::default() (6 960 lamports per byte).
    pub const MIN_RENT_ALLOWANCE: u64 = 2_000_000;
    pub const MAX_RENT_ALLOWANCE: u64 = 5_000_000;
    /// Fee refund: each coin's vault pays back the network fee of the keeper's (or the coin's signer's) transactions on
    /// that coin, to whichever of the two signed. The most
    /// config_admin may set Global.fee_refund_lamports to: one transaction at a compute-unit price of 1 100
    /// micro-lamports and the largest compute-unit limit a transaction may ask for (1 400 000): 5 000 (one
    /// signature) + 1 100 x 1 400 000 / 10^6 = 6 540 lamports, rounded up to 7 000. A keeper key (or keeper +
    /// config_admin) can gain at most 7 000 - 5 000 = 2 000 lamports per transaction over its own fee (one refund per
    /// transaction and one per coin per slot).
    pub const MAX_FEE_REFUND_LAMPORTS: u64 = 7_000;
    /// The value intended for init_global: 5 000 + 500 of priority, which covers a transaction at a compute-unit price
    /// of 1 100 micro-lamports up to 454 545 compute units.
    pub const DEFAULT_FEE_REFUND_LAMPORTS: u64 = 5_500;
    /// What a wrap by anyone but the keeper must leave unwrapped above the vault's floor while the refund is on
    /// (Global.fee_refund_lamports > 0). The refund is paid from lamports only and the program cannot unwrap, so on a
    /// SOL pool coin the keeper keeps lamports unwrapped for its refunds; this keeps another caller's wrap from moving
    /// them into wSOL. 200 refunds at the compiled maximum. The keeper's own wrap does not keep it; a fallback caller's
    /// wrap loses at most this much of buying power.
    pub const REFUND_BUFFER_LAMPORTS: u64 = 200 * MAX_FEE_REFUND_LAMPORTS;
    /// slots of keeper silence before the fallback opens: 9 000 is about 33 min at the ~217 ms slots of mainnet in
    /// December 2026 (one hour at 400 ms), 1 512 000 about 3.8 days (a week at 400 ms)
    pub const MIN_FALLBACK_AFTER_SLOTS: u64 = 9_000;
    pub const MAX_FALLBACK_AFTER_SLOTS: u64 = 1_512_000;
    pub const MIN_POKE_SPACING_SLOTS: u64 = 10;
    pub const MAX_POKE_SPACING_SLOTS: u64 = 9_000;
    /// An emergency pause reaches at most this far ahead per call, so an absent operator cannot freeze trading for
    /// ever: the pause expires by itself. Seconds of the cluster clock (Clock::unix_timestamp).
    pub const MAX_PAUSE_SECS: u64 = 259_200;
    /// When a pause lies between the keeper's last action and now, the fallback also needs fallback_after_slots x this
    /// many ms of UNPAUSED cluster-clock time since that action, on top of the silence counted in slots. Slots are
    /// ~217 ms on mainnet (December 2026), so this clock rule waits ~1.84x longer than the slot count (the safe side).
    pub const FALLBACK_PAUSE_MS_PER_SLOT: u64 = 400;
    /// A pool's live sigma may differ from pin_sigma * lp_supply / pin_lp_supply by this many bps of that value plus
    /// POOL_SIGMA_TOL_ABS base units. Read by poke and the fallback only (the keeper rules use a loose check, rules::market).
    pub const POOL_SIGMA_TOL_BPS: u16 = 10;
    pub const POOL_SIGMA_TOL_ABS: u64 = 1_000;
    /// Allowlist indices from this value on name the compiled entries (the four of `default_allowlist`), which
    /// config_admin cannot change or deactivate, so the fallback always has a path.
    pub const COMPILED_ENTRY_BASE: u8 = 0x80;
    pub const COMPILED_ENTRIES: u8 = 4;
    /// legacy coins (fee share locked to an old keyed wallet): the most a stored split can send to the platform / infra
    pub const MAX_LEGACY_PLATFORM_BPS: u16 = 2_000;
    pub const MAX_LEGACY_INFRA_BPS: u16 = 500;
    /// legacy exact mode (register_legacy's third argument, 17.12.2026): the wallet's share in the sharing config lies
    /// in this range, so the platform's part of a sweep (at most 2 000 / 5 000 of it, plus one unit) and infra's (at
    /// most 5 %) never exceed what is swept
    pub const MIN_LEGACY_EXACT_SHARE_BPS: u16 = 5_000;
    pub const MAX_LEGACY_EXACT_SHARE_BPS: u16 = 10_000;
    // ---- the reference price (poke EMA and the median of three samples). It feeds the fallback's band only; no
    // keeper trade reads it.
    /// A fallback buy needs at least this many samples (pokes) since the reference was last seeded (register_coin,
    /// migrate_venue).
    pub const MIN_REF_SAMPLES: u32 = 3;
    /// Time weighting: a sample moves the EMA by gap x min(elapsed, REF_MAX_WEIGHT_SLOTS) / REF_WINDOW_SLOTS.
    pub const REF_WINDOW_SLOTS: u64 = 150;
    pub const REF_MAX_WEIGHT_SLOTS: u64 = 75;
    /// ...and by at most this share of the EMA.
    pub const REF_MAX_STEP_BPS: u16 = 300;
    // ---- the fallback (a keyless caller once the keeper is silent past fallback_after_slots): buy-and-burn only,
    // every bound compiled
    /// band: the pre-trade price at most this far over min(EMA, median of the last three samples)
    pub const FALLBACK_MAX_REF_DEV_BPS: u16 = 300;
    pub const FALLBACK_MAX_SLIP_BPS: u16 = 500;
    pub const FALLBACK_MAX_IMPACT_BPS: u16 = 300;
    /// per buy: at most this share of the vault's quote and of the market's quote reserves (but never under
    /// fallback_min_trade, so it never becomes 0)
    pub const FALLBACK_MAX_TRADE_BPS_OF_VAULT: u16 = 100;
    pub const FALLBACK_MAX_TRADE_BPS_OF_POOL: u16 = 75;
    /// slots between two trades of the coin when the fallback buys
    pub const FALLBACK_MIN_INTERVAL_SLOTS: u64 = 8;
    /// the fallback's buys in the rolling day stay under this share of the vault's quote before them
    /// (vault quote now + the fallback's own buys in the window)
    pub const FALLBACK_DAILY_BPS_OF_VAULT: u16 = 500;
    /// The compiled quote mints (USDC, WBTC) and the fallback's per-buy floor in each (about 0.0001 SOL). A mint not
    /// listed here cannot be placed in Global (QuoteBoundsNotCompiled). SOL (None): 100 000 lamports.
    pub fn fallback_min_trade(mint: Option<&solana_program::pubkey::Pubkey>) -> Option<u64> {
        match mint {
            None => Some(100_000),
            Some(m) if *m == super::USDC => Some(20_000),
            Some(m) if *m == super::WBTC => Some(20),
            Some(_) => None,
        }
    }
    // ---- the rolling window of the fallback's "daily" share
    /// WINDOW_BUCKETS buckets of WINDOW_BUCKET_SLOTS each; every interval of WINDOW_SLOTS slots lies inside the buckets
    /// of one check. 216 000 slots were a day at 400 ms; at the ~217 ms slots of mainnet (December 2026) they are ~13 h.
    pub const WINDOW_BUCKET_SLOTS: u64 = 36_000;
    pub const WINDOW_BUCKETS: usize = 7;
    pub const WINDOW_SLOTS: u64 = 216_000;
    /// recentre_pool (anyone) re-pins sigma and the LP supply when the live sigma lies within this many bps of the
    /// pinned sigma scaled by the LP supply (LP rounding drift); larger changes stay with repin_pool.
    pub const RECENTRE_BAND_BPS: u16 = 100;
    // ---- paired coins (Coin.quote_kind 1: quoted in a graduated pump coin that trades in its canonical PumpSwap pool
    // against WSOL). Compiled; no setting changes them.
    /// The fallback's per-buy floor of a paired coin is quote_scale / this (quote_scale = the value of 30 SOL in the
    /// pair at create, so the floor is the value of 0.0001 SOL then: 100 000 lamports for SOL, as compiled above).
    pub const PAIR_FALLBACK_FLOOR_DIVISOR: u64 = 300_000;
    /// A pair's quote_scale must lie within this factor of the value of 30 SOL at the pair pool's spot at registration
    /// (either way). It is read from the curve, which pump set from the pair's price at create; a creator who moved
    /// that price inside the create transaction, or a pair whose price moved this much since, is refused (7123).
    pub const QUOTE_SCALE_BAND: u64 = 10;
    /// 30 SOL: the value pump's initial virtual quote reserves stand for, in every quote
    pub const QUOTE_SCALE_SOL: u64 = 30_000_000_000;
    /// fuel (tag 16, keeper only): the vault sells a little of its pair token for SOL in that token's canonical
    /// PumpSwap pool against WSOL, into its own lamports, to pay its own fee refunds and account rent.
    pub mod fuel {
        /// due only while the vault holds less than its token floor (rent-exempt(0) + RESERVE_LAMPORTS +
        /// Global.rent_allowance) + this: about 360 refunds of 5 500
        pub const TRIGGER_LAMPORTS: u64 = 2_000_000;
        /// slots between two fuels of a coin (about 13 min at 217 ms a slot)
        pub const MIN_SLOTS: u64 = 3_600;
        /// the most one fuel may sell, valued at max(the pool's spot, the coin's fuel reference): MIN_SLOTS x
        /// MAX_FEE_REFUND_LAMPORTS, so fuel never brings lamports faster than the refund ceiling (one per coin per slot)
        /// can spend them
        pub const MAX_LAMPORTS: u64 = MIN_SLOTS * super::MAX_FEE_REFUND_LAMPORTS;
        /// the most one fuel may sell, as a share of the vault's pair tokens
        pub const MAX_BPS: u16 = 2_000;
        /// what the sale brings must reach tokens sold x the pool's spot before it x (1 - this). PumpSwap's fees are
        /// about 1.25 %.
        pub const MAX_SLIP_BPS: u16 = 1_000;
        /// the fuel reference (Coin.fuel_ref_q64: lamports per pair unit, Q64) is seeded at registration with
        /// max(the pool's spot, the pair's price at the coin's create, 30 SOL / quote_scale) and after each fuel moves
        /// toward that fuel's execution price by at most this share. One bundle sets at most one step; the next waits
        /// MIN_SLOTS. The steps compound: a reference walked down by a key thief's fuels halves in about 7 fuels and
        /// falls 10x in about 22 (about 5 h at MIN_SLOTS), 100x in about 44.
        pub const REF_STEP_BPS: u16 = 1_000;
    }
    /// The coin's own signer (Coin.signer, set_coin_signer tag 17) and what its vault may pay it for network fees
    /// (fund_signer tag 18). Compiled; no setting changes them.
    pub mod signer {
        /// the largest account a coin's signer opens and pays rent for: the vault's wSOL account at migrate_venue (an
        /// SPL Token account, 165 bytes)
        pub const WSOL_ACCOUNT_LEN: usize = 165;
        /// working room above the two rents in the cap: about 54 unrefunded fees of 5 500
        pub const FLOAT_EXTRA: u64 = 300_000;
        /// the funding day is the cluster clock's unix day (UTC): unix_timestamp / DAY_SECS
        pub const DAY_SECS: u64 = 86_400;
        /// per coin and UTC day: at most this many caps in all (a first seed, its growth, a refill after migrate_venue,
        /// a new signer after a leak). Naming or clearing a signer does not reset it.
        pub const DAY_FLOATS: u64 = 3;
        /// between two namings (or clearings) of the coin's signer: at most this many caps in all. A backstop for a
        /// watcher that failed; an honest signer does not reach it in years.
        pub const GEN_FLOATS: u64 = 50;
    }
    /// fund_signer_token (tag 19, 17.12): a coin quoted in a Global-slot token (USDC / WBTC) gets no lamports, so its
    /// vault pays its signer in that token, and the signer sells it for SOL itself. Compiled per quote mint, as
    /// fallback_min_trade: the most the signer may hold of the token right after a payment (about 2 US dollars on
    /// 17.12.2026: 2 USDC; 4 000 units = 0.00004 WBTC, 1.81 dollars at 45 146), DAY_HOLDS of that per coin and UTC day,
    /// GEN_HOLDS between two namings. No setting changes them.
    pub mod signer_token {
        pub const DAY_HOLDS: u64 = 3;
        pub const GEN_HOLDS: u64 = 50;
        pub fn hold(mint: &solana_program::pubkey::Pubkey) -> Option<u64> {
            if *mint == super::super::USDC {
                Some(2_000_000)
            } else if *mint == super::super::WBTC {
                Some(4_000)
            } else {
                None
            }
        }
    }
}
const _: () = assert!(abs::fuel::MAX_LAMPORTS == 25_200_000);
const _: () = assert!(abs::signer::DAY_FLOATS >= 1 && abs::signer::GEN_FLOATS >= abs::signer::DAY_FLOATS);
const _: () = assert!(abs::signer_token::DAY_HOLDS >= 1 && abs::signer_token::GEN_HOLDS >= abs::signer_token::DAY_HOLDS);
// every interval of WINDOW_SLOTS slots touches at most WINDOW_BUCKETS consecutive buckets
const _: () = assert!(abs::WINDOW_BUCKET_SLOTS * (abs::WINDOW_BUCKETS as u64 - 1) >= abs::WINDOW_SLOTS);
// the fallback's median is of exactly three samples
const _: () = assert!(abs::MIN_REF_SAMPLES == 3);
const _: () = assert!(abs::MIN_RENT_ALLOWANCE <= abs::MAX_RENT_ALLOWANCE);
const _: () = assert!(abs::DEFAULT_FEE_REFUND_LAMPORTS <= abs::MAX_FEE_REFUND_LAMPORTS);

/// The fee split a coin launched into the program must carry to be registered: the vault
/// 7 500 bps, the platform (Global.burner) 2 000 bps, and one creator address (any key the launcher names, not the
/// vault, the burner or the default key, and payable by pump: see RESERVED_KEYS) 500 bps. Exactly these three
/// shareholders, in any order. Outside coins: OUTSIDE_VAULT_SHARE_BPS / OUTSIDE_SOLE_SHARE_BPS.
pub const VAULT_SHARE_BPS: u16 = 7_500;
pub const PLATFORM_SHARE_BPS: u16 = 2_000;
pub const CREATOR_SHARE_BPS: u16 = 500;
const _: () = assert!(VAULT_SHARE_BPS as u32 + PLATFORM_SHARE_BPS as u32 + CREATOR_SHARE_BPS as u32 == 10_000);

/// Outside coins: a coin launched elsewhere that gives the vault 95 % points its sharing config at the vault with
/// exactly 9 500 bps (any other shareholders, the vault listed once), or, in the older form, with 10 000 bps as the
/// sole shareholder. Only the vault's own share is checked. The form is stored in Coin.vault_share_bps (7 500 for a
/// coin launched into the program, 9 500 / 10 000 for an outside coin, 0 for a legacy coin).
pub const OUTSIDE_VAULT_SHARE_BPS: u16 = 9_500;
pub const OUTSIDE_SOLE_SHARE_BPS: u16 = 10_000;

/// pump-fees' distribute_creator_fees pays every shareholder in one instruction, so a
/// shareholder pump can never pay blocks the vault's share for the coin's whole life (the split cannot be repaired once
/// the sharing admin is revoked). Measured against pump-fees: an executable account fails 6052, a
/// reserved account key fails PrivilegeEscalation (or, the instructions sysvar, pays nothing); a token account, a
/// pump- or hb-owned account, a wallet and an address that does not exist yet are all paid. register_coin refuses a
/// shareholder (other than the vault and Global.burner) that is executable, owned by the sysvar owner or the native
/// loader, or one of these keys: the runtime's reserved account keys (agave-reserved-account-keys 4.3.2), which it
/// demotes to read-only in any transaction, whether an account exists there or not.
pub const SYSVAR_OWNER: Pubkey = pubkey!("Sysvar1111111111111111111111111111111111111");
pub const NATIVE_LOADER: Pubkey = pubkey!("NativeLoader1111111111111111111111111111111");
pub const RESERVED_KEYS: [Pubkey; 31] = [
    // builtin programs
    pubkey!("AddressLookupTab1e1111111111111111111111111"),
    pubkey!("BPFLoader1111111111111111111111111111111111"),
    pubkey!("BPFLoader2111111111111111111111111111111111"),
    pubkey!("BPFLoaderUpgradeab1e11111111111111111111111"),
    pubkey!("ComputeBudget111111111111111111111111111111"),
    pubkey!("Config1111111111111111111111111111111111111"),
    pubkey!("Ed25519SigVerify111111111111111111111111111"),
    pubkey!("Feature111111111111111111111111111111111111"),
    pubkey!("LoaderV411111111111111111111111111111111111"),
    pubkey!("KeccakSecp256k11111111111111111111111111111"),
    pubkey!("Secp256r1SigVerify1111111111111111111111111"),
    pubkey!("StakeConfig11111111111111111111111111111111"),
    pubkey!("Stake11111111111111111111111111111111111111"),
    pubkey!("11111111111111111111111111111111"),
    pubkey!("Vote111111111111111111111111111111111111111"),
    pubkey!("ZkE1Gama1Proof11111111111111111111111111111"),
    pubkey!("ZkTokenProof1111111111111111111111111111111"),
    // sysvars
    pubkey!("SysvarC1ock11111111111111111111111111111111"),
    pubkey!("SysvarEpochRewards1111111111111111111111111"),
    pubkey!("SysvarEpochSchedu1e111111111111111111111111"),
    pubkey!("SysvarFees111111111111111111111111111111111"),
    pubkey!("Sysvar1nstructions1111111111111111111111111"),
    pubkey!("SysvarLastRestartS1ot1111111111111111111111"),
    pubkey!("SysvarRecentB1ockHashes11111111111111111111"),
    pubkey!("SysvarRent111111111111111111111111111111111"),
    pubkey!("SysvarRewards111111111111111111111111111111"),
    pubkey!("SysvarS1otHashes111111111111111111111111111"),
    pubkey!("SysvarS1otHistory11111111111111111111111111"),
    pubkey!("SysvarStakeHistory1111111111111111111111111"),
    // other
    pubkey!("NativeLoader1111111111111111111111111111111"),
    pubkey!("Sysvar1111111111111111111111111111111111111"),
];
