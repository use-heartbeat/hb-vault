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
/// allowlist in `Global`, with no code upgrade; a generation that moves an account needs one.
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

/// Where every account of an allowed trade instruction sits, per venue. Compiled in: config_admin
/// cannot remap them (an allowlist entry whose indices differ is refused, IndexMapNotCompiled), and `trade` checks the
/// accounts at these positions whatever the entry holds. Curve: pump buy_exact_quote_in_v3 / sell_v3; pool: PumpSwap
/// buy_exact_quote_in_v2 / sell_v2 (17 accounts each, pump IDL). Accounts appended after them pass through, unless they are
/// pump / PumpSwap-owned or token accounts (refused). A pump generation that moves an account, or that needs such an
/// account appended, needs a code upgrade.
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
}
/// Pump pool fields. The four keys are read once, at `migrate_venue`, to pin the pool's token accounts in `Coin`.
/// `VIRTUAL_QUOTE_RESERVES` (i128, signed) is read by poke and fallback trades (keeper trades do not read it):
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
/// authority.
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

/// Compiled numbers. The keeper's trades are bounded only by custody (the vault's own balances, the pinned pump
/// market, the balance check around the pump call) and by the lamport floor below; the keeper has no per-trade,
/// per-slot or per-day limit and no price band. What is here is the fallback's own bounds (a keyless caller), the
/// poke spacing that feeds them, the pause, the rent numbers and the fee refund.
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
    /// Fee refund: each coin's vault pays back the network fee of the keeper's transactions on that coin. The most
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
    pub const MIN_FALLBACK_AFTER_SLOTS: u64 = 9_000; // about one hour
    pub const MAX_FALLBACK_AFTER_SLOTS: u64 = 1_512_000; // about one week
    pub const MIN_POKE_SPACING_SLOTS: u64 = 10;
    pub const MAX_POKE_SPACING_SLOTS: u64 = 9_000;
    /// An emergency pause reaches at most this far ahead per call, so an absent operator cannot freeze trading for
    /// ever: the pause expires by itself. Seconds of the cluster clock (Clock::unix_timestamp).
    pub const MAX_PAUSE_SECS: u64 = 259_200;
    /// When a pause lies between the keeper's last action and now, the fallback also needs fallback_after_slots x this
    /// many ms of UNPAUSED cluster-clock time since that action, on top of the silence counted in slots.
    pub const FALLBACK_PAUSE_MS_PER_SLOT: u64 = 400;
    /// A pool's live sigma may differ from pin_sigma * lp_supply / pin_lp_supply by this many bps of that value plus
    /// POOL_SIGMA_TOL_ABS base units. Read by poke and the fallback only (the keeper's trades read no pool state).
    pub const POOL_SIGMA_TOL_BPS: u16 = 10;
    pub const POOL_SIGMA_TOL_ABS: u64 = 1_000;
    /// Allowlist indices from this value on name the compiled entries (the four of `default_allowlist`), which
    /// config_admin cannot change or deactivate, so the fallback always has a path.
    pub const COMPILED_ENTRY_BASE: u8 = 0x80;
    pub const COMPILED_ENTRIES: u8 = 4;
    /// legacy coins (fee share locked to an old keyed wallet): the most a stored split can send to the platform / infra
    pub const MAX_LEGACY_PLATFORM_BPS: u16 = 2_000;
    pub const MAX_LEGACY_INFRA_BPS: u16 = 500;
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
    // ---- the rolling day of the fallback's daily share
    /// WINDOW_BUCKETS buckets of WINDOW_BUCKET_SLOTS each; every interval of WINDOW_SLOTS slots lies inside the buckets
    /// of one check.
    pub const WINDOW_BUCKET_SLOTS: u64 = 36_000;
    pub const WINDOW_BUCKETS: usize = 7;
    pub const WINDOW_SLOTS: u64 = 216_000;
    /// recentre_pool (anyone) re-pins sigma and the LP supply when the live sigma lies within this many bps of the
    /// pinned sigma scaled by the LP supply (LP rounding drift); larger changes stay with repin_pool.
    pub const RECENTRE_BAND_BPS: u16 = 100;
}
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
