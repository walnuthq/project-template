use integration::helpers::{
    build_project_in_dir, create_testing_account_from_package, create_testing_note_from_package,
    AccountCreationConfig, NoteCreationConfig,
};

use miden_client::{
    account::{AccountId, StorageSlot, StorageSlotName},
    asset::{Asset, FungibleAsset},
    note::NoteAssets,
    transaction::OutputNote,
    Felt, Word,
};
use miden_standards::note::WellKnownNote;
use miden_testing::{Auth, MockChain};
use std::{path::Path, sync::Arc};

// Storage slot names
const CONFIG_SLOT: &str = "miden::component::miden_auction_account::config";
const HIGHEST_BID_SLOT: &str = "miden::component::miden_auction_account::highest_bid";
const TOKEN_FAUCET_SLOT: &str = "miden::component::miden_auction_account::token_faucet";

/// Convert AccountId to [prefix_felt, suffix_felt]
fn account_id_to_felts(id: AccountId) -> [Felt; 2] {
    <[Felt; 2]>::from(id)
}

/// Build all auction contracts
fn build_contracts() -> anyhow::Result<(
    Arc<miden_mast_package::Package>,
    Arc<miden_mast_package::Package>,
    Arc<miden_mast_package::Package>,
)> {
    let account_pkg = Arc::new(build_project_in_dir(
        Path::new("../contracts/auction-account"),
        true,
    )?);
    let bid_pkg = Arc::new(build_project_in_dir(
        Path::new("../contracts/bid-note"),
        true,
    )?);
    let finalize_pkg = Arc::new(build_project_in_dir(
        Path::new("../contracts/finalize-note"),
        true,
    )?);
    Ok((account_pkg, bid_pkg, finalize_pkg))
}

/// Create auction config Word: [creator_prefix, creator_suffix, deadline_block, min_bid_amount]
fn make_config(creator_id: AccountId, deadline: u64, min_bid: u64) -> Word {
    let [prefix, suffix] = account_id_to_felts(creator_id);
    Word::from([prefix, suffix, Felt::new(deadline), Felt::new(min_bid)])
}

/// Create storage slots for auction account
fn make_auction_storage(config: Word) -> Vec<StorageSlot> {
    vec![
        StorageSlot::with_value(StorageSlotName::new(CONFIG_SLOT).unwrap(), config),
        StorageSlot::with_empty_value(StorageSlotName::new(HIGHEST_BID_SLOT).unwrap()),
        StorageSlot::with_empty_value(StorageSlotName::new(TOKEN_FAUCET_SLOT).unwrap()),
    ]
}

/// Serial number inputs for note creation
fn serial_inputs(n: u64) -> Vec<Felt> {
    vec![Felt::new(n), Felt::new(0), Felt::new(0), Felt::new(0)]
}

// -------------------------------------------------------------------------
// Test 1: Place valid bid
// -------------------------------------------------------------------------
#[tokio::test]
async fn test_place_valid_bid() -> anyhow::Result<()> {
    let mut builder = MockChain::builder();

    let faucet = builder.add_existing_basic_faucet(Auth::IncrNonce, "BID", 1_000_000, Some(500_000))?;
    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;

    let (account_pkg, bid_pkg, _) = build_contracts()?;

    let config = make_config(sender.id(), 10, 50);
    let mut auction_account = create_testing_account_from_package(
        account_pkg.clone(),
        AccountCreationConfig {
            storage_slots: make_auction_storage(config),
            ..Default::default()
        },
    ).await?;

    let bid_asset = Asset::Fungible(FungibleAsset::new(faucet.id(), 100)?);
    let bid_note = create_testing_note_from_package(
        bid_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid_asset])?,
            inputs: serial_inputs(1),
            ..Default::default()
        },
    )?;

    builder.add_account(auction_account.clone())?;
    builder.add_output_note(OutputNote::Full(bid_note.clone()));

    let mut mock_chain = builder.build()?;
    let tx_context = mock_chain
        .build_tx_context(auction_account.id(), &[bid_note.id()], &[])?
        .add_note_script(WellKnownNote::P2ID.script())
        .build()?;

    let executed_tx = tx_context.execute().await?;
    auction_account.apply_delta(executed_tx.account_delta())?;
    mock_chain.add_pending_executed_transaction(&executed_tx)?;
    mock_chain.prove_next_block()?;

    let highest_bid_slot = StorageSlotName::new(HIGHEST_BID_SLOT).unwrap();
    let highest_bid = auction_account.storage().get_item(&highest_bid_slot)?;
    assert_eq!(highest_bid[0].as_int(), 100, "Bid amount should be 100");

    println!("Test 1 (place valid bid) passed!");
    Ok(())
}

// -------------------------------------------------------------------------
// Test 2: Higher bid replaces lower — refund via P2ID output note
// -------------------------------------------------------------------------
#[tokio::test]
async fn test_higher_bid_replaces_lower() -> anyhow::Result<()> {
    let mut builder = MockChain::builder();

    let faucet = builder.add_existing_basic_faucet(Auth::IncrNonce, "BID", 1_000_000, Some(500_000))?;
    let bidder1 = builder.add_existing_wallet(Auth::BasicAuth)?;
    let bidder2 = builder.add_existing_wallet(Auth::BasicAuth)?;

    let (account_pkg, bid_pkg, _) = build_contracts()?;

    let config = make_config(bidder1.id(), 20, 50);
    let mut auction_account = create_testing_account_from_package(
        account_pkg.clone(),
        AccountCreationConfig {
            storage_slots: make_auction_storage(config),
            ..Default::default()
        },
    ).await?;

    // Create both bid notes upfront (added to builder before build)
    let bid1_asset = Asset::Fungible(FungibleAsset::new(faucet.id(), 100)?);
    let bid1_note = create_testing_note_from_package(
        bid_pkg.clone(),
        bidder1.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid1_asset])?,
            inputs: serial_inputs(1),
            ..Default::default()
        },
    )?;

    let bid2_asset = Asset::Fungible(FungibleAsset::new(faucet.id(), 200)?);
    let bid2_note = create_testing_note_from_package(
        bid_pkg.clone(),
        bidder2.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid2_asset])?,
            inputs: serial_inputs(2),
            ..Default::default()
        },
    )?;

    builder.add_account(auction_account.clone())?;
    builder.add_output_note(OutputNote::Full(bid1_note.clone()));
    builder.add_output_note(OutputNote::Full(bid2_note.clone()));

    let mut mock_chain = builder.build()?;

    // Execute first bid
    let tx1_context = mock_chain
        .build_tx_context(auction_account.id(), &[bid1_note.id()], &[])?
        .add_note_script(WellKnownNote::P2ID.script())
        .build()?;
    let executed_tx1 = tx1_context.execute().await?;
    auction_account.apply_delta(executed_tx1.account_delta())?;
    mock_chain.add_pending_executed_transaction(&executed_tx1)?;
    mock_chain.prove_next_block()?;

    let highest_bid_slot = StorageSlotName::new(HIGHEST_BID_SLOT).unwrap();
    let highest_bid = auction_account.storage().get_item(&highest_bid_slot)?;
    assert_eq!(highest_bid[0].as_int(), 100, "First bid should be 100");

    // Execute second bid (higher)
    let tx2_context = mock_chain
        .build_tx_context(auction_account.id(), &[bid2_note.id()], &[])?
        .add_note_script(WellKnownNote::P2ID.script())
        .build()?;
    let executed_tx2 = tx2_context.execute().await?;

    // Should have P2ID refund output note for bidder1
    let output_notes = executed_tx2.output_notes();
    assert!(output_notes.num_notes() > 0, "Should have P2ID refund note for bidder1");

    auction_account.apply_delta(executed_tx2.account_delta())?;
    mock_chain.add_pending_executed_transaction(&executed_tx2)?;
    mock_chain.prove_next_block()?;

    let highest_bid = auction_account.storage().get_item(&highest_bid_slot)?;
    assert_eq!(highest_bid[0].as_int(), 200, "Second bid should now be highest at 200");

    println!("Test 2 (higher bid replaces lower) passed!");
    Ok(())
}

// -------------------------------------------------------------------------
// Test 3: Lower bid gets refunded immediately
// -------------------------------------------------------------------------
#[tokio::test]
async fn test_lower_bid_gets_refunded() -> anyhow::Result<()> {
    let mut builder = MockChain::builder();

    let faucet = builder.add_existing_basic_faucet(Auth::IncrNonce, "BID", 1_000_000, Some(500_000))?;
    let bidder1 = builder.add_existing_wallet(Auth::BasicAuth)?;
    let bidder2 = builder.add_existing_wallet(Auth::BasicAuth)?;

    let (account_pkg, bid_pkg, _) = build_contracts()?;

    let config = make_config(bidder1.id(), 20, 50);
    let mut auction_account = create_testing_account_from_package(
        account_pkg.clone(),
        AccountCreationConfig {
            storage_slots: make_auction_storage(config),
            ..Default::default()
        },
    ).await?;

    // First bid: 200 tokens
    let bid1_asset = Asset::Fungible(FungibleAsset::new(faucet.id(), 200)?);
    let bid1_note = create_testing_note_from_package(
        bid_pkg.clone(),
        bidder1.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid1_asset])?,
            inputs: serial_inputs(1),
            ..Default::default()
        },
    )?;

    // Second bid: 100 tokens (lower)
    let bid2_asset = Asset::Fungible(FungibleAsset::new(faucet.id(), 100)?);
    let bid2_note = create_testing_note_from_package(
        bid_pkg.clone(),
        bidder2.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid2_asset])?,
            inputs: serial_inputs(2),
            ..Default::default()
        },
    )?;

    builder.add_account(auction_account.clone())?;
    builder.add_output_note(OutputNote::Full(bid1_note.clone()));
    builder.add_output_note(OutputNote::Full(bid2_note.clone()));

    let mut mock_chain = builder.build()?;

    // Execute first bid
    let tx1_context = mock_chain
        .build_tx_context(auction_account.id(), &[bid1_note.id()], &[])?
        .add_note_script(WellKnownNote::P2ID.script())
        .build()?;
    let executed_tx1 = tx1_context.execute().await?;
    auction_account.apply_delta(executed_tx1.account_delta())?;
    mock_chain.add_pending_executed_transaction(&executed_tx1)?;
    mock_chain.prove_next_block()?;

    // Execute second bid (lower — should produce refund)
    let tx2_context = mock_chain
        .build_tx_context(auction_account.id(), &[bid2_note.id()], &[])?
        .add_note_script(WellKnownNote::P2ID.script())
        .build()?;
    let executed_tx2 = tx2_context.execute().await?;

    // Should have P2ID refund output note for bidder2
    let output_notes = executed_tx2.output_notes();
    assert!(output_notes.num_notes() > 0, "Should have P2ID refund note for bidder2");

    auction_account.apply_delta(executed_tx2.account_delta())?;
    mock_chain.add_pending_executed_transaction(&executed_tx2)?;
    mock_chain.prove_next_block()?;

    // Highest bid should still be bidder1's 200
    let highest_bid_slot = StorageSlotName::new(HIGHEST_BID_SLOT).unwrap();
    let highest_bid = auction_account.storage().get_item(&highest_bid_slot)?;
    assert_eq!(highest_bid[0].as_int(), 200, "Highest bid should still be 200");

    println!("Test 3 (lower bid gets refunded) passed!");
    Ok(())
}

// -------------------------------------------------------------------------
// Test 4: Bid after deadline MUST FAIL
// -------------------------------------------------------------------------
#[tokio::test]
async fn test_bid_after_deadline_fails() -> anyhow::Result<()> {
    let mut builder = MockChain::builder();

    let faucet = builder.add_existing_basic_faucet(Auth::IncrNonce, "BID", 1_000_000, Some(500_000))?;
    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;

    let (account_pkg, bid_pkg, _) = build_contracts()?;

    // Deadline at block 3
    let config = make_config(sender.id(), 3, 50);
    let auction_account = create_testing_account_from_package(
        account_pkg.clone(),
        AccountCreationConfig {
            storage_slots: make_auction_storage(config),
            ..Default::default()
        },
    ).await?;

    let bid_asset = Asset::Fungible(FungibleAsset::new(faucet.id(), 100)?);
    let bid_note = create_testing_note_from_package(
        bid_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid_asset])?,
            inputs: serial_inputs(1),
            ..Default::default()
        },
    )?;

    builder.add_account(auction_account.clone())?;
    builder.add_output_note(OutputNote::Full(bid_note.clone()));

    let mut mock_chain = builder.build()?;

    // Advance past deadline
    mock_chain.prove_until_block(5u32)?;

    let tx_context = mock_chain
        .build_tx_context(auction_account.id(), &[bid_note.id()], &[])?
        .add_note_script(WellKnownNote::P2ID.script())
        .build()?;

    let result = tx_context.execute().await;
    assert!(result.is_err(), "Bid after deadline should fail");

    println!("Test 4 (bid after deadline fails) passed!");
    println!("  Error: {:?}", result.unwrap_err());
    Ok(())
}

// -------------------------------------------------------------------------
// Test 5: Bid below minimum MUST FAIL
// -------------------------------------------------------------------------
#[tokio::test]
async fn test_bid_below_minimum_fails() -> anyhow::Result<()> {
    let mut builder = MockChain::builder();

    let faucet = builder.add_existing_basic_faucet(Auth::IncrNonce, "BID", 1_000_000, Some(500_000))?;
    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;

    let (account_pkg, bid_pkg, _) = build_contracts()?;

    let config = make_config(sender.id(), 20, 50);
    let auction_account = create_testing_account_from_package(
        account_pkg.clone(),
        AccountCreationConfig {
            storage_slots: make_auction_storage(config),
            ..Default::default()
        },
    ).await?;

    // Bid only 10 — below minimum of 50
    let bid_asset = Asset::Fungible(FungibleAsset::new(faucet.id(), 10)?);
    let bid_note = create_testing_note_from_package(
        bid_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid_asset])?,
            inputs: serial_inputs(1),
            ..Default::default()
        },
    )?;

    builder.add_account(auction_account.clone())?;
    builder.add_output_note(OutputNote::Full(bid_note.clone()));

    let mut mock_chain = builder.build()?;
    let tx_context = mock_chain
        .build_tx_context(auction_account.id(), &[bid_note.id()], &[])?
        .add_note_script(WellKnownNote::P2ID.script())
        .build()?;

    let result = tx_context.execute().await;
    assert!(result.is_err(), "Bid below minimum should fail");

    println!("Test 5 (bid below minimum fails) passed!");
    println!("  Error: {:?}", result.unwrap_err());
    Ok(())
}

// -------------------------------------------------------------------------
// Test 6: Finalize before deadline MUST FAIL
// -------------------------------------------------------------------------
#[tokio::test]
async fn test_finalize_before_deadline_fails() -> anyhow::Result<()> {
    let mut builder = MockChain::builder();

    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;

    let (account_pkg, _, finalize_pkg) = build_contracts()?;

    // Deadline far in the future
    let config = make_config(sender.id(), 100, 50);
    let auction_account = create_testing_account_from_package(
        account_pkg.clone(),
        AccountCreationConfig {
            storage_slots: make_auction_storage(config),
            ..Default::default()
        },
    ).await?;

    let finalize_note = create_testing_note_from_package(
        finalize_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            inputs: serial_inputs(1),
            ..Default::default()
        },
    )?;

    builder.add_account(auction_account.clone())?;
    builder.add_output_note(OutputNote::Full(finalize_note.clone()));

    let mut mock_chain = builder.build()?;
    let tx_context = mock_chain
        .build_tx_context(auction_account.id(), &[finalize_note.id()], &[])?
        .add_note_script(WellKnownNote::P2ID.script())
        .build()?;

    let result = tx_context.execute().await;
    assert!(result.is_err(), "Finalize before deadline should fail");

    println!("Test 6 (finalize before deadline fails) passed!");
    println!("  Error: {:?}", result.unwrap_err());
    Ok(())
}

// -------------------------------------------------------------------------
// Test 7: Finalize after deadline — creator receives winning bid
// -------------------------------------------------------------------------
#[tokio::test]
async fn test_finalize_after_deadline() -> anyhow::Result<()> {
    let mut builder = MockChain::builder();

    let faucet = builder.add_existing_basic_faucet(Auth::IncrNonce, "BID", 1_000_000, Some(500_000))?;
    let creator = builder.add_existing_wallet(Auth::BasicAuth)?;
    let bidder = builder.add_existing_wallet(Auth::BasicAuth)?;

    let (account_pkg, bid_pkg, finalize_pkg) = build_contracts()?;

    // Deadline at block 5
    let config = make_config(creator.id(), 5, 50);
    let mut auction_account = create_testing_account_from_package(
        account_pkg.clone(),
        AccountCreationConfig {
            storage_slots: make_auction_storage(config),
            ..Default::default()
        },
    ).await?;

    // Bid of 150
    let bid_asset = Asset::Fungible(FungibleAsset::new(faucet.id(), 150)?);
    let bid_note = create_testing_note_from_package(
        bid_pkg.clone(),
        bidder.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid_asset])?,
            inputs: serial_inputs(1),
            ..Default::default()
        },
    )?;

    // Finalize note (no assets)
    let finalize_note = create_testing_note_from_package(
        finalize_pkg.clone(),
        creator.id(),
        NoteCreationConfig {
            inputs: serial_inputs(5),
            ..Default::default()
        },
    )?;

    builder.add_account(auction_account.clone())?;
    builder.add_output_note(OutputNote::Full(bid_note.clone()));
    builder.add_output_note(OutputNote::Full(finalize_note.clone()));

    let mut mock_chain = builder.build()?;

    // Execute bid
    let tx1_context = mock_chain
        .build_tx_context(auction_account.id(), &[bid_note.id()], &[])?
        .add_note_script(WellKnownNote::P2ID.script())
        .build()?;
    let executed_tx1 = tx1_context.execute().await?;
    auction_account.apply_delta(executed_tx1.account_delta())?;
    mock_chain.add_pending_executed_transaction(&executed_tx1)?;
    mock_chain.prove_next_block()?;

    let highest_bid_slot = StorageSlotName::new(HIGHEST_BID_SLOT).unwrap();
    let highest_bid = auction_account.storage().get_item(&highest_bid_slot)?;
    assert_eq!(highest_bid[0].as_int(), 150, "Bid should be 150");

    // Advance past deadline
    mock_chain.prove_until_block(6u32)?;

    // Execute finalize
    let tx2_context = mock_chain
        .build_tx_context(auction_account.id(), &[finalize_note.id()], &[])?
        .add_note_script(WellKnownNote::P2ID.script())
        .build()?;
    let executed_tx2 = tx2_context.execute().await?;

    // Should have P2ID output note sending winning bid to creator
    let output_notes = executed_tx2.output_notes();
    assert!(output_notes.num_notes() > 0, "Should have P2ID note to creator");

    auction_account.apply_delta(executed_tx2.account_delta())?;
    mock_chain.add_pending_executed_transaction(&executed_tx2)?;
    mock_chain.prove_next_block()?;

    // Highest bid should be cleared
    let highest_bid = auction_account.storage().get_item(&highest_bid_slot)?;
    assert_eq!(highest_bid[0].as_int(), 0, "Highest bid should be cleared after finalize");

    println!("Test 7 (finalize after deadline) passed!");
    Ok(())
}
