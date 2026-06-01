/// Tests for the `claim_reward` instruction.
///
/// Covered scenarios:
///   ✅  Happy path – rewards are minted to the user ATA after staking for N days.
///   ✅  Reward amount – tokens minted = staked_days * rewards_bps / 10_000 * decimals.
///   ✅  last_claimed_at is reset – a second claim yields only incremental rewards.
///   ❌  Claim without staking fails (AssetNotStaked).
///   ❌  Claim by wrong owner fails.
mod common;
use common::*;
use solana_sdk::{signature::Keypair, signer::Signer};

// ─── Happy path ───────────────────────────────────────────────────────────────

#[test]
fn test_claim_reward_succeeds_after_staking() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    let rewards_bps: u16 = 500; // 5%
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, rewards_bps, 1);

    // Warp 2 days so there are accrued rewards.
    ctx.warp_days(2);

    let ix = ix_claim_reward(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix], &[&user]);

    // Verify the user ATA now has a non-zero balance.
    let (stake_state_pda, _) = stake_state_pda(&collection.pubkey());
    let (rewards_mint_pda, _) = rewards_mint_pda(&stake_state_pda);
    let ata = user_reward_ata(&user.pubkey(), &rewards_mint_pda);

    let ata_account = ctx.svm.get_account(&ata).expect("user ATA should exist");
    // ATA data starts with mint (32), owner (32), amount (8) ...
    // Parse amount from raw bytes (Token-2022 account layout).
    let amount = u64::from_le_bytes(ata_account.data[64..72].try_into().unwrap());
    assert!(amount > 0, "reward amount should be greater than 0 after 2 days");
}

#[test]
fn test_claim_reward_amount_matches_formula() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    // rewards_bps = 10_000 → 100% per day (easy math: 1 token per day per NFT).
    let rewards_bps: u16 = 10_000;
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, rewards_bps, 1);

    let days: u64 = 3;
    ctx.warp_days(days);

    let ix = ix_claim_reward(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix], &[&user]);

    let (stake_state_pda, _) = stake_state_pda(&collection.pubkey());
    let (rewards_mint_pda, _) = rewards_mint_pda(&stake_state_pda);
    let ata = user_reward_ata(&user.pubkey(), &rewards_mint_pda);

    let ata_account = ctx.svm.get_account(&ata).unwrap();
    let amount = u64::from_le_bytes(ata_account.data[64..72].try_into().unwrap());

    // Expected: days * rewards_bps * 10^MINT_DECIMALS / 10_000
    // = 3 * 10_000 * 1_000_000 / 10_000 = 3_000_000 (3 tokens with 6 decimals)
    let expected = days * rewards_bps as u64 * 10u64.pow(6) / 10_000;
    assert_eq!(amount, expected, "minted amount should match reward formula");
}

#[test]
fn test_claim_reward_resets_last_claimed_at() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    let rewards_bps: u16 = 10_000;
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, rewards_bps, 1);

    // --- First claim: 2 days ---
    ctx.warp_days(2);
    let ix1 = ix_claim_reward(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix1], &[&user]);

    let (stake_state_pda, _) = stake_state_pda(&collection.pubkey());
    let (rewards_mint_pda, _) = rewards_mint_pda(&stake_state_pda);
    let ata = user_reward_ata(&user.pubkey(), &rewards_mint_pda);

    let after_first = {
        let d = ctx.svm.get_account(&ata).unwrap().data;
        u64::from_le_bytes(d[64..72].try_into().unwrap())
    };

    // --- Second claim: 1 more day ---
    ctx.warp_days(1);
    let ix2 = ix_claim_reward(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix2], &[&user]);

    let after_second = {
        let d = ctx.svm.get_account(&ata).unwrap().data;
        u64::from_le_bytes(d[64..72].try_into().unwrap())
    };

    // second claim should add only ~1 day worth of rewards, not 3 days.
    let incremental = after_second - after_first;
    let one_day = rewards_bps as u64 * 10u64.pow(6) / 10_000;
    assert_eq!(
        incremental, one_day,
        "second claim should only cover incremental time since last_claimed_at reset"
    );
}

// ─── Error paths ──────────────────────────────────────────────────────────────

#[test]
fn test_claim_reward_without_staking_fails() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    // Collection + init + mint, but NO stake.
    let collection = Keypair::new();
    let ix_col = ix_create_collection(&admin.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_col], &[&admin, &collection]);
    let ix_i = ix_init(&admin.pubkey(), &collection.pubkey(), 500, 1);
    ctx.send_tx(&[ix_i], &[&admin]);

    let asset = setup_mint_asset(&mut ctx, &user, &collection.pubkey());

    let ix = ix_claim_reward(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    let result = ctx.try_send_tx(&[ix], &[&user]);
    assert!(
        result.is_err(),
        "claim_reward without staking must fail (AssetNotStaked)"
    );
}

#[test]
fn test_claim_reward_wrong_owner_fails() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 20_000_000_000).unwrap();

    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, 500, 1);
    ctx.warp_days(2);

    let attacker = Keypair::new();
    ctx.svm.airdrop(&attacker.pubkey(), 5_000_000_000).unwrap();

    let ix = ix_claim_reward(&attacker.pubkey(), &asset.pubkey(), &collection.pubkey());
    let result = ctx.try_send_tx(&[ix], &[&attacker]);
    assert!(
        result.is_err(),
        "claim_reward with wrong owner must fail (InvalidOwner)"
    );
}
