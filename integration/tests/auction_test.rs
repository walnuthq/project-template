use integration::helpers::{
    account_component_from_package, build_project_in_dir, create_testing_note_from_package,
    AccountCreationConfig, NoteCreationConfig,
};

use miden_client::{
    account::{
        component::{BasicWallet, NoAuth},
        AccountBuilder, AccountStorageMode, AccountType, StorageSlot, StorageSlotName,
    },
    asset::{Asset, FungibleAsset},
    note::NoteAssets,
    transaction::OutputNote,
    Felt, Word,
};
use miden_standards::note::WellKnownNote;
use miden_testing::{Auth, MockChain};
use std::{path::Path, sync::Arc};

/// Build auction account with BasicWallet component for asset operations
fn build_auction_account(
    auction_pkg: Arc<miden_mast_package::Package>,
    storage_slots: Vec<StorageSlot>,
) -> anyhow::Result<miden_client::account::Account> {
    let auction_cfg = AccountCreationConfig {
        storage_slots,
        ..Default::default()
    };
    let auction_component = account_component_from_package(auction_pkg, &auction_cfg)?;

    let account = AccountBuilder::new([3u8; 32])
        .account_type(AccountType::RegularAccountImmutableCode)
        .storage_mode(AccountStorageMode::Public)
        .with_component(auction_component)
        .with_component(BasicWallet)
        .with_auth_component(NoAuth)
        .build_existing()?;

    Ok(account)
}

/// Convert AccountId to storage Word [prefix, suffix, 0, 0]
fn account_id_to_word(id: miden_client::account::AccountId) -> Word {
    let parts: [Felt; 2] = id.into();
    Word::from([parts[0], parts[1], Felt::new(0), Felt::new(0)])
}

/// Storage slot name for auction account fields
fn slot_name(field: &str) -> StorageSlotName {
    StorageSlotName::new(format!(
        "miden::component::miden_auction_account::{}",
        field
    ))
    .unwrap()
}

#[tokio::test]
async fn test_auction_full_flow() -> anyhow::Result<()> {
    let mut builder = MockChain::builder();

    // Create wallets
    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;
    let bidder_a = builder.add_existing_wallet(Auth::BasicAuth)?;
    let bidder_b = builder.add_existing_wallet(Auth::BasicAuth)?;

    // Create faucets
    let bid_faucet =
        builder.add_existing_basic_faucet(Auth::BasicAuth, "BID", 1_000_000, Some(10_000))?;
    let prize_faucet =
        builder.add_existing_basic_faucet(Auth::BasicAuth, "PRIZE", 1_000_000, Some(10_000))?;

    // Build all contracts
    let auction_pkg = Arc::new(build_project_in_dir(
        Path::new("../contracts/auction-account"),
        true,
    )?);
    let fund_pkg = Arc::new(build_project_in_dir(
        Path::new("../contracts/fund-note"),
        true,
    )?);
    let bid_pkg = Arc::new(build_project_in_dir(
        Path::new("../contracts/bid-note"),
        true,
    )?);
    let settle_pkg = Arc::new(build_project_in_dir(
        Path::new("../contracts/settle-note"),
        true,
    )?);

    // Get P2ID script root for storage
    let p2id_root = WellKnownNote::P2ID.script_root();

    // Auction ends at block 10
    let auction_end_block = 10u64;

    // Create auction account with 9 Value storage slots
    let storage_slots = vec![
        StorageSlot::with_value(slot_name("highest_bid"), Word::default()),
        StorageSlot::with_value(slot_name("highest_bidder"), Word::default()),
        StorageSlot::with_value(
            slot_name("auction_end_block"),
            Word::from([
                Felt::new(auction_end_block),
                Felt::new(0),
                Felt::new(0),
                Felt::new(0),
            ]),
        ),
        StorageSlot::with_value(slot_name("auction_owner"), account_id_to_word(sender.id())),
        StorageSlot::with_value(slot_name("is_settled"), Word::default()),
        StorageSlot::with_value(
            slot_name("bid_faucet_id"),
            account_id_to_word(bid_faucet.id()),
        ),
        StorageSlot::with_value(
            slot_name("auctioned_faucet_id"),
            account_id_to_word(prize_faucet.id()),
        ),
        StorageSlot::with_value(
            slot_name("auctioned_amount"),
            Word::from([Felt::new(500), Felt::new(0), Felt::new(0), Felt::new(0)]),
        ),
        StorageSlot::with_value(slot_name("p2id_script_root"), p2id_root),
    ];

    let mut auction_account = build_auction_account(auction_pkg.clone(), storage_slots)?;
    let auction_id = auction_account.id();

    // --- Create all notes upfront ---

    // Fund note: 500 PRIZE tokens
    let prize_asset = FungibleAsset::new(prize_faucet.id(), 500)?;
    let fund_note = create_testing_note_from_package(
        fund_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![prize_asset.into()])?,
            inputs: vec![Felt::new(1)],
            ..Default::default()
        },
    )?;

    // Bid note A: 100 BID tokens from bidder A
    let bid_asset_a = FungibleAsset::new(bid_faucet.id(), 100)?;
    let bid_note_a = create_testing_note_from_package(
        bid_pkg.clone(),
        bidder_a.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid_asset_a.into()])?,
            inputs: vec![Felt::new(2)],
            ..Default::default()
        },
    )?;

    // Bid note B: 200 BID tokens from bidder B
    let bid_asset_b = FungibleAsset::new(bid_faucet.id(), 200)?;
    let bid_note_b = create_testing_note_from_package(
        bid_pkg.clone(),
        bidder_b.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid_asset_b.into()])?,
            inputs: vec![Felt::new(3)],
            ..Default::default()
        },
    )?;

    // Settle note (no assets)
    let settle_note = create_testing_note_from_package(
        settle_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            inputs: vec![Felt::new(4)],
            ..Default::default()
        },
    )?;

    // Add everything to mock chain builder
    builder.add_account(auction_account.clone())?;
    builder.add_output_note(OutputNote::Full(fund_note.clone()));
    builder.add_output_note(OutputNote::Full(bid_note_a.clone()));
    builder.add_output_note(OutputNote::Full(bid_note_b.clone()));
    builder.add_output_note(OutputNote::Full(settle_note.clone()));

    let mut mock_chain = builder.build()?;

    // =============================
    // TEST 1: Fund the auction with PRIZE tokens
    // =============================
    println!("=== Test 1: Fund auction with 500 PRIZE tokens ===");
    let tx1 = mock_chain
        .build_tx_context(auction_id, &[fund_note.id()], &[])?
        .build()?;
    let exec1 = tx1.execute().await?;
    auction_account.apply_delta(exec1.account_delta())?;
    mock_chain.add_pending_executed_transaction(&exec1)?;
    mock_chain.prove_next_block()?;
    println!("Fund transaction succeeded");

    // =============================
    // TEST 2: Bidder A places bid of 100 BID
    // =============================
    println!("\n=== Test 2: Bidder A bids 100 BID ===");
    let tx2 = mock_chain
        .build_tx_context(auction_id, &[bid_note_a.id()], &[])?
        .build()?;
    let exec2 = tx2.execute().await?;
    auction_account.apply_delta(exec2.account_delta())?;
    mock_chain.add_pending_executed_transaction(&exec2)?;
    mock_chain.prove_next_block()?;

    // Verify highest bid = 100
    let highest_bid = auction_account
        .storage()
        .get_item(&slot_name("highest_bid"))?;
    assert_eq!(
        highest_bid[0],
        Felt::new(100),
        "Highest bid should be 100"
    );

    // Verify highest bidder = bidder A
    let highest_bidder = auction_account
        .storage()
        .get_item(&slot_name("highest_bidder"))?;
    let bidder_a_parts: [Felt; 2] = bidder_a.id().into();
    assert_eq!(
        highest_bidder[0], bidder_a_parts[0],
        "Bidder prefix should match A"
    );
    assert_eq!(
        highest_bidder[1], bidder_a_parts[1],
        "Bidder suffix should match A"
    );
    println!("Verified: highest_bid=100, highest_bidder=A");

    // =============================
    // TEST 3: Bidder B outbids with 200 BID → refund to A
    // =============================
    println!("\n=== Test 3: Bidder B outbids with 200 BID ===");
    let tx3 = mock_chain
        .build_tx_context(auction_id, &[bid_note_b.id()], &[])?
        .build()?;
    let exec3 = tx3.execute().await?;

    // Verify refund output note was created
    let output_notes_count = exec3.output_notes().iter().count();
    println!("Output notes from outbid tx: {}", output_notes_count);
    assert!(
        output_notes_count >= 1,
        "Should have at least 1 output note (refund to A)"
    );

    auction_account.apply_delta(exec3.account_delta())?;
    mock_chain.add_pending_executed_transaction(&exec3)?;
    mock_chain.prove_next_block()?;

    // Verify highest bid = 200
    let highest_bid = auction_account
        .storage()
        .get_item(&slot_name("highest_bid"))?;
    assert_eq!(
        highest_bid[0],
        Felt::new(200),
        "Highest bid should be 200"
    );

    // Verify highest bidder = bidder B
    let highest_bidder = auction_account
        .storage()
        .get_item(&slot_name("highest_bidder"))?;
    let bidder_b_parts: [Felt; 2] = bidder_b.id().into();
    assert_eq!(
        highest_bidder[0], bidder_b_parts[0],
        "Bidder prefix should match B"
    );
    assert_eq!(
        highest_bidder[1], bidder_b_parts[1],
        "Bidder suffix should match B"
    );
    println!("Verified: highest_bid=200, highest_bidder=B, refund note created");

    // =============================
    // TEST 4: Settle auction after end block
    // =============================
    println!("\n=== Test 4: Settle auction ===");

    // Advance past auction end block
    mock_chain.prove_until_block(auction_end_block as u32 + 1)?;

    let tx4 = mock_chain
        .build_tx_context(auction_id, &[settle_note.id()], &[])?
        .build()?;
    let exec4 = tx4.execute().await?;

    // Verify settlement output notes (bid→owner + prize→winner)
    let settle_notes_count = exec4.output_notes().iter().count();
    println!("Settlement output notes: {}", settle_notes_count);
    assert!(
        settle_notes_count >= 2,
        "Should have 2 output notes (bid→owner, prize→winner)"
    );

    auction_account.apply_delta(exec4.account_delta())?;
    mock_chain.add_pending_executed_transaction(&exec4)?;
    mock_chain.prove_next_block()?;

    // Verify is_settled = 1
    let is_settled = auction_account
        .storage()
        .get_item(&slot_name("is_settled"))?;
    assert_eq!(
        is_settled[0],
        Felt::new(1),
        "Auction should be settled"
    );
    println!("Verified: auction settled, 2 output notes created");

    println!("\n=== All auction flow tests passed! ===");
    Ok(())
}

#[tokio::test]
async fn test_bid_after_auction_ended() -> anyhow::Result<()> {
    let mut builder = MockChain::builder();

    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;
    let bidder_c = builder.add_existing_wallet(Auth::BasicAuth)?;
    let bid_faucet =
        builder.add_existing_basic_faucet(Auth::BasicAuth, "BID", 1_000_000, Some(10_000))?;
    let prize_faucet =
        builder.add_existing_basic_faucet(Auth::BasicAuth, "PRIZE", 1_000_000, Some(10_000))?;

    let auction_pkg = Arc::new(build_project_in_dir(
        Path::new("../contracts/auction-account"),
        true,
    )?);
    let bid_pkg = Arc::new(build_project_in_dir(
        Path::new("../contracts/bid-note"),
        true,
    )?);

    let p2id_root = WellKnownNote::P2ID.script_root();
    let auction_end_block = 5u64;

    let storage_slots = vec![
        StorageSlot::with_value(slot_name("highest_bid"), Word::default()),
        StorageSlot::with_value(slot_name("highest_bidder"), Word::default()),
        StorageSlot::with_value(
            slot_name("auction_end_block"),
            Word::from([
                Felt::new(auction_end_block),
                Felt::new(0),
                Felt::new(0),
                Felt::new(0),
            ]),
        ),
        StorageSlot::with_value(slot_name("auction_owner"), account_id_to_word(sender.id())),
        StorageSlot::with_value(slot_name("is_settled"), Word::default()),
        StorageSlot::with_value(
            slot_name("bid_faucet_id"),
            account_id_to_word(bid_faucet.id()),
        ),
        StorageSlot::with_value(
            slot_name("auctioned_faucet_id"),
            account_id_to_word(prize_faucet.id()),
        ),
        StorageSlot::with_value(
            slot_name("auctioned_amount"),
            Word::from([Felt::new(500), Felt::new(0), Felt::new(0), Felt::new(0)]),
        ),
        StorageSlot::with_value(slot_name("p2id_script_root"), p2id_root),
    ];

    let auction_account = build_auction_account(auction_pkg.clone(), storage_slots)?;
    let auction_id = auction_account.id();

    // Late bid: 300 BID tokens from bidder C
    let bid_asset_c = FungibleAsset::new(bid_faucet.id(), 300)?;
    let bid_note_c = create_testing_note_from_package(
        bid_pkg.clone(),
        bidder_c.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid_asset_c.into()])?,
            inputs: vec![Felt::new(5)],
            ..Default::default()
        },
    )?;

    builder.add_account(auction_account.clone())?;
    builder.add_output_note(OutputNote::Full(bid_note_c.clone()));

    let mut mock_chain = builder.build()?;

    // Advance past auction end block
    mock_chain.prove_until_block(auction_end_block as u32 + 1)?;

    // Try to place bid after auction ended — should fail
    println!("=== Test 5: Bid after auction ended (should fail) ===");
    let tx = mock_chain
        .build_tx_context(auction_id, &[bid_note_c.id()], &[])?
        .build()?;
    let result = tx.execute().await;

    assert!(
        result.is_err(),
        "Bid after auction ended should fail with assertion error"
    );
    println!("Correctly rejected bid after auction ended");

    Ok(())
}
