use integration::helpers::{
    account_component_from_package, build_project_in_dir, create_basic_wallet_account,
    create_faucet_account, create_note_from_package, setup_local_client, AccountCreationConfig,
    ClientSetup, NoteCreationConfig,
};

use anyhow::{Context, Result};
use miden_client::{
    account::{
        component::{BasicWallet, NoAuth},
        AccountBuilder, AccountId, AccountStorageMode, AccountType, StorageSlot, StorageSlotName,
    },
    asset::FungibleAsset,
    keystore::FilesystemKeyStore,
    note::{Note, NoteAssets, NoteTag, NoteType},
    transaction::{OutputNote, TransactionRequestBuilder},
    Client, Felt, Word,
};
use miden_standards::note::WellKnownNote;
use rand::RngCore;
use std::{path::Path, sync::Arc};

/// Storage slot name for auction account fields
fn slot_name(field: &str) -> StorageSlotName {
    StorageSlotName::new(format!(
        "miden::component::miden_auction_account::{}",
        field
    ))
    .unwrap()
}

/// Convert AccountId to storage Word [prefix, suffix, 0, 0]
fn account_id_to_word(id: AccountId) -> Word {
    let parts: [Felt; 2] = id.into();
    Word::from([parts[0], parts[1], Felt::new(0), Felt::new(0)])
}

/// Sync state and wait until the block number advances (transaction is committed).
async fn wait_for_next_block(client: &mut Client<FilesystemKeyStore>) -> Result<u32> {
    let start_block = client.sync_state().await?.block_num.as_u32();
    loop {
        tokio::time::sleep(tokio::time::Duration::from_secs(3)).await;
        let current = client.sync_state().await?.block_num.as_u32();
        if current > start_block {
            return Ok(current);
        }
    }
}

/// Wait until at least one consumable note appears for the given account.
/// Polls sync_state + get_consumable_notes every 3s, up to ~60s timeout.
async fn wait_for_consumable_notes(
    client: &mut Client<FilesystemKeyStore>,
    account_id: AccountId,
) -> Result<Vec<(miden_client::store::InputNoteRecord, Vec<miden_client::note::NoteConsumability>)>>
{
    for _ in 0..20 {
        let notes = client.get_consumable_notes(Some(account_id)).await?;
        if !notes.is_empty() {
            return Ok(notes);
        }
        tokio::time::sleep(tokio::time::Duration::from_secs(3)).await;
        client.sync_state().await?;
    }
    anyhow::bail!("Timed out waiting for consumable notes for account {:?}", account_id);
}

#[tokio::main]
async fn main() -> Result<()> {
    println!("=== Miden Auction — Local Node Validation ===\n");

    // Set CWD to integration/ so relative paths (../contracts/, ../keystore-local) work
    std::env::set_current_dir(Path::new("integration"))
        .context("Failed to cd to integration/ — run this binary from project-template/")?;

    // --- Setup client ---
    let ClientSetup {
        mut client,
        keystore,
    } = setup_local_client().await?;

    let sync_summary = client.sync_state().await?;
    println!("Connected to local node. Latest block: {}", sync_summary.block_num);

    // Note: we'll register account-targeted note tags after creating wallets
    // so contract-generated P2ID notes are discoverable via sync.

    // --- Build all contracts ---
    println!("\n--- Building contracts ---");
    let auction_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/auction-account"), true)
            .context("Failed to build auction-account")?,
    );
    let fund_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/fund-note"), true)
            .context("Failed to build fund-note")?,
    );
    let bid_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/bid-note"), true)
            .context("Failed to build bid-note")?,
    );
    let settle_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/settle-note"), true)
            .context("Failed to build settle-note")?,
    );
    println!("All contracts built successfully.");

    // --- Create faucets ---
    println!("\n--- Creating faucets ---");
    let bid_faucet = create_faucet_account(&mut client, keystore.clone(), "BID", 1_000_000, 0)
        .await
        .context("Failed to create BID faucet")?;
    let prize_faucet =
        create_faucet_account(&mut client, keystore.clone(), "PRZ", 1_000_000, 0)
            .await
            .context("Failed to create PRIZE faucet")?;

    // --- Create wallets ---
    println!("\n--- Creating wallets ---");
    let owner = create_basic_wallet_account(&mut client, keystore.clone(), Default::default())
        .await
        .context("Failed to create owner wallet")?;
    println!("Owner ID: {:?}", owner.id());

    let bidder_a = create_basic_wallet_account(&mut client, keystore.clone(), Default::default())
        .await
        .context("Failed to create bidder A wallet")?;
    println!("Bidder A ID: {:?}", bidder_a.id());

    let bidder_b = create_basic_wallet_account(&mut client, keystore.clone(), Default::default())
        .await
        .context("Failed to create bidder B wallet")?;
    println!("Bidder B ID: {:?}", bidder_b.id());

    // Register note tags so contract-generated P2ID notes are discoverable
    for (name, id) in [("owner", owner.id()), ("bidder_a", bidder_a.id()), ("bidder_b", bidder_b.id())] {
        let tag = NoteTag::with_account_target(id);
        client.add_note_tag(tag).await
            .context(format!("Failed to add note tag for {}", name))?;
        println!("Registered note tag for {}: {:?}", name, tag);
    }

    // --- Create auction account ---
    println!("\n--- Creating auction account ---");
    let current_block = client.sync_state().await?.block_num.as_u32();
    let auction_end_block = current_block as u64 + 30;
    println!(
        "Current block: {}, auction ends at block: {}",
        current_block, auction_end_block
    );

    let p2id_root = WellKnownNote::P2ID.script_root();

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
        StorageSlot::with_value(slot_name("auction_owner"), account_id_to_word(owner.id())),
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

    let auction_cfg = AccountCreationConfig {
        storage_slots,
        ..Default::default()
    };
    let auction_component = account_component_from_package(auction_pkg.clone(), &auction_cfg)?;

    let mut auction_seed = [0_u8; 32];
    client.rng().fill_bytes(&mut auction_seed);

    let auction_account = AccountBuilder::new(auction_seed)
        .account_type(AccountType::RegularAccountImmutableCode)
        .storage_mode(AccountStorageMode::Public)
        .with_component(auction_component)
        .with_component(BasicWallet)
        .with_auth_component(NoAuth)
        .build()
        .context("Failed to build auction account")?;

    let auction_id = auction_account.id();
    client
        .add_account(&auction_account, false)
        .await
        .context("Failed to add auction account")?;
    println!("Auction account ID: {:?}", auction_id);

    // ========================================
    // Step 1: Mint 1000 BID → bidder A
    // ========================================
    println!("\n=== Step 1: Mint 1000 BID → bidder A ===");
    let mint_bid_a = TransactionRequestBuilder::new()
        .build_mint_fungible_asset(
            FungibleAsset::new(bid_faucet.id(), 1000)?,
            bidder_a.id(),
            NoteType::Public,
            client.rng(),
        )
        .context("Failed to build mint BID for A")?;
    client
        .submit_new_transaction(bid_faucet.id(), mint_bid_a)
        .await
        .context("Failed to submit mint BID for A")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Minted 1000 BID → bidder A (block {})", blk);

    // ========================================
    // Step 2: Bidder A consumes mint note
    // ========================================
    println!("\n=== Step 2: Bidder A consumes mint note ===");
    let consumable_a = wait_for_consumable_notes(&mut client, bidder_a.id()).await?;
    println!("Consumable notes for bidder A: {}", consumable_a.len());

    let (note_a, _) = consumable_a.into_iter().next().unwrap();
    let note_a: Note = note_a.try_into().context("Failed to convert note A")?;
    let consume_a = TransactionRequestBuilder::new()
        .input_notes([(note_a, None)])
        .build()
        .context("Failed to build consume for A")?;
    client
        .submit_new_transaction(bidder_a.id(), consume_a)
        .await
        .context("Failed to consume mint note for A")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Bidder A received 1000 BID (block {})", blk);

    // ========================================
    // Step 3: Mint 1000 BID → bidder B
    // ========================================
    println!("\n=== Step 3: Mint 1000 BID → bidder B ===");
    let mint_bid_b = TransactionRequestBuilder::new()
        .build_mint_fungible_asset(
            FungibleAsset::new(bid_faucet.id(), 1000)?,
            bidder_b.id(),
            NoteType::Public,
            client.rng(),
        )
        .context("Failed to build mint BID for B")?;
    client
        .submit_new_transaction(bid_faucet.id(), mint_bid_b)
        .await
        .context("Failed to submit mint BID for B")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Minted 1000 BID → bidder B (block {})", blk);

    // ========================================
    // Step 4: Bidder B consumes mint note
    // ========================================
    println!("\n=== Step 4: Bidder B consumes mint note ===");
    let consumable_b = wait_for_consumable_notes(&mut client, bidder_b.id()).await?;
    println!("Consumable notes for bidder B: {}", consumable_b.len());

    let (note_b, _) = consumable_b.into_iter().next().unwrap();
    let note_b: Note = note_b.try_into().context("Failed to convert note B")?;
    let consume_b = TransactionRequestBuilder::new()
        .input_notes([(note_b, None)])
        .build()
        .context("Failed to build consume for B")?;
    client
        .submit_new_transaction(bidder_b.id(), consume_b)
        .await
        .context("Failed to consume mint note for B")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Bidder B received 1000 BID (block {})", blk);

    // ========================================
    // Step 5: Mint 500 PRIZE → owner
    // ========================================
    println!("\n=== Step 5: Mint 500 PRIZE → owner ===");
    let mint_prize = TransactionRequestBuilder::new()
        .build_mint_fungible_asset(
            FungibleAsset::new(prize_faucet.id(), 500)?,
            owner.id(),
            NoteType::Public,
            client.rng(),
        )
        .context("Failed to build mint PRIZE")?;
    client
        .submit_new_transaction(prize_faucet.id(), mint_prize)
        .await
        .context("Failed to submit mint PRIZE")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Minted 500 PRIZE → owner (block {})", blk);

    // ========================================
    // Step 6: Owner consumes mint note
    // ========================================
    println!("\n=== Step 6: Owner consumes PRIZE mint note ===");
    let consumable_owner = wait_for_consumable_notes(&mut client, owner.id()).await?;
    println!("Consumable notes for owner: {}", consumable_owner.len());

    let (note_owner, _) = consumable_owner.into_iter().next().unwrap();
    let note_owner: Note = note_owner.try_into().context("Failed to convert owner note")?;
    let consume_owner = TransactionRequestBuilder::new()
        .input_notes([(note_owner, None)])
        .build()
        .context("Failed to build consume for owner")?;
    client
        .submit_new_transaction(owner.id(), consume_owner)
        .await
        .context("Failed to consume mint note for owner")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Owner received 500 PRIZE (block {})", blk);

    // ========================================
    // Step 7: Owner publishes fund note (500 PRIZE → auction)
    // ========================================
    println!("\n=== Step 7: Owner publishes fund note (500 PRIZE) ===");
    let prize_asset = FungibleAsset::new(prize_faucet.id(), 500)?;
    let fund_note = create_note_from_package(
        &mut client,
        fund_pkg.clone(),
        owner.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![prize_asset.into()])?,
            ..Default::default()
        },
    )
    .context("Failed to create fund note")?;

    let publish_fund = TransactionRequestBuilder::new()
        .own_output_notes(vec![OutputNote::Full(fund_note.clone())])
        .build()
        .context("Failed to build fund publish tx")?;
    client
        .submit_new_transaction(owner.id(), publish_fund)
        .await
        .context("Failed to publish fund note")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Fund note published (block {}). Note ID: {:?}", blk, fund_note.id());

    // ========================================
    // Step 8: Auction account consumes fund note
    // ========================================
    println!("\n=== Step 8: Auction consumes fund note ===");
    let consume_fund = TransactionRequestBuilder::new()
        .input_notes([(fund_note.clone(), None)])
        .build()
        .context("Failed to build fund consume tx")?;
    client
        .submit_new_transaction(auction_id, consume_fund)
        .await
        .context("Failed to consume fund note")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Auction vault funded with 500 PRIZE (block {})", blk);

    // ========================================
    // Step 9: Bidder A publishes bid note (100 BID)
    // ========================================
    println!("\n=== Step 9: Bidder A publishes bid note (100 BID) ===");
    let bid_asset_a = FungibleAsset::new(bid_faucet.id(), 100)?;
    let bid_note_a = create_note_from_package(
        &mut client,
        bid_pkg.clone(),
        bidder_a.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid_asset_a.into()])?,
            ..Default::default()
        },
    )
    .context("Failed to create bid note A")?;

    let publish_bid_a = TransactionRequestBuilder::new()
        .own_output_notes(vec![OutputNote::Full(bid_note_a.clone())])
        .build()
        .context("Failed to build bid A publish tx")?;
    client
        .submit_new_transaction(bidder_a.id(), publish_bid_a)
        .await
        .context("Failed to publish bid note A")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Bid note A published (block {})", blk);

    // ========================================
    // Step 10: Auction consumes bid note A
    // ========================================
    println!("\n=== Step 10: Auction consumes bid note A ===");
    let consume_bid_a = TransactionRequestBuilder::new()
        .input_notes([(bid_note_a.clone(), None)])
        .build()
        .context("Failed to build bid A consume tx")?;
    client
        .submit_new_transaction(auction_id, consume_bid_a)
        .await
        .context("Failed to consume bid note A")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Bid A consumed. Highest bid = 100, bidder = A (block {})", blk);

    // ========================================
    // Step 11: Bidder B publishes bid note (200 BID)
    // ========================================
    println!("\n=== Step 11: Bidder B publishes bid note (200 BID) ===");
    let bid_asset_b = FungibleAsset::new(bid_faucet.id(), 200)?;
    let bid_note_b = create_note_from_package(
        &mut client,
        bid_pkg.clone(),
        bidder_b.id(),
        NoteCreationConfig {
            assets: NoteAssets::new(vec![bid_asset_b.into()])?,
            ..Default::default()
        },
    )
    .context("Failed to create bid note B")?;

    let publish_bid_b = TransactionRequestBuilder::new()
        .own_output_notes(vec![OutputNote::Full(bid_note_b.clone())])
        .build()
        .context("Failed to build bid B publish tx")?;
    client
        .submit_new_transaction(bidder_b.id(), publish_bid_b)
        .await
        .context("Failed to publish bid note B")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Bid note B published (block {})", blk);

    // ========================================
    // Step 12: Auction consumes bid note B (refund → A)
    // ========================================
    println!("\n=== Step 12: Auction consumes bid note B (outbids A, refund created) ===");
    let consume_bid_b = TransactionRequestBuilder::new()
        .input_notes([(bid_note_b.clone(), None)])
        .build()
        .context("Failed to build bid B consume tx")?;
    client
        .submit_new_transaction(auction_id, consume_bid_b)
        .await
        .context("Failed to consume bid note B")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Bid B consumed. Highest bid = 200, bidder = B. Refund note for A. (block {})", blk);

    // ========================================
    // Step 13: Bidder A consumes refund P2ID note
    // ========================================
    println!("\n=== Step 13: Bidder A consumes refund P2ID note ===");
    let consumable_refund = wait_for_consumable_notes(&mut client, bidder_a.id()).await?;
    println!(
        "Consumable notes for bidder A (refund): {}",
        consumable_refund.len()
    );
    let (refund_record, _) = consumable_refund.into_iter().next().unwrap();
    let refund_note: Note = refund_record.try_into().context("Failed to convert refund note")?;
    let consume_refund = TransactionRequestBuilder::new()
        .input_notes([(refund_note, None)])
        .build()
        .context("Failed to build refund consume tx")?;
    client
        .submit_new_transaction(bidder_a.id(), consume_refund)
        .await
        .context("Failed to consume refund note")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Bidder A received 100 BID refund (block {})", blk);

    // ========================================
    // Step 14: Wait for auction to end
    // ========================================
    println!("\n=== Step 14: Waiting for auction end block ({}) ===", auction_end_block);
    loop {
        let sync = client.sync_state().await?;
        let current = sync.block_num.as_u32();
        println!("  Current block: {} / target: {}", current, auction_end_block);
        if current as u64 >= auction_end_block {
            println!("Auction period ended.");
            break;
        }
        tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
    }

    // ========================================
    // Step 15: Owner publishes settle note
    // ========================================
    println!("\n=== Step 15: Owner publishes settle note ===");
    let settle_note = create_note_from_package(
        &mut client,
        settle_pkg.clone(),
        owner.id(),
        NoteCreationConfig::default(),
    )
    .context("Failed to create settle note")?;

    let publish_settle = TransactionRequestBuilder::new()
        .own_output_notes(vec![OutputNote::Full(settle_note.clone())])
        .build()
        .context("Failed to build settle publish tx")?;
    client
        .submit_new_transaction(owner.id(), publish_settle)
        .await
        .context("Failed to publish settle note")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Settle note published (block {}).", blk);

    // ========================================
    // Step 16: Auction consumes settle note → 2 payout notes
    // ========================================
    println!("\n=== Step 16: Auction consumes settle note ===");
    let consume_settle = TransactionRequestBuilder::new()
        .input_notes([(settle_note.clone(), None)])
        .build()
        .context("Failed to build settle consume tx")?;
    client
        .submit_new_transaction(auction_id, consume_settle)
        .await
        .context("Failed to consume settle note")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Auction settled! Payout notes created (block {}).", blk);

    // ========================================
    // Step 17: Owner consumes BID payout P2ID
    // ========================================
    println!("\n=== Step 17: Owner consumes BID payout ===");
    let consumable_payout_owner = wait_for_consumable_notes(&mut client, owner.id()).await?;
    println!(
        "Consumable notes for owner (payout): {}",
        consumable_payout_owner.len()
    );
    let (payout_record, _) = consumable_payout_owner.into_iter().next().unwrap();
    let payout_note: Note = payout_record.try_into().context("Failed to convert payout note")?;
    let consume_payout = TransactionRequestBuilder::new()
        .input_notes([(payout_note, None)])
        .build()
        .context("Failed to build owner payout consume tx")?;
    client
        .submit_new_transaction(owner.id(), consume_payout)
        .await
        .context("Failed to consume owner payout")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Owner received 200 BID payout (block {})", blk);

    // ========================================
    // Step 18: Bidder B consumes PRIZE payout P2ID
    // ========================================
    println!("\n=== Step 18: Bidder B consumes PRIZE payout ===");
    let consumable_payout_b = wait_for_consumable_notes(&mut client, bidder_b.id()).await?;
    println!(
        "Consumable notes for bidder B (payout): {}",
        consumable_payout_b.len()
    );
    let (payout_record_b, _) = consumable_payout_b.into_iter().next().unwrap();
    let payout_note_b: Note = payout_record_b.try_into().context("Failed to convert payout note B")?;
    let consume_payout_b = TransactionRequestBuilder::new()
        .input_notes([(payout_note_b, None)])
        .build()
        .context("Failed to build bidder B payout consume tx")?;
    client
        .submit_new_transaction(bidder_b.id(), consume_payout_b)
        .await
        .context("Failed to consume bidder B payout")?;
    let blk = wait_for_next_block(&mut client).await?;
    println!("Bidder B received 500 PRIZE payout (block {})", blk);

    // ========================================
    // Summary
    // ========================================
    println!("\n=== Auction Complete ===");
    println!("Expected final balances:");
    println!("  Owner: 200 BID");
    println!("  Bidder A: 1000 BID (900 remaining + 100 refund)");
    println!("  Bidder B: 800 BID + 500 PRIZE");
    println!("  Auction: empty vault, is_settled = 1");

    Ok(())
}
