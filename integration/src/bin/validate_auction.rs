use integration::helpers::{
    build_project_in_dir, create_account_from_package, create_basic_wallet_account,
    create_note_from_package, setup_local_client, AccountCreationConfig, ClientSetup,
    NoteCreationConfig,
};

use anyhow::{Context, Result};
use miden_client::{
    account::{AccountStorageMode, AccountType, StorageSlot, StorageSlotName},
    asset::{FungibleAsset, TokenSymbol},
    account::component::BasicFungibleFaucet,
    note::NoteType,
    transaction::{OutputNote, TransactionRequestBuilder},
    Felt, Word,
};
use std::{path::Path, sync::Arc};

// Storage slot names (must match the contract)
const CONFIG_SLOT: &str = "miden::component::miden_auction_account::config";
const HIGHEST_BID_SLOT: &str = "miden::component::miden_auction_account::highest_bid";

#[tokio::main]
async fn main() -> Result<()> {
    println!("=== Sealed-Bid Auction: Local Node Validation ===\n");

    // 1. Setup local client
    let ClientSetup {
        mut client,
        keystore,
    } = setup_local_client().await?;

    let sync = client.sync_state().await?;
    println!("[1] Connected to local node. Latest block: {}", sync.block_num);

    // 2. Build contracts
    println!("\n[2] Building contracts...");
    let account_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/auction-account"), true)
            .context("Failed to build auction-account")?,
    );
    let bid_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/bid-note"), true)
            .context("Failed to build bid-note")?,
    );
    let finalize_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/finalize-note"), true)
            .context("Failed to build finalize-note")?,
    );
    println!("    All 3 contracts built successfully.");

    // 3. Create faucet account
    println!("\n[3] Creating faucet account...");
    let mut init_seed = [0u8; 32];
    client.rng().fill_bytes(&mut init_seed);

    let key_pair = miden_client::crypto::rpo_falcon512::SecretKey::with_rng(client.rng());
    let symbol = TokenSymbol::new("BID").context("Invalid token symbol")?;
    let max_supply = Felt::try_from(1_000_000_u64.to_le_bytes().as_slice())
        .expect("u64 fits in field element");

    let faucet = miden_client::account::AccountBuilder::new(init_seed)
        .account_type(AccountType::FungibleFaucet)
        .storage_mode(AccountStorageMode::Public)
        .with_auth_component(miden_client::account::component::AuthFalcon512Rpo::new(
            miden_client::auth::PublicKeyCommitment::from(key_pair.public_key().to_commitment()),
        ))
        .with_component(BasicFungibleFaucet::new(symbol, 10, max_supply)?)
        .build()
        .context("Failed to build faucet account")?;

    keystore
        .add_key(&miden_client::auth::AuthSecretKey::Falcon512Rpo(key_pair))
        .context("Failed to add faucet key")?;

    client
        .add_account(&faucet, false)
        .await
        .context("Failed to add faucet to client")?;

    println!("    Faucet ID: {}", faucet.id().to_hex());

    // 4. Create creator wallet
    println!("\n[4] Creating creator wallet...");
    let creator = create_basic_wallet_account(
        &mut client,
        keystore.clone(),
        AccountCreationConfig::default(),
    )
    .await
    .context("Failed to create creator wallet")?;
    println!("    Creator ID: {}", creator.id().to_hex());

    // 5. Create bidder wallets
    println!("\n[5] Creating bidder wallets...");
    let bidder1 = create_basic_wallet_account(
        &mut client,
        keystore.clone(),
        AccountCreationConfig::default(),
    )
    .await
    .context("Failed to create bidder1 wallet")?;
    println!("    Bidder1 ID: {}", bidder1.id().to_hex());

    let bidder2 = create_basic_wallet_account(
        &mut client,
        keystore.clone(),
        AccountCreationConfig::default(),
    )
    .await
    .context("Failed to create bidder2 wallet")?;
    println!("    Bidder2 ID: {}", bidder2.id().to_hex());

    // 6. Mint tokens to bidders
    println!("\n[6] Minting tokens to bidders...");
    let mint1_asset = FungibleAsset::new(faucet.id(), 500)?;
    let mint1_request = TransactionRequestBuilder::new()
        .build_mint_fungible_asset(mint1_asset, bidder1.id(), NoteType::Public, client.rng())
        .context("Failed to build mint1 request")?;
    let mint1_note = mint1_request.expected_output_own_notes().pop().unwrap();

    client
        .submit_new_transaction(faucet.id(), mint1_request)
        .await
        .context("Failed to submit mint1 tx")?;
    println!("    Minted 500 BID to bidder1");

    client.sync_state().await?;

    let mint2_asset = FungibleAsset::new(faucet.id(), 500)?;
    let mint2_request = TransactionRequestBuilder::new()
        .build_mint_fungible_asset(mint2_asset, bidder2.id(), NoteType::Public, client.rng())
        .context("Failed to build mint2 request")?;
    let mint2_note = mint2_request.expected_output_own_notes().pop().unwrap();

    client
        .submit_new_transaction(faucet.id(), mint2_request)
        .await
        .context("Failed to submit mint2 tx")?;
    println!("    Minted 500 BID to bidder2");

    client.sync_state().await?;

    // Consume mint notes so bidders have funds in their vaults
    println!("    Consuming mint notes...");
    let consume1 = TransactionRequestBuilder::new()
        .input_notes([(mint1_note, None)])
        .build()
        .context("Failed to build consume1 request")?;
    client
        .submit_new_transaction(bidder1.id(), consume1)
        .await
        .context("Failed to consume mint1 note")?;

    client.sync_state().await?;

    let consume2 = TransactionRequestBuilder::new()
        .input_notes([(mint2_note, None)])
        .build()
        .context("Failed to build consume2 request")?;
    client
        .submit_new_transaction(bidder2.id(), consume2)
        .await
        .context("Failed to consume mint2 note")?;

    client.sync_state().await?;
    println!("    Bidders funded.");

    // 7. Create auction account
    println!("\n[7] Creating auction account...");
    let sync = client.sync_state().await?;
    let current_block = sync.block_num;
    let deadline_block = current_block + 5;
    println!("    Current block: {}, Deadline: {}", current_block, deadline_block);

    let [creator_prefix, creator_suffix] = <[Felt; 2]>::from(creator.id());
    let config = Word::from([
        creator_prefix,
        creator_suffix,
        Felt::from(deadline_block),
        Felt::new(50), // min bid
    ]);

    let storage_slots = vec![
        StorageSlot::with_value(StorageSlotName::new(CONFIG_SLOT).unwrap(), config),
        StorageSlot::with_empty_value(StorageSlotName::new(HIGHEST_BID_SLOT).unwrap()),
        StorageSlot::with_empty_value(
            StorageSlotName::new("miden::component::miden_auction_account::token_faucet").unwrap(),
        ),
    ];

    let auction_account = create_account_from_package(
        &mut client,
        account_pkg.clone(),
        AccountCreationConfig {
            storage_slots,
            ..Default::default()
        },
    )
    .await
    .context("Failed to create auction account")?;
    println!("    Auction account ID: {}", auction_account.id().to_hex());

    // 8. Bidder1 places bid (100 tokens)
    println!("\n[8] Bidder1 placing bid of 100 BID...");
    let bid1_note = create_note_from_package(
        &mut client,
        bid_pkg.clone(),
        bidder1.id(),
        NoteCreationConfig {
            assets: miden_client::note::NoteAssets::new(vec![
                FungibleAsset::new(faucet.id(), 100)?.into(),
            ])?,
            inputs: vec![Felt::new(1), Felt::new(0), Felt::new(0), Felt::new(0)],
            ..Default::default()
        },
    )
    .context("Failed to create bid1 note")?;

    // Publish bid1 note from bidder1
    let publish_bid1 = TransactionRequestBuilder::new()
        .own_output_notes(vec![OutputNote::Full(bid1_note.clone())])
        .build()
        .context("Failed to build publish bid1 request")?;
    client
        .submit_new_transaction(bidder1.id(), publish_bid1)
        .await
        .context("Failed to publish bid1 note")?;
    client.sync_state().await?;

    // Consume bid1 note on auction account
    let consume_bid1 = TransactionRequestBuilder::new()
        .input_notes([(bid1_note.clone(), None)])
        .build()
        .context("Failed to build consume bid1 request")?;
    client
        .submit_new_transaction(auction_account.id(), consume_bid1)
        .await
        .context("Failed to consume bid1 on auction account")?;
    client.sync_state().await?;
    println!("    Bid1 accepted! (100 BID from bidder1)");

    // 9. Bidder2 places higher bid (200 tokens)
    println!("\n[9] Bidder2 placing higher bid of 200 BID...");
    let bid2_note = create_note_from_package(
        &mut client,
        bid_pkg.clone(),
        bidder2.id(),
        NoteCreationConfig {
            assets: miden_client::note::NoteAssets::new(vec![
                FungibleAsset::new(faucet.id(), 200)?.into(),
            ])?,
            inputs: vec![Felt::new(2), Felt::new(0), Felt::new(0), Felt::new(0)],
            ..Default::default()
        },
    )
    .context("Failed to create bid2 note")?;

    let publish_bid2 = TransactionRequestBuilder::new()
        .own_output_notes(vec![OutputNote::Full(bid2_note.clone())])
        .build()
        .context("Failed to build publish bid2 request")?;
    client
        .submit_new_transaction(bidder2.id(), publish_bid2)
        .await
        .context("Failed to publish bid2 note")?;
    client.sync_state().await?;

    let consume_bid2 = TransactionRequestBuilder::new()
        .input_notes([(bid2_note.clone(), None)])
        .build()
        .context("Failed to build consume bid2 request")?;
    client
        .submit_new_transaction(auction_account.id(), consume_bid2)
        .await
        .context("Failed to consume bid2 on auction account")?;
    client.sync_state().await?;
    println!("    Bid2 accepted! (200 BID from bidder2, bidder1 should get refund P2ID note)");

    // 10. Wait for deadline to pass
    println!("\n[10] Waiting for block {} (deadline)...", deadline_block);
    loop {
        let sync = client.sync_state().await?;
        println!("    Current block: {}", sync.block_num);
        if sync.block_num >= deadline_block {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    println!("    Deadline passed!");

    // 11. Creator finalizes auction
    println!("\n[11] Creator finalizing auction...");
    let finalize_note = create_note_from_package(
        &mut client,
        finalize_pkg.clone(),
        creator.id(),
        NoteCreationConfig {
            inputs: vec![Felt::new(5), Felt::new(0), Felt::new(0), Felt::new(0)],
            ..Default::default()
        },
    )
    .context("Failed to create finalize note")?;

    let publish_finalize = TransactionRequestBuilder::new()
        .own_output_notes(vec![OutputNote::Full(finalize_note.clone())])
        .build()
        .context("Failed to build publish finalize request")?;
    client
        .submit_new_transaction(creator.id(), publish_finalize)
        .await
        .context("Failed to publish finalize note")?;
    client.sync_state().await?;

    let consume_finalize = TransactionRequestBuilder::new()
        .input_notes([(finalize_note.clone(), None)])
        .build()
        .context("Failed to build consume finalize request")?;
    client
        .submit_new_transaction(auction_account.id(), consume_finalize)
        .await
        .context("Failed to consume finalize note on auction account")?;
    client.sync_state().await?;
    println!("    Auction finalized! Creator should receive winning bid via P2ID.");

    println!("\n=== Validation Complete ===");
    println!("All auction operations succeeded against local node.");

    Ok(())
}

use rand::RngCore;
