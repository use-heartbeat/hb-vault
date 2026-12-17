//! Every check in hb_vault fails with its own named error. Codes start at 7000 so they do not collide with
//! pump's (6000-6199) or with the runtime's built-in errors in a transaction log.
//! Codes 7033, 7064, 7066, 7071, 7090, 7091, 7092, 7100 and 7102 are retired and stay reserved (not reused).
//! 7018, 7049, 7075, 7099 and 7113 are defined but never raised in this version; their numbers stay reserved too.
//! Since the per-coin signer (16.12.2026), the "keeper only" errors 7016, 7093, 7105 and 7124 keep their names; they
//! now mean "neither the keeper nor this coin's live signer" (processor::is_actor).
use solana_program::program_error::ProgramError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum HbError {
    InvalidInstruction = 7000,
    NotEnoughAccounts = 7001,
    WrongGlobalAccount = 7002,
    WrongCoinAccount = 7003,
    WrongVaultAccount = 7004,
    WrongVaultBaseAccount = 7005,
    WrongVaultQuoteAccount = 7006,
    WrongMarketAccount = 7007,
    WrongMarketVaultAccount = 7008,
    WrongMint = 7009,
    WrongProgramId = 7010,
    WrongAccountOwner = 7011,
    BadAccountData = 7012,
    AlreadyInitialized = 7013,
    NotUpgradeAuthority = 7014,
    NotAdmin = 7015,
    /// trade by neither the keeper nor this coin's live signer while the fallback is closed
    NotKeeperAndFallbackClosed = 7016,
    ValueOutOfBounds = 7017,
    RegistrationPaused = 7018, // not raised in this version
    /// register_coin / register_legacy: the coin's mint is owned by neither SPL Token nor Token-2022, or account 11 is not
    /// the mint's owner (17.12.2026: SPL-Token coins are taken; the name is kept)
    MintNotToken2022 = 7019,
    WrongCurve = 7020,
    CreatorNotSharingConfig = 7021,
    /// register_coin / register_legacy: a mayhem or cashback coin, or (17.12.2026) an SPL-Token coin whose mint is not
    /// initialized or still has a mint or a freeze authority
    UnsupportedCoin = 7022,
    QuoteNotAllowed = 7023,
    WrongSharingConfig = 7024,
    SharingAdminNotRevoked = 7025,
    SharesMismatch = 7026,
    VaultNotSystemOwned = 7027,
    WrongVenue = 7028,
    CurveNotComplete = 7029,
    DiscriminatorNotAllowed = 7030,
    AccountIndexMismatch = 7031,
    /// a fallback buy less than abs::FALLBACK_MIN_INTERVAL_SLOTS after the coin's last trade (keeper trades have none; they are counted per slot by R4)
    TooSoon = 7032,
    ConservationBroken = 7034,
    SpentMoreThanAllowed = 7035,
    ReceivedLessThanMin = 7036,
    /// 7037-7040: the fallback's per-buy bounds (share of the market, share of the vault, impact, slip). Keeper
    /// trades have none of them.
    TradeTooLargeForPool = 7037,
    TradeTooLargeForVault = 7038,
    PriceImpactTooHigh = 7039,
    ExecutionPriceTooBad = 7040,
    /// a fallback buy would take the fallback's buys in the rolling day over abs::FALLBACK_DAILY_BPS_OF_VAULT of the
    /// vault's quote before them (keeper trades have no daily cap; R5 bounds their volume per minute)
    DailyCapReached = 7041,
    /// a trade that took lamports left the vault under rent-exempt + abs::RESERVE_LAMPORTS, or wrap would
    ReserveBreached = 7042,
    FallbackSellNotAllowed = 7043,
    BurnExceedsBalance = 7044,
    ZeroAmount = 7045,
    PokeTooSoon = 7046,
    WrapNotAllowed = 7047,
    MathOverflow = 7048,
    PolicyRejected = 7049, // not raised in this version
    RentAllowanceExceeded = 7050,
    NotTopLevel = 7051,
    MissingSignature = 7052,
    EmptyMarket = 7053,
    Paused = 7054,
    PauseTooLong = 7055,
    SameKeyForBothAuthorities = 7056,
    /// a fallback buy whose pre-trade price is over min(EMA, median of three samples) x (1 + 300 bps)
    PriceAwayFromReference = 7057,
    /// a fallback buy before abs::MIN_REF_SAMPLES samples since the seed
    NoReferencePrice = 7058,
    NotLegacy = 7059,
    WrongLegacyWallet = 7060,
    WrongPayoutAccount = 7061,
    // ---- bounds config_admin cannot exceed
    /// rent_allowance under its compiled floor
    LimitBelowFloor = 7062,
    /// rent_allowance or the poke spacing over its compiled ceiling
    LimitAboveCeiling = 7063,
    /// a quote mint that is not compiled in (ids::abs::fallback_min_trade: USDC, WBTC)
    QuoteBoundsNotCompiled = 7065,
    /// the keeper equals config_admin, the upgrade authority, the burner or infra
    KeeperRoleConflict = 7067,
    /// config_admin equals the keeper, the burner or infra
    AdminRoleConflict = 7068,
    /// a new pause before the cool-down (as long as the last pause) has passed since that pause ended
    PauseCooldown = 7069,
    /// a running pause may be shortened or lifted, never extended
    PauseExtensionRefused = 7070,
    // ---- compiled account positions per venue
    /// an allowlist entry whose account indices differ from the compiled positions of its venue (ids::CURVE_POS /
    /// POOL_POS), or whose account count is under the instruction's own
    IndexMapNotCompiled = 7072,
    /// a fixed account of the pump instruction (program, global, event authority, fee config, token programs, System,
    /// quote mint, the vault's volume accumulator) is not the compiled key at its compiled position
    WrongFixedAccount = 7073,
    /// inside the instruction's 17 positions: a pump / PumpSwap-owned account or a token account at a position that
    /// takes none. After them (processor::check_appended, before and after the pump call): a curve or a pool, a pinned
    /// pump account a second time, a pump account with no type passed writable, or a token account that is not a
    /// listed fee recipient's of the quote mint
    ForeignMarketAccount = 7074,
    // ---- legacy wallets and registration
    /// Not raised since 17.12.2026 (SPL-Token coins are taken: the coin's token program is its mint's owner, read at
    /// every use). The number stays reserved.
    SplTokenCoinNotSupported = 7075,
    /// register_legacy: the legacy wallet holds no share (bps > 0) in the mint's pump sharing config
    LegacyWalletNotShareholder = 7076,
    /// sweep_legacy: the marker ["legacy", wallet] is missing, malformed or names another mint
    LegacyMarkerMismatch = 7077,
    /// register_legacy: the stored split pays the platform (or infra) although it already holds a share in the
    /// sharing config (it would be charged twice)
    LegacyShareTwice = 7078,
    /// the pump sharing config is not active (status != 1)
    SharingConfigNotActive = 7079,
    /// register_legacy: the sharing config already names this coin's vault (a coin launched into the program is
    /// registered with register_coin)
    VaultIsShareholder = 7080,
    /// set_global kind 9: the quote slot already holds a mint (a quote slot is written once)
    QuoteSlotNotEmpty = 7081,
    /// a quote mint listed twice in Global
    QuoteAlreadyListed = 7082,
    /// the pool's virtual quote + protocol fees + creator fees differs from the sum pinned at
    /// migrate_venue, scaled by the LP supply, by more than abs::POOL_SIGMA_TOL_* (pump changed it, or its layout
    /// moved); repin_pool by the upgrade authority
    PoolSigmaMismatch = 7083,
    /// the pool's quote balance + its (signed) virtual quote is not positive
    PoolQuoteNotPositive = 7084,
    /// a curve whose virtual reserves are below its real reserves (pump's layout moved)
    CurveReservesInconsistent = 7085,
    /// a pool account too short to hold the two fee buckets the sigma pin needs
    PoolLayoutUnsupported = 7086,
    /// a pool whose LP supply is 0 at migrate_venue / repin_pool (sigma is pinned per LP unit)
    PoolLpSupplyZero = 7087,
    // ---- the reference price
    /// poke: its transaction holds an instruction other than compute-budget ones and other pokes (a pump / PumpSwap
    /// trade, or any program that could call one, next to the poke would let one transaction choose the sample)
    PokeNotAlone = 7088,
    /// poke: the account given as the instructions sysvar is not Sysvar1nstructions1111111111111111111111111
    WrongInstructionsSysvar = 7089,
    // ---- fallback and clocks
    /// burn (instruction 4) by anyone but the keeper or the coin's live signer. A fallback caller burns only what its
    /// own buy got, inside that same trade instruction, never the vault's standing stock
    BurnKeeperOnly = 7093,
    /// a fallback trade when pause time lies since the keeper's last action and less than fallback_after_slots x
    /// abs::FALLBACK_PAUSE_MS_PER_SLOT ms of unpaused clock time has passed since that action: the fallback's clock
    /// does not run during a pause (paused seconds are skipped, not restarted from)
    FallbackClosedAfterPause = 7094,
    // ---- state after the call into pump
    /// after the pump / PumpSwap call the vault is no longer a System-owned account with no data (a changed pump
    /// binary holding the vault's signature assigned it or allocated data in it)
    VaultChangedByCpi = 7095,
    /// after the pump call a vault token account (vault_base / vault_quote) is gone, or its token program, data
    /// length, mint or state (Initialized) differs from before the call
    VaultTokenAccountChanged = 7096,
    /// after the pump call a vault token account has a delegate, a close authority, or an owner field other than
    /// the vault
    VaultTokenAuthorityChanged = 7097,
    /// a FALLBACK buy on the curve left the curve complete (pump fills only the curve's end, so the fallback's
    /// size, slip and impact checks would see only part of the move). Keeper buys may complete the curve.
    BuyCompletesCurve = 7098,
    /// Not raised in this version (the trade floor lets pump rent come out of the reserve); the number stays reserved.
    WrapLeavesNoRent = 7099,
    /// recentre_pool when the live sigma lies more than abs::RECENTRE_BAND_BPS from the pin scaled by the LP
    /// supply (a moved pump field, or pump's admin changed the pool: repin_pool, upgrade authority)
    RecentreOutOfBand = 7101,
    // ---- registration and keeper liveness
    /// register_coin: a shareholder other than the vault and Global.burner was not passed among the accounts from 14 on
    ShareholderAccountMissing = 7103,
    /// register_coin: a shareholder pump's distribution can never pay (executable, a reserved account key, owned by the
    /// sysvar owner or the native loader); the distribution would fail for every shareholder, the vault's share included
    ShareholderUnpayable = 7104,
    /// keeper_touch: only the keeper (since the per-coin signer: or this coin's live signer) may call it
    TouchKeeperOnly = 7105,
    // ---- fee refund
    /// wrap by anyone but Global.keeper would leave less than the floor + abs::REFUND_BUFFER_LAMPORTS of unwrapped
    /// lamports while the refund is on
    WrapIntoRefundBuffer = 7106,
    // ---- bounds on keeper trades (rules.rs). Fallback trades never raise them.
    /// set_global kind 13: a rule value outside its compiled range (rules::hard)
    RulesOutOfBounds = 7107,
    /// R4: more keeper trades of the coin in this slot than the rule allows
    SlotTradesExceeded = 7108,
    /// R1: the trade's average price, fees included, is worse than the market's spot before it by more than the rule
    /// allows
    FillTooFarFromSpot = 7109,
    /// R2: the vault's own price moves in this slot, summed, exceed the rule
    SlotImpactTooHigh = 7110,
    /// R3: value at stake x deviation from the earlier-slot reference beyond the free band, summed over this slot,
    /// exceeds the rule's share of the market's depth
    ExcessOverReference = 7111,
    /// R5: the keeper's volume bucket (a share of the market's depth per 60 s) is full
    RunawayVolume = 7112,
    /// Not raised: a market state the rules cannot read lets the keeper's trade through unchecked (event hbR0). The
    /// number stays reserved.
    PoolStateUnreadable = 7113,
    // ---- paired coins (a coin quoted in a graduated pump coin, Coin.quote_kind 1) and fuel
    /// register_coin / register_legacy: the curve's quote is a token on no Global slot, and its mint fails the pair
    /// rule: not SPL Token / Token-2022 or not the given quote program, not initialized, a mint or freeze authority set,
    /// the Token-2022 native mint, an SPL mint other than 82 bytes, or a Token-2022 extension other than 18
    /// MetadataPointer / 19 TokenMetadata
    QuoteMintNotAccepted = 7114,
    /// register_coin / register_legacy (pair rule): the quote's canonical PumpSwap pool against WSOL (pump's migration
    /// PDA) or one of its two token accounts was not passed among the accounts from 14 on, or it is not that pool
    /// (owner, discriminator, base mint = the quote, quote mint = WSOL, not mayhem / cashback, a positive price)
    QuoteMarketMissing = 7115,
    /// register_coin / register_legacy (pair rule): the coin's curve is shorter than ids::curve_layout::PAIR_MIN_LEN,
    /// its depth is above 1 (17.12.2026: depth 0, a pair from pump's QuoteControl list, is taken), its initial virtual
    /// quote reserves are 0, or on a curve that is not complete virtual quote != initial + real quote (a moved pump
    /// field fails closed)
    QuoteScaleUnreadable = 7116,
    /// fuel on a coin that is not quoted in a pump coin (SOL coins and Global-slot coins)
    FuelNotPairCoin = 7117,
    /// fuel while the vault holds at least its token floor + abs::fuel::TRIGGER_LAMPORTS
    FuelNotDue = 7118,
    /// fuel less than abs::fuel::MIN_SLOTS after the coin's last fuel
    FuelTooSoon = 7119,
    /// fuel of more than abs::fuel::MAX_BPS of the vault's pair tokens, or worth more than abs::fuel::MAX_LAMPORTS at
    /// max(the pool's spot, the coin's fuel reference)
    FuelTooLarge = 7120,
    /// fuel: what the sale brought (lamports gained + the first sale's PumpSwap accumulator rent) is under `limit` or
    /// under the tokens sold x the pool's spot x (1 - abs::fuel::MAX_SLIP_BPS), or the sale moved no tokens / more
    /// than `amount`
    FuelProceedsTooLow = 7121,
    /// fuel: the coin's own mint, curve, pool or vault_base account appears among the sale's accounts
    FuelForeignAccount = 7122,
    /// register_coin / register_legacy (pair rule): the curve's initial virtual quote reserves (the coin's quote_scale,
    /// the value of 30 SOL in the pair at create) lie more than abs::QUOTE_SCALE_BAND times away from 30 SOL at the
    /// pair pool's spot now, and neither Global.keeper nor Global.config_admin signed the registration (17.12.2026: with
    /// one of them signing, the value is clamped into the band instead; register_legacy, which config_admin signs,
    /// always clamps)
    QuoteScaleOutOfBand = 7123,
    /// fuel signed by anyone but Global.keeper or the coin's live signer (since the per-coin signer: "an actor")
    FuelKeeperOnly = 7124,
    // ---- the coin's own signer (Coin.signer, set_coin_signer tag 17) and its float (fund_signer tag 18)
    /// set_coin_signer signed by anyone but Global.keeper or Global.config_admin (the coin's signer, a stranger, the
    /// upgrade authority)
    SignerAuthorityOnly = 7125,
    /// set_coin_signer op 1: the new signer (account 4) did not sign the transaction
    SignerMustSign = 7126,
    /// set_coin_signer op 1: the new signer is the default key, Global.keeper, config_admin, the burner, infra, the
    /// upgrade authority, Coin.creator or Coin.legacy_wallet
    SignerRoleConflict = 7127,
    /// fund_signer signed by anyone but an actor of this coin (Global.keeper, or this coin's live signer)
    SignerFundActorOnly = 7128,
    /// fund_signer on a coin with no live signer (none named, or named before the last bump of Global.signer_epoch)
    NoLiveSigner = 7129,
    /// fund_signer: account 4 is not Coin.signer, or not a System account with no data; set_coin_signer op 1: the new
    /// signer is not a System account with no data (a fee payer must be one)
    WrongSignerAccount = 7130,
    /// fund_signer while the public fallback is open (the vault's SOL is then for its buy-and-burn)
    SignerFundFallbackOpen = 7131,
    /// fund_signer would leave the vault under its floor (rent-exempt(0) + RESERVE_LAMPORTS, plus rent_allowance on a
    /// coin quoted in a token), or the coin is quoted in a Global-slot token (USDC / WBTC: no lamport source)
    SignerFundFloor = 7132,
    /// fund_signer would leave the signer under rent-exempt(0) or over the cap (abs::signer: its own rent + the rent
    /// of a wSOL account + FLOAT_EXTRA); fund_signer_token would leave the signer holding more of the token than
    /// abs::signer_token::hold
    SignerFloatOutOfRange = 7133,
    /// fund_signer over abs::signer::DAY_FLOATS caps in the coin's cluster-clock (UTC) day; fund_signer_token over
    /// abs::signer_token::DAY_HOLDS holds
    SignerFundDayCap = 7134,
    /// fund_signer over abs::signer::GEN_FLOATS caps since the coin's signer was last named or cleared;
    /// fund_signer_token over abs::signer_token::GEN_HOLDS holds
    SignerFundGenCap = 7135,
    /// a second fund_signer or fund_signer_token of the coin in the same slot
    SignerFundTooSoon = 7136,
    /// set_coin_signer op 1 with the optional epoch argument: it is not Global.signer_epoch (the sender derived the key
    /// for an epoch that has since been ended by set_global kind 0 / 14; naming it would bring an ended key back)
    SignerEpochMismatch = 7137,
    /// fund_signer_token (tag 19) on a coin that is not quoted in a Global-slot token: SOL, a pump-coin pair (they
    /// have fund_signer), or a quote mint with no compiled cap (abs::signer_token::hold) or on none of Global's slots
    SignerTokenFundNotSlotCoin = 7138,
    // ---- the platform's cut (17.12.2026, UPGRADE_ALL_COINS.md section 2)
    /// settle_cut on a coin with no cut (a 7 500 coin, a legacy coin, or a 9 500 / 10 000 coin registered before the
    /// upgrade and not armed yet); arm_cut on a coin that cannot have one (legacy, or a vault share other than 9 500 /
    /// 10 000)
    CutNotArmed = 7139,
    /// a trade (keeper or fallback, buy, or a sell that lowers what settle_cut could pay), fuel, fund_signer or
    /// fund_signer_token that would leave the vault able to pay less than it owes the platform
    SpendIntoCut = 7140,
    /// register_legacy in exact mode: platform_bps is not 0, the wallet's share in the sharing config is not the one
    /// given, or the share given is outside 5 000..=10 000
    LegacyShareMismatch = 7141,
    /// settle_cut, arm_cut, or sweep_legacy / deposit_legacy of a legacy coin in exact mode, with Coin passed read-only
    /// (the cut record must be written every time; design check 17.12, must-fix 6)
    CutRecordReadOnly = 7142,
}

impl From<HbError> for ProgramError {
    fn from(e: HbError) -> Self {
        ProgramError::Custom(e as u32)
    }
}

/// `require!(cond, HbError::X)`: return the named error when the condition does not hold.
#[macro_export]
macro_rules! require {
    ($cond:expr, $err:expr) => {
        if !($cond) {
            solana_program::msg!("hb_vault: {:?}", $err);
            return Err($err.into());
        }
    };
}
