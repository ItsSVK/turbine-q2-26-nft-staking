/// Tests for the `init` instruction.
///
/// Covered scenarios:
///   ✅  Happy path – stake_state account is created with correct fields.
///   ✅  Happy path – rewards_mint PDA is created.
///   ❌  Duplicate init – second call fails (account already exists).
mod common;
use common::*;
use solana_sdk::signer::Signer;
use turbine_q2_26_nft_staking::StakeState;

// ─── Happy path ───────────────────────────────────────────────────────────────

#[test]
fn test_init_creates_stake_state() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    // Create a collection first (init requires a valid collection account).
    let collection = setup_collection(&mut ctx, &admin);

    let rewards_bps: u16 = 500; // 5 %
    let freeze_period: u16 = 7; // 7 days

    let ix = ix_init(
        &admin.pubkey(),
        &collection.pubkey(),
        rewards_bps,
        freeze_period,
    );
    ctx.send_tx(&[ix], &[&admin]);

    // Verify the on-chain state.
    let (stake_state_pda, _) = stake_state_pda(&collection.pubkey());
    let state: StakeState = ctx.get_account(&stake_state_pda);

    assert_eq!(state.rewards_bps, rewards_bps, "rewards_bps mismatch");
    assert_eq!(state.freeze_period, freeze_period, "freeze_period mismatch");
}

#[test]
fn test_init_creates_rewards_mint() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let collection = setup_collection(&mut ctx, &admin);

    let ix = ix_init(&admin.pubkey(), &collection.pubkey(), 100, 1);
    ctx.send_tx(&[ix], &[&admin]);

    let (stake_state_pda, _) = stake_state_pda(&collection.pubkey());
    let (rewards_mint_pda, _) = rewards_mint_pda(&stake_state_pda);

    let mint_account = ctx.svm.get_account(&rewards_mint_pda);
    assert!(
        mint_account.is_some(),
        "rewards_mint account should exist after init"
    );
}

// ─── Error path ───────────────────────────────────────────────────────────────

#[test]
fn test_init_fails_on_duplicate() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let collection = setup_collection(&mut ctx, &admin);

    // First init succeeds.
    let ix1 = ix_init(&admin.pubkey(), &collection.pubkey(), 500, 7);
    ctx.send_tx(&[ix1], &[&admin]);

    // Second init on the same collection must fail.
    let ix2 = ix_init(&admin.pubkey(), &collection.pubkey(), 100, 1);
    let result = ctx.try_send_tx(&[ix2], &[&admin]);
    assert!(
        result.is_err(),
        "duplicate init should fail (account already initialized)"
    );
}
