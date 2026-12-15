# hb_vault

A Solana program (native Rust, `solana-program` 6.0.0, no Anchor) that holds the market-making funds of each
Heartbeat coin. Every coin has its own vault: the PDA `["vault", mint]`, a System-owned account with no data that only
this program can sign for. The vault's part of the coin's pump.fun creator fees (7 500 bps for a coin launched into the
program, 9 500 or 10 000 bps for a coin launched elsewhere; see Roles) is paid into it through the coin's pump-fees
sharing config or, for a legacy coin, through `deposit_legacy` / `sweep_legacy`.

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
  token account there must be of the quote mint); accounts appended after the 17 pass through to pump unless they are
  pump / PumpSwap-owned or token accounts;
- a Token-2022 burn of its own coin from its own token account;
- `wrap`: a System transfer of its lamports into its own wSOL account (coins on a SOL-quoted PumpSwap pool);
- the fee refund: at most `Global.fee_refund_lamports` (capped at 7 000 lamports in the code) to the keeper, at the end
  of a keeper instruction on that coin, once per coin per slot and once per transaction.

There is no withdraw instruction, and no instruction takes a destination address for the vault's money. Value can
still leave the vault through trades: keeper trades have no price bound (see "keeper" under Roles).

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

Any keeper instruction that does work for the coin can carry the fee refund, a 1-unit burn included, so its ceiling
is one refund per coin per slot. At 216 000 slots a day (400 ms slots) that is up to about 1.19 SOL per coin per day
at 5 500 lamports (the value set on mainnet), or about 1.51 SOL at the compiled maximum of 7 000.

## Roles

Each role is a single key, not a multisig: on mainnet every role key, the upgrade authority included, is an ordinary
keypair address (on the ed25519 curve, not a PDA). Changes made with `set_global`, `set_config_admin` or a program
upgrade take effect without delay; there is no timelock (`set_global` in `src/processor.rs`: "No delay is coded
here").

### Upgrade authority

- Can replace the program's code.
- Signs `init_global` (once), `set_config_admin` while the program is upgradeable, and `repin_pool` (re-reads a pool's
  sigma from the pool itself; the signer does not supply the value).
- It appoints `config_admin`, which appoints the keeper.
- If the upgrade authority is removed (the program made immutable), config_admin signs `set_config_admin` itself: it
  may hand over to another key or renounce (the default key), and a renounce closes `set_global` for good.

### config_admin

Signs `set_global`, inside bounds compiled into the program:

- set or clear the keeper (a key other than config_admin, the upgrade authority, burner and infra);
- pause `trade` (keeper and fallback trades alike), `burn`, `keeper_touch` and the fee refund for at most 72 hours per
  call; a running pause can be shortened or lifted, not extended, and a new pause may start only once as much time as
  the last one lasted has passed since it ended. Repeating this, config_admin can keep them paused about half of the
  time indefinitely (72 hours paused, 72 hours not);
- `fallback_after_slots` (9 000 to 1 512 000 slots), the poke spacing (10 to 9 000 slots), `rent_allowance`
  (2 000 000 to 5 000 000 lamports), `fee_refund_lamports` (0 to 7 000);
- add pump instruction discriminators to the allowlist, at the compiled account positions only; the four compiled
  entries cannot be changed;
- fill an empty quote-mint slot once, with USDC or WBTC.

It also signs `register_legacy`, together with the legacy wallet. It cannot move vault funds directly. It cannot
change burner or infra or a coin's pinned addresses, or go past a compiled bound. Since it chooses the keeper, it can
give the keeper's powers to a key it controls.

### keeper

- `trade`: buys and sells the coin through its pinned market with the vault's funds. Keeper trades have no size,
  price or frequency limit; they are held by the custody checks above and may complete the bonding curve. The keeper
  sets `amount` and `limit`, and `limit` may be 0.
- `burn`: burns any amount of the vault's coin, up to its balance.
- `keeper_touch`: resets the fallback clock; apart from the fee refund it moves no money.
- Receives the fee refund.

Keeper trades have no price bound: whoever holds the keeper key, or appoints it (config_admin, the upgrade authority),
can trade the vault's funds at any price, so a counterparty it controls can take their value through the market.

### burner and infra

As burner and infra they sign no instruction of this program. On mainnet infra is the same key as the upgrade
authority.

- burner is the platform shareholder: a coin launched into the program must have exactly three shareholders in its
  pump-fees sharing config, the vault (7 500 bps), burner (2 000 bps) and one creator address (500 bps). pump-fees pays
  burner's share directly.
- For a legacy coin (one whose fee share is locked to an older keyed wallet), `deposit_legacy` and `sweep_legacy` pay
  the stored platform part (at most 2 000 bps) to burner, the infra part (at most 500 bps) to infra and the rest to the
  coin's vault.

### Anyone

- `register_coin`: registers a coin. Its mint is Token-2022; its quote is SOL or a mint in one of Global's three quote
  slots (bytes 170, 202 and 234, filled by config_admin as above; on 15 December 2026 all three were empty, so only
  SOL-quoted coins could register); its pump.fun bonding curve names the mint's pump-fees sharing config as creator
  (mayhem and cashback curves are refused); the sharing config is active and its admin revoked; its shareholders are
  as above or, for a coin launched elsewhere, include the vault with exactly 9 500 bps, or list the vault alone with
  10 000 bps. Every shareholder other than the vault and burner must be passed as an account, and it is refused if it
  is executable, owned by the sysvar owner or the native loader, or one of the runtime's 31 reserved account keys
  (cases pump-fees cannot pay). The payer funds the Coin account, the vault's token account(s) and the vault's floor.
- `migrate_venue`: after the curve completes, pins the coin's canonical PumpSwap pool and its token accounts.
- `poke`: records a price sample for the fallback's reference price (alone in its transaction, spaced in slots).
- `recentre_pool`: re-pins a pool's sigma when it moved less than 1 % (any value when none is pinned or the fallback
  is open).
- `wrap`: as above; while the fee refund is on, a caller other than the keeper leaves 1 400 000 lamports unwrapped
  above the floor.
- `deposit_legacy`, `sweep_legacy`: legacy coins, as above.
- Fallback `trade`: when the keeper has not traded, burned or touched the coin for `fallback_after_slots` slots (paused
  time not counted), anyone can make the vault buy its coin, and the bought tokens are burned in the same instruction.
  Fallback trades are buys only, with compiled bounds: at least three pokes since the reference was seeded; pre-trade
  price at most 3 % above min(EMA, median of the last three pokes); per buy at most 1 % of the vault's quote and
  0.75 % of the market's quote reserves (with a floor of 100 000 lamports, 20 000 USDC units or 20 WBTC units);
  slippage at most 5 %; price impact at most 3 %; at least 8 slots after the coin's last trade; at most 5 % of the
  vault's quote in a rolling window of about a day; the buy may not complete the curve.

## Accounts and instructions

| Account | Seeds | Size |
|---|---|---|
| Global | `["global"]` | 1 024 bytes |
| Coin | `["coin", mint]` | 1 152 bytes |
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

For the code in this repository the build gives a 211 904-byte `target/deploy/hb_vault.so` with executable hash
`378905a7aad6fa709327db2a66ffb17a633174c3d89546410cc5e2d11a74f75f`.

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
