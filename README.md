# turbine-q2-26-nft-staking

An Anchor program on Solana that lets users stake mpl-core NFTs and earn SPL Token-2022 rewards based on how long the NFT stays locked.

## How it works

Collections are created with the program's `update_authority` PDA as the mpl-core update authority. Staking freezes the NFT via a `FreezeDelegate` plugin and writes three attributes directly onto the asset: `staked=true`, `staked_at`, and `last_claimed_at`. Rewards accrue at `rewards_bps / 10_000` tokens per day (6 decimals). A `freeze_period` (in days) enforces a minimum lock before unstaking is allowed.

```
tokens_minted = elapsed_days × rewards_bps × 10^6 / 10_000
```

```mermaid
sequenceDiagram
    actor User
    participant Program
    participant MplCore as mpl-core
    participant Mint as Rewards Mint (Token-2022)

    User->>Program: stake(asset)
    Program->>MplCore: write Attributes (staked=true, staked_at, last_claimed_at)
    Program->>MplCore: increment collection staked_count
    Program->>MplCore: add FreezeDelegate(frozen=true)
    Note over MplCore: NFT locked in wallet

    User->>Program: claim_reward (any time while staked)
    Program->>Mint: mint(elapsed_days × rewards_bps / 10_000)
    Note over Program: last_claimed_at reset to now

    User->>Program: unstake(asset)
    Note over Program: require staked_days ≥ freeze_period
    Program->>MplCore: unfreeze + remove FreezeDelegate
    Program->>MplCore: clear staked attributes
    Program->>Mint: mint remaining accrued rewards
```

## On-chain accounts

```mermaid
graph LR
    Collection[Collection<br/>mpl-core] -->|stake_state + collection| StakeState[StakeState PDA<br/>rewards_bps · freeze_period · bumps]
    Collection -->|update_authority + collection| UA[Update Authority PDA]
    StakeState -->|rewards_mint + stake_state| RewardsMint[Rewards Mint<br/>Token-2022 · 6 decimals]
    Asset[Asset<br/>mpl-core] -.belongs to.-> Collection
    User -->|owner| Asset
    RewardsMint -->|ATA| User
```

| Account | Seeds | Holds |
|---|---|---|
| `StakeState` | `stake_state` + collection key | `rewards_bps`, `freeze_period`, bumps |
| Update Authority | `update_authority` + collection key | signer PDA for mpl-core CPIs |
| Rewards Mint | `rewards_mint` + stake_state key | Token-2022 mint, 6 decimals |

## Instructions

| Instruction | Who calls it | What it does |
|---|---|---|
| `init` | admin | Creates `StakeState` and the Token-2022 rewards mint for a collection |
| `create_collection` | admin | Mints an mpl-core collection with the program PDA as update authority |
| `mint_asset` | user | Mints an NFT into a collection, owned by the caller |
| `stake` | NFT owner | Writes staking attributes, increments `staked_count`, freezes the asset |
| `claim_reward` | NFT owner | Mints accrued tokens to the owner's ATA; asset stays frozen |
| `unstake` | NFT owner | Enforces `freeze_period`, unfreezes asset, mints remaining rewards |

## Development

**Prerequisites:** Rust, Anchor 0.31, Solana CLI.

```bash
# 1. Build the program
anchor build

# 2. Fetch the mpl-core binary needed by the LiteSVM test suite (idempotent)
./scripts/setup-test.sh

# 3. Run all tests (~1 s once compiled)
cargo test
```

`scripts/setup-test.sh` runs `solana program dump` against mainnet once and caches the result in `target/deploy/mpl_core.so`. Re-running is a no-op if the file already exists.

## Testing

Tests are written in Rust using [LiteSVM](https://github.com/LiteSVM/litesvm) — no local validator needed. The suite covers:

- `test_init` — StakeState and rewards mint are created correctly
- `test_collection` — collection creation and update authority wiring
- `test_stake` — happy path, duplicate stake, wrong owner
- `test_claim_reward` — reward formula, `last_claimed_at` reset, error paths
- `test_unstake` — freeze period enforcement, reward payout on exit, re-stake after unstake
- `test_integration` — full lifecycle and multi-user scenarios

### All tests passing

![tests passing 1](assets/nft-staking-1.png)
![tests passing 2](assets/nft-staking-2.png)
