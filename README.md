# hb_vault

A Solana program (native Rust, `solana-program` 6.0.0, no Anchor) that holds the market-making funds of each
Heartbeat coin. Every coin has its own vault: the PDA `["vault", mint]`, a System-owned account with no data that only
this program can sign for. The vault's part of the coin's pump.fun creator fees (7 500 bps for a coin launched into the
program, 9 500 or 10 000 bps for a coin launched elsewhere; see Roles) is paid into it through the coin's pump-fees
sharing config or, for a legacy coin, through `deposit_legacy` / `sweep_legacy`. The fees come in the coin's quote: SOL,
or the token the coin is paired with (see "Coins paired with a pump coin"). For a coin launched elsewhere the program
itself sends the platform 20 % of the coin's total creator fees out of the vault (see "The platform's cut"). The coin's
mint may be Token-2022 or SPL Token.

## Mainnet

| | |
|---|---|
| Program id | `BFT2vV3GPDqMWUn9GvxfoLFxRfE5V1gWDSmKd4HY8E57` |
| Loader | BPF Upgradeable Loader |
| Upgrade authority | `9aRUZh1ZEYB2MhpFPDZ71RhVtnGgqeeeMng5z5JbyDu7` |
| Global (PDA `["global"]`) | `E9nWy1J3F3nP2awbPEoVq7abLmmpdiBYHhRGpxA54Y1g` |

The program is upgradeable. The upgrade authority is a key held by Heartbeat's server; whoever holds it can replace
the program's code. The rules below are those of the code in this repository, and they hold on chain while the
deployed program matches it (see "Verify").

The other role keys are stored in Global: `config_admin` at byte 10, `keeper` at 42, `burner` at 74 and `infra` at
106 (32 bytes each). `burner` and `infra` are set once, at `init_global`.

## What the vault can do

The vault signs only in these places:

- a trade of its own coin on the coin's pinned market: its pump.fun bonding curve and, after graduation, the
  canonical PumpSwap pool pinned by `migrate_venue`. Only allowlisted pump / PumpSwap instructions are accepted (the
  four compiled buy/sell entries, plus discriminators config_admin adds at the same account positions), with the
  instruction's 17 accounts at compiled positions, all pinned except pump's protocol fee recipient (pump checks it; a
  token account there must be of the quote mint); accounts after the 17 are accepted or refused by kind (see "When
  pump adds an account to an instruction");
- a burn of its own coin from its own token account, under the coin's token program (Token-2022, or SPL Token for a
  coin made with pump's older create);
- `wrap`: a System transfer of its lamports into its own wSOL account (coins on a SOL-quoted PumpSwap pool);
- `fuel`, for a coin paired with a pump coin: a sale of a bounded amount of the vault's pair token in that token's
  canonical PumpSwap pool against SOL, into the vault's own lamports (see "Coins paired with a pump coin"). The vault
  creates its own wSOL account for the sale and closes it into itself in the same instruction;
- the fee refund: at most `Global.fee_refund_lamports` (capped at 7 000 lamports in the code) to the keeper or the
  coin's signing key, whichever signed, at the end of its instruction on that coin, once per coin per slot and once per
  transaction;
- `fund_signer`: a System transfer of its lamports to the coin's signing key, the address written in the coin's own
  record, within the limits in "The coin's signing key";
- `fund_signer_token`, for a coin quoted in USDC or WBTC: a Token transfer of its quote token to the signing key's own
  associated account of that token, within the limits in "The coin's signing key";
- `migrate_venue`: the rent of its own wSOL account, when it holds its floor, that rent, one refund and what it owes
  the platform;
- `settle_cut`, for a coin launched elsewhere: a System transfer of its lamports above its floor, or a Token transfer of
  its quote token, to the platform (`Global.burner` and its associated account of the coin's quote), of what it owes
  under "The platform's cut".

There is no withdraw instruction, and no instruction takes a destination address for the vault's money. The vault's
lamports reach three kinds of address besides its own accounts and its market: the key that signed an instruction for
the coin (the fee refund), the coin's signing key (`fund_signer`) and, for a coin launched elsewhere, the platform
(`settle_cut`). A USDC or WBTC coin's token reaches two addresses besides its market: the signing key's own associated
account of that token (`fund_signer_token`) and, for a coin launched elsewhere, the platform's associated account of it
(`settle_cut`); a paired coin's token, the platform's associated account of it the same way. Value can also leave the vault
through trades and, for a paired coin, through fuel sales. Keeper trades are bounded by the
rules below, which stop a single trade at a price far from the market and limit what a keeper key working with a
counterparty inside one slot can take, but do not stop one working with a counterparty over two slots (see "Bounds on
keeper trades").

Around every trade the program checks the vault's own balances: they move in the trade's direction (a buy: quote down,
base up; a sell: base down, quote not down, apart from rent); at most `amount` is spent, plus at most `rent_allowance`
lamports more, meant for rent of accounts pump creates for the vault (the program bounds the amount, not its use); at
least `limit` is received; and the vault and its token accounts keep their owner, with no delegate and no close
authority. Lamports a trade spends as quote stop at the vault's floor: the rent-exempt minimum plus 2 000 000
lamports.

In a trade the vault's signature goes to pump.fun's bonding-curve program or to PumpSwap, which can pass it on to the
programs they call. pump.fun can upgrade its bonding-curve, PumpSwap and pump-fees programs. A changed pump program
could take up to the trade's `amount` plus `rent_allowance` lamports while returning only `limit`; the checks after
the call refuse anything beyond that.

Any instruction of the keeper or of the coin's signing key that does work for the coin can carry the fee refund, a
1-unit burn or a 1-lamport `fund_signer` included, so its ceiling is one refund per coin per slot. Mainnet slots were about 0.217 s in December 2026, about 398 000 a day, so that is
up to about 2.2 SOL per coin per day at 5 500 lamports (the value set on mainnet), or about 2.8 SOL at the compiled
maximum of 7 000. It goes to validators as network fees; the key that signed keeps at most 500 (2 000 at the
maximum) lamports a transaction. A paired coin's vault gets no lamports from its fees (they come in the pair token); it pays
refunds only from what fuel brought, above a floor that also keeps `rent_allowance` for pump's account rent.

## When pump adds an account to an instruction

The four instructions the vault calls (`buy_exact_quote_in_v3` and `sell_v3` on the bonding curve,
`buy_exact_quote_in_v2` and `sell_v2` on PumpSwap) take 17 accounts each, and the program checks every one of them at
its compiled position. Going by the IDLs of pump-sdk 4.3.1, pump.fun does not move an account inside an existing
instruction: a new layout comes as a new instruction (`buy`, `buy_v2`, `buy_exact_quote_in_v3`) and the old one keeps
working. It has added accounts at the END of existing instructions. Its first `buy` carries, after its own `program` account, `global_volume_accumulator`,
`user_volume_accumulator` (writable), `fee_config` and `fee_program`; its first `sell` carries `fee_config` and
`fee_program`; PumpSwap's first `buy` and `sell` carry `coin_creator_vault_ata` (a writable token account),
`coin_creator_vault_authority`, the accumulators, `fee_config` and `fee_program`; and the SDK passes two more after
those, the read-only address `["bonding-curve-v2", mint]` and a writable fee recipient.

If pump does the same to one of the four instructions above, the keeper (or the coin's signing key) passes the new
account after the 17 and trading goes on with no upgrade of this program. What may follow the 17 positions is decided
by the kind of account. The same list is checked before the pump call and again after it.

pump opened `user_volume_accumulator` inside the trade and the user paid its rent. If pump opens an appended account
the same way, the vault pays that rent inside `rent_allowance`, and it is counted as rent and not as part of the
trade's price: by the bounds on keeper trades on a SOL curve (where rent and price are both lamports of the vault) and
by fuel's check of what a sale brought. Counted is the rent-exempt minimum of an account that held no lamports before
the call and that pump, PumpSwap or pump-fees owns after it, each address once; together with the rent of the vault's
own volume accumulator at most `rent_allowance` a call. Lamports beyond an account's rent-exempt minimum, lamports
sent to an address that stays a System account or to an account that was there before the call, and the rent of a token
account are not counted: the bounds see them as a worse price. So a trade as small as the rent itself passes when pump
opens such an account, and a trade whose price is off by more than the bounds allow is refused as before.

| Account after the 17 positions | | Why |
|---|---|---|
| The vault, the vault's base or quote token account | refused (7031) | They appear once, in their own positions. |
| A pump or PumpSwap account typed `BondingCurve` or `Pool`, of any length, read-only or writable, the coin's own market included | refused (7074) | These are the markets: the only pump accounts that price a trade and whose token accounts hold its two sides. pump's `multi_hop_swap` takes exactly such accounts after its own. |
| The venue's global account or the vault's volume accumulator a second time | refused (7074) | Pinned accounts appear once. |
| Any other account pump or PumpSwap has typed: `Global`, `GlobalConfig`, `GlobalVolumeAccumulator`, a `UserVolumeAccumulator`, `QuoteControl`, or a type pump adds later | accepted, read-only or writable | Only pump writes the data of an account it owns, so a type tag that is not a market's is pump's own statement of what the account is. None of these types holds tokens or prices a trade. |
| A pump or PumpSwap account with no type (under 8 bytes, or 8 zero bytes) | accepted read-only, refused writable (7074) | Anyone can create such an account and assign it to pump. Passed writable, it could be given any type inside the call. |
| A pump-fees account (`FeeConfig`, `SharingConfig`, `BuybackVault`, `DonationFeePda`, `FeeProgramGlobal`, `SocialFeePda`, or a later type) | accepted | Fee rules and fee bookkeeping. None is a market. |
| A program, a System-owned account (a wallet, or an address where pump opens an account during the call), a mint, an account of any other program | accepted | As before this rule. Rent the vault pays for an account pump opens stays inside `rent_allowance` and is counted as rent (above). |
| A token account of the trade's quote mint whose owner equals 32 consecutive bytes of the venue's global account, at any offset after its type tag (pump writes its protocol and buyback fee recipients there) | accepted | pump takes its fees in the quote. The program does not know pump's field boundaries, so a run of bytes that straddles two fields also matches; nobody holds a key for such an owner, and the default key is excluded. The owner is looked up in pump's own account, wherever in it the key stands. |
| A token account of the quote mint owned by the address that collects this market's creator fees (`["creator-vault", creator]` of pump on the curve, `["creator_vault", coin_creator]` of PumpSwap in a pool) | accepted | The account PumpSwap's first `buy` and `sell` took. The address is derived from the creator key the pinned market holds. |
| Every other token account: a second one of the vault, one of the market outside its two positions, one of another market or another coin, of another coin's creator vault, of the keeper, of a coin's signing key, of any wallet, or a fee recipient's of another mint | refused (7074) | |

pump and PumpSwap read their accounts by position and ignore what follows the ones an instruction declares: in the
tests a plain trader's buy and sell on the curve and in a pool, sent to the mainnet binaries with eight accounts
appended (a pool, a curve and a token account among them), leave the market byte for byte as the same trade without
them does. So with today's pump an appended account changes nothing, whoever passes it.

The list keeps out what could act as a second market or as a second account of the vault. It does not decide what a
trade may cost: that is measured on the vault's own balances around the call (direction, `amount`, `rent_allowance`,
`limit`, the floor) and by the bounds below, and those run the same with or without appended accounts. A market of a
type pump has not created yet would not be recognised by its type tag; its token accounts would be refused as any
other, and the vault's balances are checked whatever pump did.

An upgrade of this program is still needed when pump moves an account inside the 17 positions of an instruction the
vault calls, changes the fields this program reads in a curve or a pool, or appends an account the table refuses.
Refused kinds that pump has used or may use next:

- the cashback accounts of PumpSwap's first `buy` and `sell`: a quote token account owned by the user's volume
  accumulator, and that accumulator passed a second time. Registration refuses cashback coins (7022), so no vault
  coin needs them today;
- a fee recipient's token account when pump keeps that recipient somewhere else than the venue's global account (a
  new config account, a new fee PDA);
- a curve or a pool of a new generation, if pump gives it the `BondingCurve` or `Pool` type tag.

The weakest point of the list is the reverse case: a market of a new generation under a NEW type tag is accepted as
"another account pump has typed", writable too, so another coin's market of that kind could be appended. What then
stands between it and the vault is the token-account row and the checks on the vault's own balances.

The second look after the call is part of the rule: an empty address, or a zeroed Token-2022 account of token-account
length, passes the look before the call, and only the look after it refuses what pump made of it.

Cost in compute units, against the build before appended accounts had a rule: up to 19 more on a curve trade and up to
10 more on a pool trade when nothing is appended; about 1 100 for one appended pump account; about 5 300 (curve) to
5 650 (pool) for five, a fee recipient's token account among them.

## Bounds on keeper trades

Keeper trades are checked on what they did. The program reads the coin's market (the curve's virtual reserves, or
the pool's two token balances plus its virtual quote) just before and just after each keeper trade, and the vault's
own balance changes, and refuses the trade:

- R1: if its average price, fees included, is more than 20 % worse than the market's spot price just before it;
- R2: if the coin's keeper trades in one slot move the price by more than 30 % in all (each trade's move counted, the
  moves summed);
- R3: if, summed over the coin's keeper trades in one slot, the quote a trade puts at stake times how far the price
  stands against it beyond 2 %, divided by the market's quote reserve, exceeds 1.5 %. The price is compared with a
  reference: the market's spot right after the coin's latest keeper trade in an earlier slot, however long ago that
  was (the reference does not expire). Nothing in the current slot changes it. `register_coin` and
  `register_legacy` record the curve's spot as the coin's first price, so a coin has a reference from the slot after
  its registration. `migrate_venue` records the pool's spot as the coin's latest price, so the pool's spot is the
  reference from the slot after the migration; in the migration slot itself the curve's latest price (a keeper
  trade's, or the registration's) still is. There is no reference for a keeper trade in the registration slot itself,
  or on a coin registered before this version until its first keeper trade or `migrate_venue`. At stake is the quote
  a buy spends, or the tokens a sale sells valued at the reference;
- R4: if the coin has more than 24 keeper trades in the slot;
- R5: the quote of the coin's keeper trades runs through a bucket that holds twice the market's quote reserve and
  empties at that rate per 60 s of the cluster clock; a trade that would overfill it is refused. Up to twice the
  market's quote reserve can trade at once, and about four times within any 60 s.

The rules do not read the instruction's `amount`, `limit` or `reason`, or which allowlist entry it uses, so every
entry config_admin adds is bound the same way. On a SOL curve a trade's price is counted apart from the rent pump takes
in that call for the vault's volume accumulator and for an account it opens at an appended address (see "When pump adds
an account to an instruction"), together at most `rent_allowance`. config_admin can tighten the values at once (`set_global` kind 13); looser
values take effect 48 hours after they are written, and never go past the limits compiled into the program
(`src/rules.rs`, `hard`). While Global holds no values (bytes 626 onward all zero, as on mainnet before this version),
the compiled defaults above apply. If the market's state cannot be read (a pump layout change, or a pool whose virtual
quote moved more than half away from its pinned value), the trade is not checked against R1-R3 and R5: it goes through
and the program logs an `hbR0` event; R4 still counts it. The rules work the same on a paired coin, in its quote's units
(a pool with no pinned value is read only while its virtual quote is under the value of 1 000 SOL in the pair at the
coin's creation, `quote_scale` x 1 000 / 30).

What this stops: one trade at a price far from the market, such as a sale of the whole stock with `limit` 0, the
whole cash into a thin market, or an allowlist entry that trades at a bad price. A heart that loops is held to R2 in
each slot and to R5 across slots: it can still move the price by up to 30 % a slot until R5's bucket is full.

What it limits but does not stop: a stolen keeper key with a counterparty inside one slot (one bundle: the
counterparty moves the price, the keeper trades the vault's money there, the counterparty trades back). The
counterparty's move counts against the keeper's trade however long the keeper has been quiet, but R3 allows a free
2 % move and then 1.5 % of the market's quote reserve of excess per slot, so a push inside that allowance still
passes. Measured at the edge of the allowance (LiteSVM with the real pump programs, December 2026): against a keeper
trade of 10 % of the quote reserve the counterparty made about 1.4 % of the reserve per bundle (0.75 SOL on a 55 SOL
curve, 1.5-1.6 SOL on a 114 SOL pool, buys and sales alike); against a keeper trade of 3 %, about 0.5-0.65 %. The
price after the keeper's trade is also the next slot's reference, which leads into the two-slot walk below. A keeper
trade with no reference (in the registration slot, or the first one on a coin registered before this version) is not
limited by R3 at all; R1, R2, R4 and R5 still apply.

What it does not stop: a stolen keeper key working with a counterparty over two slots. In one slot the counterparty
moves the price and the keeper trades a small amount there, which makes that price the reference; in the next slot the
counterparty moves the price there again and the keeper trades the vault's money at it, as much as R1 and R2 allow.
The first slot needs no keeper trade when it is a graduated coin's migration slot (anyone may call `migrate_venue`
after the push) or the coin's registration slot (anyone may call `register_coin` after the push). That can spend the
vault's cash in about two slots (about half a second); the stock can be sold the same way at a price pushed down.
Whoever holds the keeper key, or appoints it (config_admin, the upgrade authority), can still lose the vault's value
this way. The upgrade authority can replace the program and these rules with it. Without the keeper key, the same
permissionless calls let anyone make a pushed price a coin's first reference or its first pool reference; that costs
the honest keeper one refused trade (7111) and a small one (below).

The same reference can refuse an honest keeper trade. When the market has moved since the coin's latest price (a
quiet spell, the time between the registration and the first keeper trade, or the first slot of a migration), a large
keeper trade against that move is refused with 7111. A keeper trade small enough to pass R3 then makes the market's
price the reference, and from the next slot the large trade is measured against it. Measured: after the curve
doubled since the registration, a first buy of 10 % of the quote reserve was refused once and passed in the next slot
after a small buy; the largest first buy that passed at once was about 1.6 % of the reserve. With `ref_rate` set below
10 000 the reference follows such a move only at that speed: at the tightest value, 25, after the market doubled, a buy
of 10 % of the reserve passed only after 238 slots (about 52 s) with a small keeper trade in every slot.

Each checked keeper trade logs one `Program data:` event: `hbR1` and 82 bytes (flags: 1 = sell, 2 = the state after the
trade not read; the quote and base reserves before and after, u64 each; the reference, Q64 u128; the deviation from
it, u64 bps; the trade's own price move and the slot's sum, u32 bps each; the slot's keeper trades, u8; R3's sum for
the slot in 1/10 000 bps of the quote reserve, u64; R5's bucket level in quote units, u64). An unchecked trade logs
`hbR0` and two bytes (1 = sell; the slot's keeper trades). `set_global` kind 13 logs `hbRS` and the rules block as
written. The per-coin state is in Coin bytes 529-622 (`src/rules.rs`, `st`).

## The coin's signing key

Each coin can have one signing key of its own, written in its Coin account (bytes 920-951). While it is live, that key
may do on its coin what the keeper may do on every coin: trade under the custody checks and the bounds on keeper
trades, burn, `keeper_touch`, `fuel`, `wrap` down to the floor, and receive the fee refund of the transactions it
signs. On every other coin it is an ordinary caller. It cannot name or clear a signing key, its own included, and it
signs no `set_global`. Its trades, the keeper's and the bounds R1-R5 share one state per coin, so two keys do not
double any bound.

**Naming.** `set_coin_signer` (tag 17) is signed by the keeper or config_admin. To name a key, that key signs the same
transaction, is a System account with no data, and is none of the keeper, config_admin, the upgrade authority, burner,
infra, the coin's creator address or its legacy wallet. Naming is refused during a pause. Clearing a name (the same
instruction, op 0) has no condition but the keeper's or config_admin's signature and also lands during a pause.

**Ending every signing key at once.** A signing key is live only while the epoch stored with it (Coin bytes 952-955)
equals `Global.signer_epoch` (Global bytes 722-725). `set_global` kind 14 adds 1 to that epoch; so does kind 0, which
names another keeper. After either, no coin's signing key is live until it is named again. With no keeper set, no
signing key is live either.

**Who funds it first.** The program sends a signing key nothing until it is named. In a launch through hrtbt.fun, the
launching wallet's lock transaction carries one System transfer to the coin's signing key: at today's network rent
about 0.0109 SOL for a coin quoted in SOL and about 0.0189 SOL for a coin paired with a pump coin, computed when the
transaction is built. The signing key then pays `register_coin` (the Coin account, the vault's token accounts and the
vault's floor), is named in that same transaction with the keeper co-signing, and builds the coin's lookup table. What
is left, about 0.00086 SOL, pays its network fees. The keeper pays for none of this: it co-signs and holds no SOL. For
the coins registered before this version, Heartbeat's main wallet sends each signing key 429 600 lamports once.

**Who funds it later.** The coin's vault. Each transaction the signing key sends for the coin is paid back by the fee
refund. `fund_signer` (tag 18), signed by the signing key itself or by the keeper, moves lamports from the vault to the
signing key and to no other address:

- after it the signing key holds at least its own rent-exempt minimum and at most that minimum + the rent of a 165-byte
  token account + 300 000 lamports (1 384 075 lamports at today's rent);
- per coin and UTC day at most three times that (4 152 225), so at most 8 304 450 in any 24 hours across midnight;
- between two namings of a signing key at most fifty times that (69 203 750);
- at most one such payment per coin per slot;
- the vault keeps its floor (its rent-exempt minimum + 2 000 000 lamports, plus `rent_allowance` for a paired coin);
- not during a pause, and not once the fallback is open;
- a coin quoted in USDC or WBTC is refused.

The limits are compiled; no setting changes them.

**A coin quoted in USDC or WBTC.** Its vault gets its fees in the token and no lamports, so `fund_signer` refuses it and
the fee refund finds nothing above its floor. `fund_signer_token` (tag 19), signed by the signing key itself or by the
keeper, moves the coin's quote token from the vault's account to the signing key's own associated account of that
token, and to no other account. The signing key sells it for SOL itself, outside this program. Limits, compiled per
token:

- after it the signing key holds at most 2 USDC, or 0.00004 WBTC (4 000 units), of the token;
- per coin and UTC day at most three times that (6 USDC, 0.00012 WBTC);
- between two namings of a signing key at most fifty times that (100 USDC, 0.002 WBTC);
- at most one payment per coin per slot, `fund_signer`'s included;
- not during a pause, and not once the fallback is open;
- only a coin quoted in a token on one of Global's quote slots; a coin quoted in SOL or in a pump coin is refused (7138).

It pays no fee refund and moves none of the vault's lamports. It uses the same record as `fund_signer` (Coin bytes
968-1007), counted in units of the token; no coin can use both.

**If a key is stolen.** A coin's stolen signing key can do on that coin what a stolen keeper key can do on every coin
(see "Bounds on keeper trades"), take the SOL the key holds, and make that coin's vault pay the key up to the daily
limit above (for a coin quoted in USDC or WBTC: up to 6 USDC or 0.00012 WBTC a UTC day, and 100 USDC or 0.002 WBTC
between two namings). The keeper or config_admin clears it with one instruction. A stolen keeper key, or a stolen
config_admin key, can name a key of the thief's own as any coin's signing key; each vault then pays that key its fee
refunds and up to the daily limit above. Heartbeat's server derives every coin's signing key from the keeper's key, so
a stolen keeper key also holds every signing key and the SOL and tokens in them.

## The platform's cut

A coin launched elsewhere gives its vault 9 500 bps of its creator fees (the creator keeps 500) or 10 000 bps. On the
site a coin's sharing config pays the platform its 2 000 bps directly; here pump pays the vault instead, so the program
pays the platform out of the vault: 20 % of the coin's total creator fees, the same share. It is armed when the coin is
registered (`register_coin`), or by `arm_cut` (config_admin) for such a coin registered before this version.

**What is counted.** The program measures the vault's value V: a SOL coin's lamports plus its wSOL, a token coin's quote
token. V only goes down inside this program (the vault signs nowhere else, and its token accounts have no delegate or
close authority), so whatever V gained between two of the program's instructions came from outside: pump's
distribution (whoever sends it), a plain transfer of SOL or of the quote token, fees that sat in the vault before the
coin was registered. Each instruction that sees all of V counts that gain when it starts and records V when it ends;
instructions that see only the lamports of a SOL coin record their own spend. What an instruction moves itself (trade
proceeds, refunds, rent, wraps, signer funds, fuel, the payment to the platform) is never counted. Lamports sent to a
token coin's vault, and coin tokens sent to any vault, are not V and are not counted.

**What is owed.** `floor(cut_in x num / den) - paid`: cut_in is everything counted, num is 2 000 minus the platform's
own share in the sharing config (0 to 500), den the vault's share (9 500 or 10 000). One floor over the coin's life:
after a payment the platform has exactly floor(cut_in x num / den). With the 9 500 form and the platform holding no
share, it gets 2 000 / 9 500 of what reaches the vault, which is 20 % of the total; the vault keeps 75 %.

**Paying it.** `settle_cut` (tag 20, anyone): a SOL coin pays from its lamports above its floor first, then from its
wSOL; a token coin pays in its token. The destination is fixed: `Global.burner` and its associated account of the
coin's quote. A payment that cannot be made (nothing above the floor, the platform's account missing, frozen or
requiring a memo, an account passed read-only) is skipped, never an error, and while a pause runs settle_cut does
nothing. What is not paid stays owed and held: while anything is owed, a trade that lowers what settle_cut could pay,
fuel, `fund_signer` and `fund_signer_token` are refused when they would leave less than that (7140), and a fee refund
that would is skipped.

**Coins registered before.** A 9 500 / 10 000 coin registered by an earlier version trades uncut until config_admin
sends `arm_cut`, which counts what the vault holds above its floor less what the coin's sales brought, and from then on
as above.

**Legacy exact mode.** A keyed wallet that holds 9 500 bps (or another share from 5 000 to 10 000) can be moved with
`register_legacy` and the wallet's share as a third argument: each `sweep_legacy` / `deposit_legacy` then pays the
platform floor((cut_in + amount) x num / den) - paid of it, so the platform gets exactly 20 % of the total.

Events: `hbC0` (armed; 40 bytes: cut_in, pre, seen, slot, num, den, mode, flags) and `hbC1` (a settle with something
owed; 64 bytes: owed, paid in lamports, paid in the token, cut_in, paid, V after, slot, payments, mode). The record is
in Coin bytes 1008-1063 (`src/state.rs`, CoinCut).

## Coins paired with a pump coin

A coin whose pump.fun curve is quoted in another pump coin (such as BEAT or LAST) holds its money in that token.

**Admission.** `register_coin` and `register_legacy` accept such a coin without any admin step when all of these hold
(otherwise 7114-7116 or 7123):

- the pair's mint is SPL Token or Token-2022, initialized, with no mint authority and no freeze authority, not
  Token-2022's native mint; an SPL mint is 82 bytes; a Token-2022 mint has no extension other than 18
  (MetadataPointer) and 19 (TokenMetadata). A freeze authority could freeze the vault's account, a permanent delegate
  could move its tokens, and a transfer fee, transfer hook, pausable or default-frozen mint, a close authority or the
  confidential, non-transferable, interest-bearing or scaled-UI extensions change what the vault holds or can move.
  Extensions cannot be added to a mint after it is initialized;
- the pair's canonical PumpSwap pool against WSOL (the address only pump's migration of a SOL-quoted curve creates)
  and its two token accounts are passed among the accounts after the shareholders, the pool is not mayhem or cashback,
  and its price is positive;
- the coin's curve has a quote-chain depth of 0 or 1 and initial virtual quote reserves above 0; on a curve that has
  not completed, virtual quote reserves equal initial plus real quote reserves exactly (a moved pump field is refused).
  Depth 1: pump set those reserves to the value of 30 SOL in the pair when the coin was created. Depth 0: the pair is
  on pump's own list (QuoteControl) and pump's admin set the reserves for it;
- those initial reserves (stored as the coin's `quote_scale`) lie within a factor of 10 of 30 SOL at the pool's price
  now. When they do not (a coin registered long after its creation, the pair's price having moved), the registration is
  refused, unless the keeper or config_admin signs it: then `quote_scale` is stored clamped to the edge of that range.
  A stranger who pushed an illiquid pair's price inside the registration's own transaction therefore cannot set it.

USDC and WBTC keep the Global slots (above); a quote that is neither on a slot nor passes this rule is refused.

**Fallback floor.** The fallback's per-buy floor for a paired coin is `quote_scale` / 300 000: the value of 0.0001 SOL
in the pair at creation (for SOL this is the same 100 000 lamports).

**fuel.** A paired vault receives no lamports, but its fee refunds and pump's account rent are paid in lamports. The
keeper's `fuel` sells some of the vault's pair token in the pair's canonical pool against WSOL, into the vault's
lamports. The pool is derived from the coin's quote, never taken from the caller, and the coin's own mint, curve, pool
and token account cannot be among the sale's accounts. Compiled bounds, which no setting changes:

- only while the vault holds less than its floor plus 2 000 000 lamports, and at least 3 600 slots (about 13 minutes)
  after the coin's last fuel;
- at most 20 % of the vault's pair tokens, and at most 25 200 000 lamports (0.0252 SOL) worth, valued at the higher of
  the pool's price and the coin's fuel reference. At registration the reference is the higher of the pool's price and
  the pair's price when the coin was created (30 SOL / `quote_scale`); after each fuel it moves toward that fuel's own
  price by at most 10 %;
- what the sale brings must reach the keeper's `limit` and 90 % of the tokens sold at the pool's price before the sale
  (the first sale's PumpSwap volume-accumulator rent counts toward it, and so does the rent of an account PumpSwap
  opens in the sale at an appended address, together at most `rent_allowance`);
- the vault keeps every lamport: the wSOL account is closed into the vault, which must stay System-owned with no data,
  its pair account unchanged in owner, delegate and close authority, and no more than `amount` sold.

Fuel carries the fee refund like other keeper instructions. It does not count as keeper activity for the fallback.
In a fuel the vault's signature goes to PumpSwap. A changed PumpSwap could take the `amount` while returning only 90 %
of its value at the pool's price (or `limit`, if higher), and on the vault's first PumpSwap sale up to the
accumulator's rent-exempt minimum more. If the keeper also passes empty addresses after the 17 accounts, a changed
PumpSwap could open accounts of its own there at the vault's cost, up to `rent_allowance` a sale with the
accumulator's rent. The checks after the call refuse anything beyond that.

What the reference stops: a price pushed down inside the fuel's own transaction or bundle cannot enlarge the sale, and
a price pushed down inside the registration's transaction or bundle cannot set the first reference under the pair's
price at the coin's creation. If the pair's price has fallen since the coin was created, the first fuels are smaller
until the reference has come down to the pool's price, 10 % a fuel. What it does not stop: a stolen keeper key working
with a counterparty. Each fuel can still sell up to 0.0252 SOL worth (at the reference) at a price the counterparty
pushed down, the reference then falls by up to 10 %, and the next fuel can follow 3 600 slots later: about 110 a day
per coin, each limited to 20 % of the pair tokens left. The steps compound: the reference halves in about 7 such
fuels, falls 10x in about 22 (about 5 hours) and 100x in about 44 (about 10 hours), and one fuel can then sell about
10 or 100 times 0.0252 SOL of the pair's fair value, still at most 20 % of the pair tokens left. The same key can
already lose the vault's value through its own market (see "Bounds on keeper trades").

Fuel emits one `Program data:` event, `hbF1` and 96 bytes: the amount, the tokens sold, what the sale brought, the
accumulator rent credited, the vault's lamports before and after (u64 each), the pool's price, and the reference before
and after (Q64 u128 each, lamports per pair unit). The coin's pair fields are in Coin bytes 856-919 (`src/state.rs`).

A coin that was launched on a keyed wallet before this version keeps its fees on that wallet's token account, which
the program cannot move; such a coin can be moved with `register_legacy`, but its new fees pass through the old wallet.

## Roles

Each role is a single key, not a multisig: on mainnet every role key, the upgrade authority included, is an ordinary
keypair address (on the ed25519 curve, not a PDA). Changes made with `set_global`, `set_config_admin` or a program
upgrade take effect without delay, with one exception: a looser set of keeper rules (`set_global` kind 13) takes
effect 48 hours after it is written.

### Upgrade authority

- Can replace the program's code.
- Signs `init_global` (once), `set_config_admin` while the program is upgradeable, and `repin_pool` (re-reads a pool's
  sigma from the pool itself; the signer does not supply the value).
- It appoints `config_admin`, which appoints the keeper.
- If the upgrade authority is removed (the program made immutable), config_admin signs `set_config_admin` itself: it
  may hand over to another key or renounce (the default key), and a renounce closes `set_global` for good.

### config_admin

Signs `arm_cut` (arms the cut of a coin registered at 9 500 / 10 000 before this version; see "The platform's cut").
Signs `set_global`, inside bounds compiled into the program:

- set or clear the keeper (a key other than config_admin, the upgrade authority, burner and infra); this also ends
  every coin's signing key;
- end every coin's signing key without changing the keeper (kind 14);
- pause `trade` (keeper and fallback trades alike), `burn`, `keeper_touch`, `fuel`, `fund_signer`, the naming of
  signing keys and the fee refund for at most 72 hours per call; a running pause can be shortened or lifted, not extended, and a new pause may start only once as much time as
  the last one lasted has passed since it ended. Repeating this, config_admin can keep them paused about half of the
  time indefinitely (72 hours paused, 72 hours not);
- `fallback_after_slots` (9 000 to 1 512 000 slots: about 33 minutes to 3.8 days at 0.217 s a slot), the poke spacing
  (10 to 9 000 slots), `rent_allowance` (2 000 000 to 5 000 000 lamports), `fee_refund_lamports` (0 to 7 000);
- the keeper rules (kind 13): any value within its compiled range; a tighter set applies at once, a looser one 48 hours
  later;
- add pump instruction discriminators to the allowlist, at the compiled account positions only; the four compiled
  entries cannot be changed;
- fill an empty quote-mint slot once, with USDC or WBTC.

It cannot admit or refuse a pair token, change a coin's `quote_scale`, choose fuel's market or change fuel's bounds.
It also signs `register_legacy`, together with the legacy wallet, and `set_coin_signer` (it can name or clear any
coin's signing key). It cannot move vault funds directly. It cannot
change burner or infra or a coin's pinned addresses, or go past a compiled bound. Since it chooses the keeper, it can
give the keeper's powers to a key it controls.

### keeper

- `trade`: buys and sells the coin through its pinned market with the vault's funds. Keeper trades are held by the
  custody checks above and by the bounds on keeper trades; they may complete the bonding curve. The keeper sets
  `amount` and `limit`, and `limit` may be 0.
- `burn`: burns any amount of the vault's coin, up to its balance.
- `keeper_touch`: resets the fallback clock; apart from the fee refund it moves no money.
- `fuel`: for a paired coin, sells a bounded amount of the vault's pair token for SOL in the pair's canonical pool
  (see "Coins paired with a pump coin").
- `set_coin_signer`: names or clears a coin's signing key.
- `fund_signer`: makes a vault pay its coin's signing key, within that instruction's limits.
- `fund_signer_token`: makes the vault of a coin quoted in USDC or WBTC pay its coin's signing key in that token, within
  that instruction's limits.
- Receives the fee refund of the transactions it signs, when its account stays rent-exempt after it. A keeper that
  holds no SOL and only co-signs receives none.

No instruction needs the keeper's SOL. In this version Heartbeat's keeper pays for no transaction: it signs
`set_coin_signer` and the lookup tables' extensions as their authority, and the coin's signing key pays the fee.

### A coin's signing key

- On its own coin: `trade`, `burn`, `keeper_touch`, `fuel`, `wrap` and `fund_signer` as the keeper, and the fee
  refund of the transactions it signs.
- On any other coin, and for `set_coin_signer` and `set_global`: no more than anyone.

The bounds on keeper trades stop a single trade at a price far from the market, and limit what a keeper key with a
counterparty can take inside one slot. They do not stop whoever holds the keeper key, or appoints it (config_admin,
the upgrade authority), from taking the vault's value through the market with a counterparty over two or more slots
(see "Bounds on keeper trades").

### burner and infra

As burner and infra they sign no instruction of this program. On mainnet infra is the same key as the upgrade
authority.

- burner is the platform shareholder: a coin launched into the program must have exactly three shareholders in its
  pump-fees sharing config, the vault (7 500 bps), burner (2 000 bps) and one creator address (500 bps). pump-fees pays
  burner's share directly. For a coin launched elsewhere burner receives the program's cut (`settle_cut`).
- For a legacy coin (one whose fee share is locked to an older keyed wallet), `deposit_legacy` and `sweep_legacy` pay
  the stored platform part (at most 2 000 bps) to burner, the infra part (at most 500 bps) to infra and the rest to the
  coin's vault.

### Anyone

- `register_coin`: registers a coin. Its mint is Token-2022 or SPL Token (an SPL mint with no mint and no freeze
  authority), and the token program passed is the mint's owner; its quote is SOL, a mint in one of Global's three quote
  slots (bytes 170, 202 and 234, filled by config_admin as above; on 15 December 2026 all three were empty), or a pump
  coin that passes the pair rule (see "Coins paired with a pump coin"); its pump.fun bonding curve names the mint's pump-fees sharing config as creator
  (mayhem and cashback curves are refused); the sharing config is active and its admin revoked; its shareholders are
  as above or, for a coin launched elsewhere, include the vault with exactly 9 500 bps, or list the vault alone with
  10 000 bps. Every shareholder other than the vault and burner must be passed as an account, and it is refused if it
  is executable, owned by the sysvar owner or the native loader, or one of the runtime's 31 reserved account keys
  (cases pump-fees cannot pay). The payer funds the Coin account, the vault's token account(s) and the vault's floor;
  in a launch through hrtbt.fun the payer is the coin's signing key.
  The curve's spot at registration is recorded as the coin's first price (R3's reference from the next slot).
- `settle_cut`: pays the platform what a coin launched elsewhere owes it (see "The platform's cut").
- `migrate_venue`: after the curve completes, pins the coin's canonical PumpSwap pool and its token accounts, and
  records the pool's spot as the coin's latest price (R3's reference from the next slot). A SOL coin's vault pays the
  rent of its own wSOL account when it is passed writable and holds its floor, that rent and one refund; otherwise the
  caller pays it.
- `poke`: records a price sample for the fallback's reference price (alone in its transaction, spaced in slots).
- `recentre_pool`: re-pins a pool's sigma when it moved less than 1 % (any value when none is pinned or the fallback
  is open).
- `wrap`: as above; while the fee refund is on, a caller other than the keeper leaves 1 400 000 lamports unwrapped
  above the floor.
- `deposit_legacy`, `sweep_legacy`: legacy coins, as above. A `sweep_legacy` signed by the keeper or the coin's
  signing key can carry the fee refund.
- Fallback `trade`: when neither the keeper nor the coin's signing key has traded, burned or touched the coin for `fallback_after_slots` slots (paused
  time not counted), anyone can make the vault buy its coin, and the bought tokens are burned in the same instruction.
  Fallback trades are buys only, with compiled bounds: at least three pokes since the reference was seeded; pre-trade
  price at most 3 % above min(EMA, median of the last three pokes); per buy at most 1 % of the vault's quote and
  0.75 % of the market's quote reserves (with a floor of 100 000 lamports, 20 000 USDC units, 20 WBTC units or, for a paired coin, `quote_scale` / 300 000);
  slippage at most 5 %; price impact at most 3 %; at least 8 slots after the coin's last trade; at most 5 % of the
  vault's quote in a rolling window of 216 000 slots (about 13 hours at 0.217 s a slot); the buy may not complete the
  curve. The fallback is not subject to the bounds on keeper trades and does not touch their state.

## Accounts and instructions

| Account | Seeds | Size |
|---|---|---|
| Global | `["global"]` | 1 024 bytes (the keeper rules at 626-721, the signing keys' epoch at 722-725) |
| Coin | `["coin", mint]` | 1 152 bytes (the keeper rules' state at 529-622, the pair fields at 856-919, the signing key's record at 920-1007, the platform's cut at 1008-1063) |
| Vault | `["vault", mint]` | System-owned, no data |
| Legacy marker | `["legacy", wallet]` | 96 bytes |

No program id is compiled in; all PDAs derive from the id the program is deployed at. Instruction data is one tag
byte followed by little-endian arguments; the tags are listed at the top of `src/processor.rs`, account layouts are in
`src/state.rs`, compiled bounds in `src/ids.rs` and error codes (7000 and up) in `src/error.rs`.

## Build

Reproducible builds use [solana-verify](https://github.com/Ellipsis-Labs/solana-verifiable-build) and Docker.
`Cargo.toml` has no `[workspace.metadata.cli]` entry, so the build image is passed with `--base-image`, pinned by
digest: `solanafoundation/solana-verifiable-build` 4.3.0 (cargo-build-sbf 4.3.0, platform-tools v1.57). `--arch v3`
builds sBPF v3, the version of the deployed program; cargo-build-sbf 4.3.0 defaults to v0, which gives a different
binary.

```sh
solana-verify build --library-name hb_vault --arch v3 \
  --base-image solanafoundation/solana-verifiable-build@sha256:12fd4c0a0790f0fc41ef74b0cdb6bccc167ba6137eb1adb749bac649481c86bd
solana-verify get-executable-hash target/deploy/hb_vault.so
```

**This version, deployed since 17 December 2026 (slot 482 769 513).** The build above gives a 344 544-byte
`target/deploy/hb_vault.so`, sha256 `aa54789d977495aaf10903cc098bd54bfec49788667e6314ef2261312b5f7cac`, executable hash
`995c97a13f2540e0f4111218144358c9cf8fa24ae82770eb1c35db520dac3d9e` (built twice from clean copies, the same bytes). It
adds to the earlier version: `fund_signer_token` (USDC / WBTC coins), the platform's cut (`settle_cut`, `arm_cut`,
legacy exact mode), depth-0 pairs, the clamp for registrations the keeper or config_admin signs, and SPL-Token coins.
Every coin registered by the earlier version keeps its bytes and its behaviour.

For the code of the earlier version the build gives a 296 440-byte `target/deploy/hb_vault.so` (sha256
`81e65baae0507d2f146582841be4fb9f8076c7e181c75cc133507818b87314a9`) with executable hash
`c9a68878a302c6e83a5d997413065ba37852d859f8882346c1bf891ea9ebfc9c`. That version was the deployed program from 17 December
2026 (slot 482 628 878).

## Verify

Hash of the deployed program:

```sh
solana-verify get-program-hash -u https://api.mainnet-beta.solana.com BFT2vV3GPDqMWUn9GvxfoLFxRfE5V1gWDSmKd4HY8E57
```

Build this repository at a commit and compare it with the deployed program:

```sh
solana-verify verify-from-repo -u https://api.mainnet-beta.solana.com \
  --program-id BFT2vV3GPDqMWUn9GvxfoLFxRfE5V1gWDSmKd4HY8E57 \
  --library-name hb_vault \
  --arch v3 \
  --base-image solanafoundation/solana-verifiable-build@sha256:12fd4c0a0790f0fc41ef74b0cdb6bccc167ba6137eb1adb749bac649481c86bd \
  --commit-hash <COMMIT> \
  <REPOSITORY_URL>
```

After a match, `verify-from-repo` offers to write a verification record on chain, signed by the keypair you run it
with. Solscan and the OtterSec API use the record signed by the program's upgrade authority; anyone else can decline
the prompt. The status of the remote (OtterSec) verification:

```sh
solana-verify remote get-status -u https://api.mainnet-beta.solana.com --program-id BFT2vV3GPDqMWUn9GvxfoLFxRfE5V1gWDSmKd4HY8E57
```
