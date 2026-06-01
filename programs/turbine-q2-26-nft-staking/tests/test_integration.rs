/// End-to-end integration tests combining multiple instructions.
///
/// These tests exercise realistic user flows rather than single instructions.
///
/// Covered flows:
///   ✅  Full lifecycle: create_collection → init → mint → stake → claim → unstake.
///   ✅  Multi-user: two users stake into the same collection independently.
///   ✅  Partial claim then unstake: correct cumulative rewards.
///   ✅  Multiple claims compound correctly over time.
mod common;
use common::*;
use solana_sdk::{signature::Keypair, signer::Signer};

// ─── Full lifecycle ───────────────────────────────────────────────────────────

#[test]
fn test_full_lifecycle() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 50_000_000_000).unwrap();

    let rewards_bps: u16 = 1_000; // 10%/day
    let freeze_period: u16 = 3;

    // 1. Collection + init.
    let (collection, asset) =
        setup_staked_nft(&mut ctx, &admin, &user, rewards_bps, freeze_period);

    // 2. Mid-stake claim.
    ctx.warp_days(2);
    let ix_claim = ix_claim_reward(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_claim], &[&user]);

    // 3. Warp past freeze_period and unstake.
    ctx.warp_days(freeze_period as u64); // total > 3 days
    let ix_unstake = ix_unstake(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_unstake], &[&user]);

    // Verify ATA is non-zero.
    let (stake_state_pda, _) = stake_state_pda(&collection.pubkey());
    let (rewards_mint_pda, _) = rewards_mint_pda(&stake_state_pda);
    let ata = user_reward_ata(&user.pubkey(), &rewards_mint_pda);
    let ata_account = ctx.svm.get_account(&ata).unwrap();
    let amount = u64::from_le_bytes(ata_account.data[64..72].try_into().unwrap());
    assert!(amount > 0, "user should have received rewards across claim+unstake");
}

// ─── Multi-user ───────────────────────────────────────────────────────────────

#[test]
fn test_multi_user_independent_staking() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user_a = Keypair::new();
    let user_b = Keypair::new();
    ctx.svm.airdrop(&user_a.pubkey(), 30_000_000_000).unwrap();
    ctx.svm.airdrop(&user_b.pubkey(), 30_000_000_000).unwrap();

    // Shared collection.
    let collection = Keypair::new();
    let ix_col = ix_create_collection(&admin.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_col], &[&admin, &collection]);
    let ix_i = ix_init(&admin.pubkey(), &collection.pubkey(), 1_000, 1);
    ctx.send_tx(&[ix_i], &[&admin]);

    // Both users mint and stake.
    let asset_a = setup_mint_asset(&mut ctx, &user_a, &collection.pubkey());
    let asset_b = setup_mint_asset(&mut ctx, &user_b, &collection.pubkey());

    let ix_sa = ix_stake(&user_a.pubkey(), &asset_a.pubkey(), &collection.pubkey());
    let ix_sb = ix_stake(&user_b.pubkey(), &asset_b.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_sa], &[&user_a]);
    ctx.send_tx(&[ix_sb], &[&user_b]);

    // Warp and let both claim.
    ctx.warp_days(5);

    let ix_ca = ix_claim_reward(&user_a.pubkey(), &asset_a.pubkey(), &collection.pubkey());
    let ix_cb = ix_claim_reward(&user_b.pubkey(), &asset_b.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_ca], &[&user_a]);
    ctx.send_tx(&[ix_cb], &[&user_b]);

    // Both users should have equal rewards (same stake duration, same bps).
    let (stake_state_pda, _) = stake_state_pda(&collection.pubkey());
    let (rewards_mint_pda, _) = rewards_mint_pda(&stake_state_pda);

    let ata_a = user_reward_ata(&user_a.pubkey(), &rewards_mint_pda);
    let ata_b = user_reward_ata(&user_b.pubkey(), &rewards_mint_pda);

    let amount_a = {
        let d = ctx.svm.get_account(&ata_a).unwrap().data;
        u64::from_le_bytes(d[64..72].try_into().unwrap())
    };
    let amount_b = {
        let d = ctx.svm.get_account(&ata_b).unwrap().data;
        u64::from_le_bytes(d[64..72].try_into().unwrap())
    };

    assert_eq!(
        amount_a, amount_b,
        "both users staked for the same duration and should earn equal rewards"
    );
    assert!(amount_a > 0, "reward amount should be positive");
}

// ─── Partial claim then unstake ───────────────────────────────────────────────

#[test]
fn test_partial_claim_then_unstake_gives_total_rewards() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 30_000_000_000).unwrap();

    // 100%/day for easy math.
    let rewards_bps: u16 = 10_000;
    let freeze_period: u16 = 1;
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, rewards_bps, freeze_period);

    // Claim after 2 days.
    ctx.warp_days(2);
    let ix_claim = ix_claim_reward(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_claim], &[&user]);

    // Unstake after another 2 days.
    ctx.warp_days(2);
    let ix_unstake = ix_unstake(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
    ctx.send_tx(&[ix_unstake], &[&user]);

    let (stake_state_pda, _) = stake_state_pda(&collection.pubkey());
    let (rewards_mint_pda, _) = rewards_mint_pda(&stake_state_pda);
    let ata = user_reward_ata(&user.pubkey(), &rewards_mint_pda);
    let ata_account = ctx.svm.get_account(&ata).unwrap();
    let total = u64::from_le_bytes(ata_account.data[64..72].try_into().unwrap());

    // Should be 4 days total: 2 from claim + 2 from unstake.
    let expected = 4 * rewards_bps as u64 * 10u64.pow(6) / 10_000;
    assert_eq!(total, expected, "cumulative rewards should span all staked days");
}

// ─── Multiple sequential claims ───────────────────────────────────────────────

#[test]
fn test_multiple_claims_compound_rewards() {
    let mut ctx = TestContext::new();
    let admin = ctx.admin.insecure_clone();

    let user = Keypair::new();
    ctx.svm.airdrop(&user.pubkey(), 30_000_000_000).unwrap();

    let rewards_bps: u16 = 10_000;
    let (collection, asset) = setup_staked_nft(&mut ctx, &admin, &user, rewards_bps, 1);

    let mut total_expected: u64 = 0;

    // Three separate 1-day claims.
    for _ in 0..3 {
        ctx.warp_days(1);
        let ix = ix_claim_reward(&user.pubkey(), &asset.pubkey(), &collection.pubkey());
        ctx.send_tx(&[ix], &[&user]);
        total_expected += rewards_bps as u64 * 10u64.pow(6) / 10_000;
    }

    let (stake_state_pda, _) = stake_state_pda(&collection.pubkey());
    let (rewards_mint_pda, _) = rewards_mint_pda(&stake_state_pda);
    let ata = user_reward_ata(&user.pubkey(), &rewards_mint_pda);
    let ata_account = ctx.svm.get_account(&ata).unwrap();
    let total = u64::from_le_bytes(ata_account.data[64..72].try_into().unwrap());

    assert_eq!(
        total, total_expected,
        "3 × daily claims should equal 3 days of total rewards"
    );
}
