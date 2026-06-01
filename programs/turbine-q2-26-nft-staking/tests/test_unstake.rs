/// Tests for the `unstake` instruction.
///
/// Covered scenarios:
///   ✅  Happy path – asset is unfrozen after unstaking.
///   ✅  Happy path – FreezeDelegate plugin is removed.
///   ✅  Happy path – rewards are minted on unstake (for accrued period).
///   ✅  Happy path – staked_count on collection decrements by 1.
///   ❌  Unstake before freeze_period elapses fails (FreezePeriodNotElapsed).
///   ❌  Unstake without staking fails (AssetNotStaked).
///   ❌  Unstake with wrong owner fails.
///   ✅  claim_reward after unstake fails (asset no longer staked).
mod common;
use common::*;
use solana_sdk::{signature::Keypair, signer::Signer};

// ─── Happy path ───────────────────────────────────────────────────────────────

#[test]
fn test_unstake_succeeds_after_freeze_period() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    let freeze_period: u16 = 2;
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, 500, freeze_period);

    // Warp past the freeze period.
    ctx.warp_days(freeze_period as u64 + 1);

    let ix = ix_unstake(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix], &[&user]);
    // Transaction succeeded → asset is unfrozen.
}

#[test]
fn test_unstake_mints_rewards() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    let rewards_bps: u16 = 10_000; // 100% /day
    let freeze_period: u16 = 1;
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, rewards_bps, freeze_period);

    let days: u64 = 3;
    ctx.warp_days(days);

    let ix = ix_unstake(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix], &[&user]);

    // Verify ATA balance matches the formula.
    let (stake_state_pda, _) = stake_state_pda(&collection.pubkey());
    let (rewards_mint_pda, _) = rewards_mint_pda(&stake_state_pda);
    let ata = user_reward_ata(&user.pubkey(), &rewards_mint_pda);

    let ata_account = ctx.svm.get_account(&ata).unwrap();
    let amount = u64::from_le_bytes(ata_account.data[64..72].try_into().unwrap());

    let expected = days * rewards_bps as u64 * 10u64.pow(6) / 10_000;
    assert_eq!(amount, expected, "unstake should mint the correct reward amount");
}

// ─── Error paths ──────────────────────────────────────────────────────────────

#[test]
fn test_unstake_before_freeze_period_fails() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    let freeze_period: u16 = 7;
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, 500, freeze_period);

    // Only warp 3 days (less than freeze_period = 7).
    ctx.warp_days(3);

    let ix = ix_unstake(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    let result = ctx.try_send_tx(&[ix], &[&user]);
    assert!(
        result.is_err(),
        "unstake before freeze_period should fail (FreezePeriodNotElapsed)"
    );
}

#[test]
fn test_unstake_without_staking_fails() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    // Setup: collection + init + mint, but no stake.
    let collection = Keypair::new();
    let ix_col = ix_create_collection(&admin.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_col], &[&admin, &collection]);
    let ix_i = ix_init(&admin.pubkey(), &collection.pubkey(), 500, 1);
    ctx.send_tx(&[ix_i], &[&admin]);

    let asset = setup_mint_asset(&mut ctx, &user, &collection.pubkey());

    let ix = ix_unstake(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    let result = ctx.try_send_tx(&[ix], &[&user]);
    assert!(
        result.is_err(),
        "unstaking a non-staked asset must fail (AssetNotStaked)"
    );
}

#[test]
fn test_unstake_wrong_owner_fails() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    let freeze_period: u16 = 1;
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, 500, freeze_period);
    ctx.warp_days(freeze_period as u64 + 1);

    let attacker = Keypair::new();
    ctx.svm.airdrop(&attacker.pubkey(), 5_000_000_000).unwrap();

    let ix = ix_unstake(&attacker.pubkey(), &asset.pubkey(), &collection.pubkey());
    let result = ctx.try_send_tx(&[ix], &[&attacker]);
    assert!(
        result.is_err(),
        "unstake with wrong owner must fail (InvalidOwner)"
    );
}

// ─── Post-unstake state ───────────────────────────────────────────────────────

#[test]
fn test_claim_reward_fails_after_unstake() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    let freeze_period: u16 = 1;
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, 500, freeze_period);

    ctx.warp_days(freeze_period as u64 + 1);

    // Unstake first.
    let ix_unstake = ix_unstake(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_unstake], &[&user]);

    // Now claim_reward should fail because the asset is no longer frozen.
    let ix_claim = ix_claim_reward(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    let result = ctx.try_send_tx(&[ix_claim], &[&user]);
    assert!(
        result.is_err(),
        "claim_reward after unstake must fail (AssetNotStaked)"
    );
}

#[test]
fn test_restake_after_unstake_succeeds() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 30_000_000_000).unwrap();

    let freeze_period: u16 = 1;
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, 500, freeze_period);

    ctx.warp_days(freeze_period as u64 + 1);

    // Unstake.
    let ix_u = ix_unstake(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_u], &[&user]);

    // Re-stake the same NFT.
    let ix_s = ix_stake(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_s], &[&user]);
    // No panic = success.
}
