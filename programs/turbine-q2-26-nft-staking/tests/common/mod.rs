/// Common test infrastructure for the NFT staking program.
///
/// Builds every instruction manually using:
///   - The 8-byte Anchor discriminator (SHA256 of "global:<ix_name>")[..8]
///   - Borsh-serialized arguments appended after
///   - `ToAccountMetas` on the account structs exposed by the program crate
///
/// This avoids the need for the `::client::` module that Anchor only
/// generates when `anchor-client` is used.
use anchor_lang::{prelude::Pubkey, solana_program::system_program, AnchorDeserialize, InstructionData, ToAccountMetas};
use litesvm::LiteSVM;
use solana_sdk::{
    instruction::Instruction,
    signature::Keypair,
    signer::Signer,                 // brings .pubkey() into scope
    sysvar::clock::Clock,
    transaction::Transaction,
};

// ─── Re-exports ───────────────────────────────────────────────────────────────
pub use turbine_q2_26_nft_staking::ID as STAKING_ID;

/// MPL Core program ID.
pub const MPL_CORE_ID: Pubkey =
    solana_sdk::pubkey!("CoREENxT6tW1HoK8ypY1SxRMZTcVPm7R94rH4PZNhX7d");

// ─── Seed constants (mirrors constants.rs) ────────────────────────────────────
pub const STAKE_STATE_SEED: &[u8] = b"stake_state";
pub const UPDATE_AUTHORITY_SEED: &[u8] = b"update_authority";
pub const REWARDS_MINT_SEED: &[u8] = b"rewards_mint";

// ─── PDA helpers ─────────────────────────────────────────────────────────────

pub fn stake_state_pda(collection: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[STAKE_STATE_SEED, collection.as_ref()], &STAKING_ID)
}

pub fn update_authority_pda(collection: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[UPDATE_AUTHORITY_SEED, collection.as_ref()], &STAKING_ID)
}

pub fn rewards_mint_pda(stake_state: &Pubkey) -> (Pubkey, u8) {
    Pubkey::find_program_address(&[REWARDS_MINT_SEED, stake_state.as_ref()], &STAKING_ID)
}

/// Derives the SPL Token-2022 ATA for `owner` over `mint`.
pub fn user_reward_ata(owner: &Pubkey, mint: &Pubkey) -> Pubkey {
    spl_associated_token_account::get_associated_token_address_with_program_id(
        owner,
        mint,
        &anchor_spl::token_2022::ID,
    )
}

// ─── TestContext ─────────────────────────────────────────────────────────────

/// A ready-to-use LiteSVM environment with the staking + MPL-Core programs loaded.
pub struct TestContext {
    pub svm: LiteSVM,
    /// Admin / deployer wallet (funded with 100 SOL).
    pub admin: Keypair,
}

impl TestContext {
    /// Build a fresh environment.
    ///
    /// **Prerequisites** (run once before tests):
    /// ```
    /// anchor build
    /// # Then place mpl_core.so in target/deploy/
    /// ```
    pub fn new() -> Self {
        let mut svm = LiteSVM::new();

        svm.add_program_from_file(
            STAKING_ID,
            "../../target/deploy/turbine_q2_26_nft_staking.so",
        )
        .expect("staking .so not found – run `anchor build` first");

        svm.add_program_from_file(
            MPL_CORE_ID,
            "../../target/deploy/mpl_core.so",
        )
        .expect(
            "mpl_core.so not found at target/deploy/mpl_core.so – \
             download the binary and copy it there",
        );

        // LiteSVM starts at unix_timestamp=0; set a realistic value so
        // on-chain checks like `last_claimed_at > 0` pass on first stake.
        let mut clock = svm.get_sysvar::<Clock>();
        clock.unix_timestamp = 1_700_000_000; // 2023-11-15
        svm.set_sysvar(&clock);

        let admin = Keypair::new();
        svm.airdrop(&admin.pubkey(), 100_000_000_000).unwrap();

        Self { svm, admin }
    }

    /// Sign + submit; panics on failure with the error message.
    pub fn send_tx(
        &mut self,
        instructions: &[Instruction],
        signers: &[&Keypair],
    ) {
        let tx = Transaction::new_signed_with_payer(
            instructions,
            Some(&signers[0].pubkey()),
            signers,
            self.svm.latest_blockhash(),
        );
        self.svm.send_transaction(tx).unwrap_or_else(|e| {
            panic!("transaction failed: {e:?}");
        });
    }

    /// Like `send_tx` but returns the result so tests can assert on errors.
    pub fn try_send_tx(
        &mut self,
        instructions: &[Instruction],
        signers: &[&Keypair],
    ) -> litesvm::types::TransactionResult {
        let tx = Transaction::new_signed_with_payer(
            instructions,
            Some(&signers[0].pubkey()),
            signers,
            self.svm.latest_blockhash(),
        );
        self.svm.send_transaction(tx)
    }

    /// Advance the SVM clock by `days` days.
    ///
    /// Bumps both the slot counter and the `unix_timestamp` field on the
    /// Clock sysvar so on-chain `Clock::get()` returns consistent time.
    pub fn warp_days(&mut self, days: u64) {
        let seconds = days * 86_400_u64;
        // ~400 ms/slot on mainnet
        let slots = seconds * 1_000 / 400;
        let mut clock = self.svm.get_sysvar::<Clock>();
        let new_slot = clock.slot + slots;
        self.svm.warp_to_slot(new_slot);
        // warp_to_slot doesn't rotate the blockhash; expire it so subsequent
        // transactions with the same instruction data aren't rejected as AlreadyProcessed.
        self.svm.expire_blockhash();
        // Refresh and patch unix_timestamp
        clock = self.svm.get_sysvar::<Clock>();
        clock.unix_timestamp += seconds as i64;
        self.svm.set_sysvar(&clock);
    }

    /// Fund a new keypair with `lamports` and return it.
    pub fn funded_keypair(&mut self, lamports: u64) -> Keypair {
        let kp = Keypair::new();
        self.svm.airdrop(&kp.pubkey(), lamports).unwrap();
        kp
    }

    /// Fetch and deserialize an Anchor account from the SVM.
    ///
    /// Panics if the account does not exist or cannot be deserialized.
    /// Skips the 8-byte Anchor discriminator before Borsh-decoding.
    pub fn get_account<T: AnchorDeserialize>(&self, pubkey: &Pubkey) -> T {
        let account = self
            .svm
            .get_account(pubkey)
            .unwrap_or_else(|| panic!("account {} not found", pubkey));
        // Anchor accounts are prefixed with an 8-byte discriminator.
        T::deserialize(&mut &account.data[8..])
            .unwrap_or_else(|e| panic!("failed to deserialize account {}: {e}", pubkey))
    }
}

// ─── Instruction builders ─────────────────────────────────────────────────────
//
// Each function constructs an `Instruction` using:
//   - `turbine_q2_26_nft_staking::instruction::<Variant>` for the 8-byte
//     discriminator + Borsh-encoded args  (via `InstructionData::data()`).
//   - The program's own `accounts::*` structs for `ToAccountMetas`.

/// `init` — initialise the staking configuration for a collection.
pub fn ix_init(
    admin: &Pubkey,
    collection: &Pubkey,
    rewards_bps: u16,
    freeze_period: u16,
) -> Instruction {
    let (stake_state, _) = stake_state_pda(collection);
    let (update_authority, _) = update_authority_pda(collection);
    let (rewards_mint, _) = rewards_mint_pda(&stake_state);

    Instruction {
        program_id: STAKING_ID,
        accounts: turbine_q2_26_nft_staking::accounts::Init {
            admin: *admin,
            stake_state,
            collection: *collection,
            update_authority,
            rewards_mint,
            system_program: system_program::ID,
            token_program: anchor_spl::token_2022::ID,
        }
        .to_account_metas(None),
        data: turbine_q2_26_nft_staking::instruction::Init {
            rewards_bps,
            freeze_period,
        }
        .data(),
    }
}

/// `create_collection` — creates an MPL-Core collection with staked_count = 0.
pub fn ix_create_collection(payer: &Pubkey, collection: &Pubkey) -> Instruction {
    let (update_authority, _) = update_authority_pda(collection);

    Instruction {
        program_id: STAKING_ID,
        accounts: turbine_q2_26_nft_staking::accounts::CreateCollection {
            payer: *payer,
            collection: *collection,
            update_authority,
            system_program: system_program::ID,
            mpl_core_program: MPL_CORE_ID,
        }
        .to_account_metas(None),
        data: turbine_q2_26_nft_staking::instruction::CreateCollection {
            name: "Test Collection".to_string(),
            uri: "https://example.com/collection.json".to_string(),
        }
        .data(),
    }
}

/// `mint_asset` — mints a new NFT into `collection` for `user`.
pub fn ix_mint_asset(user: &Pubkey, asset: &Pubkey, collection: &Pubkey) -> Instruction {
    let (update_authority, _) = update_authority_pda(collection);

    Instruction {
        program_id: STAKING_ID,
        accounts: turbine_q2_26_nft_staking::accounts::MintAsset {
            user: *user,
            asset: *asset,
            collection: *collection,
            update_authority,
            system_program: system_program::ID,
            mpl_core_program: MPL_CORE_ID,
        }
        .to_account_metas(None),
        data: turbine_q2_26_nft_staking::instruction::MintAsset {
            name: "Test NFT".to_string(),
            uri: "https://example.com/nft.json".to_string(),
        }
        .data(),
    }
}

/// `stake` — freezes the asset and records staking attributes.
pub fn ix_stake(owner: &Pubkey, asset: &Pubkey, collection: &Pubkey) -> Instruction {
    let (stake_state, _) = stake_state_pda(collection);
    let (update_authority, _) = update_authority_pda(collection);

    Instruction {
        program_id: STAKING_ID,
        accounts: turbine_q2_26_nft_staking::accounts::Stake {
            owner: *owner,
            stake_state,
            asset: *asset,
            collection: *collection,
            update_authority,
            system_program: system_program::ID,
            mpl_core_program: MPL_CORE_ID,
        }
        .to_account_metas(None),
        data: turbine_q2_26_nft_staking::instruction::Stake {}.data(),
    }
}

/// `unstake` — unfreezes the asset and mints accrued rewards (after freeze_period).
pub fn ix_unstake(owner: &Pubkey, asset: &Pubkey, collection: &Pubkey) -> Instruction {
    let (stake_state, _) = stake_state_pda(collection);
    let (update_authority, _) = update_authority_pda(collection);
    let (rewards_mint, _) = rewards_mint_pda(&stake_state);
    let ata = user_reward_ata(owner, &rewards_mint);

    Instruction {
        program_id: STAKING_ID,
        accounts: turbine_q2_26_nft_staking::accounts::Unstake {
            owner: *owner,
            stake_state,
            asset: *asset,
            collection: *collection,
            update_authority,
            rewards_mint,
            user_reward_ata: ata,
            system_program: system_program::ID,
            token_program: anchor_spl::token_2022::ID,
            associated_token_program: spl_associated_token_account::ID,
            mpl_core_program: MPL_CORE_ID,
        }
        .to_account_metas(None),
        data: turbine_q2_26_nft_staking::instruction::Unstake {}.data(),
    }
}

/// `claim_reward` — mints accrued rewards without unstaking.
pub fn ix_claim_reward(owner: &Pubkey, asset: &Pubkey, collection: &Pubkey) -> Instruction {
    let (stake_state, _) = stake_state_pda(collection);
    let (update_authority, _) = update_authority_pda(collection);
    let (rewards_mint, _) = rewards_mint_pda(&stake_state);
    let ata = user_reward_ata(owner, &rewards_mint);

    Instruction {
        program_id: STAKING_ID,
        accounts: turbine_q2_26_nft_staking::accounts::ClaimReward {
            owner: *owner,
            stake_state,
            asset: *asset,
            collection: *collection,
            update_authority,
            rewards_mint,
            user_reward_ata: ata,
            system_program: system_program::ID,
            token_program: anchor_spl::token_2022::ID,
            associated_token_program: spl_associated_token_account::ID,
            mpl_core_program: MPL_CORE_ID,
        }
        .to_account_metas(None),
        data: turbine_q2_26_nft_staking::instruction::ClaimReward {}.data(),
    }
}

// ─── Reusable setup helpers ───────────────────────────────────────────────────

/// Creates a collection and returns its keypair.
pub fn setup_collection(ctx: &mut TestContext, payer: &Keypair) -> Keypair {
    let collection = Keypair::new();
    let ix = ix_create_collection(&payer.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix], &[payer, &collection]);
    collection
}

/// Mints a single asset for `user` into `collection`.
pub fn setup_mint_asset(ctx: &mut TestContext, user: &Keypair, collection: &Pubkey) -> Keypair {
    let asset = Keypair::new();
    let ix = ix_mint_asset(&user.pubkey(), &asset.pubkey(), collection);
    ctx.send_tx(&[ix], &[user, &asset]);
    asset
}

/// Full happy-path setup: create_collection → init → mint_asset → stake.
/// Returns `(collection, asset)` keypairs ready for further testing.
pub fn setup_staked_nft(
    ctx: &mut TestContext,
    admin: &Keypair,
    user: &Keypair,
    rewards_bps: u16,
    freeze_period: u16,
) -> (Keypair, Keypair) {
    // 1. Create collection
    let collection = Keypair::new();
    ctx.send_tx(
        &[ix_create_collection(&admin.pubkey(), &collection.pubkey())],
        &[admin, &collection],
    );

    // 2. Init staking config
    ctx.send_tx(
        &[ix_init(&admin.pubkey(), &collection.pubkey(), rewards_bps, freeze_period)],
        &[admin],
    );

    // 3. Mint asset to user
    let asset = Keypair::new();
    ctx.send_tx(
        &[ix_mint_asset(&user.pubkey(), &asset.pubkey(), &collection.pubkey())],
        &[user, &asset],
    );

    // 4. Stake
    ctx.send_tx(
        &[ix_stake(&user.pubkey(), &asset.pubkey(), &collection.pubkey())],
        &[user],
    );

    (collection, asset)
}
